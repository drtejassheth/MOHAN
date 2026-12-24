//! The prescription writer, brought over from the RADHA app. On the patient's page: one page with the diagnosis
//! (and WHO ICD-11 codes), medicines by composition, advice, tests and follow-up, issued with a number and printed
//! on the hospital's letterhead. In the pharmacy: the issued prescriptions, each medicine given from stock or
//! marked as bought outside.
//!
//! What the chart already holds is not typed again: allergies, problems, today's vitals and the tests ordered.
//! The draft is saved as the doctor moves from field to field. MOHAN never suggests a dose.
use crate::api::{self, J, short_time};
use crate::med1::common::{Act, ActStatus, ConfirmButton, Info, NumField, ReasonButton, use_act};
use crate::patients::encode;
use crate::print::{fmt_day, print_html, render};
use dioxus::prelude::*;
use mohan_core::rx::{self, Dx, Med, RxBody};
use serde_json::{Value, json};

const VITALS: [(&str, &str, &str); 7] =
    [("bpSystolic", "BP upper", "mmHg"), ("bpDiastolic", "BP lower", "mmHg"), ("pulse", "Pulse", "/min"), ("tempC", "Temp", "°C"), ("spo2", "SpO₂", "%"), ("weightKg", "Weight", "kg"), ("heightCm", "Height", "cm")];

#[derive(Clone, PartialEq, Default)]
struct Draft {
    id: Option<String>,
    date: String,
    vitals: [Option<f64>; 7],
    complaints: String,
    findings: String,
    diagnosis: String,
    dx: Vec<Dx>,
    meds: Vec<Med>,
    advice: String,
    tests: String,
    follow_up: String,
    referral: String,
}

impl Draft {
    /// The draft being written, or a new one filled from the chart (today's vitals, the tests already ordered).
    fn start(d: &Value) -> Draft {
        let today = api::now_ist().format("%Y-%m-%d").to_string();
        let src = &d["draft"];
        if src.is_null() {
            let v = &d["vitals"];
            return Draft {
                date: today,
                vitals: VITALS.map(|(k, _, _)| v.num(k)),
                complaints: d.str_("reason"),
                tests: d.arr("orderedTests").iter().filter_map(|t| t.as_str()).collect::<Vec<_>>().join(", "),
                meds: vec![Med::default()],
                ..Default::default()
            };
        }
        let mut meds: Vec<Med> = serde_json::from_value(src["meds"].clone()).unwrap_or_default();
        if meds.is_empty() {
            meds.push(Med::default());
        }
        Draft {
            id: src.ostr("id"),
            date: src.ostr("rxDate").unwrap_or(today),
            vitals: VITALS.map(|(k, _, _)| src["vitals"].num(k)),
            complaints: src.str_("complaints"),
            findings: src.str_("findings"),
            diagnosis: src.str_("diagnosis"),
            dx: serde_json::from_value(src["dx"].clone()).unwrap_or_default(),
            meds,
            advice: src.str_("advice"),
            tests: src.str_("tests"),
            follow_up: src.str_("followUp"),
            referral: src.str_("referral"),
        }
    }

    fn body(&self) -> Value {
        let mut vitals = serde_json::Map::new();
        for (i, (k, _, _)) in VITALS.iter().enumerate() {
            if let Some(x) = self.vitals[i] {
                vitals.insert(k.to_string(), json!(x));
            }
        }
        json!({
            "rxDate": self.date, "vitals": vitals, "complaints": self.complaints, "findings": self.findings, "diagnosis": self.diagnosis, "dx": self.dx,
            "meds": self.meds.iter().filter(|m| !m.is_blank()).collect::<Vec<_>>(), "advice": self.advice, "tests": self.tests, "followUp": self.follow_up,
            "referral": self.referral,
        })
    }

    fn template_body(&self) -> RxBody {
        RxBody { diagnosis: self.diagnosis.clone(), dx: self.dx.clone(), meds: self.meds.iter().filter(|m| !m.is_blank()).cloned().collect(), advice: self.advice.clone(), tests: self.tests.clone() }
    }
}

/// Everything the writer keeps while the doctor types.
#[derive(Clone, Copy, PartialEq)]
struct Pen {
    pid: Signal<String>,
    draft: Signal<Draft>,
    saved: Signal<Value>,
    warnings: Signal<Vec<Value>>,
    note: Signal<String>,
    act: Act,
}

