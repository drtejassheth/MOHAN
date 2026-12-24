//! Administration screens: staff credentials and duty roster (Adm1c), users and roles (Adm3a), integrations —
//! FHIR export and monthly DHIS2 figures (Adm3b), patient reminders (Adm1a) and the Reports page.
//! Features modelled on OpenMRS provider management, admin tools, FHIR2, DHIS connector, patient
//! communications, reporting and cohort builder.
use crate::api::{self, J, human, short_time};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, Info, NumField, use_act};
use crate::patients::{PatientPicker, age_text};
use crate::placement::unit_name;
use dioxus::prelude::*;
use mohan_core::records::rupees;
use serde_json::{Value, json};

// ---------------- Staff: Roster tab (Adm1c) ----------------

#[component]
pub fn StaffScreen() -> Element {
    let mut data = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    let mut editing = use_signal(|| None::<Value>);
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get("/v1/staff").await {
            data.set(Some(r));
        }
    });
    let Some(d) = data() else { return rsx! {} };
    let manage = d.flag("canManage");
    let staff = d.arr("staff");
    rsx! {
        Roster { staff: staff.clone() }
        div { class: "card",
            h3 { "Staff " span { class: "badge", {staff.len().to_string()} } }
            if let Some(s) = editing() { ProfileForm { key: "{s.str_(\"id\")}", s: s, staff: staff.clone(), ondone: move |_| { editing.set(None); tick += 1; } } }
            table { class: "table dense",
                thead { tr { th { "Name" } th { "Roles" } th { "Cadre" } th { "Registration" } th { "Valid until" } th { "Supervisor" } th {} } }
                tbody {
                    for s in staff.iter() {
                        {
                            let sv = s.clone();
                            rsx! {
                                tr { key: "{s.str_(\"id\")}",
                                    td { strong { {s.str_("displayName")} } div { class: "small muted", {s.str_("username")} } }
                                    td { class: "small", {s.arr("roles").iter().filter_map(|r| r.as_str()).collect::<Vec<_>>().join(", ")} }
                                    td { {s.str_("cadre")} if let Some(sp) = s.ostr("specialty") { div { class: "small muted", "{sp}" } } }
                                    td { class: "small", {[s.ostr("council"), s.ostr("registrationNo")].into_iter().flatten().collect::<Vec<_>>().join(" · ")} }
                                    td { {s.str_("validUntil")}
                                        if s.flag("expired") { " " span { class: "badge badge-bad", "expired" } }
                                        if s.flag("expiringSoon") { " " span { class: "badge badge-warn", "renew soon" } } }
                                    td { {s.str_("supervisor")} }
                                    td { if manage { button { class: "btn btn-sm", onclick: move |_| editing.set(Some(sv.clone())), "Edit" } } }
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
fn ProfileForm(s: Value, staff: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let f = |k: &str| use_signal({ let v = s.str_(k); move || v });
    let mut cadre = use_signal({ let v = s.ostr("cadre").unwrap_or_else(|| "doctor".into()); move || v });
    let mut specialty = f("specialty");
    let mut qual = f("qualification");
    let mut council = f("council");
    let mut reg = f("registrationNo");
    let mut until = f("validUntil");
    let mut phone = f("phone");
    let mut sup = f("supervisorId");
    let act = use_act();
    let id = s.str_("id");
    let o = |x: Signal<String>| { let v = x.read().trim().to_string(); if v.is_empty() { Value::Null } else { json!(v) } };
    rsx! {
        div { class: "edit-details",
            h4 { {format!("Credentials · {}", s.str_("displayName"))} }
            div { class: "inline-form",
                select { value: "{cadre}", onchange: move |e| cadre.set(e.value()), for c in ["doctor", "nurse", "technician", "pharmacist", "admin", "support", "other"] { option { key: "{c}", value: "{c}", selected: cadre().to_string() == c.to_string(), "{c}" } } }
                input { placeholder: "Specialty", value: "{specialty}", oninput: move |e| specialty.set(e.value()) }
                input { class: "grow", placeholder: "Qualification", value: "{qual}", oninput: move |e| qual.set(e.value()) }
            }
            div { class: "inline-form",
                input { class: "grow", placeholder: "Council (e.g. Karnataka Medical Council)", value: "{council}", oninput: move |e| council.set(e.value()) }
                input { placeholder: "Registration no.", value: "{reg}", oninput: move |e| reg.set(e.value()) }
                label { "Valid until " input { r#type: "date", value: "{until}", oninput: move |e| until.set(e.value()) } }
                input { placeholder: "Phone", size: 12, value: "{phone}", oninput: move |e| phone.set(e.value()) }
                select { value: "{sup}", onchange: move |e| sup.set(e.value()),
                    option { value: "", "No supervisor" }
                    for x in staff.iter().filter(|x| x.str_("id") != id) { option { key: "{x.str_(\"id\")}", value: x.str_("id"), selected: sup().to_string() == x.str_("id"), {x.str_("displayName")} } }
                }
            }
            div { class: "actions",
                button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| {
                    let body = json!({ "cadre": cadre(), "specialty": o(specialty), "qualification": o(qual), "council": o(council), "registrationNo": o(reg), "validUntil": o(until), "phone": o(phone), "supervisorId": o(sup) });
                    let id = s.str_("id");
                    spawn(async move { if act.run(Some("Saved"), api::post(&format!("/v1/staff/{id}/profile"), body)).await.is_some() { ondone.call(()); } });
                }, "Save" }
                button { class: "btn btn-sm", onclick: move |_| ondone.call(()), "Cancel" }
                ActStatus { act }
            }
        }
    }
}

const SHIFTS: &[(&str, &str)] = &[("morning", "M"), ("evening", "E"), ("night", "N"), ("on_call", "OC"), ("off", "Off")];

#[component]
fn Roster(staff: Vec<Value>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut week = use_signal(|| api::now_ist().format("%Y-%m-%d").to_string());
    let mut data = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    let mut unit = use_signal(String::new);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get(&format!("/v1/roster?week={}", week())).await {
            data.set(Some(r));
        }
    });
    let Some(d) = data() else { return rsx! {} };
    let manage = d.flag("canManage");
    let days: Vec<String> = d.arr("days").iter().filter_map(|x| x.as_str().map(String::from)).collect();
    let shifts = d.arr("shifts");
    let shift_of = |u: &str, day: &str| shifts.iter().find(|s| s.str_("userId") == u && s.str_("day").starts_with(day)).cloned();
    let week_start = d.str_("weekStart");
    let step = move |n: i64| {
        if let Ok(dt) = chrono::NaiveDate::parse_from_str(&week_start, "%Y-%m-%d") {
            week.set((dt + chrono::Duration::days(n)).to_string());
        }
    };
    let mut step2 = step.clone();
    let mut step3 = step.clone();
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Duty roster " Info { text: "Click a cell to cycle Morning → Evening → Night → On call → Off → empty. The section chosen on the right is recorded with the shift.".to_string() } }
                div { class: "inline-form",
                    button { class: "btn btn-sm", onclick: move |_| step2(-7), "◀" }
                    span { {format!("Week of {}", d.str_("weekStart"))} }
                    button { class: "btn btn-sm", onclick: move |_| step3(7), "▶" }
                    if manage {
                        select { value: "{unit}", onchange: move |e| unit.set(e.value()),
                            option { value: "", "Any section" }
                            for s in ctx.all_subs() { option { key: "{s.str_(\"code\")}", value: s.str_("code"), selected: unit().to_string() == s.str_("code"), {s.str_("name")} } }
                        }
                    }
                    ActStatus { act }
                }
            }
            table { class: "table dense roster",
                thead { tr { th { "Staff" } for day in days.iter() { th { key: "{day}", {chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").map(|x| x.format("%a %d").to_string()).unwrap_or_default()} } } } }
                tbody {
                    for s in staff.iter() {
                        tr { key: "{s.str_(\"id\")}",
                            td { {s.str_("displayName")} }
                            for day in days.iter() {
                                {
                                    let cur = shift_of(&s.str_("id"), day);
                                    let code = cur.as_ref().map(|c| c.str_("shift")).unwrap_or_default();
                                    let lbl = SHIFTS.iter().find(|(k, _)| *k == code).map(|(_, l)| *l).unwrap_or("");
                                    let next = match SHIFTS.iter().position(|(k, _)| *k == code) { Some(i) if i + 1 < SHIFTS.len() => SHIFTS[i + 1].0, Some(_) => "clear", None => SHIFTS[0].0 };
                                    let (uid, d2) = (s.str_("id"), day.clone());
                                    let title = cur.as_ref().and_then(|c| c.ostr("unitCode")).map(|u| unit_name(&ctx, &u)).unwrap_or_default();
                                    rsx! {
                                        td { key: "{day}", class: format!("shift shift-{code}"), title: "{title}",
                                            onclick: move |_| if manage {
                                                let body = json!({ "userId": uid, "day": d2, "shift": next, "unitCode": if unit.read().is_empty() { Value::Null } else { json!(unit()) } });
                                                spawn(async move { if act.run(None, api::post("/v1/roster", body)).await.is_some() { tick += 1; } });
                                            },
                                            "{lbl}"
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

// ---------------- Users and roles (Adm3a) ----------------

#[component]
pub fn UsersScreen() -> Element {
    let ctx = use_context::<Ctx>();
    let mut users = use_signal(Vec::<Value>::new);
    let mut roles = use_signal(Vec::<Value>::new);
    let mut tick = use_signal(|| 0u64);
    let mut uname = use_signal(String::new);
    let mut dname = use_signal(String::new);
    let mut role = use_signal(String::new);
    let mut first_pw = use_signal(String::new);
    // The account whose password is being set, and the password typed for it.
    let mut pw_for = use_signal(String::new);
    let mut pw_new = use_signal(String::new);
    // The password just given to someone (name, username, password): shown once so it can be passed on.
    let mut told = use_signal(|| None::<(String, String, String)>);
    let act = use_act();
    let demo = ctx.me.read().as_ref().is_some_and(|m| m.flag("demo"));
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get("/v1/admin/users").await {
            users.set(r.arr("users"));
        }
        if let Ok(r) = api::get("/v1/admin/roles").await {
            roles.set(r.arr("roles"));
        }
    });
    let fac = ctx.me.read().as_ref().map(|m| m["facility"].str_("code")).unwrap_or_default();
    let role_list: Vec<Value> = roles.read().iter().filter(|r| r.str_("code") != "dev_master").cloned().collect();
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { "Users " span { class: "badge", {users.read().len().to_string()} } } ActStatus { act } }
            div { class: "inline-form",
                input { placeholder: "username", value: "{uname}", oninput: move |e| uname.set(e.value().to_lowercase()) }
                input { class: "grow", placeholder: "Full name", value: "{dname}", oninput: move |e| dname.set(e.value()) }
                select { value: "{role}", onchange: move |e| role.set(e.value()),
                    option { value: "", "Role…" }
                    for r in role_list.iter() { option { key: "{r.str_(\"code\")}", value: r.str_("code"), selected: role().to_string() == r.str_("code"), {r.str_("name")} } }
                }
                if !demo {
                    input { placeholder: "First password", value: "{first_pw}", oninput: move |e| first_pw.set(e.value()) }
                    button { class: "btn btn-sm", title: "Make up a password that is easy to read out", onclick: move |_| first_pw.set(crate::setup::suggest_password()), "Suggest" }
                }
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || uname.read().len() < 3 || dname.read().trim().len() < 3 || role.read().is_empty() || (!demo && first_pw.read().is_empty()), onclick: move |_| {
                    let mut body = json!({ "username": uname(), "displayName": dname.read().trim(), "roles": [role()] });
                    if !first_pw.read().is_empty() { body["password"] = json!(first_pw()); }
                    spawn(async move { if act.run(Some("User added"), api::post("/v1/admin/users", body)).await.is_some() {
                        if !first_pw.read().is_empty() { told.set(Some((dname.read().trim().to_string(), uname(), first_pw()))); }
                        uname.set(String::new()); dname.set(String::new()); first_pw.set(String::new()); tick += 1; } });
                }, "+ User" }
                if demo {
                    Info { text: "Practice accounts open without a password.".to_string() }
                } else {
                    Info { text: "Tell the person their username and first password. At their first sign-in MOHAN makes them choose their own, which nobody else knows.".to_string() }
                }
            }
            if let Some((name, user, pw)) = told() {
                div { class: "alert alert-info", role: "status",
                    "Tell " strong { "{name}" } " now — username " code { "{user}" } ", first password " code { "{pw}" } ". It is not shown again; they choose their own at sign-in. "
                    button { class: "btn btn-sm", onclick: move |_| told.set(None), "Done" }
                }
            }
            table { class: "table dense",
                thead { tr { th { "User" } th { {format!("Roles at {fac}")} } th { "Status" } th {} } }
                tbody {
                    for u in users.read().iter() {
                        {
                            let uid = u.str_("id");
                            let here: Vec<String> = u.arr("grants").iter().filter(|g| g.str_("facility") == fac).map(|g| g.str_("role")).collect();
                            let other: Vec<String> = u.arr("grants").iter().filter(|g| g.str_("facility") != fac).map(|g| format!("{} @ {}", g.str_("role"), g.str_("facility"))).collect();
                            let active = u.str_("status") == "active";
                            let (u2, u3) = (uid.clone(), uid.clone());
                            let addable: Vec<Value> = role_list.iter().filter(|r| !here.contains(&r.str_("code"))).cloned().collect();
                            rsx! {
                                tr { key: "{uid}", class: if active { "" } else { "row-dim" },
                                    td { strong { {u.str_("displayName")} } div { class: "small muted", {u.str_("username")} } }
                                    td {
                                        for r in here.iter() {
                                            {
                                                let (rc, uid) = (r.clone(), uid.clone());
                                                rsx! { span { key: "{r}", class: "badge role-chip", {human(r)}
                                                    if r != "dev_master" { button { class: "link small", title: "Remove role", onclick: move |_| { let (rc, uid) = (rc.clone(), uid.clone()); spawn(async move {
                                                        if act.run(Some("Role removed"), api::post(&format!("/v1/admin/users/{uid}/roles"), json!({ "role": rc, "grant": false }))).await.is_some() { tick += 1; } }); }, "×" } } } }
                                            }
                                        }
                                        if !other.is_empty() { div { class: "small muted", {other.join(", ")} } }
                                        select { class: "small", value: "", onchange: move |e| { let (rc, uid) = (e.value(), u2.clone()); if rc.is_empty() { return; } spawn(async move {
                                            if act.run(Some("Role given"), api::post(&format!("/v1/admin/users/{uid}/roles"), json!({ "role": rc, "grant": true }))).await.is_some() { tick += 1; } }); },
                                            option { value: "", "+ role" }
                                            for r in addable.iter() { option { key: "{r.str_(\"code\")}", value: r.str_("code"), {r.str_("name")} } }
                                        }
                                    }
                                    td { span { class: if active { "badge badge-ok" } else { "badge badge-muted" }, {u.str_("status")} } }
                                    td { class: "row-actions",
                                        if !demo {
                                            button { class: "btn btn-sm", title: "Give a new password (forgotten, or the account is locked)", onclick: { let uid = uid.clone(); move |_| {
                                                if *pw_for.peek() == uid { pw_for.set(String::new()); } else { pw_for.set(uid.clone()); pw_new.set(crate::setup::suggest_password()); } } }, "Password" }
                                        }
                                        button { class: "btn btn-sm", onclick: move |_| { let uid = u3.clone(); spawn(async move {
                                            if act.run(None, api::post(&format!("/v1/admin/users/{uid}/status"), json!({ "status": if active { "disabled" } else { "active" } }))).await.is_some() { tick += 1; } }); },
                                            if active { "Disable" } else { "Enable" } }
                                    }
                                }
                                if *pw_for.read() == uid {
                                    tr { key: "{uid}-pw", class: "row-sub",
                                        td { colspan: 4,
                                            div { class: "inline-form",
                                                span { class: "small", "New password for " strong { {u.str_("displayName")} } }
                                                input { value: "{pw_new}", oninput: move |e| pw_new.set(e.value()) }
                                                button { class: "btn btn-sm", onclick: move |_| pw_new.set(crate::setup::suggest_password()), "Suggest" }
                                                button { class: "btn btn-primary btn-sm", disabled: act.busy() || pw_new.read().is_empty(), onclick: { let (uid, name, user) = (uid.clone(), u.str_("displayName"), u.str_("username")); move |_| { let (uid, name, user) = (uid.clone(), name.clone(), user.clone()); spawn(async move {
                                                    if act.run(Some("Password set"), api::post(&format!("/v1/admin/users/{uid}/password"), json!({ "newPassword": pw_new() }))).await.is_some() {
                                                        told.set(Some((name, user, pw_new()))); pw_for.set(String::new()); pw_new.set(String::new()); tick += 1; } }); } }, "Set" }
                                                button { class: "btn btn-sm", onclick: move |_| pw_for.set(String::new()), "Cancel" }
                                                Info { text: "Read it out or write it down for them. It unlocks the account, signs it out everywhere, and works once: they choose their own at the next sign-in.".to_string() }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            details { class: "small",
                summary { "What each role can do" }
                for r in role_list.iter() {
                    div { key: "{r.str_(\"code\")}", class: "hist", strong { {r.str_("name")} } " — " {r.str_("description")}
                        div { class: "muted", {r.arr("permissions").iter().filter_map(|p| p.as_str()).collect::<Vec<_>>().join(", ")} } }
                }
            }
        }
    }
}

// ---------------- Integrations (Adm3b) ----------------

#[component]
pub fn IntegrationsScreen() -> Element {
    let mut patient = use_signal(|| None::<Value>);
    let mut month = use_signal(|| api::now_ist().format("%Y-%m").to_string());
    let mut monthly = use_signal(|| None::<Value>);
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "FHIR export " Info { text: "A patient's record as a FHIR R4 bundle — the format used to share health records under ABDM.".to_string() } }
            if let Some(p) = patient() {
                div { class: "inline-form",
                    strong { {p.str_("label")} } span { class: "muted", {format!(" {} · {}, {}", p.str_("uhid"), p.str_("sex"), age_text(&p))} }
                    button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| { let p = p.clone(); spawn(async move {
                        if let Some(b) = act.run(None, api::get(&format!("/v1/fhir/Patient/{}/everything", p.str_("id")))).await {
                            let n = b.arr("entry").len();
                            match crate::platform::save_text_file("Save FHIR bundle", &format!("{}-fhir.json", p.str_("uhid")), &serde_json::to_string_pretty(&b).unwrap_or_default()).await {
                                Ok(Some(path)) => { let mut ok = act.ok; ok.set(Some(format!("{n} resources saved to {path}"))); }
                                Ok(None) => {}
                                Err(e) => act.fail(e),
                            }
                        } }); }, "Export bundle" }
                    button { class: "link small", onclick: move |_| patient.set(None), "Change" }
                }
            } else {
                PatientPicker { onpick: move |p: Value| patient.set(Some(p)) }
            }
            ActStatus { act }
        }
        div { class: "card",
            h3 { "Monthly figures (DHIS2) " Info { text: "Counts for the month as a DHIS2 data value set, for upload to HMIS.".to_string() } }
            div { class: "inline-form",
                input { r#type: "month", value: "{month}", oninput: move |e| month.set(e.value()) }
                button { class: "btn btn-sm", onclick: move |_| { spawn(async move { if let Some(r) = act.run(None, api::get(&format!("/v1/reports/monthly?month={}", month()))).await { monthly.set(Some(r)); } }); }, "Show" }
                if let Some(m) = monthly() {
                    button { class: "btn btn-sm", onclick: move |_| { let m = m.clone(); spawn(async move {
                        let mut out = m.clone();
                        if let Some(o) = out.as_object_mut() { o.remove("labels"); }
                        match crate::platform::save_text_file("Save data value set", &format!("dhis2-{}.json", m.str_("period")), &serde_json::to_string_pretty(&out).unwrap_or_default()).await {
                            Ok(Some(path)) => { let mut ok = act.ok; ok.set(Some(format!("Saved {path}"))); }
                            Ok(None) => {}
                            Err(e) => act.fail(e),
                        } }); }, "Save JSON" }
                }
            }
            if let Some(m) = monthly() {
                table { class: "table dense",
                    thead { tr { th { "Data element" } th { "Meaning" } th { class: "r", "Value" } } }
                    tbody { for l in m.arr("labels") { tr { key: "{l.str_(\"dataElement\")}", td { class: "code", {l.str_("dataElement")} } td { {l.str_("label")} } td { class: "r", {l.int("value").to_string()} } } } }
                }
            }
        }
    }
}

// ---------------- Reminders (Adm1a) ----------------

fn whatsapp_link(phone: &str, text: &str) -> String {
    let digits: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
    let num = if digits.len() == 10 { format!("91{digits}") } else { digits };
    format!("https://wa.me/{num}?text={}", crate::patients::encode(text))
}

#[component]
pub fn RemindersScreen() -> Element {
    let ctx = use_context::<Ctx>();
    let mut status = use_signal(|| "due".to_string());
    let mut data = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    let mut composing = use_signal(|| None::<Value>);
    let mut text = use_signal(String::new);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get(&format!("/v1/messages?status={}", status())).await {
            data.set(Some(r));
        }
    });
    let Some(d) = data() else { return rsx! {} };
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Reminders " Info { text: "Appointment and vaccination reminders are queued automatically for the day before. Open WhatsApp (text filled in) or send an SMS, then mark it sent.".to_string() } }
                ActStatus { act }
            }
            div { class: "tabs",
                for (k, l) in [("due", format!("To send {}", d.int("due"))), ("later", format!("Later {}", d.int("later"))), ("sent", "Sent".to_string())] {
                    button { key: "{k}", class: if status() == k { "on" } else { "" }, onclick: move |_| status.set(k.to_string()), "{l}" }
                }
            }
            if d.arr("messages").is_empty() { p { class: "muted", "None" } }
            for m in d.arr("messages") {
                {
                    let mid = m.str_("id");
                    let pid = m.str_("patientId");
                    let (m1, m2, m3) = (mid.clone(), mid.clone(), mid.clone());
                    let wa = whatsapp_link(&m.str_("phone"), &m.str_("text"));
                    let sms = format!("sms:{}?body={}", m.str_("phone"), crate::patients::encode(&m.str_("text")));
                    rsx! {
                        div { key: "{mid}", class: "hist",
                            div { span { class: "badge", {human(&m.str_("kind"))} } " "
                                button { class: "link strong", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {m.str_("patientLabel")} }
                                span { class: "muted small", {format!(" · {} · send {}", m.str_("phone"), short_time(m.ostr("sendAfter").as_deref()))} }
                                if m.str_("status") == "sent" { span { class: "muted small", {format!(" · sent by {} ({})", m.str_("sentBy"), m.str_("channel"))} } } }
                            div { class: "small", {m.str_("text")} }
                            if m.str_("status") == "queued" {
                                div { class: "actions",
                                    a { class: "btn btn-sm", href: "{wa}", target: "_blank", rel: "noopener", "WhatsApp" }
                                    a { class: "btn btn-sm", href: "{sms}", "SMS" }
                                    for (ch, l, mm) in [("whatsapp", "Sent (WhatsApp)", m1.clone()), ("sms", "Sent (SMS)", m2.clone()), ("call", "Phoned", m2.clone())] {
                                        button { key: "{ch}", class: "btn btn-sm", onclick: move |_| { let id = mm.clone(); spawn(async move {
                                            if act.run(Some("Marked sent"), api::post(&format!("/v1/messages/{id}/sent"), json!({ "channel": ch }))).await.is_some() { tick += 1; } }); }, "{l}" }
                                    }
                                    button { class: "link small", onclick: move |_| { let id = m3.clone(); spawn(async move {
                                        if act.run(Some("Cancelled"), api::post(&format!("/v1/messages/{id}/cancel"), json!({}))).await.is_some() { tick += 1; } }); }, "Cancel" }
                                }
                            }
                        }
                    }
                }
            }
            h4 { "New message" }
            if let Some(p) = composing() {
                div { class: "inline-form",
                    strong { {p.str_("label")} }
                    input { class: "grow", placeholder: "Message", value: "{text}", oninput: move |e| text.set(e.value()) }
                    button { class: "btn btn-primary btn-sm", disabled: text.read().trim().len() < 5 || act.busy(), onclick: move |_| {
                        let body = json!({ "patientId": p.str_("id"), "text": text.read().trim() });
                        spawn(async move { if act.run(Some("Queued"), api::post("/v1/messages", body)).await.is_some() { text.set(String::new()); composing.set(None); tick += 1; } });
                    }, "Queue" }
                    button { class: "link small", onclick: move |_| composing.set(None), "Cancel" }
                }
            } else {
                PatientPicker { onpick: move |p: Value| composing.set(Some(p)) }
            }
        }
    }
}

// ---------------- Reports page ----------------

fn bars(rows: &[Value], money: bool) -> Element {
    let max = rows.iter().map(|r| r.num("value").unwrap_or(0.0)).fold(0.0_f64, f64::max).max(1.0);
    rsx! {
        div { class: "bars",
            if rows.is_empty() { p { class: "muted small", "None" } }
            for (i, r) in rows.iter().enumerate() {
                {
                    let v = r.num("value").unwrap_or(0.0);
                    rsx! {
                        div { key: "{i}", class: "bar-row",
                            span { class: "bar-label", {mohan_core::subdivision_name(&r.str_("label"))} }
                            span { class: "bar", span { class: "bar-fill", style: format!("width:{}%", v / max * 100.0) } }
                            span { class: "bar-value", {if money { rupees(v as i64) } else { v.to_string() }} }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn ReportsPage() -> Element {
    let ctx = use_context::<Ctx>();
    let today = api::now_ist().date_naive();
    let mut from = use_signal(move || (today - chrono::Duration::days(29)).to_string());
    let mut to = use_signal(move || today.to_string());
    let mut data = use_signal(|| None::<Value>);
    let mut err = use_signal(|| None::<String>);
    let _load = use_resource(move || async move {
        match api::get(&format!("/v1/reports/summary?from={}&to={}", from(), to())).await {
            Ok(r) => {
                data.set(Some(r));
                err.set(None);
            }
            Err(e) => err.set(Some(e.to_string())),
        }
    });
    let csv = data().map(|d| {
        let t = &d["totals"];
        let mut out = format!("MOHAN report,{} to {}\nmeasure,value\n", d.str_("from"), d.str_("to"));
        if let Some(o) = t.as_object() {
            for (k, v) in o {
                out.push_str(&format!("{k},{v}\n"));
            }
        }
        for (name, key) in [("arrivals", "arrivalsBySection"), ("lab", "labTests"), ("dispensed", "dispensed"), ("appointments", "appointments")] {
            for r in d.arr(key) {
                out.push_str(&format!("{name}:{},{}\n", r.str_("label").replace(',', " "), r["value"]));
            }
        }
        out
    });
    let act = use_act();
    rsx! {
        section {
            div { class: "page-head", div { h1 { "Reports" } } }
            div { class: "card",
                div { class: "inline-form",
                    label { "From " input { r#type: "date", value: "{from}", oninput: move |e| from.set(e.value()) } }
                    label { "To " input { r#type: "date", value: "{to}", oninput: move |e| to.set(e.value()) } }
                    if let Some(c) = csv { button { class: "btn btn-sm", onclick: move |_| { let c = c.clone(); spawn(async move {
                        match crate::platform::save_text_file("Save report", "mohan-report.csv", &c).await { Ok(Some(p)) => { let mut ok = act.ok; ok.set(Some(format!("Saved {p}"))); } Ok(None) => {} Err(e) => act.fail(e) } }); }, "Save CSV" } }
                    ActStatus { act }
                }
            }
            if let Some(e) = err() { div { class: "card notice", "{e}" } }
            if let Some(d) = data() {
                {
                    let t = d["totals"].clone();
                    let tiles: Vec<(String, &str)> = vec![
                        (t.int("newPatients").to_string(), "New patients"), (t.int("visits").to_string(), "Visits"), (t.int("discharges").to_string(), "Left hospital"),
                        (t.int("edEpisodes").to_string(), "Emergency"), (t.int("mlc").to_string(), "MLC"), (t.int("labDone").to_string(), "Lab tests"),
                        (t.int("criticalResults").to_string(), "Critical results"), (t.int("imagingDone").to_string(), "Imaging"), (t.int("prescriptions").to_string(), "Prescriptions"),
                        (t.int("operations").to_string(), "Operations"), (rupees(t.int("billedPaise")), "Billed"), (rupees(t.int("collectedPaise")), "Collected"),
                        (t.int("drugReactions").to_string(), "Drug reactions"),
                    ];
                    rsx! {
                        div { class: "card stat-row wrap",
                            for (v, l) in tiles { div { key: "{l}", class: "stat", strong { "{v}" } span { "{l}" } } }
                        }
                        div { class: "two-col",
                            div { class: "card", h3 { "Arrivals by section" } {bars(&d.arr("arrivalsBySection"), false)} }
                            div { class: "card", h3 { "Emergency triage" } {bars(&d.arr("triage"), false)} }
                            div { class: "card", h3 { "Lab tests done" } {bars(&d.arr("labTests"), false)} }
                            div { class: "card", h3 { "Medicines dispensed" } {bars(&d.arr("dispensed"), false)} }
                            div { class: "card", h3 { "Payments by mode" } {bars(&d.arr("paymentsByMode"), true)} }
                            div { class: "card", h3 { "Appointments" } {bars(&d.arr("appointments"), false)} }
                            div { class: "card", h3 { "Beds now" }
                                for b in d.arr("beds") { div { key: "{b.str_(\"label\")}", class: "hist small", strong { {unit_name(&ctx, &b.str_("label"))} } {format!(" — {} of {} occupied", b.int("occupied"), b.int("total"))} } }
                            }
                        }
                    }
                }
            }
            Cohort {}
        }
    }
}

/// "Find patients who…" — combine criteria; save the result as a patient list.
#[component]
fn Cohort() -> Element {
    let ctx = use_context::<Ctx>();
    let mut sex = use_signal(String::new);
    let mut amin = use_signal(|| None::<f64>);
    let mut amax = use_signal(|| None::<f64>);
    let mut cond = use_signal(String::new);
    let mut test = use_signal(String::new);
    let mut unit = use_signal(String::new);
    let mut allergy = use_signal(|| false);
    let mut inside = use_signal(|| false);
    let mut save_as = use_signal(String::new);
    let mut found = use_signal(|| None::<Value>);
    let act = use_act();
    let run = move |save: bool| {
        let o = |s: Signal<String>| { let v = s.read().trim().to_string(); if v.is_empty() { Value::Null } else { json!(v) } };
        let mut body = json!({ "sex": o(sex), "ageMin": amin(), "ageMax": amax(), "condition": o(cond), "abnormalTest": o(test), "unit": o(unit), "hasAllergy": allergy(), "inHospital": inside() });
        if save {
            body["saveAs"] = o(save_as);
        }
        spawn(async move {
            if let Some(r) = act.run(if save { Some("Saved as a list") } else { None }, api::post("/v1/reports/cohort", body)).await {
                found.set(Some(r));
            }
        });
    };
    let run2 = run.clone();
    rsx! {
        div { class: "card",
            h3 { "Find patients " Info { text: "Every criterion given must match. Dates above set the period for 'seen in' and 'abnormal result'.".to_string() } }
            div { class: "inline-form",
                select { value: "{sex}", onchange: move |e| sex.set(e.value()), option { value: "", "Any sex" } for s in ["female", "male", "other"] { option { key: "{s}", value: "{s}", selected: sex().to_string() == s.to_string(), "{s}" } } }
                NumField { label: "Age from", value: amin(), onchange: move |x| amin.set(x), min: 0.0 }
                NumField { label: "to", value: amax(), onchange: move |x| amax.set(x), min: 0.0 }
                input { placeholder: "Problem contains… (e.g. diabetes)", value: "{cond}", oninput: move |e| cond.set(e.value()) }
                input { placeholder: "Abnormal test code (e.g. HBA1C)", size: 14, value: "{test}", oninput: move |e| test.set(e.value().to_uppercase()) }
                select { value: "{unit}", onchange: move |e| unit.set(e.value()), option { value: "", "Seen anywhere" }
                    for s in ctx.all_subs().into_iter().filter(|s| s.str_("code").starts_with("Med")) { option { key: "{s.str_(\"code\")}", value: s.str_("code"), selected: unit().to_string() == s.str_("code"), {format!("Seen in {}", s.str_("name"))} } } }
                label { class: "check", input { r#type: "checkbox", checked: allergy(), onchange: move |e| allergy.set(e.checked()) } " has an allergy" }
                label { class: "check", input { r#type: "checkbox", checked: inside(), onchange: move |e| inside.set(e.checked()) } " in hospital now" }
                button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| run(false), "Find" }
            }
            ActStatus { act }
            if let Some(f) = found() {
                div { class: "inline-form",
                    strong { {format!("{} patients", f.arr("patients").len())} }
                    input { placeholder: "Save as list named…", value: "{save_as}", oninput: move |e| save_as.set(e.value()) }
                    button { class: "btn btn-sm", disabled: save_as.read().trim().len() < 2 || f.arr("patients").is_empty(), onclick: move |_| run2(true), "Save list" }
                    if let Some(l) = f["savedList"].as_object().map(|o| o.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string()) {
                        button { class: "link small", onclick: move |_| ctx.go(Route::List(l.clone())), "Open list" }
                    }
                }
                table { class: "table dense",
                    tbody {
                        for p in f.arr("patients").iter().take(200) {
                            {
                                let pid = p.str_("id");
                                rsx! {
                                    tr { key: "{pid}",
                                        td { button { class: "link strong", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {p.str_("label")} } }
                                        td { class: "small", {format!("{} · {}, {}", p.str_("uhid"), p.str_("sex"), age_text(p))} }
                                        td { if let Some(u) = p.ostr("unitCode") { span { class: "badge", {unit_name(&ctx, &u)} } } }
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

/// Open to-dos for a section (critical results, pre-op checks, staff-made).
#[component]
pub fn SectionTodos(code: String) -> Element {
    let ctx = use_context::<Ctx>();
    let code_sig = use_signal(|| code.clone());
    let mut tasks = use_signal(Vec::<Value>::new);
    let mut tick = use_signal(|| 0u64);
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get(&format!("/v1/clinical-tasks?unit={}", code_sig())).await {
            tasks.set(r.arr("tasks"));
        }
    });
    if tasks.read().is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "card",
            h3 { "To-dos " span { class: "badge", {tasks.read().len().to_string()} } }
            for t in tasks.read().iter() {
                {
                    let (tid, pid) = (t.str_("id"), t.str_("patientId"));
                    rsx! {
                        div { key: "{tid}", class: "hist small",
                            if t.str_("priority") == "urgent" { span { class: "badge badge-bad", "urgent" } " " }
                            button { class: "link strong", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {t.str_("patientLabel")} } " — " {t.str_("title")}
                            span { class: "muted", {t.ostr("dueAt").map(|d| format!(" · due {}", short_time(Some(&d)))).unwrap_or_default()} }
                            " " button { class: "btn btn-sm", onclick: move |_| { let tid = tid.clone(); spawn(async move {
                                if api::post(&format!("/v1/clinical-tasks/{tid}/done"), json!({})).await.is_ok() { tick += 1; } }); }, "Done" }
                        }
                    }
                }
            }
        }
    }
}
