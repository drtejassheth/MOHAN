//! For a patient who is staying: the discharge summary, and the nursing chart (medicines given, intake and output).
use crate::api::{self, J, fmt_time, short_time};
use crate::med1::common::{ActStatus, ConfirmButton, Info, NumField, ReasonButton, use_act};
use dioxus::prelude::*;
use serde_json::{Value, json};

fn day_time(iso: Option<&str>) -> String {
    iso.and_then(api::parse_iso).map(|t| t.with_timezone(&api::ist()).format("%d %b, %I:%M %P").to_string()).unwrap_or_else(|| "—".into())
}

// ---------------- discharge summary ----------------

const PARTS: &[(&str, &str, &str, usize)] = &[
    ("diagnosis", "Diagnosis", "Final diagnosis; one on each line.", 2),
    ("course", "Course", "What happened during the stay: how the patient came, what was done, how they responded.", 4),
    ("procedures", "Procedures", "Operations and procedures done, with dates.", 2),
    ("results", "Tests", "Important test results. Filled from the reports of this stay.", 3),
    ("conditionEnd", "On leaving", "How the patient was when leaving: vitals, wound, eating, walking.", 2),
    ("medicines", "Medicines", "Medicines to continue at home. Filled from the last prescription of this stay.", 4),
    ("advice", "Advice", "Diet, activity, wound care, and when to come back urgently.", 3),
    ("followUp", "Follow-up", "When and where to come for review.", 1),
];

