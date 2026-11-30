//! One-step patient arrival. Everything known at the door is entered once, including the section the patient
//! goes to (any Medical section: Emergency, Outpatients, Inpatients, Diagnostics). The server registers the
//! patient and places them there; for Emergency it also records triage, raises the cross-ring tasks and (for
//! cardiac arrest) starts the code clock — in a single request. The panel on the right shows, before anything
//! is saved, exactly what will happen.
use crate::api::{self, J, human, new_key};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, Info, NumField, TriagePill, use_act};
use dioxus::prelude::*;
use mohan_core::clinical::*;
use serde_json::{Value, json};

/// What the server did automatically for the arrival just registered: (episode or placement id, actions).
pub static ARRIVAL_DONE: GlobalSignal<Option<(String, Vec<String>)>> = Signal::global(|| None);

/// A returning patient to register a new visit for (from search or the patient page).
pub static ARRIVAL_PATIENT: GlobalSignal<Option<Value>> = Signal::global(|| None);

/// Section to pre-select when the arrival form is opened from a section's page.
pub static ARRIVAL_UNIT: GlobalSignal<Option<String>> = Signal::global(|| None);

/// Airway/breathing criteria that apply to every presentation; the rest are trauma-specific.
pub const GENERAL_FLAGS: &[&str] = &["compromised_airway", "laboured_breathing", "deteriorating_in_yellow"];

const SEXES: &[(&str, &str)] = &[("male", "Male"), ("female", "Female"), ("other", "Other"), ("unknown", "Not known")];

