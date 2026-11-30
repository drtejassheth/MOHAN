//! Wards and beds (OpenMRS ward app + bed management): the ward view of an Inpatients section — admission
//! requests, the bed layout with occupants, patients without a bed — and the bed set-up page.
use crate::api::{self, J, fmt_dur, minutes_since, short_time};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, Info, TriagePill, use_act};
use crate::patients::age_text;
use crate::placement::{SendTo, unit_name};
use dioxus::prelude::*;
use serde_json::{Value, json};

#[component]
pub fn WardView(code: String) -> Element {
    let ctx = use_context::<Ctx>();
    let code_sig = use_signal(|| code.clone());
    let mut data = use_signal(|| Value::Null);
    let mut tick = use_signal(|| 0u64);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get(&format!("/v1/units/{}/ward", code_sig())).await {
            data.set(r);
        }
    });
    use_future(move || async move {
        loop {
            crate::platform::sleep(std::time::Duration::from_secs(20)).await;
            tick += 1;
        }
    });
    let d = data();
    let can_work = ctx.has(&format!("{code}:queue.work"));
    let free: Vec<Value> = d.arr("beds").into_iter().filter(|b| b["visitId"].is_null()).collect();
    let s = &d["summary"];
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Ward" }
                div { class: "actions",
                    span { class: "stat-chip", {format!("Beds {}", s.int("beds"))} }
                    span { class: "stat-chip", {format!("Free {}", s.int("free"))} }
                    span { class: "stat-chip", {format!("Patients {}", s.int("patients"))} }
                    if ctx.has("Med3a:bed.configure") { button { class: "btn", onclick: move |_| ctx.go(Route::BedSetup), "Set up beds" } }
                    ActStatus { act }
                }
            }
            if !d.arr("requests").is_empty() {
                h4 { "Admission requests " Info { text: "Patients a doctor decided to admit (ED Disposition → Admit). Choose a bed and admit: the patient leaves the emergency department and comes here.".to_string() } }
                for r in d.arr("requests") {
                    AdmitRow { key: "{r.str_(\"id\")}", r: r.clone(), free: free.clone(), can_work, ondone: move |_| tick += 1 }
                }
            }
            div { class: "bed-grid",
                for b in d.arr("beds") {
                    {
                        let style = format!("grid-row: {}; grid-column: {};", b.int("row"), b.int("col"));
                        let occupied = !b["visitId"].is_null();
                        let vid = b.str_("visitId");
                        let pid = b.str_("patientId");
                        let since = minutes_since(b.ostr("since").as_deref(), 0);
                        let others: Vec<Value> = free.clone();
                        rsx! {
                            div { key: "{b.str_(\"id\")}", class: if occupied { "bed-card occupied" } else { "bed-card" }, style: "{style}",
                                div { class: "bed-head", strong { {b.str_("label")} } span { class: "small muted", {b.str_("typeName")} }
                                    for t in b.arr("tags") { span { class: "badge", {t.as_str().unwrap_or("").to_string()} } } }
                                if occupied {
                                    button { class: "link strong", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {b.str_("patientLabel")} }
                                    div { class: "small muted", {format!("{}, {} · {} · {}", b.str_("sex"), age_text(&b), b.str_("reason"), fmt_dur(since))} }
                                    if let Some(n) = b.ostr("lastNote") { div { class: "small bed-note", "📝 {n}" } }
                                    if can_work { BedActions { visit_id: vid, version: b.int("visitVersion"), unit: code.clone(), free: others, ondone: move |_| tick += 1 } }
                                } else {
                                    div { class: "small muted", "Free" }
                                }
                            }
                        }
                    }
                }
            }
            if !d.arr("unplaced").is_empty() {
                h4 { "Without a bed" }
                for u in d.arr("unplaced") {
                    {
                        let vid = u.str_("visitId");
                        let pid = u.str_("patientId");
                        rsx! {
                            div { key: "{vid}", class: "match-row",
                                span { button { class: "link strong", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {u.str_("patientLabel")} }
                                    span { class: "small muted", {format!(" · {} · {}", u.str_("uhid"), u.str_("reason"))} } }
                                if can_work { BedActions { visit_id: vid.clone(), version: u.int("visitVersion"), unit: code.clone(), free: free.clone(), ondone: move |_| tick += 1 } }
                            }
                        }
                    }
                }
            }
            if d.arr("beds").is_empty() { p { class: "muted small", "No beds set up for this section yet." } }
        }
    }
}

