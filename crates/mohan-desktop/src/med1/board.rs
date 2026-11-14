//! Med1a — emergency department board and arrival registration.
use crate::api::{self, J, fmt_dur, human, minutes_since, new_key, parse_iso, short_time};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, TriagePill, use_act};
use dioxus::prelude::*;
use serde_json::{Value, json};

fn target_min(cat: &str) -> Option<i64> {
    mohan_core::clinical::triage_target_minutes(cat)
}

fn care_label(level: &str) -> Option<&'static str> {
    match level {
        "tertiary_immediate" => Some("Burn: tertiary NOW"),
        "tertiary" => Some("Burn: tertiary"),
        "secondary" => Some("Burn: secondary"),
        "primary" => Some("Burn: primary"),
        _ => None,
    }
}

#[component]
pub fn EdBoard(can_register: bool, filter: Option<String>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut rows = use_signal(Vec::<Value>::new);
    let mut offset = use_signal(|| 0i64);
    let mut recent = use_signal(|| false);
    let mut show_reg = use_signal(|| false);
    let mut last_load = use_signal(|| None::<String>);
    let mut err = use_signal(|| None::<String>);
    let mut tick = use_signal(|| 0u64);

    // Poll every 15 s (and immediately when "show departed" changes).
    let _poll = use_resource(move || async move {
        let path = if recent() { "/v1/ed/board?include=recent" } else { "/v1/ed/board" };
        let _ = tick();
        match api::get(path).await {
            Ok(r) => {
                rows.set(r.arr("episodes"));
                if let Some(t) = r.ostr("serverTime").as_deref().and_then(parse_iso) {
                    offset.set(t.timestamp_millis() - chrono::Utc::now().timestamp_millis());
                }
                last_load.set(Some(chrono::Utc::now().to_rfc3339()));
                err.set(None);
            }
            Err(e) => err.set(Some(e.message)),
        }
    });
    use_future(move || async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            tick += 1;
        }
    });

    let all = rows.read().clone();
    let shown: Vec<Value> = match &filter {
        Some(f) => all.iter().filter(|r| r.str_("presentation") == *f).cloned().collect(),
        None => all.clone(),
    };
    let active: Vec<&Value> = all.iter().filter(|r| r.str_("status") != "departed").collect();
    let cnt = |c: Option<&str>| active.iter().filter(|r| r.ostr("triageCategory").as_deref() == c).count();
    let title = match filter.as_deref() {
        Some("trauma") => "Trauma patients in ED",
        Some("burn") => "Burn patients in ED",
        _ => "Emergency department board",
    };
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "{title}" }
                div { class: "actions",
                    span { class: "tri tri-red", {format!("RED {}", cnt(Some("RED")))} }
                    span { class: "tri tri-yellow", {format!("YELLOW {}", cnt(Some("YELLOW")))} }
                    span { class: "tri tri-green", {format!("GREEN {}", cnt(Some("GREEN")))} }
                    span { class: "tri tri-none", {format!("UNTRIAGED {}", cnt(None))} }
                    label { class: "check", input { r#type: "checkbox", checked: recent(), onchange: move |e| recent.set(e.checked()) } " show departed (24 h)" }
                    if can_register {
                        button { class: "btn btn-primary", onclick: move |_| show_reg.toggle(), if show_reg() { "Close" } else { "+ Register arrival" } }
                    }
                }
            }
            p { class: "muted small",
                {format!("Refreshes every 15 s · last update {} ", short_time(last_load().as_deref()))}
                if let Some(e) = err() { span { class: "text-danger", "· refresh failed: {e} — data may be stale" } }
            }
            if show_reg() {
                RegisterForm { ondone: move |id: String| { show_reg.set(false); ctx.go(Route::Episode(id)); } }
            }
            table { class: "table board",
                thead { tr { th { "Triage" } th { "Patient" } th { "Complaint" } th { "Arrived · waiting" } th { "Area / status" } th { "Doctor" } th { "Flags" } } }
                tbody {
                    if shown.is_empty() { tr { td { colspan: 7, class: "muted", "No patients." } } }
                    for r in shown.iter() {
                        {
                            let id = r.str_("id");
                            let waited = minutes_since(r.ostr("arrivalAt").as_deref(), offset());
                            let status = r.str_("status");
                            let untreated = status == "waiting" || status == "triaged";
                            let cat = r.ostr("triageCategory");
                            let breach = untreated && matches!((cat.as_deref().and_then(target_min), waited), (Some(t), Some(w)) if w > t);
                            let age = match r.num("ageYears") { Some(a) => format!("{}{} y", if r.flag("ageIsEstimate") { "~" } else { "" }, a), None => "age ?".into() };
                            let id2 = id.clone();
                            let open_tasks = r.int("openTasks");
                            rsx! {
                                tr { key: "{id}", class: if status == "departed" { "clickable row-dim" } else { "clickable" }, onclick: move |_| ctx.go(Route::Episode(id2.clone())),
                                    td { TriagePill { cat: cat.clone() } }
                                    td {
                                        strong { {r.str_("patientLabel")} } " "
                                        if r.flag("provisional") { span { class: "badge badge-warn", "PROV" } }
                                        div { class: "small muted", {format!("{} · {}, {age}", r.str_("uhid"), r.str_("sex"))} }
                                    }
                                    td { {r.str_("complaint")} div { class: "small muted", {format!("{} · {}", human(&r.str_("presentation")), human(&r.str_("arrivalMode")))} } }
                                    td {
                                        {format!("{} · ", short_time(r.ostr("arrivalAt").as_deref()))}
                                        span { class: if breach { "text-danger strong" } else { "" }, {format!("{}{}", fmt_dur(waited), if breach { " ⚠ over target" } else { "" })} }
                                    }
                                    td {
                                        span { class: "badge", {r.str_("area")} } " " span { class: "small", {human(&status)} }
                                        if let Some(d) = r.ostr("disposition") { div { class: "small", {format!("→ {}", human(&d))} } }
                                    }
                                    td { if let Some(d) = r.ostr("doctor") { "{d}" } else { span { class: "muted", "unassigned" } } }
                                    td { div { class: "flags-wrap",
                                        if !r["activeCodeId"].is_null() { span { class: "badge badge-bad blink", "CODE" } }
                                        if r.flag("mtpActive") { span { class: "badge badge-bad", "MTP" } }
                                        if r.flag("mlc") { span { class: "badge badge-bad", "MLC" } }
                                        if let Some(l) = r.ostr("burnCareLevel").as_deref().and_then(care_label) { span { class: "badge badge-warn", "{l}" } }
                                        if open_tasks > 0 { span { class: "badge", {format!("{open_tasks} task{}", if open_tasks > 1 { "s" } else { "" })} } }
                                    } }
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
fn RegisterForm(ondone: EventHandler<String>) -> Element {
    let mut known = use_signal(|| false);
    let mut given = use_signal(String::new);
    let mut family = use_signal(String::new);
    let mut sex = use_signal(|| "unknown".to_string());
    let mut age = use_signal(String::new);
    let mut age_est = use_signal(|| true);
    let mut arrival = use_signal(|| "walk_in".to_string());
    let mut presentation = use_signal(|| "medical".to_string());
    let mut complaint = use_signal(String::new);
    let mut mlc = use_signal(|| false);
    let mut mass = use_signal(|| false);
    let mut key = use_signal(new_key);
    let act = use_act();
    // Any edit makes it a different request, so it gets a new idempotency key.
    let mut rekey = move || key.set(new_key());

    let submit = move |_| {
        let mut body = json!({
            "known": known(), "sexAdmin": sex(), "ageIsEstimate": age_est(), "arrivalMode": arrival(),
            "presentation": presentation(), "complaint": complaint(), "mlc": mlc(), "massCasualty": mass(),
        });
        if let Ok(a) = age.read().trim().parse::<f64>() {
            body["ageYears"] = json!(a);
        }
        if known() {
            body["givenName"] = json!(given());
            if !family.read().trim().is_empty() {
                body["familyName"] = json!(family());
            }
        }
        spawn(async move {
            if let Some(r) = act.run(Some("Registered"), api::post_idem("/v1/ed/episodes", body, &key())).await {
                ondone.call(r.str_("episodeId"));
            }
        });
    };

    rsx! {
        div { class: "reg-form",
            div { class: "seg", role: "radiogroup", aria_label: "Identity",
                button { r#type: "button", class: if !known() { "on" } else { "" }, onclick: move |_| { known.set(false); given.set(String::new()); family.set(String::new()); rekey(); }, "Unknown / unidentified" }
                button { r#type: "button", class: if known() { "on" } else { "" }, onclick: move |_| { known.set(true); rekey(); }, "Known name" }
            }
            div { class: "inline-form",
                if known() {
                    label { "Given name " input { value: "{given}", oninput: move |e| { given.set(e.value()); rekey(); } } }
                    label { "Family name " input { value: "{family}", oninput: move |e| { family.set(e.value()); rekey(); } } }
                }
                label { "Sex " select { value: "{sex}", onchange: move |e| { sex.set(e.value()); rekey(); },
                    option { value: "unknown", "unknown" } option { "male" } option { "female" } option { "other" } } }
                label { "Age (y) " input { r#type: "number", min: 0, max: 129, step: "any", size: 5, value: "{age}", oninput: move |e| { age.set(e.value()); rekey(); } } }
                label { class: "check", input { r#type: "checkbox", checked: age_est(), onchange: move |e| { age_est.set(e.checked()); rekey(); } } " age estimated" }
                label { "Arrival " select { value: "{arrival}", onchange: move |e| { arrival.set(e.value()); rekey(); },
                    for x in ["walk_in", "ambulance", "police", "referred", "other"] { option { key: "{x}", value: "{x}", {human(x)} } } } }
                label { "Presentation " select { value: "{presentation}", onchange: move |e| { presentation.set(e.value()); rekey(); },
                    option { value: "medical", "medical" } option { value: "trauma", "trauma" } option { value: "burn", "burn" } option { value: "cardiac_arrest", "cardiac arrest" } } }
                label { class: "grow", "Presenting complaint " input { value: "{complaint}", oninput: move |e| { complaint.set(e.value()); rekey(); } } }
                label { class: "check", input { r#type: "checkbox", checked: mlc(), onchange: move |e| { mlc.set(e.checked()); rekey(); } } " Medico-legal case" }
                label { class: "check", input { r#type: "checkbox", checked: mass(), onchange: move |e| { mass.set(e.checked()); rekey(); } } " Mass casualty" }
                button { class: "btn btn-primary", disabled: act.busy() || complaint.read().trim().chars().count() < 2 || (known() && given.read().trim().is_empty()), onclick: submit, "Register & open" }
                ActStatus { act }
            }
            p { class: "small muted", "Registration never requires payment or insurance. Unknown patients receive a temporary alias and a provisional UHID; identity is reconciled later by records staff — never by automatic merge." }
        }
    }
}
