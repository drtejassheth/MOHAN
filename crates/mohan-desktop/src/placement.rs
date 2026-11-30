//! Where each patient is: the patient list of a Medical section and "Send to" any other section.
//! Emergency sections (Med1a–d) use the ED board; every other Medical section uses `UnitPatients`.
use crate::api::{self, J, fmt_dur, minutes_since, parse_iso, short_time};
use crate::app::{Ctx, Route};
use crate::med1::arrival::{ARRIVAL_UNIT, ArrivalSummary};
use crate::med1::common::{ActStatus, Info, use_act};
use dioxus::prelude::*;
use serde_json::{Value, json};

/// Display name of a section from the catalog ("Med3a" → "Wards").
pub fn unit_name(ctx: &Ctx, code: &str) -> String {
    ctx.all_subs().into_iter().find(|s| s.str_("code") == code).map(|s| s.str_("name")).unwrap_or_else(|| code.to_string())
}

/// Send a patient to another Medical section. Leaving Emergency needs the doctor's disposition first (the
/// server says so); arriving in Emergency opens an emergency episode. The receiving section is told by task.
#[component]
pub fn SendTo(visit_id: String, version: i64, current: String, ondone: EventHandler<String>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut open = use_signal(|| false);
    let mut to = use_signal(String::new);
    let mut reason = use_signal(String::new);
    let act = use_act();
    let med = ctx.rings.read().iter().find(|r| r.str_("code") == "Med").cloned().unwrap_or_default();
    let cur = current.clone();
    let send = move |_| {
        let (vid, target) = (visit_id.clone(), to());
        if target.is_empty() {
            return;
        }
        let mut body = json!({ "to": target, "expectedVersion": version });
        if !reason.read().trim().is_empty() {
            body["reason"] = json!(reason.read().trim());
        }
        spawn(async move {
            if act.run(Some("Sent"), api::post(&format!("/v1/visits/{vid}/move"), body)).await.is_some() {
                open.set(false);
                reason.set(String::new());
                to.set(String::new());
                ondone.call(target);
            }
        });
    };
    rsx! {
        span { class: "send-to",
            if !open() {
                button { class: "btn btn-sm", title: "Send this patient to another section", onclick: move |e| { e.stop_propagation(); open.set(true); }, "Send to ▸" }
            } else {
                span { class: "send-to-form", onclick: move |e| e.stop_propagation(),
                    select { value: "{to}", aria_label: "Section", onchange: move |e| to.set(e.value()),
                        option { value: "", "Section…" }
                        for d in med.arr("divisions") {
                            optgroup { key: "{d.str_(\"code\")}", label: d.str_("name"),
                                for s in d.arr("subdivisions") {
                                    {
                                        let sc = s.str_("code");
                                        rsx! { option { key: "{sc}", value: "{sc}", disabled: sc == cur, {s.str_("name")} } }
                                    }
                                }
                            }
                        }
                    }
                    input { class: "send-reason", value: "{reason}", placeholder: "Note (optional)", oninput: move |e| reason.set(e.value()) }
                    button { class: "btn btn-sm btn-primary", disabled: act.busy() || to.read().is_empty(), onclick: send, "Send" }
                    button { class: "btn btn-sm", onclick: move |_| open.set(false), "✕" }
                }
            }
            ActStatus { act }
        }
    }
}

