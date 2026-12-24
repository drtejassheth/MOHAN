//! Adm1a — patients: top-bar search, the patient page (details, edit, confirm identity, visits) and the
//! Active Visits page. Features modelled on OpenMRS patient search / registration / active visits.
use crate::api::{self, J, fmt_dur, fmt_time, human, minutes_since, parse_iso, short_time};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, Info, TriagePill, use_act};
use crate::placement::{SendTo, unit_name};
use dioxus::prelude::*;
use serde_json::{Value, json};

pub fn age_text(p: &Value) -> String {
    match p.num("ageYears") {
        Some(a) => format!("{}{} y", if p.flag("ageIsEstimate") { "~" } else { "" }, a),
        None => "age ?".into(),
    }
}

/// True when the last search text was a full UHID whose check digit does not match (a typing mistake).
pub static UHID_TYPO: GlobalSignal<bool> = Signal::global(|| false);

/// Search as you type (after a short pause); `None` = query too short.
pub fn use_patient_search(query: Signal<String>) -> Signal<Option<Vec<Value>>> {
    let mut results = use_signal(|| None::<Vec<Value>>);
    use_effect(move || {
        let q = query.read().trim().to_string();
        if q.chars().count() < 2 {
            results.set(None);
            return;
        }
        spawn(async move {
            crate::platform::sleep(std::time::Duration::from_millis(250)).await;
            if query.peek().trim() != q {
                return; // typing continued
            }
            let path = format!("/v1/patients?q={}", encode(&q));
            if let Ok(r) = api::get(&path).await {
                if query.peek().trim() == q {
                    *UHID_TYPO.write() = r.flag("uhidTypo");
                    results.set(Some(r.arr("patients")));
                }
            }
        });
    });
    results
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'-' { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Top-bar patient search.
#[component]
pub fn PatientSearchBox() -> Element {
    let ctx = use_context::<Ctx>();
    let mut q = use_signal(String::new);
    let results = use_patient_search(q);
    let mut open = use_signal(|| false);
    rsx! {
        div { class: "psearch",
            input { class: "psearch-input", r#type: "search", placeholder: "Find patient…", value: "{q}", aria_label: "Find a patient by name, UHID, ABHA or phone",
                onfocus: move |_| open.set(true), oninput: move |e| { q.set(e.value()); open.set(true); },
                onkeydown: move |e| if e.key() == Key::Escape { open.set(false) } }
            if open() {
                if let Some(list) = results() {
                    div { class: "psearch-menu card", role: "listbox",
                        if UHID_TYPO() { p { class: "small text-danger", "This UHID has a typing mistake (check digit)" } }
                        if list.is_empty() { p { class: "small muted", "No patient found" } }
                        for p in list.iter() {
                            {
                                let id = p.str_("id");
                                rsx! {
                                    button { key: "{id}", class: "user-item", role: "option",
                                        onclick: move |_| { open.set(false); q.set(String::new()); ctx.go(Route::Patient(id.clone())); },
                                        strong { {p.str_("label")} if p.flag("provisional") { " " span { class: "badge badge-warn", "PROV" } }
                                            if p.flag("soundsLike") { " " span { class: "badge badge-muted", title: "Spelt differently but sounds the same", "sounds like" } } }
                                        small { {format!("{} · {}, {}{}", p.str_("uhid"), p.str_("sex"), age_text(p),
                                            p.ostr("unitCode").map(|u| format!(" · now in {}", unit_name(&ctx, &u))).unwrap_or_default())} }
                                    }
                                }
                            }
                        }
                        button { class: "link small", onclick: move |_| open.set(false), "Close" }
                    }
                }
            }
        }
    }
}

/// Search box that hands back the chosen patient (booking, adding to a list).
#[component]
pub fn PatientPicker(onpick: EventHandler<Value>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut q = use_signal(String::new);
    let results = use_patient_search(q);
    rsx! {
        div { class: "picker",
            input { r#type: "search", value: "{q}", placeholder: "Find patient by name, UHID, ABHA or phone…", oninput: move |e| q.set(e.value()) }
            if let Some(list) = results() {
                if list.is_empty() { p { class: "small muted", "No patient found" } }
                for p in list.iter().take(8) {
                    {
                        let p2 = p.clone();
                        rsx! {
                            div { key: "{p.str_(\"id\")}", class: "match-row",
                                span { strong { {p.str_("label")} } span { class: "small muted", {format!(" · {} · {}, {}{}", p.str_("uhid"), p.str_("sex"), age_text(p),
                                    p.ostr("unitCode").map(|u| format!(" · in {}", unit_name(&ctx, &u))).unwrap_or_default())} } }
                                button { class: "btn btn-sm", onclick: move |_| { onpick.call(p2.clone()); q.set(String::new()); }, "Choose" }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------------- Patient page ----------------
#[component]
pub fn PatientPage(id: String) -> Element {
    let ctx = use_context::<Ctx>();
    let id_sig = use_signal(|| id.clone());
    let mut data = use_signal(|| None::<Value>);
    let mut err = use_signal(|| None::<String>);
    let mut editing = use_signal(|| false);
    let mut tick = use_signal(|| 0u64);
    let mut tab = use_signal(|| "details".to_string());
    let _load = use_resource(move || async move {
        let _ = tick();
        match api::get(&format!("/v1/patients/{}", id_sig())).await {
            Ok(r) => {
                data.set(Some(r));
                err.set(None);
            }
            Err(e) => err.set(Some(e.message)),
        }
    });
    if let Some(e) = err() {
        return rsx! { div { class: "card alert alert-error", "{e}" } };
    }
    let Some(d) = data() else { return rsx! { p { class: "muted", "Loading…" } } };
    let p = d["patient"].clone();
    let visits = d.arr("visits");
    let active = visits.iter().find(|v| v.str_("status") == "active").cloned();
    let can_edit = ctx.has("Adm1a:patient.edit");
    // The visit a discharge summary is about (the present one, else the last), and the stay a nursing chart is kept for.
    let last_visit: Option<String> = active.as_ref().or(visits.first()).map(|v| v.str_("id"));
    let on_ward = |v: &Value| v.arr("moves").iter().any(|m| m.str_("to").starts_with("Med1") || m.str_("to").starts_with("Med3")) || v.str_("unitCode").starts_with("Med1") || v.str_("unitCode").starts_with("Med3");
    let stay: Option<String> = active.as_ref().filter(|v| on_ward(v)).or(visits.iter().find(|v| on_ward(v))).map(|v| v.str_("id"));
    rsx! {
        section {
            div { class: "pt-banner", aria_label: "Patient",
                div { class: "pt-main",
                    span { class: "pt-name", {label(&p)} }
                    if p.flag("provisional") { span { class: "badge badge-warn", title: "Identity not yet confirmed", "PROVISIONAL ID" } }
                    else { span { class: "badge badge-ok", title: format!("Confirmed by {} · {}", p.str_("verifiedBy"), fmt_time(p.ostr("verifiedAt").as_deref())), "✓ CONFIRMED" } }
                    span { class: "pt-meta", "UHID " strong { class: "code", {p.str_("uhid")} } }
                    span { class: "pt-meta", {format!("{}, {}", p.str_("sex"), age_text(&p))} }
                    if let Some(ph) = p.ostr("phone") { span { class: "pt-meta", "{ph}" } }
                    crate::print::PrintButton { kind: "wristband".to_string(), data: p.clone() }
                }
                crate::chart::FlagBadges { flags: d.arr("flags") }
                div { class: "pt-flags",
                    if let Some(v) = active.clone() {
                        {
                            let unit = v.str_("unitCode");
                            let (vid, vv, u2) = (v.str_("id"), v.int("version"), unit.clone());
                            let ep = v.ostr("edEpisodeId");
                            rsx! {
                                span { class: "path-section", {format!("Now in {}", unit_name(&ctx, &unit))} }
                                if let Some(e) = ep.filter(|_| unit.starts_with("Med1")) {
                                    button { class: "btn btn-sm", onclick: move |_| ctx.go(Route::Episode(e.clone())), "Open" }
                                } else {
                                    button { class: "btn btn-sm", onclick: move |_| ctx.go(Route::Sub(u2.clone())), "Open" }
                                }
                                if ctx.has(&format!("{unit}:queue.work")) {
                                    SendTo { visit_id: vid, version: vv, current: unit.clone(), ondone: move |_| tick += 1 }
                                }
                            }
                        }
                    }
                }
            }
            crate::journey::JourneyBar { key: "{tick}", detail: d.clone(), ondone: move |_| tick += 1, ontab: move |t: String| tab.set(t) }
            {
                let can_chart = ctx.has("Med2a:chart.read") || ctx.has("Med2a:chart.write");
                // Papers: anyone who keeps a register about patients (doctors, nurses, records, insurance, diet…).
                let can_papers = mohan_core::registers::REGISTERS.iter().any(|r| r.patient != mohan_core::registers::Link::No
                    && (crate::journey::can_view_unit(&ctx, r.section) || r.also.is_some_and(|p| ctx.has(p))));
                // Nursing: for a stay on a ward or in emergency (the present one, else the last).
                let has_stay = stay.is_some();
                let tabs: Vec<(&str, &str)> = [("details", "Details"), ("chart", "Chart"), ("orders", "Orders"), ("rx", "Prescription"), ("nursing", "Nursing"), ("papers", "Papers"), ("forms", "Forms"), ("files", "Files"), ("bills", "Bills")]
                    .into_iter().filter(|(k, _)| match *k { "papers" => can_papers, "nursing" => can_chart && has_stay, _ => can_chart || matches!(*k, "details" | "bills") }).collect();
                rsx! {
                    div { class: "tabs", role: "tablist",
                        for (k, l) in tabs {
                            button { key: "{k}", role: "tab", class: if tab() == k { "on" } else { "" }, aria_selected: tab() == k, onclick: move |_| tab.set(k.to_string()), "{l}" }
                        }
                    }
                }
            }
            if tab() == "chart" { crate::chart::PatientChart { key: "c{id}", id: id.clone(), ondone: move |_| tick += 1 } }
            if tab() == "orders" { crate::orders::PatientOrders { key: "o{id}", id: id.clone() } }
            if tab() == "rx" { crate::rx::PatientRx { key: "r{id}", id: id.clone() } }
            if tab() == "nursing" { if let Some(v) = stay.clone() { crate::inpatient::NursingChart { key: "n{v}", visit_id: v } } }
            if tab() == "papers" && (ctx.has("Med2a:chart.read") || ctx.has("Med2a:chart.write")) { if let Some(v) = last_visit.clone() { crate::inpatient::DischargeSummary { key: "ds{v}", visit_id: v } } }
            if tab() == "papers" { crate::registers::PatientPapers { key: "pp{id}", id: id.clone(), label: format!("{} · {}", label(&p), p.str_("uhid")) } }
            if tab() == "forms" { crate::forms::PatientForms { key: "f{id}", id: id.clone() } }
            if tab() == "files" { crate::chart::PatientFiles { key: "a{id}", id: id.clone() } }
            if tab() == "bills" { crate::billing::PatientBills { key: "b{id}", id: id.clone() } }
            if tab() == "details" {
            div { class: "two-col",
                div { class: "card",
                    div { class: "card-head",
                        h3 { "Details" }
                        if can_edit && !editing() { button { class: "btn btn-sm", onclick: move |_| editing.set(true), "Edit" } }
                    }
                    if editing() {
                        EditDetails { p: p.clone(), ondone: move |saved: bool| { editing.set(false); if saved { tick += 1; } } }
                    } else {
                        DetailsView { p: p.clone() }
                    }
                }
                div {
                div { class: "card",
                    h3 { "Visits " span { class: "badge", {visits.len().to_string()} } }
                    if visits.is_empty() { p { class: "muted", "None" } }
                    for v in visits.iter() {
                        {
                            let path: Vec<String> = v.arr("moves").iter().map(|m| unit_name(&ctx, &m.str_("to"))).collect();
                            let ep = v.ostr("edEpisodeId");
                            rsx! {
                                div { key: "{v.str_(\"id\")}", class: "hist",
                                    div {
                                        strong { {path.join(" → ")} } " "
                                        span { class: if v.str_("status") == "active" { "badge badge-ok" } else { "badge" }, {if v.str_("status") == "active" { "here now".to_string() } else { "left".to_string() }} }
                                    }
                                    div { class: "small", {format!("{} · {}", v.str_("reason"), human(&v.str_("arrivalMode")))} }
                                    div { class: "small muted",
                                        {format!("Arrived {}", fmt_time(v.ostr("arrivedAt").as_deref()))}
                                        if let Some(c) = v.ostr("closedAt") { {format!(" · left {} ({})", fmt_time(Some(&c)), v.str_("closeReason"))} }
                                    }
                                    if let Some(e) = ep { button { class: "link small", onclick: move |_| ctx.go(Route::Episode(e.clone())), "Emergency record" } }
                                }
                            }
                        }
                    }
                }
                PatientAppointments { p: p.clone(), items: d.arr("appointments") }
                PatientLists { patient_id: p.str_("id"), lists: d.arr("lists"), ondone: move |_| tick += 1 }
                }
            }
            }
        }
    }
}

fn label(p: &Value) -> String {
    match p.ostr("givenName") {
        Some(g) => format!("{g}{}", p.ostr("familyName").map(|f| format!(" {f}")).unwrap_or_default()),
        None => p.str_("alias"),
    }
}

#[component]
fn DetailsView(p: Value) -> Element {
    let addr: Vec<String> = ["addressLine", "cityVillage", "district", "state", "pinCode"].iter().filter_map(|k| p.ostr(k)).collect();
    let rows: Vec<(&str, String)> = vec![
        ("Name", if p.flag("nameKnown") { label(&p) } else { format!("Not known (alias {})", p.str_("alias")) }),
        ("Sex", p.str_("sex")),
        ("Date of birth", p.ostr("birthDate").unwrap_or_else(|| format!("— (age {})", age_text(&p)))),
        ("Phone", p.ostr("phone").unwrap_or_else(|| "—".into())),
        ("Address", if addr.is_empty() { "—".into() } else { addr.join(", ") }),
        ("ABHA number", p.ostr("abhaNumber").map(|a| fmt_abha(&a)).unwrap_or_else(|| "—".into())),
        ("Other ID", match (p.ostr("otherIdType"), p.ostr("otherIdValue")) { (Some(t), Some(v)) => format!("{t}: {v}"), _ => "—".into() }),
        ("Next of kin", match p.ostr("kinName") {
            Some(n) => format!("{n}{}{}", p.ostr("kinRelation").map(|r| format!(" ({r})")).unwrap_or_default(), p.ostr("kinPhone").map(|r| format!(" · {r}")).unwrap_or_default()),
            None => "—".into(),
        }),
        ("Registered", fmt_time(p.ostr("registeredAt").as_deref())),
    ];
    rsx! {
        dl { class: "details",
            for (k, v) in rows { dt { key: "{k}", "{k}" } dd { "{v}" } }
        }
    }
}

fn fmt_abha(a: &str) -> String {
    if a.len() == 14 { format!("{}-{}-{}-{}", &a[0..2], &a[2..6], &a[6..10], &a[10..14]) } else { a.to_string() }
}

#[component]
fn EditDetails(p: Value, ondone: EventHandler<bool>) -> Element {
    let f = |k: &str| use_signal({ let v = p.ostr(k).unwrap_or_default(); move || v });
    let mut given = f("givenName");
    let mut family = f("familyName");
    let mut sex = f("sex");
    let mut dob = f("birthDate");
    let mut age = use_signal(|| p.num("ageYears"));
    let mut age_est = use_signal(|| p.flag("ageIsEstimate"));
    let mut phone = f("phone");
    let mut addr = f("addressLine");
    let mut city = f("cityVillage");
    let mut district = f("district");
    let mut state = f("state");
    let mut pin = f("pinCode");
    let mut abha = use_signal({ let v = p.ostr("abhaNumber").map(|a| fmt_abha(&a)).unwrap_or_default(); move || v });
    let mut oid_t = f("otherIdType");
    let mut oid_v = f("otherIdValue");
    let mut kin = f("kinName");
    let mut kin_rel = f("kinRelation");
    let mut kin_ph = f("kinPhone");
    let mut verified = use_signal(|| !p.flag("provisional"));
    let mut districts = use_signal(Vec::<String>::new);
    // Districts already used for the chosen state (the list learns from registrations).
    use_effect(move || {
        let st = state.read().trim().to_string();
        spawn(async move {
            if st.is_empty() { districts.set(vec![]); return; }
            if let Ok(r) = api::get(&format!("/v1/address/districts?state={}", encode(&st))).await {
                districts.set(r.arr("districts").iter().filter_map(|d| d.as_str().map(String::from)).collect());
            }
        });
    });
    let act = use_act();
    let (id, version, was_confirmed) = (p.str_("id"), p.int("version"), !p.flag("provisional"));
    let save = move |_| {
        let mut body = json!({
            "expectedVersion": version, "sexAdmin": sex(), "givenName": given(), "familyName": family(), "birthDate": dob(),
            "ageIsEstimate": age_est(), "phone": phone(), "addressLine": addr(), "cityVillage": city(), "district": district(), "state": state(),
            "pinCode": pin(), "abhaNumber": abha(), "otherIdType": oid_t(), "otherIdValue": oid_v(), "kinName": kin(), "kinRelation": kin_rel(),
            "kinPhone": kin_ph(), "verified": verified() && !was_confirmed,
        });
        if let Some(a) = age() { body["ageYears"] = json!(a); }
        let id = id.clone();
        spawn(async move {
            if act.run(Some("Saved"), api::post(&format!("/v1/patients/{id}"), body)).await.is_some() {
                ondone.call(true);
            }
        });
    };
    macro_rules! text { ($label:expr, $sig:ident, $cls:expr) => {
        rsx! { label { class: $cls, {$label} input { value: $sig(), oninput: move |e| $sig.set(e.value()) } } }
    }; }
    rsx! {
        div { class: "edit-details",
            div { class: "inline-form", {text!("First name ", given, "grow")} {text!("Surname ", family, "grow")} }
            div { class: "inline-form",
                div { class: "seg", role: "radiogroup", aria_label: "Sex",
                    for (v, l) in [("male", "Male"), ("female", "Female"), ("other", "Other"), ("unknown", "Not known")] {
                        button { key: "{v}", r#type: "button", class: if sex() == v { "on" } else { "" }, onclick: move |_| sex.set(v.to_string()), "{l}" }
                    }
                }
                label { "Date of birth " input { r#type: "date", value: "{dob}", oninput: move |e| dob.set(e.value()) } }
                if dob.read().is_empty() {
                    crate::med1::common::NumField { label: "or age", unit: "years".to_string(), value: age(), onchange: move |x| age.set(x), min: 0.0, max: 129.0 }
                    label { class: "check", input { r#type: "checkbox", checked: age_est(), onchange: move |e| age_est.set(e.checked()) } " approx." }
                }
            }
            div { class: "inline-form", {text!("Phone ", phone, "")} }
            h4 { "Address" }
            div { class: "inline-form", {text!("House / street ", addr, "grow")} {text!("Village / city ", city, "grow")} }
            div { class: "inline-form",
                label { "PIN " input { value: "{pin}", inputmode: "numeric", maxlength: 6, oninput: move |e| {
                    let v = e.value();
                    // A PIN code suggests the state when none is chosen yet.
                    if state.read().is_empty() { if let Some(sname) = mohan_core::records::state_for_pin(&v) { state.set(sname.to_string()); } }
                    pin.set(v);
                } } }
                label { class: "grow", "State " input { value: "{state}", list: "mohan-states", oninput: move |e| state.set(e.value()) } }
                label { class: "grow", "District " input { value: "{district}", list: "mohan-districts", oninput: move |e| district.set(e.value()) } }
                datalist { id: "mohan-states", for st in mohan_core::records::INDIAN_STATES.iter() { option { key: "{st}", value: "{st}" } } }
                datalist { id: "mohan-districts", for d in districts.read().iter() { option { key: "{d}", value: "{d}" } } }
            }
            h4 { "IDs " Info { text: "ABHA: the 14-digit Ayushman Bharat Health Account number. Another ID: e.g. ration card or employee ID.".to_string() } }
            div { class: "inline-form", {text!("ABHA number ", abha, "grow")} {text!("Other ID type ", oid_t, "")} {text!("Number ", oid_v, "")} }
            h4 { "Next of kin" }
            div { class: "inline-form", {text!("Name ", kin, "grow")} {text!("Relation ", kin_rel, "")} {text!("Phone ", kin_ph, "")} }
            div { class: "inline-form",
                label { class: "check", title: "Tick after checking an identity document",
                    input { r#type: "checkbox", checked: verified(), disabled: was_confirmed, onchange: move |e| verified.set(e.checked()) }
                    " Identity confirmed" }
            }
            div { class: "actions",
                button { class: "btn btn-primary", disabled: act.busy(), onclick: save, "Save" }
                button { class: "btn", onclick: move |_| ondone.call(false), "Cancel" }
                ActStatus { act }
            }
        }
    }
}

// ---------------- Active visits ----------------
#[component]
pub fn ActiveVisits(discharge: bool) -> Element {
    let ctx = use_context::<Ctx>();
    let mut rows = use_signal(Vec::<Value>::new);
    let mut offset = use_signal(|| 0i64);
    let mut dept = use_signal(String::new);
    let mut tick = use_signal(|| 0u64);
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get("/v1/visits/active").await {
            rows.set(r.arr("visits"));
            if let Some(t) = r.ostr("serverTime").as_deref().and_then(parse_iso) {
                offset.set(t.timestamp_millis() - chrono::Utc::now().timestamp_millis());
            }
        }
    });
    use_future(move || async move {
        loop {
            crate::platform::sleep(std::time::Duration::from_secs(20)).await;
            tick += 1;
        }
    });
    let med = ctx.rings.read().iter().find(|r| r.str_("code") == "Med").cloned().unwrap_or_default();
    let all = rows.read().clone();
    let shown: Vec<&Value> = all.iter().filter(|r| dept.read().is_empty() || r.str_("unitCode").starts_with(dept.read().as_str())).collect();
    rsx! {
        section {
            div { class: "card",
                if discharge { p { class: "small muted", "Emergency patients leave through Disposition on their emergency record; everyone else is discharged here. Settle the bill first (step 7)." } }
                div { class: "seg", role: "radiogroup", aria_label: "Department",
                    button { class: if dept.read().is_empty() { "on" } else { "" }, onclick: move |_| dept.set(String::new()), {format!("All {}", all.len())} }
                    for d in med.arr("divisions") {
                        {
                            let dc = d.str_("code");
                            let n = all.iter().filter(|r| r.str_("unitCode").starts_with(&dc)).count();
                            let on = *dept.read() == dc;
                            rsx! { button { key: "{dc}", class: if on { "on" } else { "" }, onclick: move |_| dept.set(dc.clone()), {format!("{} {n}", d.str_("name"))} } }
                        }
                    }
                }
                table { class: "table board",
                    thead { tr { th { "Patient" } th { "Section" } th { "Reason" } th { "Arrived" } th { "Triage" } if discharge { th {} } } }
                    tbody {
                        if shown.is_empty() { tr { td { colspan: 6, class: "muted", "No patients." } } }
                        for r in shown {
                            {
                                let pid = r.str_("id");
                                let waited = minutes_since(r.ostr("arrivedAt").as_deref(), offset());
                                let ep = r.ostr("edEpisodeId").filter(|_| r.str_("unitCode").starts_with("Med1"));
                                let (vid, vver) = (r.str_("visitId"), r.int("visitVersion"));
                                let book = json!({ "id": r.str_("id"), "uhid": r.str_("uhid"), "label": r.str_("label"), "sex": r.str_("sex"), "ageYears": r["ageYears"], "ageIsEstimate": r["ageIsEstimate"] });
                                rsx! {
                                    tr { key: "{r.str_(\"visitId\")}", class: "clickable", onclick: move |_| ctx.go(Route::Patient(pid.clone())),
                                        td { strong { {r.str_("label")} } " " if r.flag("provisional") { span { class: "badge badge-warn", "PROV" } }
                                            div { class: "small muted", {format!("{} · {}, {}", r.str_("uhid"), r.str_("sex"), age_text(r))} } }
                                        td { span { class: "badge", {unit_name(&ctx, &r.str_("unitCode"))} } }
                                        td { {r.str_("reason")} }
                                        td { {format!("{} · {}", short_time(r.ostr("arrivedAt").as_deref()), fmt_dur(waited))} }
                                        td { if r.ostr("edEpisodeId").is_some() { TriagePill { cat: r.ostr("triageCategory") } } }
                                        if discharge {
                                            td { class: "row-actions", onclick: move |e| e.stop_propagation(),
                                                if let Some(e) = ep { button { class: "btn btn-sm", onclick: move |_| ctx.go(Route::Episode(e.clone())), "Disposition" } }
                                                else { crate::placement::Discharge { visit_id: vid.clone(), version: vver, ondone: move |_| tick += 1 } }
                                                if ctx.has("Adm1a:appointment.manage") {
                                                    button { class: "btn btn-sm", title: "Book a follow-up appointment", onclick: move |_| { *crate::appointments::BOOK_PATIENT.write() = Some(book.clone()); ctx.go(Route::Step(crate::journey::Step::Arrive, "appointments".into())); }, "Follow-up" }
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
fn PatientAppointments(p: Value, items: Vec<Value>) -> Element {
    let ctx = use_context::<Ctx>();
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Appointments " span { class: "badge", {items.len().to_string()} } }
                if ctx.has("Adm1a:appointment.manage") {
                    button { class: "btn btn-sm", onclick: move |_| { *crate::appointments::BOOK_PATIENT.write() = Some(json!({
                        "id": p.str_("id"), "uhid": p.str_("uhid"), "label": label(&p), "sex": p.str_("sex"), "ageYears": p["ageYears"], "ageIsEstimate": p["ageIsEstimate"] }));
                        ctx.go(Route::Step(crate::journey::Step::Arrive, "appointments".into())); }, "+ Book" }
                }
            }
            if items.is_empty() { p { class: "muted", "None" } }
            for a in items.iter().take(8) {
                div { key: "{a.str_(\"id\")}", class: "hist small",
                    strong { {fmt_time(a.ostr("startsAt").as_deref())} } " · " {unit_name(&ctx, &a.str_("unitCode"))}
                    {a.ostr("provider").map(|x| format!(" · {x}")).unwrap_or_default()} " "
                    span { class: format!("badge appt-{}", a.str_("status")), {a.str_("status").replace('_', " ")} }
                    if let Some(r) = a.ostr("reason") { div { class: "muted", "{r}" } }
                }
            }
        }
    }
}

#[component]
fn PatientLists(patient_id: String, lists: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut all = use_signal(Vec::<Value>::new);
    let mut pick = use_signal(String::new);
    let act = use_act();
    use_hook(move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/lists").await {
                all.set(r.arr("lists"));
            }
        });
    });
    let on: Vec<String> = lists.iter().map(|l| l.str_("id")).collect();
    let others: Vec<Value> = all.read().iter().filter(|l| !on.contains(&l.str_("id"))).cloned().collect();
    rsx! {
        div { class: "card",
            h3 { "Lists" }
            div { class: "flags-wrap",
                if lists.is_empty() { span { class: "muted small", "On no list" } }
                for l in lists.iter() {
                    {
                        let id = l.str_("id");
                        rsx! { button { key: "{id}", class: "badge", onclick: move |_| ctx.go(Route::List(id.clone())), {l.str_("name")} } }
                    }
                }
            }
            if !others.is_empty() {
                div { class: "inline-form",
                    select { value: "{pick}", onchange: move |e| pick.set(e.value()),
                        option { value: "", "Add to list…" }
                        for l in others.iter() { option { key: "{l.str_(\"id\")}", value: l.str_("id"), selected: pick().to_string() == l.str_("id"), {l.str_("name")} } }
                    }
                    button { class: "btn btn-sm", disabled: pick.read().is_empty() || act.busy(), onclick: move |_| { let (lid, pid) = (pick(), patient_id.clone()); spawn(async move {
                        if act.run(Some("Added"), api::post(&format!("/v1/lists/{lid}/members"), json!({ "patientId": pid }))).await.is_some() { pick.set(String::new()); ondone.call(()); }
                    }); }, "Add" }
                    ActStatus { act }
                }
            }
        }
    }
}