impl Pen {
    /// Saves the draft if it changed (or always, with `force`). Returns whether the server has it.
    async fn save(self, force: bool) -> bool {
        let Pen { pid, mut draft, mut saved, mut warnings, mut note, act } = self;
        let body = draft.peek().body();
        if !force && body == *saved.peek() {
            return true;
        }
        match api::post(&format!("/v1/patients/{}/prescriptions/draft", pid.peek()), body.clone()).await {
            Ok(r) => {
                saved.set(body);
                warnings.set(r.arr("warnings"));
                if draft.peek().id.is_none() {
                    draft.write().id = r.ostr("id");
                }
                note.set(format!("Draft saved {}", short_time(r.ostr("updatedAt").as_deref())));
                let mut err = act.err;
                err.set(None);
                true
            }
            Err(e) => {
                act.fail(e.to_string());
                false
            }
        }
    }
    fn autosave(self) {
        spawn(async move {
            self.save(false).await;
        });
    }
    fn med(self, i: usize, f: impl FnOnce(&mut Med)) {
        let mut draft = self.draft;
        if let Some(m) = draft.write().meds.get_mut(i) {
            f(m);
        }
    }
}

/// The patient page's Prescription tab.
#[component]
pub fn PatientRx(id: String) -> Element {
    let id_sig = use_signal(|| id.clone());
    let mut data = use_signal(|| None::<Value>);
    let mut err = use_signal(|| None::<String>);
    let mut tick = use_signal(|| 0u64);
    // Counts the loads: the writer starts afresh only once the new data has arrived, never from the old data.
    let mut loaded = use_signal(|| 0u64);
    let _load = use_resource(move || async move {
        let _ = tick();
        match api::get(&format!("/v1/patients/{}/prescriptions", id_sig())).await {
            Ok(r) => {
                data.set(Some(r));
                loaded += 1;
            }
            Err(e) => err.set(Some(e.to_string())),
        }
    });
    if let Some(e) = err() {
        return rsx! { div { class: "card notice", "{e}" } };
    }
    let Some(d) = data() else { return rsx! {} };
    let can_write = d.flag("canWrite");
    rsx! {
        if can_write { RxWriter { key: "w{loaded}", id: id.clone(), start: d.clone(), ondone: move |_| tick += 1 } }
        RxHistory { list: d.arr("prescriptions"), can_write, ondone: move |_| tick += 1 }
    }
}