/// Patients currently in a non-emergency Medical section — a service queue (OpenMRS-style): token, priority,
/// waiting / in service with room, call and send back, plus Send to and Discharge, and the day's figures.
#[component]
pub fn UnitPatients(code: String, can_register: bool) -> Element {
    let ctx = use_context::<Ctx>();
    let code_sig = use_signal(|| code.clone());
    let mut rows = use_signal(Vec::<Value>::new);
    let mut metrics = use_signal(|| Value::Null);
    let mut offset = use_signal(|| 0i64);
    let mut err = use_signal(|| None::<String>);
    let mut tick = use_signal(|| 0u64);
    let mut room = use_signal(|| crate::platform::store_read("room.txt").unwrap_or_else(|| "Room 1".to_string()));
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        match api::get(&format!("/v1/units/{}/patients", code_sig())).await {
            Ok(r) => {
                rows.set(r.arr("patients"));
                metrics.set(r["metrics"].clone());
                if let Some(t) = r.ostr("serverTime").as_deref().and_then(parse_iso) {
                    offset.set(t.timestamp_millis() - chrono::Utc::now().timestamp_millis());
                }
                err.set(None);
            }
            Err(e) => err.set(Some(e.message)),
        }
    });
    use_future(move || async move {
        loop {
            crate::platform::sleep(std::time::Duration::from_secs(15)).await;
            tick += 1;
        }
    });
    let can_work = ctx.has(&format!("{code}:queue.work"));
    let list = rows.read().clone();
    let m = metrics();
    let (c2, c3) = (code.clone(), code.clone());
    let queue = move |vid: String, body: Value| {
        spawn(async move {
            if act.run(None, api::post(&format!("/v1/visits/{vid}/queue"), body)).await.is_some() {
                tick += 1;
            }
        });
    };
    rsx! {
        ArrivalSummary { episode_id: None }
        div { class: "card",
            div { class: "card-head",
                h3 { "Queue " span { class: "badge", "{list.len()}" } }
                div { class: "actions",
                    span { class: "stat-chip", title: "Waiting now", {format!("Waiting {}", m.int("waiting"))} }
                    span { class: "stat-chip", title: "Called to a room", {format!("In service {}", m.int("inService"))} }
                    span { class: "stat-chip", title: "Called today", {format!("Seen today {}", m.int("seenToday"))} }
                    span { class: "stat-chip", title: "Average wait before being called, today", {format!("Avg wait {} min", m.int("avgWaitMinutes"))} }
                    button { class: "btn", title: "Waiting-room display: token numbers and rooms only", onclick: move |_| ctx.go(Route::Screen(c3.clone())), "Screen" }
                    if can_register {
                        button { class: "btn btn-primary", onclick: move |_| { *ARRIVAL_UNIT.write() = Some(c2.clone()); ctx.go(Route::Arrival); }, "+ Arrival" }
                    }
                }
            }
            if can_work {
                div { class: "inline-form",
                    label { "My room " input { value: "{room}", size: 10, oninput: move |e| { room.set(e.value()); crate::platform::store_write("room.txt", &e.value()); } } }
                    ActStatus { act }
                }
            }
            if let Some(e) = err() { p { class: "small text-danger", "{e}" } }
            table { class: "table board",
                thead { tr { th { "Token" } th { "Patient" } th { "Reason" } th { "Priority" } th { "Status" } th { "Waiting" } th {} } }
                tbody {
                    if list.is_empty() { tr { td { colspan: 7, class: "muted", "No patients." } } }
                    for r in list.iter() {
                        {
                            let id = r.str_("id");
                            let pid = r.str_("patientId");
                            let waited = minutes_since(r.ostr("unitSince").as_deref(), offset());
                            let age = match r.num("ageYears") { Some(a) => format!("{}{} y", if r.flag("ageIsEstimate") { "~" } else { "" }, a), None => "age ?".into() };
                            let from = r.ostr("cameFrom").map(|c| unit_name(&ctx, &c)).unwrap_or_else(|| "Registration".into());
                            let in_service = r.str_("queueStatus") == "in_service";
                            let prio = r.str_("priority");
                            let ver = r.int("version");
                            let (v1, v2, v3) = (id.clone(), id.clone(), id.clone());
                            rsx! {
                                tr { key: "{id}", class: if in_service { "row-active" } else { "" },
                                    td { span { class: "token", {format!("#{}", r.int("token"))} } }
                                    td {
                                        button { class: "link strong", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {r.str_("patientLabel")} } " "
                                        if r.flag("provisional") { span { class: "badge badge-warn", "PROV" } }
                                        div { class: "small muted", {format!("{} · {}, {age} · from {from}", r.str_("uhid"), r.str_("sex"))} }
                                    }
                                    td { {r.str_("reason")} }
                                    td {
                                        if can_work {
                                            select { class: "prio prio-{prio}", value: "{prio}", aria_label: "Priority",
                                                onchange: move |e| queue(v1.clone(), json!({ "expectedVersion": ver, "action": "priority", "priority": e.value() })),
                                                option { value: "emergency", "Emergency" } option { value: "urgent", "Urgent" } option { value: "routine", "Routine" } }
                                        } else { span { class: "badge prio-{prio}", "{prio}" } }
                                    }
                                    td { if in_service { span { class: "badge badge-ok", {format!("With {}", r.str_("room"))} } } else { span { class: "badge", "Waiting" } } }
                                    td { {format!("{} · {}", short_time(r.ostr("unitSince").as_deref()), fmt_dur(waited))} }
                                    td { class: "row-actions",
                                        if can_work {
                                            if in_service {
                                                button { class: "btn btn-sm", title: "Back to waiting", onclick: move |_| queue(v2.clone(), json!({ "expectedVersion": ver, "action": "wait" })), "Back" }
                                            } else {
                                                button { class: "btn btn-sm btn-primary", title: "Call this patient to your room",
                                                    onclick: move |_| queue(v3.clone(), json!({ "expectedVersion": ver, "action": "call", "room": room() })), "Call" }
                                            }
                                            SendTo { visit_id: id.clone(), version: ver, current: code.clone(), ondone: move |_| tick += 1 }
                                            Discharge { visit_id: id.clone(), version: ver, ondone: move |_| tick += 1 }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !can_work { p { class: "small muted", "View only " Info { text: format!("Calling, sending on or discharging patients needs work access to {code}.") } } }
        }
    }
}

/// Waiting-room display for a section: tokens being called (with room) and tokens waiting. No names.
#[component]
pub fn QueueScreen(code: String) -> Element {
    let ctx = use_context::<Ctx>();
    let code_sig = use_signal(|| code.clone());
    let mut data = use_signal(|| Value::Null);
    use_future(move || async move {
        loop {
            if let Ok(r) = api::get(&format!("/v1/units/{}/screen", code_sig())).await {
                data.set(r);
            }
            crate::platform::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
    let d = data();
    let c2 = code.clone();
    rsx! {
        section { class: "qscreen",
            div { class: "qscreen-head",
                h1 { {unit_name(&ctx, &code)} }
                button { class: "btn", onclick: move |_| ctx.go(Route::Sub(c2.clone())), "← Back" }
            }
            div { class: "qscreen-grid",
                div {
                    h2 { "Now calling" }
                    if d.arr("called").is_empty() { p { class: "muted", "—" } }
                    for c in d.arr("called") {
                        div { key: "{c.int(\"token\")}", class: "qcall",
                            span { class: "qtoken", {format!("#{}", c.int("token"))} }
                            span { class: "qroom", {format!("→ {}", c.str_("room"))} }
                        }
                    }
                }
                div {
                    h2 { "Waiting" }
                    div { class: "qwaiting",
                        for w in d.arr("waiting") {
                            span { key: "{w.int(\"token\")}", class: format!("qsmall prio-{}", w.str_("priority")), {format!("#{}", w.int("token"))} }
                        }
                    }
                }
            }
        }
    }
}

/// A patient leaves from a non-emergency section.
#[component]
fn Discharge(visit_id: String, version: i64, ondone: EventHandler<()>) -> Element {
    let mut open = use_signal(|| false);
    let mut reason = use_signal(|| "Discharged".to_string());
    let act = use_act();
    rsx! {
        if !open() {
            button { class: "btn btn-sm", onclick: move |_| open.set(true), "Discharge" }
        } else {
            span { class: "send-to-form",
                input { class: "send-reason", value: "{reason}", oninput: move |e| reason.set(e.value()) }
                button { class: "btn btn-sm btn-primary", disabled: act.busy() || reason.read().trim().chars().count() < 2, onclick: move |_| {
                    let vid = visit_id.clone();
                    let body = json!({ "expectedVersion": version, "reason": reason.read().trim() });
                    spawn(async move { if act.run(Some("Discharged"), api::post(&format!("/v1/visits/{vid}/close"), body)).await.is_some() { open.set(false); ondone.call(()); } });
                }, "Confirm" }
                button { class: "btn btn-sm", onclick: move |_| open.set(false), "✕" }
            }
        }
        ActStatus { act }
    }
}