#[component]
fn AdmitRow(r: Value, free: Vec<Value>, can_work: bool, ondone: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut bed = use_signal(String::new);
    let mut cancel = use_signal(|| None::<String>);
    let act = use_act();
    let (id, ver) = (r.str_("id"), r.int("version"));
    let id2 = id.clone();
    rsx! {
        div { class: "admit-row",
            div { class: "grow",
                TriagePill { cat: r.ostr("triageCategory") } " "
                strong { {r.str_("patientLabel")} }
                span { class: "small muted", {format!(" · {} · {}, {} · from {} · {} {}", r.str_("uhid"), r.str_("sex"), age_text(&r),
                    unit_name(&ctx, &r.str_("fromUnit")), r.str_("requestedBy"), short_time(r.ostr("requestedAt").as_deref()))} }
                if let Some(n) = r.ostr("note") { div { class: "small", "{n}" } }
            }
            if can_work {
                if let Some(reason) = cancel() {
                    span { class: "send-to-form",
                        input { class: "send-reason", value: "{reason}", placeholder: "Reason", oninput: move |e| cancel.set(Some(e.value())) }
                        button { class: "btn btn-sm", disabled: reason.trim().chars().count() < 2, onclick: move |_| { let id = id2.clone(); spawn(async move {
                            if act.run(None, api::post(&format!("/v1/admissions/{id}/cancel"), json!({ "expectedVersion": ver, "reason": cancel().unwrap_or_default() }))).await.is_some() { ondone.call(()); }
                        }); }, "Confirm" }
                        button { class: "btn btn-sm", onclick: move |_| cancel.set(None), "✕" }
                    }
                } else {
                    select { value: "{bed}", aria_label: "Bed", onchange: move |e| bed.set(e.value()),
                        option { value: "", "No bed yet" }
                        for b in free.iter() { option { key: "{b.str_(\"id\")}", value: b.str_("id"), {b.str_("label")} } }
                    }
                    button { class: "btn btn-sm btn-primary", disabled: act.busy(), onclick: move |_| { let id = id.clone(); spawn(async move {
                        let mut body = json!({ "expectedVersion": ver });
                        if !bed.read().is_empty() { body["bedId"] = json!(bed()); }
                        if act.run(Some("Admitted"), api::post(&format!("/v1/admissions/{id}/admit"), body)).await.is_some() { ondone.call(()); }
                    }); }, "Admit" }
                    button { class: "btn btn-sm", onclick: move |_| cancel.set(Some(String::new())), "Decline" }
                }
            }
            ActStatus { act }
        }
    }
}

/// Per-patient ward actions: move to a free bed, add a note, send on, discharge.
#[component]
fn BedActions(visit_id: String, version: i64, unit: String, free: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut bed = use_signal(String::new);
    let mut note = use_signal(|| None::<String>);
    let mut discharge = use_signal(|| None::<String>);
    let act = use_act();
    let (v1, v2, v3) = (visit_id.clone(), visit_id.clone(), visit_id.clone());
    rsx! {
        div { class: "bed-actions",
            if !free.is_empty() {
                select { value: "{bed}", aria_label: "Move to bed", onchange: move |e| {
                    let b = e.value();
                    bed.set(b.clone());
                    if !b.is_empty() { let vid = v1.clone(); spawn(async move {
                        if act.run(Some("Bed changed"), api::post(&format!("/v1/beds/{b}/assign"), json!({ "visitId": vid }))).await.is_some() { ondone.call(()); }
                    }); }
                },
                    option { value: "", "Bed…" }
                    for b in free.iter() { option { key: "{b.str_(\"id\")}", value: b.str_("id"), {b.str_("label")} } }
                }
            }
            match (note(), discharge()) {
                (Some(text), _) => rsx! { span { class: "send-to-form",
                    input { class: "send-reason", value: "{text}", placeholder: "Note", oninput: move |e| note.set(Some(e.value())) }
                    button { class: "btn btn-sm btn-primary", disabled: text.trim().chars().count() < 2, onclick: move |_| { let vid = v2.clone(); spawn(async move {
                        if act.run(Some("Noted"), api::post(&format!("/v1/visits/{vid}/notes"), json!({ "text": note().unwrap_or_default() }))).await.is_some() { note.set(None); ondone.call(()); }
                    }); }, "Save" }
                    button { class: "btn btn-sm", onclick: move |_| note.set(None), "✕" } } },
                (None, Some(reason)) => rsx! { span { class: "send-to-form",
                    input { class: "send-reason", value: "{reason}", oninput: move |e| discharge.set(Some(e.value())) }
                    button { class: "btn btn-sm btn-primary", onclick: move |_| { let vid = v3.clone(); spawn(async move {
                        if act.run(Some("Discharged"), api::post(&format!("/v1/visits/{vid}/close"), json!({ "expectedVersion": version, "reason": discharge().unwrap_or_default() }))).await.is_some() { discharge.set(None); ondone.call(()); }
                    }); }, "Confirm" }
                    button { class: "btn btn-sm", onclick: move |_| discharge.set(None), "✕" } } },
                _ => rsx! {
                    button { class: "btn btn-sm", onclick: move |_| note.set(Some(String::new())), "Note" }
                    SendTo { visit_id: visit_id.clone(), version, current: unit.clone(), ondone: move |_| ondone.call(()) }
                    button { class: "btn btn-sm", onclick: move |_| discharge.set(Some("Discharged".into())), "Discharge" }
                },
            }
            ActStatus { act }
        }
    }
}

