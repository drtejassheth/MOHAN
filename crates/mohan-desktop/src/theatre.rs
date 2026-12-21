//! Med3b — the operation theatre list for a day, by theatre (features modelled on OpenMRS operation theater).
use crate::api::{self, J, short_time};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, NumField, ReasonButton, use_act};
use crate::patients::{PatientPicker, age_text};
use dioxus::prelude::*;
use serde_json::{Value, json};

#[component]
pub fn TheatreList() -> Element {
    let ctx = use_context::<Ctx>();
    let mut date = use_signal(|| api::now_ist().format("%Y-%m-%d").to_string());
    let mut data = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    let mut booking = use_signal(|| false);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get(&format!("/v1/theatre?date={}", date())).await {
            data.set(Some(r));
        }
    });
    let Some(d) = data() else { return rsx! {} };
    let theatres: Vec<String> = d.arr("theatres").iter().filter_map(|t| t.as_str().map(String::from)).collect();
    let can = d.flag("canSchedule");
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Theatre list" }
                div { class: "inline-form",
                    input { r#type: "date", value: "{date}", oninput: move |e| date.set(e.value()) }
                    if can { button { class: "btn btn-primary btn-sm", onclick: move |_| booking.toggle(), if booking() { "Close" } else { "+ Book operation" } } }
                }
            }
            if booking() { BookForm { theatres: theatres.clone(), date: date(), ondone: move |_| { booking.set(false); tick += 1; } } }
            ActStatus { act }
            div { class: "ot-grid",
                for t in theatres.iter() {
                    div { key: "{t}", class: "ot-col",
                        h4 { "{t}" }
                        {
                            let list: Vec<Value> = d.arr("surgeries").into_iter().filter(|s| s.str_("theatre") == *t).collect();
                            rsx! {
                                if list.is_empty() { p { class: "muted small", "Free" } }
                                for s in list.iter() {
                                    {
                                        let sid = s.str_("id");
                                        let pid = s.str_("patientId");
                                        let st = s.str_("status");
                                        let (s1, s2, s3) = (sid.clone(), sid.clone(), sid.clone());
                                        rsx! {
                                            div { key: "{sid}", class: format!("ot-case ot-{st}"),
                                                div { strong { {short_time(s.ostr("startsAt").as_deref())} } {format!(" · {} min", s.int("durationMin"))} " " span { class: "badge", {st.replace('_', " ")} } }
                                                div { strong { {s.str_("procedure")} } }
                                                div { class: "small", button { class: "link", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {s.str_("patientLabel")} }
                                                    {format!(" · {}, {} · {}", s.str_("sex"), age_text(s), s.str_("uhid"))} }
                                                div { class: "small muted", {format!("{} · {} anaesthesia", s.str_("surgeon"), s.str_("anaesthesia"))} }
                                                if let Some(n) = s.ostr("notes") { div { class: "small", "{n}" } }
                                                if let Some(r) = s.ostr("cancelReason") { div { class: "small muted", {format!("Cancelled: {r}")} } }
                                                if can {
                                                    div { class: "actions",
                                                        if st == "scheduled" {
                                                            button { class: "btn btn-sm btn-primary", onclick: move |_| { let id = s1.clone(); spawn(async move {
                                                                if act.run(Some("Started"), api::post(&format!("/v1/theatre/{id}/start"), json!({}))).await.is_some() { tick += 1; } }); }, "Start" }
                                                            ReasonButton { label: "Cancel", placeholder: "Reason", min: 3, onsubmit: move |r: String| { let id = s2.clone(); spawn(async move {
                                                                if act.run(Some("Cancelled"), api::post(&format!("/v1/theatre/{id}/cancel"), json!({ "reason": r }))).await.is_some() { tick += 1; } }); } }
                                                        }
                                                        if st == "in_theatre" {
                                                            ReasonButton { label: "Finish", placeholder: "Operation note (what was done)", min: 5, onsubmit: move |n: String| { let id = s3.clone(); spawn(async move {
                                                                if act.run(Some("Finished · note added to the chart, charge billed"), api::post(&format!("/v1/theatre/{id}/finish"), json!({ "notes": n }))).await.is_some() { tick += 1; } }); } }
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
                }
            }
        }
    }
}

#[component]
fn BookForm(theatres: Vec<String>, date: String, ondone: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut patient = use_signal(|| None::<Value>);
    let mut procedure = use_signal(String::new);
    let mut theatre = use_signal({ let t = theatres.first().cloned().unwrap_or_default(); move || t });
    let mut surgeon = use_signal(|| ctx.me.read().as_ref().map(|m| m["user"].str_("displayName")).unwrap_or_default());
    let mut anaes = use_signal(|| "general".to_string());
    let mut start = use_signal(move || format!("{date}T09:00"));
    let mut minutes = use_signal(|| Some(60.0));
    let mut notes = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "edit-details",
            if let Some(p) = patient() {
                div { class: "inline-form", strong { {p.str_("label")} } span { class: "muted", {format!(" {} · {}, {}", p.str_("uhid"), p.str_("sex"), age_text(&p))} }
                    button { class: "link small", onclick: move |_| patient.set(None), "Change" } }
            } else {
                PatientPicker { onpick: move |p: Value| patient.set(Some(p)) }
            }
            div { class: "inline-form",
                input { class: "grow", placeholder: "Operation", value: "{procedure}", oninput: move |e| procedure.set(e.value()) }
                select { value: "{theatre}", onchange: move |e| theatre.set(e.value()), for t in theatres.iter() { option { key: "{t}", value: "{t}", selected: theatre().to_string() == t.to_string(), "{t}" } } }
                input { placeholder: "Surgeon", value: "{surgeon}", oninput: move |e| surgeon.set(e.value()) }
                select { value: "{anaes}", onchange: move |e| anaes.set(e.value()), for a in ["general", "spinal", "regional", "local", "sedation"] { option { key: "{a}", value: "{a}", selected: anaes().to_string() == a.to_string(), "{a}" } } }
            }
            div { class: "inline-form",
                input { r#type: "datetime-local", value: "{start}", oninput: move |e| start.set(e.value()) }
                NumField { label: "Minutes", value: minutes(), onchange: move |x| minutes.set(x), min: 10.0, max: 720.0 }
                input { class: "grow", placeholder: "Notes (implants, blood, position…)", value: "{notes}", oninput: move |e| notes.set(e.value()) }
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || patient().is_none() || procedure.read().trim().len() < 3, onclick: move |_| {
                    let Some(at) = api::from_local_input(&start()) else { act.fail("Choose a start time"); return };
                    let body = json!({ "patientId": patient().map(|p| p.str_("id")), "procedure": procedure.read().trim(), "theatre": theatre(), "surgeon": surgeon.read().trim(),
                        "anaesthesia": anaes(), "startsAt": at, "durationMin": minutes().unwrap_or(60.0) as i64, "notes": if notes.read().trim().is_empty() { Value::Null } else { json!(notes.read().trim()) } });
                    spawn(async move { if act.run(Some("Booked · pre-op checklist sent to the ward"), api::post("/v1/theatre", body)).await.is_some() { ondone.call(()); } });
                }, "Book" }
                ActStatus { act }
            }
        }
    }
}