#[component]
fn RxWriter(id: String, start: Value, ondone: EventHandler<()>) -> Element {
    let pid = use_signal(|| id.clone());
    let mut draft = use_signal(|| Draft::start(&start));
    let saved = use_signal(|| draft.peek().body());
    let warnings = use_signal(|| start["draft"].arr("warnings"));
    let note = use_signal(String::new);
    let act = use_act();
    let pen = Pen { pid, draft, saved, warnings, note, act };
    let mut pad = use_signal(|| start["pad"].clone());
    let mut pad_open = use_signal(|| !start["pad"].arr("problems").is_empty());
    let mut row = use_signal(|| None::<usize>);
    let mut sugg = use_signal(|| Value::Null);
    let mut seq = use_signal(|| 0u64);
    let mut icd_q = use_signal(String::new);
    let mut icd_hits = use_signal(Vec::<Value>::new);
    let mut icd_seq = use_signal(|| 0u64);
    let mut templates = use_signal(Vec::<Value>::new);
    let mut tpl_tick = use_signal(|| 0u64);
    let mut tpl_pick = use_signal(String::new);
    let mut tpl_name = use_signal(String::new);
    let mut tpl_share = use_signal(|| false);
    let _tpl = use_resource(move || async move {
        let _ = tpl_tick();
        if let Ok(r) = api::get("/v1/rx/templates").await {
            templates.set(r.arr("templates"));
        }
    });

    // Picking a suggestion fills the row; one of the doctor's own medicines brings its dose, timing and duration too.
    let mut pick = move |i: usize, s: Value, mine: bool| {
        pen.med(i, |m| {
            if mine {
                if let Ok(own) = serde_json::from_value::<Med>(s.clone()) {
                    *m = own;
                }
            } else {
                m.composition = s.str_("composition");
                let form = s.str_("form");
                if !form.is_empty() {
                    m.form = form;
                }
            }
        });
        if draft.peek().meds.last().is_some_and(|m| !m.is_blank()) {
            draft.write().meds.push(Med::default());
        }
        row.set(None);
        sugg.set(Value::Null);
        pen.autosave();
    };
    let mut search = move |i: usize, v: String| {
        row.set(Some(i));
        let n = seq() + 1;
        seq.set(n);
        spawn(async move {
            if v.trim().chars().count() < 2 {
                sugg.set(Value::Null);
                return;
            }
            if let Ok(r) = api::get(&format!("/v1/rx/compositions?q={}", encode(v.trim()))).await {
                if *seq.peek() == n {
                    sugg.set(r);
                }
            }
        });
    };
    let issue = move |_| {
        spawn(async move {
            if !pen.save(true).await {
                return;
            }
            if let Some(r) = act.run(Some("Issued"), api::post(&format!("/v1/patients/{}/prescriptions/draft/issue", pid()), json!({}))).await {
                print_html(render("prescription", &r));
                ondone.call(());
            }
        });
    };
    let preview = move |_| {
        spawn(async move {
            if !pen.save(true).await {
                return;
            }
            let Some(rid) = draft.peek().id.clone() else { return };
            if let Some(r) = act.run(None, api::get(&format!("/v1/prescriptions/{rid}"))).await {
                print_html(render("prescription", &r));
            }
        });
    };

    let d = draft.read().clone();
    let allergies: Vec<String> = start.arr("allergies").iter().filter_map(|a| a.as_str().map(String::from)).collect();
    let problems: Vec<String> = start.arr("conditions").iter().map(|c| c.str_("name")).collect();
    let pad_problems: Vec<String> = pad.read().arr("problems").iter().filter_map(|p| p.as_str().map(String::from)).collect();
    let warn = warnings.read().clone();
    let any_allergy = warn.iter().any(|w| w.str_("kind") == "allergy");
    let (mine, comps) = (sugg.read().arr("mine"), sugg.read().arr("compositions"));
    let unit_text = |u: &str| match u {
        "" => "—",
        "continue" => "continue",
        other => rx::UNITS.iter().find(|(k, _)| *k == other).map(|(k, _)| *k).unwrap_or("—"),
    };
    let last = d.meds.len().saturating_sub(1);
    let picked_tpl = templates.read().iter().find(|t| t.str_("id") == tpl_pick()).cloned();
    rsx! {
        div { class: "card rx-writer", onfocusout: move |_| pen.autosave(),
            div { class: "card-head",
                h3 { "Prescription " Info { text: "Write the medicines by composition (generic name). Saved as you go; nothing is final until you issue it. Hints are for you to check and are never printed.".to_string() } }
                span { class: "muted small", "{note}" }
                ActStatus { act }
                button { class: "btn btn-sm", onclick: move |_| pad_open.set(!pad_open()), "My details" }
            }
            if pad_open() {
                PadForm { pad: pad(), onsaved: move |p: Value| { let done = p.arr("problems").is_empty(); pad.set(p); if done { pad_open.set(false); } } }
            }
            div { class: "rx-known",
                if allergies.is_empty() { span { class: "badge badge-muted", "No allergy recorded" } }
                for a in allergies.iter() { span { key: "{a}", class: "badge badge-bad", title: "Allergy on the record", "Allergy: {a}" } }
                for p in problems.iter() { span { key: "{p}", class: "badge", title: "On the problem list", "{p}" } }
            }
            div { class: "inline-form rx-vitals",
                label { "Date" input { r#type: "date", value: "{d.date}", oninput: move |e| draft.write().date = e.value() } }
                for (i, (_, label, unit)) in VITALS.iter().enumerate() {
                    NumField { key: "{i}", label: label.to_string(), unit: unit.to_string(), value: d.vitals[i], onchange: move |v| draft.write().vitals[i] = v }
                }
            }
            div { class: "two-col",
                label { "Complaints" textarea { rows: 2, value: "{d.complaints}", oninput: move |e| draft.write().complaints = e.value() } }
                label { "Findings" textarea { rows: 2, value: "{d.findings}", oninput: move |e| draft.write().findings = e.value() } }
            }
            div { class: "two-col",
                label { "Diagnosis" input { value: "{d.diagnosis}", placeholder: "As you would write it", oninput: move |e| draft.write().diagnosis = e.value() } }
                div { class: "rx-comp",
                    label { span { "ICD-11 " Info { text: "Search the WHO ICD-11 list by code or by words of the title. A code you pick is printed under the diagnosis and added to the problem list.".to_string() } }
                        input { r#type: "search", placeholder: "Find a code: type 2 diab, 5A11", value: "{icd_q}",
                            oninput: move |e| {
                                let v = e.value();
                                icd_q.set(v.clone());
                                let n = icd_seq() + 1;
                                icd_seq.set(n);
                                spawn(async move {
                                    if v.trim().chars().count() < 2 { icd_hits.set(vec![]); return; }
                                    if let Ok(r) = api::get(&format!("/v1/rx/icd?q={}", encode(v.trim()))).await {
                                        if *icd_seq.peek() == n { icd_hits.set(r.arr("results")); }
                                    }
                                });
                            },
                            onblur: move |_| icd_hits.set(vec![]),
                        }
                    }
                    if !icd_hits.read().is_empty() {
                        div { class: "rx-sugg", role: "listbox",
                            for h in icd_hits.read().iter().cloned() {
                                button { key: "{h.str_(\"code\")}", r#type: "button", role: "option",
                                    onmousedown: move |e| {
                                        e.prevent_default();
                                        let x = Dx { code: h.str_("code"), title: h.str_("title") };
                                        if draft.peek().dx.len() < 12 && !draft.peek().dx.iter().any(|y| y.code == x.code) { draft.write().dx.push(x); }
                                        icd_hits.set(vec![]);
                                        icd_q.set(String::new());
                                        pen.autosave();
                                    },
                                    strong { {h.str_("code")} } " " {h.str_("title")}
                                }
                            }
                        }
                    }
                    div { class: "rx-chips",
                        for (k, x) in d.dx.iter().cloned().enumerate() {
                            span { key: "{x.code}", class: "rx-chip", title: "{x.title}", strong { "{x.code}" } " {x.title} "
                                button { r#type: "button", aria_label: "Remove {x.code}", onclick: move |_| { if k < draft.peek().dx.len() { draft.write().dx.remove(k); } pen.autosave(); }, "✕" }
                            }
                        }
                    }
                }
            }
            h4 { class: "rx-title", "℞ Medicines" }
            datalist { id: "rx-timings", for (c, w) in rx::TIMINGS.iter() { option { key: "{c}", value: "{c}", "{w}" } } }
            for (i, m) in d.meds.iter().cloned().enumerate() {
                div { key: "{i}", class: "rx-med",
                    div { class: "rx-med-top",
                        span { class: "rx-n", "{i + 1}" }
                        div { class: "rx-comp grow",
                            input { class: "wide", placeholder: "Composition: generic name and strength", value: "{m.composition}", aria_label: "Medicine {i + 1}: composition",
                                oninput: move |e| { let v = e.value(); pen.med(i, |m| m.composition = v.clone()); search(i, v); },
                                onblur: move |_| if row() == Some(i) { row.set(None) },
                                onkeydown: move |e| {
                                    if e.key() == Key::Escape { row.set(None); }
                                    if e.key() == Key::Enter && row() == Some(i) {
                                        let (own, list) = (sugg.peek().arr("mine"), sugg.peek().arr("compositions"));
                                        if let Some(s) = own.first() { pick(i, s.clone(), true); } else if let Some(s) = list.first() { pick(i, s.clone(), false); }
                                    }
                                },
                            }
                            if row() == Some(i) && (!mine.is_empty() || !comps.is_empty()) {
                                div { class: "rx-sugg", role: "listbox",
                                    for s in mine.iter().cloned() {
                                        button { key: "m{s.str_(\"id\")}", r#type: "button", role: "option", onmousedown: move |e| { e.prevent_default(); pick(i, s.clone(), true); },
                                            span { class: "badge", "Mine" } " " {s.str_("composition")} if !s.str_("brand").is_empty() { span { class: "muted", " ({s.str_(\"brand\")})" } }
                                        }
                                    }
                                    for s in comps.iter().cloned() {
                                        button { key: "c{s.str_(\"composition\")}{s.str_(\"form\")}", r#type: "button", role: "option", onmousedown: move |e| { e.prevent_default(); pick(i, s.clone(), false); },
                                            {s.str_("composition")} span { class: "muted", " · {s.str_(\"form\")}" }
                                        }
                                    }
                                }
                            }
                        }
                        input { class: "rx-brand", placeholder: "Brand (optional)", value: "{m.brand}", aria_label: "Brand", oninput: move |e| pen.med(i, |m| m.brand = e.value()) }
                        select { aria_label: "Form", onchange: move |e| { pen.med(i, |m| m.form = e.value()); pen.autosave(); },
                            option { value: "", selected: m.form.is_empty(), "Form" }
                            for f in rx::FORMS.iter() { option { key: "{f}", value: "{f}", selected: m.form == *f, "{f}" } }
                        }
                    }
                    div { class: "rx-med-how",
                        input { class: "rx-dose", placeholder: "Dose: 1 tab, 5 ml", value: "{m.dose}", aria_label: "Dose", oninput: move |e| pen.med(i, |m| m.dose = e.value()) }
                        input { class: "rx-dose", list: "rx-timings", placeholder: "Timing: 1-0-1", value: "{m.timing}", aria_label: "Timing", oninput: move |e| pen.med(i, |m| m.timing = e.value()) }
                        select { aria_label: "Food", onchange: move |e| { pen.med(i, |m| m.food = e.value()); pen.autosave(); },
                            option { value: "", selected: m.food.is_empty(), "Food" }
                            for f in rx::FOOD.iter() { option { key: "{f}", value: "{f}", selected: m.food == *f, "{f}" } }
                        }
                        input { class: "rx-n-days", r#type: "number", min: "1", max: "999", placeholder: "For", aria_label: "Duration", value: m.n.map(|n| n.to_string()).unwrap_or_default(),
                            oninput: move |e| pen.med(i, |m| {
                                m.n = e.value().trim().parse::<i64>().ok();
                                if m.n.is_some() && m.unit.is_empty() { m.unit = "days".into(); }
                            }) }
                        select { aria_label: "Duration unit", onchange: move |e| { pen.med(i, |m| m.unit = e.value()); pen.autosave(); },
                            option { value: "", selected: m.unit.is_empty(), {unit_text("")} }
                            for (u, _) in rx::UNITS.iter() { option { key: "{u}", value: "{u}", selected: m.unit == *u, {unit_text(u)} } }
                        }
                        input { class: "grow", placeholder: "Note", value: "{m.note}", aria_label: "Note", oninput: move |e| pen.med(i, |m| m.note = e.value()) }
                        span { class: "row-actions",
                            button { r#type: "button", class: "btn btn-sm", title: "Keep in My medicines: offered first next time, with this dose and timing", disabled: m.composition.trim().is_empty(),
                                onclick: move |_| { let body = json!(draft.peek().meds.get(i).cloned().unwrap_or_default()); spawn(async move { act.run(Some("Kept in My medicines"), api::post("/v1/rx/favourites", body)).await; }); }, "☆" }
                            button { r#type: "button", class: "btn btn-sm", title: "Move up", disabled: i == 0, onclick: move |_| { if i > 0 && i < draft.peek().meds.len() { draft.write().meds.swap(i, i - 1); } pen.autosave(); }, "↑" }
                            button { r#type: "button", class: "btn btn-sm", title: "Move down", disabled: i >= last, onclick: move |_| { if i + 1 < draft.peek().meds.len() { draft.write().meds.swap(i, i + 1); } pen.autosave(); }, "↓" }
                            button { r#type: "button", class: "btn btn-sm", title: "Remove this medicine",
                                onclick: move |_| { { let mut w = draft.write(); if i < w.meds.len() { w.meds.remove(i); } if w.meds.is_empty() { w.meds.push(Med::default()); } } pen.autosave(); }, "✕" }
                        }
                    }
                }
            }
            div { class: "rx-add", button { r#type: "button", class: "btn btn-sm", disabled: d.meds.len() >= 30, onclick: move |_| draft.write().meds.push(Med::default()), "+ Medicine" } }
            if !warn.is_empty() {
                div { class: if any_allergy { "suggest suggest-red" } else { "suggest suggest-yellow" }, role: "alert",
                    strong { "Check " } span { class: "muted small", "(hints for you; never printed)" }
                    ul { for (k, w) in warn.iter().enumerate() { li { key: "{k}", {w.str_("text")} } } }
                }
            }
            div { class: "two-col",
                label { "Advice" textarea { rows: 2, value: "{d.advice}", oninput: move |e| draft.write().advice = e.value() } }
                label { "Tests" textarea { rows: 2, value: "{d.tests}", placeholder: "Printed under Investigations", oninput: move |e| draft.write().tests = e.value() } }
            }
            div { class: "two-col",
                label { "Follow-up" input { value: "{d.follow_up}", placeholder: "After 5 days, or a date", oninput: move |e| draft.write().follow_up = e.value() } }
                label { "Referral" input { value: "{d.referral}", placeholder: "Referred to", oninput: move |e| draft.write().referral = e.value() } }
            }
            div { class: "inline-form rx-templates",
                label { span { "Template " Info { text: "A saved set of medicines, advice and tests. Using one adds to what is written, without repeating a medicine.".to_string() } }
                    select { onchange: move |e| tpl_pick.set(e.value()),
                        option { value: "", selected: tpl_pick().is_empty(), "Choose" }
                        for t in templates.read().iter() { option { key: "{t.str_(\"id\")}", value: "{t.str_(\"id\")}", selected: tpl_pick() == t.str_("id"), {t.str_("name")} if !t.flag("mine") { " · shared" } } }
                    }
                }
                button { r#type: "button", class: "btn btn-sm", disabled: picked_tpl.is_none(),
                    onclick: move |_| {
                        let Some(t) = templates.peek().iter().find(|t| t.str_("id") == *tpl_pick.peek()).cloned() else { return };
                        let Ok(body) = serde_json::from_value::<RxBody>(t["body"].clone()) else { return };
                        let out = rx::apply_template(&draft.peek().template_body(), &body);
                        {
                            let mut w = draft.write();
                            w.diagnosis = out.diagnosis;
                            w.dx = out.dx;
                            w.meds = out.meds;
                            w.meds.push(Med::default());
                            w.advice = out.advice;
                            w.tests = out.tests;
                        }
                        pen.autosave();
                    }, "Use" }
                if picked_tpl.as_ref().is_some_and(|t| t.flag("mine")) {
                    ConfirmButton { label: "Remove".to_string(), question: "Remove this template?".to_string(), class: "btn btn-sm".to_string(),
                        onconfirm: move |_| { let tid = tpl_pick(); spawn(async move { if act.run(Some("Template removed"), api::post(&format!("/v1/rx/templates/{tid}/remove"), json!({}))).await.is_some() { tpl_pick.set(String::new()); tpl_tick += 1; } }); } }
                }
                input { placeholder: "New template name", value: "{tpl_name}", oninput: move |e| tpl_name.set(e.value()) }
                label { class: "check", title: "Offer this template to the hospital's other doctors", input { r#type: "checkbox", checked: tpl_share(), onchange: move |e| tpl_share.set(e.checked()) } "Share" }
                button { r#type: "button", class: "btn btn-sm", disabled: tpl_name.read().trim().chars().count() < 2,
                    onclick: move |_| {
                        let body = json!({ "name": tpl_name.peek().trim(), "shared": tpl_share(), "body": draft.peek().template_body() });
                        spawn(async move { if act.run(Some("Template saved"), api::post("/v1/rx/templates", body)).await.is_some() { tpl_name.set(String::new()); tpl_tick += 1; } });
                    }, "Save template" }
            }
            if !pad_problems.is_empty() { div { class: "suggest suggest-yellow", for p in pad_problems.iter() { div { key: "{p}", "{p}" } } } }
            div { class: "inline-form rx-actions",
                button { r#type: "button", class: "btn btn-primary", disabled: act.busy() || !pad_problems.is_empty(), onclick: issue, "Issue and print" }
                button { r#type: "button", class: "btn", disabled: act.busy(), title: "See the page as it will print, marked PREVIEW", onclick: preview, "Preview" }
                ConfirmButton { label: "Discard".to_string(), question: "Discard this draft?".to_string(),
                    onconfirm: move |_| { spawn(async move { if act.run(None, api::post(&format!("/v1/patients/{}/prescriptions/draft/discard", pid()), json!({}))).await.is_some() { ondone.call(()); } }); } }
            }
        }
    }
}

/// The doctor's own qualifications and registration number: entered once, printed on every prescription.
#[component]
fn PadForm(pad: Value, onsaved: EventHandler<Value>) -> Element {
    let mut reg = use_signal(|| pad.str_("registrationNo"));
    let mut qual = use_signal(|| pad.str_("qualification"));
    let mut council = use_signal(|| pad.str_("council"));
    let mut spec = use_signal(|| pad.str_("specialty"));
    let act = use_act();
    rsx! {
        div { class: "inline-form rx-pad",
            label { "Registration no." input { value: "{reg}", oninput: move |e| reg.set(e.value()) } }
            label { "Council" input { value: "{council}", placeholder: "State medical council", oninput: move |e| council.set(e.value()) } }
            label { class: "grow", "Qualifications" input { value: "{qual}", placeholder: "MBBS, MD (Medicine)", oninput: move |e| qual.set(e.value()) } }
            label { "Speciality" input { value: "{spec}", oninput: move |e| spec.set(e.value()) } }
            button { r#type: "button", class: "btn btn-primary btn-sm", disabled: reg.read().trim().chars().count() < 2 || act.busy(),
                onclick: move |_| {
                    let body = json!({ "registrationNo": reg.peek().trim(), "qualification": qual.peek().trim(), "council": council.peek().trim(), "specialty": spec.peek().trim() });
                    spawn(async move { if let Some(p) = act.run(Some("Saved"), api::post("/v1/rx/pad", body)).await { onsaved.call(p); } });
                }, "Save" }
            ActStatus { act }
        }
    }
}

fn status_class(s: &str) -> &'static str {
    match s {
        "issued" => "badge badge-ok",
        "cancelled" => "badge badge-muted",
        _ => "badge",
    }
}

/// The patient's earlier prescriptions, newest first: print again, repeat, or cancel with a reason.
#[component]
fn RxHistory(list: Vec<Value>, can_write: bool, ondone: EventHandler<()>) -> Element {
    let act = use_act();
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { "Prescriptions " span { class: "badge", {list.len().to_string()} } } ActStatus { act } }
            if list.is_empty() { p { class: "muted", "None" } }
            for r in list.iter().cloned() {
                {
                    let rid = r.str_("id");
                    let (rid2, row) = (rid.clone(), r.clone());
                    let issued = r.str_("status") == "issued";
                    rsx! {
                        div { key: "{rid}", class: "hist",
                            div {
                                strong { {r.str_("rxNo")} } " " span { class: status_class(&r.str_("status")), {r.str_("status")} } " "
                                if issued && r.str_("supply") == "waiting" { span { class: "badge badge-warn", title: "Waiting at the pharmacy", "pharmacy" } " " }
                                span { class: "muted small", {format!("{} · {} · {}", fmt_day(&r.str_("rxDate")), r.str_("doctor"), r.str_("summary"))} }
                                span { class: "row-actions",
                                    button { class: "btn btn-sm", onclick: move |_| print_html(render("prescription", &row)), "🖨 Print" }
                                    if can_write {
                                        button { class: "btn btn-sm", title: "Start a new prescription with these medicines, diagnosis, advice and tests",
                                            onclick: move |_| { let rid = rid.clone(); spawn(async move { if act.run(Some("Copied into a new draft"), api::post(&format!("/v1/prescriptions/{rid}/repeat"), json!({}))).await.is_some() { ondone.call(()); } }); }, "Repeat" }
                                    }
                                    if can_write && issued {
                                        ReasonButton { label: "Cancel", placeholder: "Why cancel?", min: 3,
                                            onsubmit: move |why: String| { let rid = rid2.clone(); spawn(async move { if act.run(Some("Cancelled"), api::post(&format!("/v1/prescriptions/{rid}/cancel"), json!({ "reason": why }))).await.is_some() { ondone.call(()); } }); } }
                                    }
                                }
                            }
                            for (k, l) in r.arr("lines").iter().enumerate() {
                                div { key: "{k}", class: "small", strong { {l.str_("label")} } if !l.str_("doseLine").is_empty() { span { class: "muted", " — {l.str_(\"doseLine\")}" } } }
                            }
                            if let Some(why) = r.ostr("cancelReason") { div { class: "small muted", "Cancelled: {why}" } }
                        }
                    }
                }
            }
        }
    }
}

/// The pharmacy's list: issued prescriptions with medicines still to give.
#[component]
pub fn RxPharmacy() -> Element {
    let mut data = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get("/v1/pharmacy/prescriptions").await {
            data.set(Some(r));
        }
    });
    use_future(move || async move {
        loop {
            crate::platform::sleep(std::time::Duration::from_secs(20)).await;
            tick += 1;
        }
    });
    let Some(d) = data() else { return rsx! {} };
    let list = d.arr("prescriptions");
    let items = d.arr("items");
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Written prescriptions " span { class: "badge", {list.len().to_string()} } " " Info { text: "Prescriptions the doctors issued. Give each medicine from stock (stock and the bill update by themselves) or mark it as bought outside.".to_string() } }
                ActStatus { act }
                button { class: "btn btn-sm", onclick: move |_| tick += 1, "Refresh" }
            }
            if list.is_empty() { p { class: "muted", "None waiting" } }
            for r in list.iter().cloned() {
                {
                    let rid = r.str_("id");
                    let (rid2, rid3) = (rid.clone(), rid.clone());
                    let warn = r.arr("warnings");
                    rsx! {
                        div { key: "{rid}", class: "hist rx-supply",
                            div {
                                strong { {r.str_("patientLabel")} } " " span { class: "muted small", {format!("{} · {} · {} · {}", r.str_("uhid"), r.str_("rxNo"), r.str_("doctor"), short_time(r.ostr("issuedAt").as_deref()))} } " "
                                for a in r.arr("allergies").iter().filter_map(|a| a.as_str().map(String::from)) { span { key: "{a}", class: "badge badge-bad", "Allergy: {a}" } }
                                span { class: "row-actions",
                                    button { class: "btn btn-sm", title: "Print the prescription",
                                        onclick: move |_| { let rid = rid2.clone(); spawn(async move { if let Some(p) = act.run(None, api::get(&format!("/v1/prescriptions/{rid}"))).await { print_html(render("prescription", &p)); } }); }, "🖨 Print" }
                                    ConfirmButton { label: "Rest outside".to_string(), question: "Mark the remaining medicines as bought outside?".to_string(), class: "btn btn-sm".to_string(),
                                        onconfirm: move |_| { let rid = rid3.clone(); spawn(async move { if act.run(Some("Closed"), api::post(&format!("/v1/prescriptions/{rid}/supply/close"), json!({}))).await.is_some() { tick += 1; } }); } }
                                }
                            }
                            if !warn.is_empty() {
                                div { class: "suggest suggest-yellow small", strong { "Check with the doctor if unsure: " } for (k, w) in warn.iter().enumerate() { span { key: "{k}", {w.str_("text")} " " } } }
                            }
                            for l in r.arr("lines").iter().cloned() {
                                SupplyLine { key: "{rid}-{l.int(\"line\")}", rx_id: rid.clone(), line: l, items: items.clone(), act, ondone: move |_| tick += 1 }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn SupplyLine(rx_id: String, line: Value, items: Vec<Value>, act: Act, ondone: EventHandler<()>) -> Element {
    let matches = line.arr("matches");
    let mut item = use_signal(|| matches.first().map(|m| m.str_("id")).unwrap_or_default());
    let mut qty = use_signal(|| line.num("suggestedQuantity"));
    let n = line.int("line");
    let supply = line["supply"].clone();
    let stock_label = |i: &Value| format!("{}{} · {} in stock", i.str_("name"), i.ostr("strength").map(|s| format!(" {s}")).unwrap_or_default(), i.num("onHand").unwrap_or(0.0));
    // ✓ the same medicine and strength; ≈ the same medicine in another strength.
    let mark = |m: &Value| if m.flag("sameStrength") { "✓" } else { "≈ other strength:" };
    let others: Vec<Value> = items.iter().filter(|i| !matches.iter().any(|m| m.str_("id") == i.str_("id"))).cloned().collect();
    let (rid, rid2) = (rx_id.clone(), rx_id.clone());
    rsx! {
        div { class: "rx-supply-line",
            div { class: "grow",
                strong { {format!("{n}. {}", line.str_("label"))} }
                if !line.str_("doseLine").is_empty() { span { class: "muted small", " — {line.str_(\"doseLine\")}" } }
                if !line.str_("note").is_empty() { span { class: "muted small", " · {line.str_(\"note\")}" } }
            }
            if !supply.is_null() {
                if supply.str_("outcome") == "dispensed" {
                    span { class: "badge badge-ok", {format!("Given: {} × {}", supply.str_("itemName"), supply.num("quantity").unwrap_or(0.0))} }
                } else {
                    span { class: "badge badge-muted", "Bought outside" }
                }
            } else {
                select { aria_label: "Stock item", onchange: move |e| item.set(e.value()),
                    option { value: "", selected: item().is_empty(), if matches.is_empty() { "Not matched in stock" } else { "Choose" } }
                    for m in matches.iter() { option { key: "{m.str_(\"id\")}", value: "{m.str_(\"id\")}", selected: item() == m.str_("id"), {format!("{} {}", mark(m), stock_label(m))} } }
                    for m in others.iter() { option { key: "{m.str_(\"id\")}", value: "{m.str_(\"id\")}", selected: item() == m.str_("id"), {stock_label(m)} } }
                }
                NumField { label: "Qty".to_string(), value: qty(), min: 0.0, onchange: move |v| qty.set(v) }
                button { class: "btn btn-primary btn-sm", disabled: item().is_empty() || qty().is_none_or(|q| q <= 0.0) || act.busy(),
                    onclick: move |_| {
                        let (rid, body) = (rid.clone(), json!({ "line": n, "itemId": item(), "quantity": qty() }));
                        spawn(async move { if act.run(Some("Given from stock"), api::post(&format!("/v1/prescriptions/{rid}/supply"), body)).await.is_some() { ondone.call(()); } });
                    }, "Give" }
                button { class: "btn btn-sm", disabled: act.busy(), title: "The patient buys this medicine outside; nothing is taken from stock",
                    onclick: move |_| {
                        let rid = rid2.clone();
                        spawn(async move { if act.run(Some("Marked outside"), api::post(&format!("/v1/prescriptions/{rid}/supply"), json!({ "line": n, "outside": true }))).await.is_some() { ondone.call(()); } });
                    }, "Outside" }
            }
        }
    }
}
