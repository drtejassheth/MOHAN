//! The patient chart (features modelled on OpenMRS patient chart, flags, attachments, tasks, draw app and
//! medication side effects): vitals, notes, allergies, problems, alerts, to-dos, vaccinations, reactions,
//! body map, files and "find in chart".
use crate::api::{self, J, fmt_time, human, short_time};
use crate::med1::common::{ActStatus, ConfirmButton, Info, NumField, use_act};
use dioxus::prelude::*;
use serde_json::{Value, json};

pub const FLAG_LABELS: &[(&str, &str)] = &[
    ("allergy", "Allergy"), ("mlc", "MLC"), ("dnr", "DNR"), ("isolation", "Isolation"), ("fall_risk", "Fall risk"),
    ("violence_risk", "Violence risk"), ("vip", "VIP"), ("pregnant", "Pregnant"), ("other", "Alert"),
];

pub fn flag_label(k: &str) -> &'static str {
    FLAG_LABELS.iter().find(|(c, _)| *c == k).map(|(_, l)| *l).unwrap_or("Alert")
}

/// Banner alerts (allergies, medico-legal case, staff-raised flags).
#[component]
pub fn FlagBadges(flags: Vec<Value>) -> Element {
    rsx! {
        if !flags.is_empty() {
            div { class: "pt-alerts", role: "note", aria_label: "Alerts",
                for (i, f) in flags.iter().enumerate() {
                    span { key: "{i}", class: if matches!(f.str_("kind").as_str(), "allergy" | "dnr" | "isolation" | "mlc") { "badge badge-bad" } else { "badge badge-warn" },
                        title: f.str_("note"),
                        {format!("{}{}", flag_label(&f.str_("kind")), f.ostr("note").map(|n| format!(": {n}")).unwrap_or_default())} }
                }
            }
        }
    }
}

fn opt(s: &Signal<String>) -> Value {
    let v = s.read().trim().to_string();
    if v.is_empty() { Value::Null } else { json!(v) }
}

#[component]
pub fn PatientChart(id: String, ondone: EventHandler<()>) -> Element {
    let id_sig = use_signal(|| id.clone());
    let mut data = use_signal(|| None::<Value>);
    let mut err = use_signal(|| None::<String>);
    let mut tick = use_signal(|| 0u64);
    let _load = use_resource(move || async move {
        let _ = tick();
        match api::get(&format!("/v1/patients/{}/chart", id_sig())).await {
            Ok(r) => data.set(Some(r)),
            Err(e) => err.set(Some(e.to_string())),
        }
    });
    if let Some(e) = err() {
        return rsx! { div { class: "card alert alert-error", "{e}" } };
    }
    let Some(d) = data() else { return rsx! { p { class: "muted", "Loading…" } } };
    let w = d.flag("canWrite");
    let reload = move |_: ()| {
        tick += 1;
        ondone.call(());
    };
    rsx! {
        ChartSearch { id: id.clone() }
        div { class: "two-col",
            div {
                Vitals { id: id.clone(), items: d.arr("vitals"), can_write: w, ondone: reload }
                Notes { id: id.clone(), items: d.arr("notes"), can_write: w, ondone: reload }
                BodyMap { id: id.clone(), marks: d.arr("marks"), can_write: w, ondone: reload }
            }
            div {
                Allergies { id: id.clone(), items: d.arr("allergies"), can_write: w, ondone: reload }
                Problems { id: id.clone(), items: d.arr("conditions"), can_write: w, ondone: reload }
                Alerts { id: id.clone(), items: d.arr("flags"), can_write: w, ondone: reload }
                Todos { id: id.clone(), items: d.arr("tasks"), can_write: w, ondone: reload }
                Vaccines { id: id.clone(), items: d.arr("immunizations"), can_write: w, ondone: reload }
                Reactions { id: id.clone(), items: d.arr("reactions"), can_write: w, ondone: reload }
            }
        }
    }
}

#[component]
fn ChartSearch(id: String) -> Element {
    let mut q = use_signal(String::new);
    let mut hits = use_signal(|| None::<Vec<Value>>);
    let id2 = id.clone();
    let run = move || {
        let (id, text) = (id2.clone(), q.read().trim().to_string());
        spawn(async move {
            if text.chars().count() < 2 {
                hits.set(None);
                return;
            }
            if let Ok(r) = api::get(&format!("/v1/patients/{id}/chart/search?q={}", crate::patients::encode(&text))).await {
                hits.set(Some(r.arr("hits")));
            }
        });
    };
    let run2 = run.clone();
    rsx! {
        div { class: "card",
            div { class: "inline-form",
                input { class: "grow", r#type: "search", placeholder: "Find in chart — notes, results, problems, forms, files…", value: "{q}",
                    oninput: move |e| q.set(e.value()), onkeydown: move |e| if e.key() == Key::Enter { run2() } }
                button { class: "btn btn-sm", onclick: move |_| run(), "Find" }
                if hits().is_some() { button { class: "link small", onclick: move |_| { hits.set(None); q.set(String::new()); }, "Clear" } }
            }
            if let Some(list) = hits() {
                if list.is_empty() { p { class: "muted small", "Nothing found" } }
                for (i, h) in list.iter().enumerate() {
                    div { key: "{i}", class: "hist small", span { class: "badge", {h.str_("kind")} } " " {short_time(h.ostr("at").as_deref())} " · " {h.str_("text")} }
                }
            }
        }
    }
}