// ---------------- Bed set-up ----------------
#[component]
pub fn BedSetup() -> Element {
    let ctx = use_context::<Ctx>();
    let mut data = use_signal(|| Value::Null);
    let mut tick = use_signal(|| 0u64);
    let mut unit = use_signal(|| "Med3a".to_string());
    let mut label = use_signal(String::new);
    let mut ty = use_signal(|| "general".to_string());
    let mut tags = use_signal(String::new);
    let mut row = use_signal(|| Some(1.0));
    let mut col = use_signal(|| Some(1.0));
    let mut t_code = use_signal(String::new);
    let mut t_name = use_signal(String::new);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get("/v1/beds/config").await {
            data.set(r);
        }
    });
    let units = crate::appointments::bookable_units(&ctx);
    let d = data();
    let add = move |_| {
        let tl: Vec<String> = tags.read().split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
        let body = json!({ "unitCode": unit(), "label": label.read().trim(), "bedType": ty(), "tags": tl, "row": row().unwrap_or(1.0) as i64, "col": col().unwrap_or(1.0) as i64 });
        spawn(async move { if act.run(Some("Bed added"), api::post("/v1/beds", body)).await.is_some() { label.set(String::new()); tick += 1; } });
    };
    rsx! {
        section {
            div { class: "page-head", div { h1 { "Bed Set-up" } } }
            div { class: "card",
                h3 { "Add bed" }
                div { class: "inline-form",
                    label { "Section " select { value: "{unit}", onchange: move |e| unit.set(e.value()),
                        for (c, n, dn) in units.iter() { option { key: "{c}", value: "{c}", {format!("{n} ({dn})")} } } } }
                    label { "Label " input { value: "{label}", size: 8, placeholder: "W-10", oninput: move |e| label.set(e.value()) } }
                    label { "Type " select { value: "{ty}", onchange: move |e| ty.set(e.value()),
                        for t in d.arr("types") { option { key: "{t.str_(\"code\")}", value: t.str_("code"), {t.str_("name")} } } } }
                    label { "Tags " input { value: "{tags}", placeholder: "Oxygen, Isolation", oninput: move |e| tags.set(e.value()) } }
                    crate::med1::common::NumField { label: "Row", value: row(), onchange: move |x| row.set(x), min: 1.0, max: 50.0, step: "1".to_string() }
                    crate::med1::common::NumField { label: "Column", value: col(), onchange: move |x| col.set(x), min: 1.0, max: 50.0, step: "1".to_string() }
                    button { class: "btn btn-primary", disabled: label.read().trim().is_empty() || act.busy(), onclick: add, "Add" }
                    ActStatus { act }
                }
                h4 { "Add bed type" }
                div { class: "inline-form",
                    label { "Code " input { value: "{t_code}", size: 10, placeholder: "hdu", oninput: move |e| t_code.set(e.value()) } }
                    label { "Name " input { value: "{t_name}", placeholder: "High dependency", oninput: move |e| t_name.set(e.value()) } }
                    button { class: "btn", onclick: move |_| { let body = json!({ "code": t_code(), "name": t_name() }); spawn(async move {
                        if act.run(Some("Type saved"), api::post("/v1/bed-types", body)).await.is_some() { t_code.set(String::new()); t_name.set(String::new()); tick += 1; }
                    }); }, "Save type" }
                }
            }
            div { class: "card",
                h3 { "Beds" }
                table { class: "table",
                    thead { tr { th { "Section" } th { "Bed" } th { "Type" } th { "Tags" } th { "Place" } th { "State" } th {} } }
                    tbody {
                        for b in d.arr("beds") {
                            {
                                let (id, active) = (b.str_("id"), b.flag("active"));
                                rsx! {
                                    tr { key: "{id}",
                                        td { {unit_name(&ctx, &b.str_("unitCode"))} }
                                        td { strong { {b.str_("label")} } }
                                        td { {b.str_("bedType")} }
                                        td { {b.arr("tags").iter().filter_map(|t| t.as_str()).collect::<Vec<_>>().join(", ")} }
                                        td { {format!("row {}, col {}", b.int("row"), b.int("col"))} }
                                        td { if b.flag("occupied") { span { class: "badge badge-warn", "occupied" } } else if active { span { class: "badge badge-ok", "in use" } } else { span { class: "badge", "out of use" } } }
                                        td { button { class: "btn btn-sm", disabled: b.flag("occupied"), onclick: move |_| { let id = id.clone(); spawn(async move {
                                            if act.run(None, api::post(&format!("/v1/beds/{id}"), json!({ "active": !active }))).await.is_some() { tick += 1; }
                                        }); }, if active { "Retire" } else { "Restore" } } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