#[component]
pub fn ArrivalForm() -> Element {
    let ctx = use_context::<Ctx>();
    // A returning patient: their record is used instead of creating a new one (no duplicate UHID).
    let mut existing = use_signal(|| ARRIVAL_PATIENT.write().take());
    let mut given = use_signal(String::new);
    let mut family = use_signal(String::new);
    let mut sex = use_signal(|| "unknown".to_string());
    let mut age = use_signal(|| None::<f64>);
    let mut age_est = use_signal(|| true);
    let mut phone = use_signal(String::new);
    let mut mode = use_signal(|| "walk_in".to_string());
    // The section the patient goes to (Med1a–Med4d); Emergency sections carry triage and codes.
    let mut unit = use_signal(|| ARRIVAL_UNIT.write().take().unwrap_or_else(|| "Med1a".to_string()));
    let mut complaint = use_signal(String::new);
    let mut weight = use_signal(|| None::<f64>);
    let mut weight_est = use_signal(|| true);
    let mut spo2 = use_signal(|| None::<f64>);
    let mut sbp = use_signal(|| None::<f64>);
    let mut hr = use_signal(|| None::<f64>);
    let mut rr = use_signal(|| None::<f64>);
    let mut gcs_v = use_signal(|| None::<f64>);
    let mut temp = use_signal(|| None::<f64>);
    let mut flags = use_signal(Vec::<String>::new);
    let mut obs = use_signal(|| None::<bool>);
    // The clinician's own choices; None = follow what MOHAN works out.
    let mut chosen = use_signal(|| None::<String>);
    let mut reason = use_signal(String::new);
    let mut mlc_choice = use_signal(|| None::<bool>);
    let mut mass = use_signal(|| false);
    let mut code_choice = use_signal(|| None::<bool>);
    // The idempotency key changes only when what is being sent changes, so a double click cannot register twice.
    let mut sent = use_signal(|| (String::new(), new_key()));
    let act = use_act();

    let can_triage = ctx.has("Med1a:triage.record");
    let can_code = ctx.has("Med1d:code.run");
    let cur_unit = unit();
    let pres = emergency_presentation(&cur_unit).unwrap_or("");
    let is_ed = !pres.is_empty();
    let med_ring = ctx.rings.read().iter().find(|r| r.str_("code") == "Med").cloned().unwrap_or_default();
    let divisions = med_ring.arr("divisions");
    let cur_div = cur_unit.get(..4).unwrap_or("Med1").to_string();
    let sections = divisions.iter().find(|d| d.str_("code") == cur_div).map(|d| d.arr("subdivisions")).unwrap_or_default();
    let unit_name = sections.iter().find(|s| s.str_("code") == cur_unit).map(|s| s.str_("name")).unwrap_or_else(|| cur_unit.clone());
    let tri_pres = if pres == "trauma" || pres == "burn" { "trauma" } else { "medical" };
    let returning = existing();
    let known = match &returning { Some(p) => p.ostr("givenName").is_some() || !p.str_("label").starts_with("Unknown"), None => !given.read().trim().is_empty() };
    // Possible matches while the name or phone is typed (OpenMRS-style duplicate check).
    let mut match_q = use_signal(String::new);
    let wanted = if returning.is_some() || !ctx.has("Adm1a:patient.read") {
        String::new()
    } else {
        let name = format!("{} {}", given.read().trim(), family.read().trim()).trim().to_string();
        let digits: String = phone.read().chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 6 { digits } else if name.chars().count() >= 3 { name } else { String::new() }
    };
    if *match_q.peek() != wanted {
        match_q.set(wanted);
    }
    let matches = crate::patients::use_patient_search(match_q);
    let flag_list: Vec<(&str, &str)> = TRAUMA_RED_FLAGS.iter().copied().filter(|(id, _)| tri_pres == "trauma" || GENERAL_FLAGS.contains(id)).collect();
    let live_flags: Vec<String> = flags.read().iter().filter(|f| flag_list.iter().any(|(id, _)| id == f)).cloned().collect();
    let needs_obs = if tri_pres == "trauma" { obs() } else { None };

    // Same rules the server applies; shown live so nothing happens that the clinician has not seen.
    let preview = suggest_triage(&TriageInput {
        presentation: tri_pres.into(),
        age_years: age(),
        vitals: TriageVitals { spo2: spo2(), sbp: sbp(), hr: hr(), rr: rr(), gcs: gcs_v() },
        red_flags: live_flags.clone(),
        needs_observation: needs_obs,
    });
    let sug = preview.suggested.clone();
    let any_obs = [spo2(), sbp(), hr(), rr(), gcs_v(), temp()].iter().any(|v| v.is_some()) || !live_flags.is_empty() || needs_obs.is_some();
    let arrest = pres == "cardiac_arrest";
    let final_cat = chosen().or(sug.clone()).or(arrest.then(|| "RED".to_string()));
    let send_triage = is_ed && can_triage && (any_obs || chosen().is_some() || arrest);
    let need_category = send_triage && final_cat.is_none();
    let overriding = send_triage && matches!((&sug, &final_cat), (Some(s), Some(f)) if s != f);
    let mlc_hint = if is_ed { mlc_suggestion(pres, &complaint.read(), known) } else { None };
    let mlc = is_ed && mlc_choice().unwrap_or(mlc_hint.is_some());
    let start_code = arrest && can_code && code_choice().unwrap_or(true);

    let complaint_ok = complaint.read().trim().chars().count() >= 2;
    let name_ok = returning.is_some() || known || family.read().trim().is_empty();
    let reason_ok = !overriding || reason.read().trim().chars().count() >= 5;
    let blocker = if !complaint_ok {
        Some("Enter the reason for coming")
    } else if !name_ok {
        Some("A family name needs a given name — leave both blank if the patient is unidentified")
    } else if need_category {
        Some("Choose a triage category — the protocol cannot decide from these observations")
    } else if !reason_ok {
        Some("Give a reason for choosing a different category from the protocol")
    } else {
        None
    };

    // What will happen on "Register" — mirrors the server's own summary.
    let mut plan = vec![match &returning {
        Some(p) => format!("New visit for {} (no new record)", p.str_("label")),
        None if known => "Register".to_string(),
        None => "Register (unknown)".to_string(),
    }];
    if !known && returning.is_none() {
        plan.push("Front office: identify".into());
    }
    if mlc {
        plan.push("Records: MLC".into());
    }
    if is_ed {
        match (&final_cat, send_triage) {
            (Some(c), true) => plan.push(format!("Triage {c} → {} area", triage_area(c).unwrap_or("triage"))),
            _ => plan.push("Triage queue".into()),
        }
    }
    plan.push(format!("Add to {unit_name}"));
    if start_code {
        plan.push("Start code → resus".into());
    }
    if let Some(w) = weight() {
        plan.push(format!("Weight {} kg kept", num(w)));
    }

    let fc_submit = final_cat.clone();
    let flags_submit = live_flags.clone();
    let submit = move |_| {
        let mut body = json!({
            "sexAdmin": sex(), "ageIsEstimate": age_est(), "arrivalMode": mode(), "unit": unit(),
            "complaint": complaint.read().trim(), "mlc": mlc, "massCasualty": is_ed && mass(), "startCode": start_code,
        });
        if let Some(p) = existing() {
            body["patientId"] = json!(p.str_("id"));
        } else if known {
            body["givenName"] = json!(given.read().trim());
            if !family.read().trim().is_empty() {
                body["familyName"] = json!(family.read().trim());
            }
        }
        if let Some(a) = age() {
            body["ageYears"] = json!(a);
        }
        if !phone.read().trim().is_empty() {
            body["phone"] = json!(phone.read().trim());
        }
        if let Some(w) = weight() {
            body["weightKg"] = json!(w);
            body["weightIsEstimate"] = json!(weight_est());
        }
        if send_triage {
            let mut vitals = serde_json::Map::new();
            for (k, v) in [("spo2", spo2()), ("sbp", sbp()), ("hr", hr()), ("rr", rr()), ("gcs", gcs_v()), ("temp", temp())] {
                if let Some(x) = v {
                    vitals.insert(k.into(), json!(x));
                }
            }
            let mut t = json!({ "vitals": vitals, "redFlags": flags_submit.clone(), "needsObservation": needs_obs, "finalCategory": fc_submit.clone() });
            if overriding {
                t["overrideReason"] = json!(reason.read().trim());
            }
            body["triage"] = t;
        }
        let text = body.to_string();
        if sent.peek().0 != text {
            sent.set((text, new_key()));
        }
        let key = sent.peek().1.clone();
        spawn(async move {
            if let Some(r) = act.run(None, api::post_idem("/v1/arrivals", body, &key)).await {
                let done: Vec<String> = r.arr("done").iter().filter_map(|x| x.as_str().map(String::from)).collect();
                match (r.ostr("episodeId"), r.ostr("codeId")) {
                    (Some(ep), code) => {
                        *ARRIVAL_DONE.write() = Some((ep.clone(), done));
                        match code {
                            Some(code) => ctx.go(Route::Code(code)),
                            None => ctx.go(Route::Episode(ep)),
                        }
                    }
                    (None, _) => {
                        *ARRIVAL_DONE.write() = Some((r.str_("visitId"), done));
                        ctx.go(Route::Sub(r.str_("unit")));
                    }
                }
            }
        });
    };

    let sug_cls = format!("suggest suggest-{}", sug.clone().unwrap_or_else(|| "none".into()).to_lowercase());
    rsx! {
        section { class: "arrival",
            button { class: "link small", onclick: move |_| ctx.go(Route::Sub("Med1a".into())), "← Board" }
            div { class: "arrival-head",
                h1 { "New Arrival " Info { text: "Enter what you know once. Registration, triage, placement, alerts and follow-up tasks happen together when you press Register. Registration, triage and stabilisation never wait for payment or insurance.".to_string() } }
            }
            div { class: "arrival-grid",
                div {
                    if let Some(p) = returning.clone() {
                        div { class: "card returning",
                            h3 { span { class: "step-no", "1" } "Patient" }
                            div { class: "inline-form",
                                div { class: "grow",
                                    strong { {p.str_("label")} } " " span { class: "badge badge-ok", "Returning" }
                                    div { class: "small muted", {format!("{} · {}, {}", p.str_("uhid"), p.str_("sex"), crate::patients::age_text(&p))} }
                                }
                                button { class: "btn btn-sm", onclick: move |_| existing.set(None), "Change" }
                            }
                        }
                    } else {
                    div { class: "card",
                        h3 { span { class: "step-no", "1" } "Patient" }
                        div { class: "inline-form",
                            label { class: "grow", "First name " input { value: "{given}", placeholder: "blank if unknown", oninput: move |e| given.set(e.value()) } }
                            label { class: "grow", "Surname " input { value: "{family}", oninput: move |e| family.set(e.value()) } }
                            label { "Phone " input { value: "{phone}", size: 14, inputmode: "tel", oninput: move |e| phone.set(e.value()) } }
                        }
                        div { class: "inline-form",
                            div { class: "seg", role: "radiogroup", aria_label: "Sex",
                                for (v, l) in SEXES.iter().copied() {
                                    button { key: "{v}", r#type: "button", class: if sex() == v { "on" } else { "" }, onclick: move |_| sex.set(v.to_string()), "{l}" }
                                }
                            }
                            NumField { label: "Age", unit: "years".to_string(), value: age(), onchange: move |x| age.set(x), min: 0.0, max: 129.0 }
                            label { class: "check", input { r#type: "checkbox", checked: age_est(), onchange: move |e| age_est.set(e.checked()) } " approx." }
                            NumField { label: "Weight", unit: "kg".to_string(), value: weight(), onchange: move |x| weight.set(x), min: 0.3, max: 400.0 }
                            label { class: "check", input { r#type: "checkbox", checked: weight_est(), onchange: move |e| weight_est.set(e.checked()) } " approx." }
                        }
                        if !known { p { class: "small muted", "Unknown patient " Info { text: "No name: the patient gets a temporary alias (e.g. “Unknown male 0007”). Identity is reconciled later by records staff — never merged automatically.".to_string() } } }
                        if let Some(list) = matches().filter(|l| !l.is_empty()) {
                            div { class: "matches", role: "region", aria_label: "Possible existing patients",
                                p { class: "small strong", "Already registered? " Info { text: "Patients with a similar name or phone number. Use one to register this visit for them instead of creating a second record.".to_string() } }
                                for m in list.iter().take(5) {
                                    {
                                        let m2 = m.clone();
                                        let here = m.ostr("unitCode");
                                        rsx! {
                                            div { key: "{m.str_(\"id\")}", class: "match-row",
                                                span { strong { {m.str_("label")} } span { class: "small muted", {format!(" · {} · {}, {}", m.str_("uhid"), m.str_("sex"), crate::patients::age_text(m))} } }
                                                if let Some(u) = here {
                                                    span { class: "small text-danger", {format!("in {} now", crate::placement::unit_name(&ctx, &u))} }
                                                } else {
                                                    button { class: "btn btn-sm", onclick: move |_| existing.set(Some(m2.clone())), "Use" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    }
                    div { class: "card",
                        h3 { span { class: "step-no", "2" } "Reason" }
                        div { class: "seg", role: "radiogroup", aria_label: "Department",
                            for d in divisions.iter() {
                                {
                                    let dc = d.str_("code");
                                    let on = dc == cur_div;
                                    rsx! {
                                        button { key: "{dc}", r#type: "button", class: if on { "on" } else { "" }, title: d.str_("formalName"),
                                            onclick: move |_| if !on { unit.set(format!("{dc}a")) }, {d.str_("name")} }
                                    }
                                }
                            }
                        }
                        div { class: "seg seg-sub", role: "radiogroup", aria_label: "Section",
                            for sd in sections.iter() {
                                {
                                    let sc = sd.str_("code");
                                    let on = sc == cur_unit;
                                    rsx! {
                                        button { key: "{sc}", r#type: "button", class: if on { "on" } else { "" }, title: sd.str_("formalName"),
                                            onclick: move |_| unit.set(sc.clone()), {sd.str_("name")} }
                                    }
                                }
                            }
                        }
                        div { class: "inline-form",
                            label { class: "grow", "Complaint "
                                input { value: "{complaint}", placeholder: if pres == "trauma" { "e.g. RTA — two-wheeler vs truck" } else { "e.g. chest pain for 2 hours" }, oninput: move |e| complaint.set(e.value()) } }
                            label { "Via " select { value: "{mode}", onchange: move |e| mode.set(e.value()),
                                for x in ["walk_in", "ambulance", "police", "referred", "other"] { option { key: "{x}", value: "{x}", {human(x)} } } } }
                        }
                        if is_ed { div { class: "inline-form",
                            label { class: "check", input { r#type: "checkbox", checked: mlc, onchange: move |e| mlc_choice.set(Some(e.checked())) } " MLC" }
                            if let Some(h) = mlc_hint {
                                span { class: "small muted", title: if mlc { "Suggested from the complaint — untick if not applicable" } else { "Suggested but cleared by you" }, "{h}" }
                            }
                            label { class: "check", input { r#type: "checkbox", checked: mass(), onchange: move |e| mass.set(e.checked()) } " Mass casualty" }
                            if arrest && can_code {
                                label { class: "check", input { r#type: "checkbox", checked: start_code, onchange: move |e| code_choice.set(Some(e.checked())) } " Start code" }
                            }
                        } }
                    }
                    if is_ed && can_triage {
                        div { class: "card",
                            h3 { span { class: "step-no", "3" } "Vitals " Info { text: "Optional. Whatever is entered triages the patient now.".to_string() } }
                            div { class: "vitals",
                                NumField { label: "SpO₂", unit: "%".to_string(), value: spo2(), onchange: move |x| spo2.set(x), min: 0.0, max: 100.0 }
                                NumField { label: "Systolic BP", unit: "mmHg".to_string(), value: sbp(), onchange: move |x| sbp.set(x) }
                                NumField { label: "Pulse", unit: "/min".to_string(), value: hr(), onchange: move |x| hr.set(x) }
                                NumField { label: "Resp. rate", unit: "/min".to_string(), value: rr(), onchange: move |x| rr.set(x) }
                                NumField { label: "GCS", unit: "3–15".to_string(), value: gcs_v(), onchange: move |x| gcs_v.set(x), min: 3.0, max: 15.0, step: "1".to_string() }
                                NumField { label: "Temp", unit: "°C".to_string(), value: temp(), onchange: move |x| temp.set(x) }
                            }
                            fieldset {
                                legend { "Red Flags" }
                                div { class: "flag-grid",
                                    for (fid, label) in flag_list {
                                        label { key: "{fid}", class: "check",
                                            input { r#type: "checkbox", checked: flags.read().iter().any(|x| x == fid),
                                                onchange: move |e| { let mut f = flags.write(); if e.checked() { f.push(fid.to_string()) } else { f.retain(|x| x != fid) } } }
                                            " {label}"
                                        }
                                    }
                                }
                            }
                            if tri_pres == "trauma" {
                                div { class: "seg", role: "radiogroup", aria_label: "Needs investigation or observation",
                                    span { class: "small strong", title: "If stable — does the patient need investigation or observation?", "Observation?" }
                                    for (val, l) in [(Some(true), "Yes"), (Some(false), "No"), (None, "Unsure")] {
                                        button { key: "{l}", r#type: "button", class: if obs() == val { "on" } else { "" }, onclick: move |_| obs.set(val), "{l}" }
                                    }
                                }
                            }
                        }
                    } else if is_ed {
                        p { class: "small muted", title: "Your role registers arrivals; the triage nurse records observations from the ED board", "Nurse triages" }
                    }
                }
                aside { class: "card arrival-side",
                    if is_ed && can_triage {
                        h3 { "Triage" }
                        div { class: sug_cls,
                            div { strong { "Suggested: " }
                                if let Some(s) = sug.clone() { TriagePill { cat: Some(s) } } else if !any_obs {
                                    em { if arrest { "RED" } else { "—" } }
                                } else {
                                    em { "You decide" }
                                }
                            }
                            if any_obs {
                                ul { for r in preview.reasons.iter() { li { key: "{r}", "{r}" } } }
                                if !preview.missing.is_empty() { p { class: "small", title: "Missing observations are not assumed normal", strong { "Missing: " } {preview.missing.join(", ")} } }
                            }
                        }
                        div { class: "seg", role: "radiogroup", aria_label: "Triage category",
                            for c in ["RED", "YELLOW", "GREEN"] {
                                button { key: "{c}", r#type: "button", class: format!("tri-btn tri-{} {}", c.to_lowercase(), if final_cat.as_deref() == Some(c) { "on" } else { "" }),
                                    onclick: move |_| chosen.set(if chosen().as_deref() == Some(c) { None } else { Some(c.to_string()) }), "{c}" }
                            }
                        }
                        if overriding {
                            label { class: "grow", title: format!("Protocol suggested {} — a reason is required", sug.clone().unwrap_or_default()), "Reason (required)"
                                input { value: "{reason}", oninput: move |e| reason.set(e.value()) } }
                        }
                    }
                    h3 { "Will Do" }
                    ol { class: "plan",
                        for (i, s) in plan.iter().enumerate() { li { key: "{i}", "{s}" } }
                    }
                    button { class: "btn btn-primary big wide", disabled: act.busy() || blocker.is_some(), onclick: submit,
                        if start_code { "Register + Code" } else { "Register" } }
                    if let Some(b) = blocker { p { class: "small text-danger", "{b}" } }
                    ActStatus { act }
                }
            }
        }
    }
}

/// Shown once where the patient just registered went (their episode, or their section's list): what was done
/// without anyone having to ask. `episode_id` is the episode or the placement; None = whatever was last registered.
#[component]
pub fn ArrivalSummary(episode_id: Option<String>) -> Element {
    let cur = ARRIVAL_DONE.read().clone();
    let Some((id, done)) = cur else { return rsx! {} };
    if episode_id.is_some_and(|e| e != id) || done.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "card arrival-done", role: "status",
            div { class: "card-head",
                h3 { "✓ Done" }
                button { class: "btn btn-sm", onclick: move |_| *ARRIVAL_DONE.write() = None, "Dismiss" }
            }
            ul { for (i, d) in done.iter().enumerate() { li { key: "{i}", "{d}" } } }
        }
    }
}

/// One care-pathway step derived from an episode bundle.
pub struct CareStep {
    pub label: String,
    pub done: bool,
    /// Tab that completes the step: triage | abcde | trauma | burns | code | flow
    pub tab: &'static str,
}

/// The patient's pathway, worked out from what is already recorded — so nobody has to remember what is left.
pub fn care_steps(b: &Value) -> Vec<CareStep> {
    let e = &b["episode"];
    let pres = e.str_("presentation");
    let status = e.str_("status");
    let mut steps = vec![CareStep { label: "Triage".into(), done: !e["triageCategory"].is_null(), tab: "triage" }];
    if let Some(def) = find_checklist("checklist.abcde-ed") {
        let total: usize = def.sections.iter().map(|s| s.items.len()).sum();
        let mut seen = std::collections::HashSet::new();
        for c in b.arr("checklist") {
            if c.str_("checklistCode") == def.code {
                seen.insert(c.str_("itemId"));
            }
        }
        steps.push(CareStep { label: format!("Survey {}/{}", seen.len(), total), done: total > 0 && seen.len() >= total, tab: "abcde" });
    }
    if pres == "trauma" {
        steps.push(CareStep { label: "Trauma".into(), done: !b.arr("trauma").is_empty(), tab: "trauma" });
    }
    if pres == "burn" {
        steps.push(CareStep { label: "Burns".into(), done: !b.arr("burns").is_empty(), tab: "burns" });
    }
    let codes = b.arr("codes");
    if pres == "cardiac_arrest" || !codes.is_empty() {
        let active = codes.iter().any(|c| c.str_("status") == "active");
        steps.push(CareStep { label: if active { "Code running".into() } else { "Code".into() }, done: !codes.is_empty() && !active, tab: "code" });
    }
    steps.push(CareStep { label: "Doctor".into(), done: !e["assignedDoctorId"].is_null(), tab: "flow" });
    steps.push(CareStep { label: "Treatment".into(), done: ["in_treatment", "disposition_decided", "departed"].contains(&status.as_str()), tab: "flow" });
    steps.push(CareStep { label: "Decision".into(), done: !e["disposition"].is_null(), tab: "flow" });
    steps.push(CareStep { label: "Departed".into(), done: status == "departed", tab: "flow" });
    steps
}