const VITAL_COLS: &[(&str, &str)] = &[("bp", "BP"), ("pulse", "Pulse"), ("respRate", "RR"), ("tempC", "Temp"), ("spo2", "SpO₂"), ("weightKg", "Wt"), ("pain", "Pain"), ("glucoseMgdl", "Sugar")];

#[component]
fn Vitals(id: String, items: Vec<Value>, can_write: bool, ondone: EventHandler<()>) -> Element {
    let mut f = use_signal(|| json!({}));
    let mut note = use_signal(String::new);
    let act = use_act();
    let set = move |k: &'static str| move |x: Option<f64>| { let mut v = f.write(); v[k] = x.map(|n| json!(n)).unwrap_or(Value::Null); };
    let get = move |k: &str| f.read()[k].as_f64();
    let id2 = id.clone();
    let save = move |_| {
        let mut body = f.read().clone();
        body["note"] = opt(&note);
        let id = id2.clone();
        spawn(async move {
            if let Some(r) = act.run(Some("Saved"), api::post(&format!("/v1/patients/{id}/vitals"), body)).await {
                f.set(json!({}));
                note.set(String::new());
                if r["flags"].as_object().is_some_and(|m| m.values().any(|x| x == "critical")) {
                    let mut ok = act.ok;
                    ok.set(Some("Saved · CRITICAL value — an urgent to-do was made for this section".into()));
                }
                ondone.call(());
            }
        });
    };
    let cell = |v: &Value, k: &str| -> (String, String) {
        let flag = v["flags"][k].as_str().unwrap_or("").to_string();
        let text = match k {
            "bp" => match (v.num("bpSystolic"), v.num("bpDiastolic")) { (Some(s), Some(d)) => format!("{s}/{d}"), _ => String::new() },
            _ => v.num(k).map(|x| x.to_string()).unwrap_or_default(),
        };
        let flag = if k == "bp" { v["flags"]["bpSystolic"].as_str().or(v["flags"]["bpDiastolic"].as_str()).unwrap_or("").to_string() } else { flag };
        (text, flag)
    };
    rsx! {
        div { class: "card",
            h3 { "Vitals" }
            if can_write {
                div { class: "vitals",
                    NumField { label: "BP sys", value: get("bpSystolic"), onchange: set("bpSystolic"), unit: "mmHg".to_string() }
                    NumField { label: "dia", value: get("bpDiastolic"), onchange: set("bpDiastolic") }
                    NumField { label: "Pulse", value: get("pulse"), onchange: set("pulse"), unit: "/min".to_string() }
                    NumField { label: "RR", value: get("respRate"), onchange: set("respRate"), unit: "/min".to_string() }
                    NumField { label: "Temp", value: get("tempC"), onchange: set("tempC"), unit: "°C".to_string(), step: "0.1".to_string() }
                    NumField { label: "SpO₂", value: get("spo2"), onchange: set("spo2"), unit: "%".to_string() }
                    NumField { label: "Weight", value: get("weightKg"), onchange: set("weightKg"), unit: "kg".to_string(), step: "0.1".to_string() }
                    NumField { label: "Height", value: get("heightCm"), onchange: set("heightCm"), unit: "cm".to_string() }
                    NumField { label: "Pain", value: get("pain"), onchange: set("pain"), unit: "/10".to_string(), min: 0.0, max: 10.0 }
                    NumField { label: "Sugar", value: get("glucoseMgdl"), onchange: set("glucoseMgdl"), unit: "mg/dL".to_string() }
                }
                div { class: "inline-form",
                    input { class: "grow", placeholder: "Note (optional)", value: "{note}", oninput: move |e| note.set(e.value()) }
                    button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: save, "Save vitals" }
                    ActStatus { act }
                }
            }
            if items.is_empty() { p { class: "muted", "None recorded" } } else {
                table { class: "table dense",
                    thead { tr { th { "When" } for (_, l) in VITAL_COLS.iter() { th { key: "{l}", "{l}" } } th { "BMI" } } }
                    tbody {
                        for v in items.iter().take(10) {
                            tr { key: "{v.str_(\"id\")}", title: format!("{}{}", v.str_("recordedBy"), v.ostr("note").map(|n| format!(" — {n}")).unwrap_or_default()),
                                td { class: "small", {short_time(v.ostr("takenAt").as_deref())} }
                                for (k, _) in VITAL_COLS.iter() {
                                    {
                                        let (t, fl) = cell(v, k);
                                        rsx! { td { key: "{k}", class: format!("v-{fl}"), "{t}" } }
                                    }
                                }
                                td { {v.num("bmi").map(|b| b.to_string()).unwrap_or_default()} }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Notes(id: String, items: Vec<Value>, can_write: bool, ondone: EventHandler<()>) -> Element {
    let mut open = use_signal(|| false);
    let mut kind = use_signal(|| "visit".to_string());
    let (mut s, mut o, mut a, mut p, mut dx) = (use_signal(String::new), use_signal(String::new), use_signal(String::new), use_signal(String::new), use_signal(String::new));
    let act = use_act();
    let id2 = id.clone();
    let save = move |_| {
        let diagnoses: Vec<String> = dx.read().split([';', ',', '\n']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        let body = json!({ "kind": kind(), "subjective": opt(&s), "objective": opt(&o), "assessment": opt(&a), "plan": opt(&p), "diagnoses": diagnoses });
        let id = id2.clone();
        spawn(async move {
            if let Some(r) = act.run(Some("Saved"), api::post(&format!("/v1/patients/{id}/notes"), body)).await {
                for x in [s, o, a, p, dx].iter_mut() {
                    x.set(String::new());
                }
                open.set(false);
                let added = r.arr("problemsAdded");
                if !added.is_empty() {
                    let mut ok = act.ok;
                    ok.set(Some(format!("Saved · added to problems: {}", added.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "))));
                }
                ondone.call(());
            }
        });
    };
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Notes " span { class: "badge", {items.len().to_string()} } }
                if can_write { button { class: "btn btn-sm", onclick: move |_| open.toggle(), if open() { "Close" } else { "+ Note" } } }
                ActStatus { act }
            }
            if open() {
                div { class: "edit-details",
                    div { class: "seg", for (k, l) in [("visit", "Visit"), ("progress", "Progress"), ("procedure", "Procedure"), ("discharge", "Discharge")] {
                        button { key: "{k}", class: if kind() == k { "on" } else { "" }, onclick: move |_| kind.set(k.to_string()), "{l}" } } }
                    label { "Complaints / history" textarea { rows: 2, value: "{s}", oninput: move |e| s.set(e.value()) } }
                    label { "Examination" textarea { rows: 2, value: "{o}", oninput: move |e| o.set(e.value()) } }
                    label { "Assessment" textarea { rows: 2, value: "{a}", oninput: move |e| a.set(e.value()) } }
                    label { "Diagnoses " Info { text: "Separate with ; — each new one is added to the problem list automatically.".to_string() }
                        input { value: "{dx}", placeholder: "e.g. Type 2 diabetes; Hypertension", oninput: move |e| dx.set(e.value()) } }
                    label { "Plan" textarea { rows: 2, value: "{p}", oninput: move |e| p.set(e.value()) } }
                    div { class: "actions", button { class: "btn btn-primary", disabled: act.busy(), onclick: save, "Save note" } }
                }
            }
            if items.is_empty() { p { class: "muted", "None" } }
            for n in items.iter().take(15) {
                div { key: "{n.str_(\"id\")}", class: "hist",
                    div { span { class: "badge", {human(&n.str_("kind"))} } " " strong { {fmt_time(n.ostr("recordedAt").as_deref())} } span { class: "muted small", {format!(" · {}", n.str_("recordedBy"))} } }
                    for (k, l) in [("subjective", "C/o"), ("objective", "O/E"), ("assessment", "A"), ("plan", "Plan")] {
                        if let Some(t) = n.ostr(k) { div { key: "{k}", class: "small note-line", strong { "{l}: " } "{t}" } }
                    }
                }
            }
        }
    }
}

/// A small add-form card used by the list sections of the chart.
#[component]
fn ListCard(title: String, count: usize, can_write: bool, add_label: String, children: Element, form: Element) -> Element {
    let mut open = use_signal(|| false);
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "{title} " span { class: "badge", "{count}" } }
                if can_write { button { class: "btn btn-sm", onclick: move |_| open.toggle(), {if open() { "Close".to_string() } else { add_label.clone() }} } }
            }
            if open() { {form} }
            {children}
        }
    }
}

#[component]
fn Allergies(id: String, items: Vec<Value>, can_write: bool, ondone: EventHandler<()>) -> Element {
    let mut allergen = use_signal(String::new);
    let mut kind = use_signal(|| "drug".to_string());
    let mut sev = use_signal(|| "moderate".to_string());
    let mut reaction = use_signal(String::new);
    let act = use_act();
    let id2 = id.clone();
    let save = move |_| {
        let body = json!({ "allergen": allergen.read().trim(), "kind": kind(), "severity": sev(), "reaction": opt(&reaction) });
        let id = id2.clone();
        spawn(async move {
            if act.run(Some("Saved"), api::post(&format!("/v1/patients/{id}/allergies"), body)).await.is_some() {
                allergen.set(String::new());
                reaction.set(String::new());
                ondone.call(());
            }
        });
    };
    let active = items.iter().filter(|a| a.str_("status") == "active").count();
    rsx! {
        ListCard { title: "Allergies", count: active, can_write, add_label: "+ Allergy",
            form: rsx! {
                div { class: "inline-form",
                    input { class: "grow", placeholder: "Allergen (e.g. Penicillin)", value: "{allergen}", oninput: move |e| allergen.set(e.value()) }
                    select { value: "{kind}", onchange: move |e| kind.set(e.value()), for k in ["drug", "food", "environment", "other"] { option { key: "{k}", value: "{k}", selected: kind().to_string() == k.to_string(), "{k}" } } }
                    select { value: "{sev}", onchange: move |e| sev.set(e.value()), for k in ["mild", "moderate", "severe"] { option { key: "{k}", value: "{k}", selected: sev().to_string() == k.to_string(), "{k}" } } }
                    input { placeholder: "Reaction", value: "{reaction}", oninput: move |e| reaction.set(e.value()) }
                    button { class: "btn btn-primary btn-sm", disabled: allergen.read().trim().len() < 2 || act.busy(), onclick: save, "Add" }
                    ActStatus { act }
                }
            },
            if items.is_empty() { p { class: "muted small", "No allergy recorded" } }
            for a in items.iter() {
                {
                    let aid = a.str_("id");
                    let on = a.str_("status") == "active";
                    rsx! {
                        div { key: "{aid}", class: if on { "hist small" } else { "hist small row-dim" },
                            span { class: if a.str_("severity") == "severe" { "badge badge-bad" } else { "badge badge-warn" }, {a.str_("severity")} } " "
                            strong { {a.str_("allergen")} } {format!(" ({})", a.str_("kind"))} {a.ostr("reaction").map(|r| format!(" — {r}")).unwrap_or_default()}
                            if !on { " · inactive" }
                            if on && can_write { " " ConfirmButton { label: "Remove", class: "link small", question: "Mark this allergy inactive?",
                                onconfirm: move |_| { let aid = aid.clone(); spawn(async move { if api::post(&format!("/v1/allergies/{aid}/inactivate"), json!({})).await.is_ok() { ondone.call(()); } }); } } }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Problems(id: String, items: Vec<Value>, can_write: bool, ondone: EventHandler<()>) -> Element {
    let mut name = use_signal(String::new);
    let mut icd = use_signal(String::new);
    let mut onset = use_signal(String::new);
    let act = use_act();
    let id2 = id.clone();
    let save = move |_| {
        let body = json!({ "name": name.read().trim(), "icdCode": opt(&icd), "onsetDate": opt(&onset) });
        let id = id2.clone();
        spawn(async move {
            if act.run(Some("Saved"), api::post(&format!("/v1/patients/{id}/conditions"), body)).await.is_some() {
                name.set(String::new());
                icd.set(String::new());
                ondone.call(());
            }
        });
    };
    let active = items.iter().filter(|a| a.str_("status") == "active").count();
    rsx! {
        ListCard { title: "Problems", count: active, can_write, add_label: "+ Problem",
            form: rsx! {
                div { class: "inline-form",
                    input { class: "grow", placeholder: "Problem / diagnosis", value: "{name}", oninput: move |e| name.set(e.value()) }
                    input { placeholder: "ICD-10 (optional)", value: "{icd}", size: 8, oninput: move |e| icd.set(e.value()) }
                    label { "Since " input { r#type: "date", value: "{onset}", oninput: move |e| onset.set(e.value()) } }
                    button { class: "btn btn-primary btn-sm", disabled: name.read().trim().len() < 2 || act.busy(), onclick: save, "Add" }
                    ActStatus { act }
                }
            },
            if items.is_empty() { p { class: "muted small", "None" } }
            for c in items.iter() {
                {
                    let cid = c.str_("id");
                    let on = c.str_("status") == "active";
                    rsx! {
                        div { key: "{cid}", class: if on { "hist small" } else { "hist small row-dim" },
                            strong { {c.str_("name")} } {c.ostr("icdCode").map(|x| format!(" ({x})")).unwrap_or_default()}
                            {c.ostr("onsetDate").map(|x| format!(" · since {x}")).unwrap_or_default()}
                            if !on { " · resolved" }
                            if on && can_write { " " ConfirmButton { label: "Resolved", class: "link small", question: "Mark as resolved?",
                                onconfirm: move |_| { let cid = cid.clone(); spawn(async move { if api::post(&format!("/v1/conditions/{cid}/resolve"), json!({})).await.is_ok() { ondone.call(()); } }); } } }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Alerts(id: String, items: Vec<Value>, can_write: bool, ondone: EventHandler<()>) -> Element {
    let mut kind = use_signal(|| "fall_risk".to_string());
    let mut note = use_signal(String::new);
    let act = use_act();
    let id2 = id.clone();
    let save = move |_| {
        let body = json!({ "kind": kind(), "note": opt(&note) });
        let id = id2.clone();
        spawn(async move {
            if act.run(Some("Raised"), api::post(&format!("/v1/patients/{id}/flags"), body)).await.is_some() {
                note.set(String::new());
                ondone.call(());
            }
        });
    };
    rsx! {
        ListCard { title: "Alerts", count: items.len(), can_write, add_label: "+ Alert",
            form: rsx! {
                div { class: "inline-form",
                    select { value: "{kind}", onchange: move |e| kind.set(e.value()),
                        for (k, l) in FLAG_LABELS.iter().filter(|(k, _)| *k != "allergy" && *k != "mlc") { option { key: "{k}", value: "{k}", selected: kind().to_string() == k.to_string(), "{l}" } } }
                    input { class: "grow", placeholder: "Note", value: "{note}", oninput: move |e| note.set(e.value()) }
                    button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: save, "Raise" }
                    ActStatus { act }
                }
            },
            if items.is_empty() { p { class: "muted small", "None" } }
            for (i, f) in items.iter().enumerate() {
                {
                    let fid = f.str_("id");
                    rsx! {
                        div { key: "{i}", class: "hist small",
                            span { class: "badge badge-warn", {flag_label(&f.str_("kind"))} } " " {f.str_("note")}
                            if f.flag("manual") { span { class: "muted", {format!(" · {}", f.str_("raisedBy"))} } } else { span { class: "muted", " · automatic" } }
                            if f.flag("manual") && can_write { " " ConfirmButton { label: "Clear", class: "link small", question: "Clear this alert?",
                                onconfirm: move |_| { let fid = fid.clone(); spawn(async move { if api::post(&format!("/v1/flags/{fid}/clear"), json!({})).await.is_ok() { ondone.call(()); } }); } } }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Todos(id: String, items: Vec<Value>, can_write: bool, ondone: EventHandler<()>) -> Element {
    let mut title = use_signal(String::new);
    let mut due = use_signal(String::new);
    let mut urgent = use_signal(|| false);
    let act = use_act();
    let id2 = id.clone();
    let save = move |_| {
        let mut body = json!({ "title": title.read().trim(), "priority": if urgent() { "urgent" } else { "routine" } });
        if let Some(t) = api::from_local_input(&due()) {
            body["dueAt"] = json!(t);
        }
        let id = id2.clone();
        spawn(async move {
            if act.run(Some("Added"), api::post(&format!("/v1/patients/{id}/tasks"), body)).await.is_some() {
                title.set(String::new());
                due.set(String::new());
                ondone.call(());
            }
        });
    };
    let open = items.iter().filter(|t| t["doneAt"].is_null()).count();
    rsx! {
        ListCard { title: "To-dos", count: open, can_write, add_label: "+ To-do",
            form: rsx! {
                div { class: "inline-form",
                    input { class: "grow", placeholder: "What needs doing", value: "{title}", oninput: move |e| title.set(e.value()) }
                    input { r#type: "datetime-local", value: "{due}", oninput: move |e| due.set(e.value()) }
                    label { class: "check", input { r#type: "checkbox", checked: urgent(), onchange: move |e| urgent.set(e.checked()) } " urgent" }
                    button { class: "btn btn-primary btn-sm", disabled: title.read().trim().len() < 3 || act.busy(), onclick: save, "Add" }
                    ActStatus { act }
                }
            },
            if items.is_empty() { p { class: "muted small", "None" } }
            for t in items.iter() {
                {
                    let tid = t.str_("id");
                    let done = !t["doneAt"].is_null();
                    rsx! {
                        div { key: "{tid}", class: if done { "hist small row-dim" } else { "hist small" },
                            if t.str_("priority") == "urgent" && !done { span { class: "badge badge-bad", "urgent" } " " }
                            if done { "✓ " } {t.str_("title")}
                            span { class: "muted", {t.ostr("dueAt").map(|d| format!(" · due {}", short_time(Some(&d)))).unwrap_or_default()} }
                            if !done && can_write { " " button { class: "btn btn-sm", onclick: move |_| { let tid = tid.clone(); spawn(async move {
                                if api::post(&format!("/v1/clinical-tasks/{tid}/done"), json!({})).await.is_ok() { ondone.call(()); } }); }, "Done" } }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Vaccines(id: String, items: Vec<Value>, can_write: bool, ondone: EventHandler<()>) -> Element {
    let today = api::now_ist().format("%Y-%m-%d").to_string();
    let mut vaccine = use_signal(String::new);
    let mut dose = use_signal(|| Some(1.0));
    let mut given = use_signal(move || today.clone());
    let mut batch = use_signal(String::new);
    let mut next = use_signal(String::new);
    let act = use_act();
    let id2 = id.clone();
    let save = move |_| {
        let body = json!({ "vaccine": vaccine.read().trim(), "doseNo": dose().map(|d| d as i64), "givenOn": given(), "batchNo": opt(&batch), "nextDue": opt(&next) });
        let id = id2.clone();
        spawn(async move {
            if let Some(r) = act.run(Some("Saved"), api::post(&format!("/v1/patients/{id}/immunizations"), body)).await {
                if r.flag("reminderQueued") {
                    let mut ok = act.ok;
                    ok.set(Some("Saved · reminder queued for the next dose".into()));
                }
                vaccine.set(String::new());
                next.set(String::new());
                ondone.call(());
            }
        });
    };
    rsx! {
        ListCard { title: "Vaccines", count: items.len(), can_write, add_label: "+ Vaccine",
            form: rsx! {
                div { class: "inline-form",
                    input { class: "grow", placeholder: "Vaccine", list: "mohan-vaccines", value: "{vaccine}", oninput: move |e| vaccine.set(e.value()) }
                    datalist { id: "mohan-vaccines", for v in ["Tetanus toxoid (Td)", "Hepatitis B", "BCG", "OPV", "Pentavalent", "MR", "Rabies (ARV)", "COVID-19", "Influenza", "HPV"] { option { key: "{v}", value: "{v}" } } }
                    NumField { label: "Dose", value: dose(), onchange: move |x| dose.set(x), min: 1.0, max: 10.0 }
                    label { "Given " input { r#type: "date", value: "{given}", oninput: move |e| given.set(e.value()) } }
                    input { placeholder: "Batch", size: 8, value: "{batch}", oninput: move |e| batch.set(e.value()) }
                    label { "Next due " input { r#type: "date", value: "{next}", oninput: move |e| next.set(e.value()) } }
                    button { class: "btn btn-primary btn-sm", disabled: vaccine.read().trim().len() < 2 || act.busy(), onclick: save, "Add" }
                    ActStatus { act }
                }
            },
            if items.is_empty() { p { class: "muted small", "None" } }
            for v in items.iter() {
                div { key: "{v.str_(\"id\")}", class: "hist small",
                    strong { {v.str_("vaccine")} } {v.ostr("doseNo").map(|d| format!(" dose {d}")).unwrap_or_default()} {format!(" · {}", v.str_("givenOn"))}
                    {v.ostr("nextDue").map(|d| format!(" · next {d}")).unwrap_or_default()}
                }
            }
        }
    }
}

#[component]
fn Reactions(id: String, items: Vec<Value>, can_write: bool, ondone: EventHandler<()>) -> Element {
    let mut drug = use_signal(String::new);
    let mut reaction = use_signal(String::new);
    let mut sev = use_signal(|| "moderate".to_string());
    let mut action = use_signal(|| "stopped".to_string());
    let mut outcome = use_signal(|| "recovering".to_string());
    let act = use_act();
    let id2 = id.clone();
    let save = move |_| {
        let body = json!({ "drug": drug.read().trim(), "reaction": reaction.read().trim(), "severity": sev(), "action": action(), "outcome": outcome() });
        let id = id2.clone();
        spawn(async move {
            if let Some(r) = act.run(Some("Reported"), api::post(&format!("/v1/patients/{id}/reactions"), body)).await {
                if r.flag("allergyAdded") {
                    let mut ok = act.ok;
                    ok.set(Some("Reported · also recorded as a drug allergy".into()));
                }
                drug.set(String::new());
                reaction.set(String::new());
                ondone.call(());
            }
        });
    };
    rsx! {
        ListCard { title: "Drug reactions", count: items.len(), can_write, add_label: "+ Report",
            form: rsx! {
                div { class: "inline-form",
                    input { placeholder: "Medicine", value: "{drug}", oninput: move |e| drug.set(e.value()) }
                    input { class: "grow", placeholder: "Reaction", value: "{reaction}", oninput: move |e| reaction.set(e.value()) }
                    select { value: "{sev}", onchange: move |e| sev.set(e.value()), for k in ["mild", "moderate", "severe", "life_threatening"] { option { key: "{k}", value: "{k}", selected: sev().to_string() == k.to_string(), {human(k)} } } }
                    select { value: "{action}", onchange: move |e| action.set(e.value()), for k in ["none", "dose_reduced", "stopped", "treated"] { option { key: "{k}", value: "{k}", selected: action().to_string() == k.to_string(), {human(k)} } } }
                    select { value: "{outcome}", onchange: move |e| outcome.set(e.value()), for k in ["recovered", "recovering", "not_recovered", "fatal", "unknown"] { option { key: "{k}", value: "{k}", selected: outcome().to_string() == k.to_string(), {human(k)} } } }
                    button { class: "btn btn-primary btn-sm", disabled: drug.read().trim().len() < 2 || reaction.read().trim().len() < 3 || act.busy(), onclick: save, "Report" }
                    ActStatus { act }
                }
            },
            if items.is_empty() { p { class: "muted small", "None" } }
            for r in items.iter() {
                div { key: "{r.str_(\"id\")}", class: "hist small",
                    span { class: "badge badge-warn", {human(&r.str_("severity"))} } " " strong { {r.str_("drug")} } {format!(" — {} · {} · {}", r.str_("reaction"), human(&r.str_("action")), human(&r.str_("outcome")))}
                }
            }
        }
    }
}

/// Click on the outline to mark a wound, burn or pain site.
#[component]
fn BodyMap(id: String, marks: Vec<Value>, can_write: bool, ondone: EventHandler<()>) -> Element {
    let mut view = use_signal(|| "front".to_string());
    let mut pending = use_signal(|| None::<(f64, f64)>);
    let mut label = use_signal(String::new);
    let act = use_act();
    let id2 = id.clone();
    let save = move |_| {
        let Some((x, y)) = pending() else { return };
        let body = json!({ "view": view(), "x": x, "y": y, "label": label.read().trim() });
        let id = id2.clone();
        spawn(async move {
            if act.run(Some("Marked"), api::post(&format!("/v1/patients/{id}/marks"), body)).await.is_some() {
                pending.set(None);
                label.set(String::new());
                ondone.call(());
            }
        });
    };
    let here: Vec<(usize, Value)> = marks.iter().cloned().enumerate().filter(|(_, m)| m.str_("view") == view()).collect();
    const W: f64 = 160.0;
    const H: f64 = 320.0;
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Body map " Info { text: "Click on the outline to mark a wound, burn or pain site, then name it.".to_string() } }
                div { class: "seg", for v in ["front", "back"] { button { key: "{v}", class: if view() == v { "on" } else { "" }, onclick: move |_| { view.set(v.to_string()); pending.set(None); }, "{v}" } } }
            }
            div { class: "bodymap-wrap",
                div { class: "bodymap", style: "width:{W}px;height:{H}px",
                    svg { width: "{W}", height: "{H}", view_box: "0 0 160 320", class: "bodymap-svg",
                        circle { cx: "80", cy: "28", r: "20" }
                        rect { x: "70", y: "46", width: "20", height: "12", rx: "4" }
                        rect { x: "48", y: "56", width: "64", height: "110", rx: "18" }
                        rect { x: "22", y: "60", width: "20", height: "110", rx: "9" }
                        rect { x: "118", y: "60", width: "20", height: "110", rx: "9" }
                        rect { x: "52", y: "164", width: "25", height: "140", rx: "10" }
                        rect { x: "83", y: "164", width: "25", height: "140", rx: "10" }
                        text { x: "4", y: "314", class: "bodymap-side", if view() == "front" { "R" } else { "L" } }
                        text { x: "148", y: "314", class: "bodymap-side", if view() == "front" { "L" } else { "R" } }
                    }
                    div { class: "bodymap-hit",
                        onclick: move |e| {
                            if !can_write { return; }
                            let c = e.element_coordinates();
                            pending.set(Some(((c.x / W * 100.0).clamp(0.0, 100.0), (c.y / H * 100.0).clamp(0.0, 100.0))));
                        },
                        for (i, m) in here.iter() {
                            span { key: "{i}", class: "bodymap-dot", style: format!("left:{}%;top:{}%", m.num("x").unwrap_or(0.0), m.num("y").unwrap_or(0.0)), title: m.str_("label"), {(i + 1).to_string()} }
                        }
                        if let Some((x, y)) = pending() { span { class: "bodymap-dot new", style: "left:{x}%;top:{y}%", "+" } }
                    }
                }
                div { class: "grow",
                    if pending().is_some() {
                        div { class: "inline-form",
                            input { class: "grow", autofocus: true, placeholder: "What is here? (e.g. 3 cm laceration)", value: "{label}", oninput: move |e| label.set(e.value()) }
                            button { class: "btn btn-primary btn-sm", disabled: label.read().trim().len() < 2 || act.busy(), onclick: save, "Save" }
                            button { class: "btn btn-sm", onclick: move |_| pending.set(None), "Cancel" }
                        }
                    }
                    ActStatus { act }
                    for (i, m) in here.iter() {
                        {
                            let mid = m.str_("id");
                            rsx! {
                                div { key: "{mid}", class: "hist small", strong { {format!("{}. ", i + 1)} } {m.str_("label")}
                                    span { class: "muted", {format!(" · {}", short_time(m.ostr("recordedAt").as_deref()))} }
                                    if can_write { " " button { class: "link small", onclick: move |_| { let mid = mid.clone(); spawn(async move {
                                        if api::post(&format!("/v1/marks/{mid}/remove"), json!({})).await.is_ok() { ondone.call(()); } }); }, "Remove" } }
                                }
                            }
                        }
                    }
                    if here.is_empty() && pending().is_none() { p { class: "muted small", "No marks" } }
                }
            }
        }
    }
}

// ---------------- Files ----------------
#[component]
pub fn PatientFiles(id: String) -> Element {
    let id_sig = use_signal(|| id.clone());
    let mut items = use_signal(Vec::<Value>::new);
    let mut can_write = use_signal(|| false);
    let mut tick = use_signal(|| 0u64);
    let mut caption = use_signal(String::new);
    let mut shown = use_signal(|| None::<Value>);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get(&format!("/v1/patients/{}/chart", id_sig())).await {
            items.set(r.arr("attachments"));
            can_write.set(r.flag("canWrite"));
        }
    });
    let upload = move |_| {
        spawn(async move {
            let Some(h) = rfd::AsyncFileDialog::new().set_title("Attach a file").add_filter("Photos, scans, PDF", &["jpg", "jpeg", "png", "webp", "pdf", "txt"]).pick_file().await else { return };
            let name = h.file_name();
            let bytes = h.read().await;
            let Some(mime) = mime_for(&name) else { act.fail("Only photos (JPG, PNG, WebP), PDF or text files"); return };
            if bytes.len() > 4 * 1_048_576 {
                act.fail("Files must be smaller than 4 MB");
                return;
            }
            use base64::Engine;
            let body = json!({ "fileName": name, "mimeType": mime, "dataBase64": base64::engine::general_purpose::STANDARD.encode(&bytes), "caption": opt(&caption) });
            if act.run(Some("Attached"), api::post(&format!("/v1/patients/{}/attachments", id_sig()), body)).await.is_some() {
                caption.set(String::new());
                tick += 1;
            }
        });
    };
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { "Files " span { class: "badge", {items.read().len().to_string()} } } }
            if can_write() {
                div { class: "inline-form",
                    input { class: "grow", placeholder: "Caption (e.g. Old discharge summary)", value: "{caption}", oninput: move |e| caption.set(e.value()) }
                    button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: upload, "Attach file…" }
                    ActStatus { act }
                }
            }
            if items.read().is_empty() { p { class: "muted", "No files" } }
            div { class: "file-grid",
                for a in items.read().iter() {
                    {
                        let aid = a.str_("id");
                        let a2 = aid.clone();
                        rsx! {
                            div { key: "{aid}", class: "file-card",
                                strong { {a.str_("fileName")} }
                                div { class: "small muted", {format!("{} KB · {} · {}", a.int("sizeBytes") / 1024 + 1, short_time(a.ostr("uploadedAt").as_deref()), a.str_("uploadedBy"))} }
                                if let Some(c) = a.ostr("caption") { div { class: "small", "{c}" } }
                                div { class: "actions",
                                    button { class: "btn btn-sm", onclick: move |_| { let aid = aid.clone(); spawn(async move {
                                        if let Ok(r) = api::get(&format!("/v1/attachments/{aid}")).await { shown.set(Some(r)); } }); }, "Open" }
                                    if can_write() { ConfirmButton { label: "Delete", class: "btn btn-sm", question: "Delete this file?",
                                        onconfirm: move |_| { let a2 = a2.clone(); spawn(async move { if api::post(&format!("/v1/attachments/{a2}/delete"), json!({})).await.is_ok() { tick += 1; } }); } } }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(f) = shown() {
                div { class: "file-view",
                    div { class: "card-head", strong { {f.str_("fileName")} } button { class: "btn btn-sm", onclick: move |_| shown.set(None), "Close" } }
                    if f.str_("mimeType").starts_with("image/") {
                        img { src: format!("data:{};base64,{}", f.str_("mimeType"), f.str_("dataBase64")), alt: f.str_("caption") }
                    } else if f.str_("mimeType") == "application/pdf" {
                        iframe { class: "file-pdf", src: format!("data:application/pdf;base64,{}", f.str_("dataBase64")) }
                    } else {
                        pre { {String::from_utf8(base64_decode(&f.str_("dataBase64"))).unwrap_or_default()} }
                    }
                }
            }
        }
    }
}

fn base64_decode(s: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(s).unwrap_or_default()
}

fn mime_for(name: &str) -> Option<&'static str> {
    Some(match name.rsplit('.').next()?.to_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        _ => return None,
    })
}