#[component]
pub fn DischargeSummary(visit_id: String) -> Element {
    let vid = use_signal(|| visit_id.clone());
    let mut data = use_signal(|| None::<Value>);
    let mut vals = use_signal(serde_json::Map::<String, Value>::new);
    let mut outcome = use_signal(|| "discharged".to_string());
    let mut open = use_signal(|| false);
    let act = use_act();
    // Fill the form from what was saved, or (nothing saved yet) from what the hospital already knows.
    let mut show = move |r: Value| {
        let s = &r["summary"];
        let src = if s.is_object() { s } else { &r["gathered"] };
        let mut m = serde_json::Map::new();
        for (k, ..) in PARTS {
            if let Some(t) = src[*k].as_str().filter(|t| !t.is_empty()) {
                m.insert(k.to_string(), json!(t));
            }
        }
        vals.set(m);
        outcome.set(s.ostr("outcome").unwrap_or_else(|| "discharged".into()));
        data.set(Some(r));
    };
    let _load = use_resource(move || async move {
        if let Ok(r) = api::get(&format!("/v1/visits/{}/discharge-summary", vid())).await {
            show(r);
        }
    });
    let Some(d) = data() else { return rsx! {} };
    let s = d["summary"].clone();
    let (is_final, has) = (s.str_("status") == "final", s.is_object());
    let (can_write, can_final) = (d.flag("canWrite"), d.flag("canFinalise"));
    let v = &d["visit"];
    let g = d["gathered"].clone();
    let body = move |finalise: bool| {
        let mut b = Value::Object(vals.peek().clone());
        b["outcome"] = json!(outcome());
        b["finalise"] = json!(finalise);
        b
    };
    let save = move |finalise: bool| {
        spawn(async move {
            let msg = if finalise { "Final" } else { "Saved" };
            if let Some(r) = act.run(Some(msg), api::post(&format!("/v1/visits/{}/discharge-summary", vid()), body(finalise))).await {
                show(r);
            }
        });
    };
    let facts = [
        Some(format!("Came {}", fmt_time(v.ostr("arrivedAt").as_deref()))),
        v.ostr("closedAt").map(|c| format!("left {}", fmt_time(Some(&c)))),
        Some(format!("{}{}", d.str_("unitName"), v.ostr("bed").map(|b| format!(", bed {b}")).unwrap_or_default())),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let allergies: Vec<String> = g.arr("allergies").iter().filter_map(|a| a.as_str().map(String::from)).collect();
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Discharge summary " Info { text: "Dates, ward, tests and medicines are filled in from this stay. Write the course and how the patient was on leaving, then a doctor finalises it. A final summary is numbered and locked.".to_string() } }
                if is_final { span { class: "badge badge-ok", {format!("Final · {}", s.str_("number"))} } } else if has { span { class: "badge badge-warn", "Draft" } }
                ActStatus { act }
                if has { crate::print::PrintButton { kind: "discharge".to_string(), data: d.clone() } }
                if !open() { button { class: "btn btn-sm", onclick: move |_| open.set(true), if is_final { "View" } else if has { "Continue" } else { "Write" } } }
                else { button { class: "btn btn-sm", onclick: move |_| open.set(false), "Close" } }
            }
            p { class: "small muted", "{facts}" if !allergies.is_empty() { span { class: "text-danger", {format!(" · Allergy: {}", allergies.join(", "))} } } }
            if let Some(why) = s.ostr("amendReason").filter(|_| !is_final) { p { class: "small muted", {format!("Reopened: {why}")} } }
            if open() {
                div { class: "form-fields reg-form",
                    label { class: "form-field", "Outcome"
                        select { disabled: is_final || !can_write, value: "{outcome}", onchange: move |e| outcome.set(e.value()),
                            for o in d.arr("outcomes") { option { key: "{o.str_(\"code\")}", value: o.str_("code"), selected: outcome() == o.str_("code"), {o.str_("label")} } }
                        }
                    }
                    for (k, label, help, rows) in PARTS.iter().copied() {
                        {
                            let text = vals.read().get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
                            rsx! {
                                label { key: "{k}", class: "form-field wide",
                                    span { "{label} " Info { text: help.to_string() } }
                                    if rows == 1 {
                                        input { disabled: is_final || !can_write, value: "{text}", maxlength: 1000, oninput: move |e| { vals.write().insert(k.to_string(), json!(e.value())); } }
                                    } else {
                                        textarea { rows: "{rows}", disabled: is_final || !can_write, value: "{text}", oninput: move |e| { vals.write().insert(k.to_string(), json!(e.value())); } }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "confirm-row",
                    if !is_final && can_write {
                        button { class: "btn btn-sm", disabled: act.busy(), onclick: move |_| save(false), "Save draft" }
                        if can_final {
                            ConfirmButton { label: "Finalise", class: "btn btn-primary btn-sm", question: "Finalise? It is numbered and locked.", onconfirm: move |_| save(true) }
                        } else { span { class: "small muted", "A doctor finalises it." } }
                        button { class: "link small", title: "Replace Tests and Medicines with the latest from this stay", onclick: move |_| {
                            let mut m = vals.write();
                            for k in ["results", "medicines"] { if let Some(t) = g[k].as_str().filter(|t| !t.is_empty()) { m.insert(k.to_string(), json!(t)); } }
                        }, "Use latest" }
                    }
                    if is_final && can_final {
                        ReasonButton { label: "Reopen", placeholder: "Why reopen it?", min: 3, onsubmit: move |r: String| { spawn(async move {
                            if let Some(x) = act.run(Some("Reopened"), api::post(&format!("/v1/visits/{}/discharge-summary/reopen", vid()), json!({ "reason": r }))).await { show(x); } }); } }
                    }
                    if is_final { span { class: "small muted", {format!("Finalised by {} · {}", s.str_("finalisedBy"), fmt_time(s.ostr("finalisedAt").as_deref()))} } }
                }
            }
        }
    }
}

// ---------------- nursing chart ----------------

#[component]
pub fn NursingChart(visit_id: String) -> Element {
    let vid = use_signal(|| visit_id.clone());
    let mut data = use_signal(|| None::<Value>);
    let act = use_act();
    let mut other = use_signal(String::new);
    let mut other_dose = use_signal(String::new);
    let mut dir = use_signal(|| "in".to_string());
    let mut kind = use_signal(|| "Oral".to_string());
    let mut ml = use_signal(|| None::<f64>);
    let mut note = use_signal(String::new);
    let mut all = use_signal(|| false);
    let _load = use_resource(move || async move {
        if let Ok(r) = api::get(&format!("/v1/visits/{}/nursing", vid())).await {
            data.set(Some(r));
        }
    });
    let Some(d) = data() else { return rsx! {} };
    let can = d.flag("canWrite");
    let give = move |m: Value, outcome: &'static str, reason: Option<String>| {
        let mut body = json!({ "medicine": m.str_("medicine"), "outcome": outcome });
        if let Some(dose) = m.ostr("dose").filter(|x| !x.is_empty()) { body["dose"] = json!(dose.chars().take(200).collect::<String>()); }
        if let Some(p) = m.ostr("prescriptionId") { body["prescriptionId"] = json!(p); body["line"] = m["line"].clone(); }
        if let Some(r) = reason { body["reason"] = json!(r); }
        spawn(async move {
            let msg = match outcome { "given" => "Given", "held" => "Held", _ => "Refused" };
            if let Some(r) = act.run(Some(msg), api::post(&format!("/v1/visits/{}/medicines-given", vid()), body)).await { data.set(Some(r)); }
        });
    };
    let strike = move |what: &'static str, id: String, reason: String| {
        spawn(async move {
            if let Some(r) = act.run(Some("Struck out"), api::post(&format!("/v1/nursing/{what}/{id}/strike"), json!({ "reason": reason }))).await { data.set(Some(r)); }
        });
    };
    let kinds: Vec<String> = d.arr(if dir() == "out" { "outputKinds" } else { "intakeKinds" }).iter().filter_map(|k| k.as_str().map(String::from)).collect();
    let given = d.arr("given");
    let fluids = d.arr("fluids");
    let shown = if all() { 200 } else { 8 };
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Medicines " Info { text: "The medicines prescribed in this stay. Press Given each time a dose is given; a dose held back or refused needs its reason.".to_string() } }
                ActStatus { act }
            }
            if !can { p { class: "small muted", if d["visit"].str_("status") == "active" { "You can read this chart." } else { "This stay has ended; the chart is kept as it was." } } }
            table { class: "table dense",
                thead { tr { th { "Medicine" } th { "Dose" } th { "Last" } th { class: "r", "Given" } th {} } }
                tbody {
                    if d.arr("medicines").is_empty() { tr { td { colspan: 5, class: "muted", "No medicine prescribed in this stay yet." } } }
                    for m in d.arr("medicines") {
                        {
                            let (m1, m2, m3) = (m.clone(), m.clone(), m.clone());
                            let last = &m["last"];
                            rsx! {
                                tr { key: "{m.str_(\"medicine\")}",
                                    td { strong { {m.str_("medicine")} } if let Some(n) = m.ostr("note").filter(|n| !n.is_empty()) { div { class: "small muted", "{n}" } } }
                                    td { class: "small", {m.str_("dose")} }
                                    td { class: "small", if last.is_object() { {format!("{} · {}", day_time(last.ostr("at").as_deref()), last.str_("outcome"))} div { class: "muted", {last.str_("by")} } } else { span { class: "muted", "—" } } }
                                    td { class: "r", {m.int("count").to_string()} }
                                    td { class: "row-actions", if can {
                                        button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| give(m1.clone(), "given", None), "Given" }
                                        ReasonButton { label: "Held", placeholder: "Why held?", min: 3, onsubmit: move |r: String| give(m2.clone(), "held", Some(r)) }
                                        ReasonButton { label: "Refused", placeholder: "What did the patient say?", min: 3, onsubmit: move |r: String| give(m3.clone(), "refused", Some(r)) }
                                    } }
                                }
                            }
                        }
                    }
                }
            }
            if can {
                div { class: "inline-form",
                    input { class: "grow", placeholder: "Other medicine given", value: "{other}", maxlength: 300, oninput: move |e| other.set(e.value()) }
                    input { placeholder: "Dose", size: 14, value: "{other_dose}", maxlength: 200, oninput: move |e| other_dose.set(e.value()) }
                    button { class: "btn btn-sm", disabled: act.busy() || other.read().trim().len() < 2, onclick: move |_| {
                        give(json!({ "medicine": other.read().trim(), "dose": other_dose.read().trim() }), "given", None);
                        other.set(String::new()); other_dose.set(String::new());
                    }, "+ Given" }
                }
            }
            if !given.is_empty() {
                div { class: "small reg-history",
                    for a in given.iter().take(shown) {
                        {
                            let struck = !a["struckAt"].is_null();
                            let aid = a.str_("id");
                            rsx! {
                                div { key: "{aid}", class: if struck { "struck" } else { "" },
                                    {format!("{} · {} · {}{} · {}", day_time(a.ostr("at").as_deref()), a.str_("medicine"), a.str_("outcome"),
                                        a.ostr("reason").map(|r| format!(" ({r})")).unwrap_or_default(), a.str_("by"))}
                                    if struck { span { class: "muted", {format!(" — struck out: {}", a.str_("struckReason"))} } }
                                    else if can { " " ReasonButton { label: "Strike", class: "link small".to_string(), placeholder: "Why is this entry wrong?", min: 3, onsubmit: move |r: String| strike("medicine", aid.clone(), r) } }
                                }
                            }
                        }
                    }
                }
            }
        }
        div { class: "card",
            div { class: "card-head", h3 { "Intake, output " Info { text: "Every amount taken in or passed out, in millilitres. Totals are by day.".to_string() } } }
            if !d.arr("days").is_empty() {
                table { class: "table dense",
                    thead { tr { th { "Day" } th { class: "r", "In (ml)" } th { class: "r", "Out (ml)" } th { class: "r", "Balance" } } }
                    tbody { for x in d.arr("days") {
                        { let bal = x.int("in") - x.int("out"); rsx! { tr { key: "{x.str_(\"day\")}", td { {crate::print::fmt_day(&x.str_("day"))} } td { class: "r", {x.int("in").to_string()} } td { class: "r", {x.int("out").to_string()} }
                            td { class: "r", strong { {format!("{}{bal}", if bal > 0 { "+" } else { "" })} } } } } }
                    } }
                }
            }
            if can {
                div { class: "inline-form",
                    div { class: "seg", for (k, l) in [("in", "In"), ("out", "Out")] { button { key: "{k}", class: if dir() == k { "on" } else { "" }, onclick: move |_| { dir.set(k.to_string()); kind.set(if k == "out" { "Urine".into() } else { "Oral".into() }); }, "{l}" } } }
                    select { value: "{kind}", aria_label: "Kind", onchange: move |e| kind.set(e.value()), for k in kinds.iter() { option { key: "{k}", value: "{k}", selected: kind() == *k, "{k}" } } }
                    NumField { label: "ml", value: ml(), onchange: move |x| ml.set(x), min: 1.0 }
                    input { class: "grow", placeholder: "Note", value: "{note}", maxlength: 200, oninput: move |e| note.set(e.value()) }
                    button { class: "btn btn-primary btn-sm", disabled: act.busy() || ml().is_none_or(|x| !(1.0..=5000.0).contains(&x)), onclick: move |_| {
                        let mut body = json!({ "direction": dir(), "kind": kind(), "volumeMl": ml().unwrap_or(0.0).round() as i64 });
                        if !note.read().trim().is_empty() { body["note"] = json!(note.read().trim()); }
                        spawn(async move {
                            if let Some(r) = act.run(Some("Added"), api::post(&format!("/v1/visits/{}/intake-output", vid()), body)).await { data.set(Some(r)); ml.set(None); note.set(String::new()); }
                        });
                    }, "+ Add" }
                }
            }
            if fluids.is_empty() { p { class: "muted", "Nothing recorded." } }
            div { class: "small reg-history",
                for f in fluids.iter().take(shown) {
                    {
                        let struck = !f["struckAt"].is_null();
                        let fid = f.str_("id");
                        rsx! {
                            div { key: "{fid}", class: if struck { "struck" } else { "" },
                                {format!("{} · {} · {} {} ml{} · {}", day_time(f.ostr("at").as_deref()), if f.str_("direction") == "in" { "In" } else { "Out" }, f.str_("kind"), f.int("volumeMl"),
                                    f.ostr("note").map(|n| format!(" · {n}")).unwrap_or_default(), f.str_("by"))}
                                if struck { span { class: "muted", {format!(" — struck out: {}", f.str_("struckReason"))} } }
                                else if can { " " ReasonButton { label: "Strike", class: "link small".to_string(), placeholder: "Why is this entry wrong?", min: 3, onsubmit: move |r: String| strike("fluid", fid.clone(), r) } }
                            }
                        }
                    }
                }
            }
            if (given.len() > 8 || fluids.len() > 8) && !all() { button { class: "link small", onclick: move |_| all.set(true), "Show all" } }
            if all() { span { class: "small muted", {format!("Last entry {}", short_time(fluids.first().and_then(|f| f.ostr("at")).as_deref()))} } }
        }
    }
}
