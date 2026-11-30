//! Med1a — emergency department board and arrival registration.
use crate::api::{self, J, fmt_dur, human, minutes_since, parse_iso, short_time};
use crate::app::{Ctx, Route};
use crate::med1::arrival::ARRIVAL_UNIT;
use crate::med1::common::TriagePill;
use crate::placement::unit_name;
use dioxus::prelude::*;
use serde_json::Value;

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
pub fn EdBoard(can_register: bool, unit: Option<String>) -> Element {
    let ctx = use_context::<Ctx>();
    let unit_sig = use_signal(|| unit.clone());
    let mut rows = use_signal(Vec::<Value>::new);
    let mut offset = use_signal(|| 0i64);
    let mut recent = use_signal(|| false);
    let mut last_load = use_signal(|| None::<String>);
    let mut err = use_signal(|| None::<String>);
    let mut tick = use_signal(|| 0u64);

    // Poll every 15 s (and immediately when "show departed" changes).
    let _poll = use_resource(move || async move {
        let path = match (recent(), unit_sig()) {
            (r, Some(u)) => format!("/v1/ed/board?unit={u}{}", if r { "&include=recent" } else { "" }),
            (true, None) => "/v1/ed/board?include=recent".to_string(),
            (false, None) => "/v1/ed/board".to_string(),
        };
        let _ = tick();
        match api::get(&path).await {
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
            crate::platform::sleep(std::time::Duration::from_secs(15)).await;
            tick += 1;
        }
    });

    let all = rows.read().clone();
    let shown: Vec<Value> = all.clone();
    let whole = unit.is_none();
    let active: Vec<&Value> = all.iter().filter(|r| r.str_("status") != "departed").collect();
    let cnt = |c: Option<&str>| active.iter().filter(|r| r.ostr("triageCategory").as_deref() == c).count();
    let title = unit.as_deref().map(|u| unit_name(&ctx, u)).unwrap_or_else(|| "ED Board".to_string());
    rsx! {
        div { class: "card",
            div { class: "card-head",
                span { class: "sr-only", "{title}" }
                div { class: "actions",
                    span { class: "tri tri-red", {format!("RED {}", cnt(Some("RED")))} }
                    span { class: "tri tri-yellow", {format!("YELLOW {}", cnt(Some("YELLOW")))} }
                    span { class: "tri tri-green", {format!("GREEN {}", cnt(Some("GREEN")))} }
                    span { class: "tri tri-none", {format!("WAITING {}", cnt(None))} }
                    label { class: "check", input { r#type: "checkbox", checked: recent(), onchange: move |e| recent.set(e.checked()) } " Departed" }
                    if can_register {
                        button { class: "btn btn-primary", onclick: move |_| { *ARRIVAL_UNIT.write() = Some(unit_sig().unwrap_or_else(|| "Med1a".into())); ctx.go(Route::Arrival); }, "+ Arrival" }
                    }
                }
            }
            if let Some(e) = err() { p { class: "small text-danger", title: "{e}", {format!("Not updated since {} — data may be stale", short_time(last_load().as_deref()))} } }
            table { class: "table board",
                thead { tr { th { "Triage" } th { "Patient" } th { "Reason" } if whole { th { "Section" } } th { "Waiting" } th { "Area" } th { "Doctor" } th { "Flags" } } }
                tbody {
                    if shown.is_empty() { tr { td { colspan: 8, class: "muted", "No patients." } } }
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
                                    td { {r.str_("complaint")} div { class: "small muted", {human(&r.str_("arrivalMode"))} } }
                                    if whole { td { span { class: "badge", {r.ostr("unitCode").map(|u| unit_name(&ctx, &u)).unwrap_or_default()} } } }
                                    td {
                                        {format!("{} · ", short_time(r.ostr("arrivalAt").as_deref()))}
                                        span { class: if breach { "text-danger strong" } else { "" }, {format!("{}{}", fmt_dur(waited), if breach { " ⚠ over target" } else { "" })} }
                                    }
                                    td {
                                        span { class: "badge", {r.str_("area")} } " " span { class: "small", {human(&status)} }
                                        if let Some(d) = r.ostr("disposition") { div { class: "small", {format!("→ {}", human(&d))} } }
                                    }
                                    td { if let Some(d) = r.ostr("doctor") { "{d}" } else { span { class: "muted", "—" } } }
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
