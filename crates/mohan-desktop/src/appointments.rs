//! Appointments (OpenMRS-style): day list with figures, month calendar, book / reschedule / cancel / check in.
use crate::api::{self, J, from_local_input, short_time, to_local_input};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, use_act};
use crate::patients::{PatientPicker, age_text};
use crate::placement::unit_name;
use dioxus::prelude::*;
use serde_json::{Value, json};

/// A patient to pre-select when booking (from the patient page).
pub static BOOK_PATIENT: GlobalSignal<Option<Value>> = Signal::global(|| None);

fn today() -> chrono::NaiveDate {
    api::now_ist().date_naive()
}

/// Non-emergency Medical sections (where appointments can be booked), from the catalog.
pub fn bookable_units(ctx: &Ctx) -> Vec<(String, String, String)> {
    let med = ctx.rings.read().iter().find(|r| r.str_("code") == "Med").cloned().unwrap_or_default();
    med.arr("divisions")
        .into_iter()
        .filter(|d| d.str_("code") != "Med1")
        .flat_map(|d| {
            let dn = d.str_("name");
            d.arr("subdivisions").into_iter().map(move |s| (s.str_("code"), s.str_("name"), dn.clone()))
        })
        .collect()
}

#[component]
pub fn AppointmentsPage() -> Element {
    let ctx = use_context::<Ctx>();
    let mut day = use_signal(today);
    let mut month_view = use_signal(|| false);
    let mut unit = use_signal(String::new);
    let mut rows = use_signal(Vec::<Value>::new);
    let mut metrics = use_signal(|| Value::Null);
    let mut month = use_signal(Vec::<Value>::new);
    let mut booking = use_signal(|| BOOK_PATIENT.peek().is_some());
    let mut tick = use_signal(|| 0u64);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        let d = day();
        let u = unit();
        let q = if u.is_empty() { String::new() } else { format!("&unit={u}") };
        if let Ok(r) = api::get(&format!("/v1/appointments?date={d}{q}")).await {
            rows.set(r.arr("appointments"));
            metrics.set(r["metrics"].clone());
        }
        if let Ok(r) = api::get(&format!("/v1/appointments/month?month={}", d.format("%Y-%m"))).await {
            month.set(r.arr("days"));
        }
    });
    let can_manage = ctx.has("Adm1a:appointment.manage");
    let units = bookable_units(&ctx);
    let m = metrics();
    let d = day();
    rsx! {
        section {
            div { class: "page-head", div { h1 { "Appointments" } } }
            div { class: "card",
                div { class: "inline-form",
                    button { class: "btn btn-sm", onclick: move |_| { let x = day(); day.set(if month_view() { x - chrono::Months::new(1) } else { x - chrono::Duration::days(1) }); }, "◀" }
                    input { r#type: "date", value: "{d}", oninput: move |e| if let Ok(x) = chrono::NaiveDate::parse_from_str(&e.value(), "%Y-%m-%d") { day.set(x) } }
                    button { class: "btn btn-sm", onclick: move |_| { let x = day(); day.set(if month_view() { x + chrono::Months::new(1) } else { x + chrono::Duration::days(1) }); }, "▶" }
                    button { class: "btn btn-sm", onclick: move |_| day.set(today()), "Today" }
                    div { class: "seg",
                        button { class: if !month_view() { "on" } else { "" }, onclick: move |_| month_view.set(false), "Day" }
                        button { class: if month_view() { "on" } else { "" }, onclick: move |_| month_view.set(true), "Month" }
                    }
                    label { "Section " select { value: "{unit}", onchange: move |e| unit.set(e.value()),
                        option { value: "", "All" }
                        for (c, n, dn) in units.iter() { option { key: "{c}", value: "{c}", selected: unit().to_string() == c.to_string(), {format!("{n} ({dn})")} } } } }
                    span { class: "spacer" }
                    if can_manage { button { class: "btn btn-primary", onclick: move |_| booking.toggle(), if booking() { "Close" } else { "+ Book" } } }
                }
                if booking() && can_manage {
                    BookForm { date: d, ondone: move |when: chrono::NaiveDate| { booking.set(false); day.set(when); tick += 1; } }
                }
            }
            if month_view() {
                MonthGrid { day: d, counts: month(), onpick: move |x: chrono::NaiveDate| { day.set(x); month_view.set(false); } }
            } else {
                div { class: "card",
                    div { class: "card-head",
                        h3 { {d.format("%a %-d %b %Y").to_string()} }
                        div { class: "actions",
                            for (k, l) in [("scheduled", "Booked"), ("checkedIn", "Checked in"), ("completed", "Done"), ("missed", "Missed"), ("cancelled", "Cancelled")] {
                                span { key: "{k}", class: "stat-chip", {format!("{l} {}", m.int(k))} }
                            }
                            ActStatus { act }
                        }
                    }
                    table { class: "table board",
                        thead { tr { th { "Time" } th { "Patient" } th { "Section" } th { "Doctor" } th { "Reason" } th { "Status" } th {} } }
                        tbody {
                            if rows.read().is_empty() { tr { td { colspan: 7, class: "muted", "No appointments." } } }
                            for a in rows.read().iter() {
                                AppointmentRow { key: "{a.str_(\"id\")}", a: a.clone(), can_manage, ondone: move |_| tick += 1 }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn AppointmentRow(a: Value, can_manage: bool, ondone: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut mode = use_signal(|| 0u8); // 0 none, 1 reschedule, 2 cancel
    let mut when = use_signal(|| to_local_input(a.ostr("startsAt").as_deref()));
    let mut reason = use_signal(String::new);
    let act = use_act();
    let (id, ver, status) = (a.str_("id"), a.int("version"), a.str_("status"));
    let open = status == "scheduled" || status == "missed";
    let pid = a.str_("patientId");
    let unit = a.str_("unitCode");
    let (i1, i2, i3) = (id.clone(), id.clone(), id.clone());
    let post = move |path: String, body: Value, ok_msg: &'static str| {
        spawn(async move {
            if act.run(Some(ok_msg), api::post(&path, body)).await.is_some() {
                mode.set(0);
                ondone.call(());
            }
        });
    };
    rsx! {
        tr {
            td { {short_time(a.ostr("startsAt").as_deref())} div { class: "small muted", {format!("{} min", a.int("durationMin"))} } }
            td { button { class: "link strong", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {a.str_("patientLabel")} }
                div { class: "small muted", {format!("{} · {}, {}", a.str_("uhid"), a.str_("sex"), age_text(&a))} } }
            td { span { class: "badge", {unit_name(&ctx, &unit)} } }
            td { {a.ostr("provider").unwrap_or_else(|| "—".into())} }
            td { {a.ostr("reason").unwrap_or_default()} if let Some(c) = a.ostr("cancelReason") { div { class: "small muted", "Cancelled: {c}" } } }
            td { span { class: format!("badge appt-{status}"), {status.replace('_', " ")} } }
            td { class: "row-actions",
                if can_manage && open {
                    if status == "scheduled" {
                        button { class: "btn btn-sm btn-primary", title: "The patient has arrived: start the visit and join the queue",
                            onclick: move |_| post(format!("/v1/appointments/{i1}/check-in"), json!({ "expectedVersion": ver }), "Checked in"), "Check in" }
                    }
                    match mode() {
                        1 => rsx! { span { class: "send-to-form",
                            input { r#type: "datetime-local", value: "{when}", oninput: move |e| when.set(e.value()) }
                            button { class: "btn btn-sm btn-primary", onclick: move |_| {
                                let Some(t) = from_local_input(&when()) else { act.fail("Choose a date and time"); return };
                                post(format!("/v1/appointments/{i2}/reschedule"), json!({ "expectedVersion": ver, "startsAt": t }), "Moved");
                            }, "Save" }
                            button { class: "btn btn-sm", onclick: move |_| mode.set(0), "✕" } } },
                        2 => rsx! { span { class: "send-to-form",
                            input { class: "send-reason", value: "{reason}", placeholder: "Reason", oninput: move |e| reason.set(e.value()) }
                            button { class: "btn btn-sm btn-primary", disabled: reason.read().trim().chars().count() < 2,
                                onclick: move |_| post(format!("/v1/appointments/{i3}/cancel"), json!({ "expectedVersion": ver, "reason": reason() }), "Cancelled"), "Confirm" }
                            button { class: "btn btn-sm", onclick: move |_| mode.set(0), "✕" } } },
                        _ => rsx! {
                            button { class: "btn btn-sm", onclick: move |_| mode.set(1), "Move" }
                            button { class: "btn btn-sm", onclick: move |_| mode.set(2), "Cancel" }
                        },
                    }
                }
                if status == "checked_in" { span { class: "small muted", "in queue" } }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn MonthGrid(day: chrono::NaiveDate, counts: Vec<Value>, onpick: EventHandler<chrono::NaiveDate>) -> Element {
    use chrono::Datelike;
    let first = day.with_day(1).unwrap();
    let lead = first.weekday().num_days_from_monday() as i64;
    let days_in = (first + chrono::Months::new(1) - chrono::Duration::days(1)).day() as i64;
    let count = |d: &chrono::NaiveDate| counts.iter().find(|c| c.str_("day") == d.to_string()).map(|c| c.int("n")).unwrap_or(0);
    let cells: Vec<Option<chrono::NaiveDate>> = (0..lead).map(|_| None).chain((0..days_in).map(|i| Some(first + chrono::Duration::days(i)))).collect();
    let t = today();
    rsx! {
        div { class: "card",
            h3 { {first.format("%B %Y").to_string()} }
            div { class: "month-grid",
                for w in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] { div { key: "{w}", class: "month-head", "{w}" } }
                for (i, c) in cells.into_iter().enumerate() {
                    if let Some(d) = c {
                        {
                            let n = count(&d);
                            rsx! {
                                button { key: "{i}", class: format!("month-day {} {}", if d == t { "today" } else { "" }, if n > 0 { "has" } else { "" }), onclick: move |_| onpick.call(d),
                                    span { class: "month-num", {d.day().to_string()} }
                                    if n > 0 { span { class: "month-count", {format!("{n} booked")} } }
                                }
                            }
                        }
                    } else { div { key: "{i}" } }
                }
            }
        }
    }
}

#[component]
fn BookForm(date: chrono::NaiveDate, ondone: EventHandler<chrono::NaiveDate>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut patient = use_signal(|| BOOK_PATIENT.write().take());
    let units = bookable_units(&ctx);
    let mut unit = use_signal(|| "Med2a".to_string());
    let mut doctors = use_signal(Vec::<Value>::new);
    let mut doctor = use_signal(String::new);
    let mut when = use_signal(move || format!("{}T{}", if date < today() { today() } else { date }, "10:00"));
    let mut duration = use_signal(|| 15i64);
    let mut reason = use_signal(String::new);
    let act = use_act();
    use_hook(move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/ed/clinicians").await {
                doctors.set(r.arr("clinicians"));
            }
        });
    });
    let book = move |_| {
        let Some(p) = patient() else { act.fail("Choose the patient"); return };
        let Some(t) = from_local_input(&when()) else { act.fail("Choose a date and time"); return };
        let mut body = json!({ "patientId": p.str_("id"), "unitCode": unit(), "startsAt": t, "durationMin": duration() });
        if !doctor.read().is_empty() { body["providerId"] = json!(doctor()); }
        if !reason.read().trim().is_empty() { body["reason"] = json!(reason.read().trim()); }
        let day = chrono::NaiveDate::parse_from_str(&when()[..10], "%Y-%m-%d").unwrap_or_else(|_| today());
        spawn(async move {
            if act.run(Some("Booked"), api::post("/v1/appointments", body)).await.is_some() {
                ondone.call(day);
            }
        });
    };
    rsx! {
        div { class: "reg-form",
            if let Some(p) = patient() {
                div { class: "inline-form",
                    strong { {p.str_("label")} } span { class: "small muted", {format!("{} · {}, {}", p.str_("uhid"), p.str_("sex"), age_text(&p))} }
                    button { class: "btn btn-sm", onclick: move |_| patient.set(None), "Change" }
                }
            } else {
                PatientPicker { onpick: move |p: Value| patient.set(Some(p)) }
            }
            div { class: "inline-form",
                label { "Section " select { value: "{unit}", onchange: move |e| unit.set(e.value()),
                    for (c, n, dn) in units.iter() { option { key: "{c}", value: "{c}", selected: unit().to_string() == c.to_string(), {format!("{n} ({dn})")} } } } }
                label { "Doctor " select { value: "{doctor}", onchange: move |e| doctor.set(e.value()),
                    option { value: "", "Any" }
                    for d in doctors.read().iter() { option { key: "{d.str_(\"id\")}", value: d.str_("id"), selected: doctor().to_string() == d.str_("id"), {d.str_("name")} } } } }
                label { "When " input { r#type: "datetime-local", value: "{when}", oninput: move |e| when.set(e.value()) } }
                label { "Length " select { value: "{duration}", onchange: move |e| duration.set(e.value().parse().unwrap_or(15)),
                    for m in [10, 15, 20, 30, 45, 60] { option { key: "{m}", value: "{m}", selected: duration().to_string() == m.to_string(), {format!("{m} min")} } } } }
                label { class: "grow", "Reason " input { value: "{reason}", oninput: move |e| reason.set(e.value()) } }
                button { class: "btn btn-primary", disabled: act.busy() || patient.read().is_none(), onclick: book, "Book" }
                ActStatus { act }
            }
        }
    }
}
