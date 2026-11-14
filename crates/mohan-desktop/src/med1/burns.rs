//! Med1c — burn assessment (TBSA, care level), fluid estimate → order → administration, sepsis screen.
use crate::api::{self, J, fmt_time, from_local_input, short_time, to_local_input};
use crate::app::Ctx;
use crate::med1::common::*;
use crate::med1::episode::ChecklistPanel;
use dioxus::prelude::*;
use mohan_core::clinical::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const DEPTH_ORDER: &[&str] = &["superficial_partial", "deep_partial", "full_thickness", "superficial"];

fn short_depth(d: &str) -> &'static str {
    match d {
        "superficial" => "Erythema",
        "superficial_partial" => "Sup. partial",
        "deep_partial" => "Deep partial",
        _ => "Full",
    }
}

fn care_text(level: &str) -> &'static str {
    match level {
        "tertiary_immediate" => "IMMEDIATE tertiary burn care",
        "tertiary" => "Tertiary burn care (after stabilisation)",
        "secondary" => "Secondary-level care",
        "primary" => "Primary-level care",
        _ => "Complete assessment",
    }
}

fn n(x: f64) -> String {
    num(x)
}

#[component]
pub fn BurnsPanel(b: Value, reload: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let last = b.arr("burns").first().cloned();
    let l = last.clone().unwrap_or_default();
    let age0 = l.num("ageYears").or(b["patient"].num("ageYears"));
    let mut injury_at = use_signal(|| to_local_input(l.ostr("injuryAt").as_deref()));
    let mut mechanism = use_signal(|| l.ostr("mechanism").unwrap_or_else(|| "flame".into()));
    let mut age = use_signal(|| age0);
    let mut weight = use_signal(|| l.num("weightKg"));
    let mut method = use_signal(|| l.ostr("method").unwrap_or_else(|| if age0.is_some_and(|a| a < 16.0) { "lund_browder".into() } else { "rule_of_nines".into() }));
    let mut band = use_signal(|| l.ostr("ageBand").unwrap_or_else(|| age0.map(|a| lb_age_band(a).to_string()).unwrap_or_else(|| "adult".into())));
    let mut entries = use_signal(|| {
        l.arr("regions").into_iter().filter_map(|r| serde_json::from_value::<RegionEntry>(r).ok()).map(|r| (r.region_id.clone(), r)).collect::<BTreeMap<_, _>>()
    });
    let mut palms = use_signal(|| serde_json::from_value::<Palms>(l["palms"].clone()).unwrap_or(Palms { count: 0.0, depth: "superficial_partial".into() }));
    let mut flags = use_signal(|| l.arr("flags").iter().filter_map(|f| f.as_str().map(String::from)).filter(|f| BURN_FLAGS.iter().any(|x| x.0 == f)).collect::<Vec<_>>());
    let mut dressing = use_signal(|| if last.is_some() { l.flag("regularDressing") } else { true });
    let mut brush = use_signal(|| "superficial_partial".to_string());
    let act = use_act();
    let can = ctx.has("Med1c:burn.assess") && b["episode"].str_("status") != "departed";

    let regions = if method() == "rule_of_nines" { rule_of_nines() } else { lund_browder_regions(&band()) };
    let region_entries: Vec<RegionEntry> = entries.read().values().filter(|e| regions.iter().any(|r| r.id == e.region_id)).cloned().collect();
    let p = palms();
    let tbsa = compute_tbsa(&TbsaInput {
        method: method(),
        age_band: Some(band()),
        regions: region_entries.clone(),
        palms: if p.count > 0.0 { Some(p.clone()) } else { None },
    });
    let mut all_flags = flags();
    if mechanism() == "chemical" { all_flags.push("chemical".into()); }
    if mechanism() == "electrical" || mechanism() == "lightning" { all_flags.push("electrical".into()); }
    let care = burn_care_level(&CareLevelInput { age_years: age(), tbsa: tbsa.clone(), flags: all_flags, regular_dressing_available: dressing() });
    let ep_id = b["episode"].str_("id");

    let record = move |_| {
        let mut body = json!({ "mechanism": mechanism(), "method": method(), "regions": region_entries.clone(), "flags": flags(), "regularDressing": dressing() });
        if let Some(t) = from_local_input(&injury_at()) { body["injuryAt"] = json!(t); }
        if let Some(a) = age() { body["ageYears"] = json!(a); }
        if let Some(w) = weight() { body["weightKg"] = json!(w); }
        if method() == "lund_browder" { body["ageBand"] = json!(band()); }
        if palms().count > 0.0 { body["palms"] = json!(palms()); }
        let id = ep_id.clone();
        spawn(async move {
            if act.run(Some("Burn assessment recorded"), api::post(&format!("/v1/ed/episodes/{id}/burns"), body)).await.is_some() { reload.call(()); }
        });
    };

    let bd = &tbsa.by_depth;
    rsx! {
        div { class: "two-col wide-left",
            div { class: "card",
                h3 { "Burn assessment" }
                ContentBadge { status: status_of(&b, "calc.burn-tbsa", "1.0.0"), label: "TBSA (Burns STG pp. 23–24)".to_string() }
                div { class: "inline-form",
                    label { "Time of burn " input { r#type: "datetime-local", value: "{injury_at}", oninput: move |e| injury_at.set(e.value()) } }
                    label { "Mechanism " select { value: "{mechanism}", onchange: move |e| mechanism.set(e.value()),
                        for m in ["flame", "scald", "contact", "chemical", "electrical", "lightning", "radiation", "other"] { option { key: "{m}", "{m}" } } } }
                    NumField { label: "Age", unit: "y".to_string(), value: age(), onchange: move |x: Option<f64>| { age.set(x); if let Some(a) = x { band.set(lb_age_band(a).into()); } } }
                    NumField { label: "Weight (pre-dressing)", unit: "kg".to_string(), value: weight(), onchange: move |x| weight.set(x) }
                }
                div { class: "inline-form",
                    div { class: "seg",
                        button { class: if method() == "rule_of_nines" { "on" } else { "" }, onclick: move |_| method.set("rule_of_nines".into()), "Rule of Nines (adult)" }
                        button { class: if method() == "lund_browder" { "on" } else { "" }, onclick: move |_| method.set("lund_browder".into()), "Lund–Browder" }
                    }
                    if method() == "lund_browder" {
                        label { "Age band " select { value: "{band}", onchange: move |e| band.set(e.value()), for x in LB_AGE_BANDS.iter() { option { key: "{x}", "{x}" } } } }
                    }
                    if method() == "rule_of_nines" && age().is_some_and(|a| a < 16.0) { span { class: "badge badge-warn", "Child — Lund–Browder recommended (STG)" } }
                }
                div { class: "seg", aria_label: "Depth to apply when selecting regions",
                    span { class: "small strong", "Paint depth:" }
                    for d in DEPTH_ORDER.iter().copied() {
                        button { key: "{d}", r#type: "button", class: format!("depth-{d} {}", if brush() == d { "on" } else { "" }), onclick: move |_| brush.set(d.into()), {short_depth(d)} }
                    }
                }
                div { class: "region-grid",
                    for r in regions.iter() {
                        {
                            let e = entries.read().get(&r.id).cloned();
                            let (rid1, rid2, rid3) = (r.id.clone(), r.id.clone(), r.id.clone());
                            rsx! {
                                div { key: "{r.id}", class: match &e { Some(x) => format!("region sel depth-{}", x.depth), None => "region".into() },
                                    button { r#type: "button", class: "region-btn", aria_pressed: e.is_some(),
                                        onclick: move |_| { let mut en = entries.write(); if en.remove(&rid1).is_none() { en.insert(rid1.clone(), RegionEntry { region_id: rid1.clone(), fraction: 1.0, depth: brush() }); } },
                                        "{r.label}" span { class: "small", {format!(" {}%", n(r.pct))} }
                                    }
                                    if let Some(x) = &e {
                                        div { class: "region-ctl",
                                            select { aria_label: "{r.label} portion", value: x.fraction.to_string(),
                                                onchange: move |ev| { if let Some(en) = entries.write().get_mut(&rid2) { en.fraction = ev.value().parse().unwrap_or(1.0); } },
                                                for f in [1.0, 0.75, 0.5, 0.25] { option { key: "{f}", value: f.to_string(), {if f == 1.0 { "all".to_string() } else { format!("{}%", f * 100.0) }} } }
                                            }
                                            select { aria_label: "{r.label} depth", value: "{x.depth}",
                                                onchange: move |ev| { if let Some(en) = entries.write().get_mut(&rid3) { en.depth = ev.value(); } },
                                                for d in DEPTH_ORDER.iter() { option { key: "{d}", value: "{d}", {short_depth(d)} } }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "inline-form",
                    NumField { label: "Patchy areas — patient palms (1% each)", value: Some(p.count), onchange: move |x: Option<f64>| palms.write().count = x.unwrap_or(0.0), min: 0.0, max: 100.0 }
                    label { "Palm depth " select { value: "{p.depth}", onchange: move |e| palms.write().depth = e.value(), for d in DEPTH_ORDER.iter() { option { key: "{d}", value: "{d}", {short_depth(d)} } } } }
                    span { class: "small muted", "Use palms only for areas outside the regions ticked above (each area counted once)." }
                }
                fieldset {
                    legend { "Red flags" }
                    div { class: "flag-grid",
                        for (fid, label) in BURN_FLAGS.iter().copied() {
                            label { key: "{fid}", class: "check",
                                input { r#type: "checkbox", checked: flags.read().iter().any(|x| x == fid), onchange: move |e| { let mut f = flags.write(); if e.checked() { f.push(fid.into()) } else { f.retain(|x| x != fid) } } }
                                " {label}"
                            }
                        }
                    }
                    label { class: "check", input { r#type: "checkbox", checked: dressing(), onchange: move |e| dressing.set(e.checked()) } " Regular dressing facility available" }
                }
                if can {
                    div { class: "actions",
                        button { class: "btn btn-primary", disabled: act.busy() || !tbsa.errors.is_empty(), onclick: record, "Record assessment" }
                        ActStatus { act }
                    }
                }
            }
            div {
                div { class: "card tbsa-card care-{care.level}",
                    div { class: "tbsa-big", {n(tbsa.tbsa)} span { "% TBSA" } }
                    div { class: "small",
                        {format!("Superficial partial {}% · Deep partial {}% · Full {}%{}", n(bd.superficial_partial), n(bd.deep_partial), n(bd.full_thickness),
                            if bd.superficial > 0.0 { format!(" · erythema {}% (not counted)", n(bd.superficial)) } else { String::new() })}
                    }
                    for e in tbsa.errors.iter() { p { key: "{e}", class: "alert alert-error", "{e}" } }
                    h4 { {care_text(&care.level)} }
                    p { class: "small", "{care.headline}" }
                    ul { class: "small", for r in care.reasons.iter() { li { key: "{r}", "{r}" } } }
                    ContentBadge { status: status_of(&b, "rule.burn-care-level", "1.0.0"), label: "Care level (STG pp. 19–21, 36)".to_string() }
                    p { class: "small muted", "Live preview — record the assessment to use it for fluid calculation." }
                }
                if !b.arr("burns").is_empty() {
                    div { class: "card", h4 { "Recorded assessments" }
                        for x in b.arr("burns") {
                            div { key: "{x.str_(\"id\")}", class: "hist small",
                                {format!("{} · {} · ", short_time(x.ostr("recordedAt").as_deref()), x.str_("recordedBy"))}
                                strong { {format!("{}%", x.num("tbsa").map(n).unwrap_or_default())} }
                                {format!(" ({}) · {}", x.str_("method").replace('_', " "), care_text(&x.str_("careLevel")))}
                            }
                        }
                    }
                }
            }
        }
        if last.is_some() { FluidPanel { b: b.clone(), reload } }
        DepthReference {}
        ChecklistPanel { b: b.clone(), codes: vec!["checklist.burn-primary".to_string()], reload }
        if last.is_some() { SepsisPanel { b: b.clone(), reload } }
    }
}

#[component]
fn FluidResult(plan: Value) -> Element {
    let r = &plan["result"];
    let i = &plan["inputs"];
    let f = |k: &str| r.num(k).map(n);
    let urine = r.arr("urineTargetMlPerHour");
    let (u0, u1) = (urine.first().and_then(|x| x.as_f64()).unwrap_or(0.0), urine.get(1).and_then(|x| x.as_f64()).unwrap_or(0.0));
    let s24 = &r["second24"];
    rsx! {
        div { class: "fluid-result",
            div { class: "fr-grid",
                div { span { "RL first 24 h" } strong { {format!("{} mL", f("rl24").unwrap_or_default())} }
                    small { {format!("{} mL × {} kg × {}%", f("mlPerKgPerPct").unwrap_or_default(), i.num("weightKg").map(n).unwrap_or_default(), f("tbsaUsed").unwrap_or_default())} } }
                div { span { "First 8 h (from burn)" } strong { {format!("{} mL", f("firstHalf").unwrap_or_default())} }
                    small { {match f("remainingFirstHalf") { Some(x) => format!("{x} mL still due ({} mL given)", i.num("priorResuscitationMl").map(n).unwrap_or_default()), None => "—".into() }} } }
                div { span { "Rate now → hour 8" } strong { {f("rateFirstWindow").map(|x| format!("{x} mL/h")).unwrap_or_else(|| "—".into())} }
                    small { {f("hoursSinceBurn").map(|h| format!("{h} h since burn")).unwrap_or_else(|| "time of burn unknown".into())} } }
                div { span { "Hours 8–24" } strong { {f("rateSecondWindow").map(|x| format!("{x} mL/h")).unwrap_or_else(|| "—".into())} } small { {format!("{} mL", f("secondHalf").unwrap_or_default())} } }
                div { span { "Maintenance" } strong { {f("maintenance24").map(|x| format!("{x} mL/day")).unwrap_or_else(|| "—".into())} } small { {r.ostr("maintenanceLabel").unwrap_or_else(|| "not part of this formula".into())} } }
                div { span { "Urine target" } strong { {if u0 == u1 { format!("{} mL/h", n(u0)) } else { format!("{}–{} mL/h", n(u0), n(u1)) }} } small { "titrate hourly" } }
            }
            p { class: "small",
                strong { if r.flag("indicated") { "IV resuscitation indicated." } else { "Formula threshold not met." } }
                {format!(" {}. Second 24 h: {} {}", r.str_("indicationText"), s24.num("rl").map(|x| format!("RL {} mL", n(x))).unwrap_or_default(), s24.str_("maintenance"))}
            }
            ul { class: "warn-list", for w in r.arr("warnings") { li { key: "{w}", {w.as_str().unwrap_or("").to_string()} } } }
            p { class: "small muted", {format!("{}@{} · calculated {} by {}", plan.str_("protocolCode"), plan.str_("protocolVersion"), fmt_time(i.ostr("calculatedAt").as_deref()), plan.str_("createdBy"))} }
        }
    }
}

#[component]
fn FluidPanel(b: Value, reload: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let last = b.arr("burns").first().cloned().unwrap_or_default();
    let mut population = use_signal(String::new);
    let mut protocol = use_signal(String::new);
    let mut maint = use_signal(String::new);
    let mut weight = use_signal(|| last.num("weightKg"));
    let mut auth_note = use_signal(String::new);
    let mut fl_kind = use_signal(|| "resuscitation".to_string());
    let mut fl_fluid = use_signal(|| "Ringer lactate".to_string());
    let mut fl_vol = use_signal(|| None::<f64>);
    let mut fl_start = use_signal(|| to_local_input(Some(&chrono::Utc::now().to_rfc3339())));
    let calc = use_act();
    let auth = use_act();
    let give = use_act();
    let plans = b.arr("fluidPlans");
    let current = plans.iter().find(|p| p.str_("status") == "estimate" && p.str_("assessmentId") == last.str_("id")).cloned();
    let order = plans.iter().find(|p| p.str_("status") == "authorized").cloned();
    let protos: Vec<&FluidProtocol> = FLUID_PROTOCOLS.iter().filter(|p| !population.read().is_empty() && (p.population == population() || p.population == "both")).collect();
    let fluids = b.arr("fluids");
    let given_total: f64 = fluids.iter().filter(|f| f["voidedAt"].is_null()).filter_map(|f| f.num("volumeMl")).sum();
    let open = b["episode"].str_("status") != "departed";
    let ep_id = b["episode"].str_("id");
    let (e1, e2) = (ep_id.clone(), ep_id.clone());
    let aid = last.str_("id");
    let current_status = current.as_ref().and_then(|c| status_of(&b, &c.str_("protocolCode"), &c.str_("protocolVersion")));
    let approved = current_status.as_deref() == Some("approved");
    rsx! {
        div { class: "card",
            h3 { "Fluid resuscitation" }
            p { class: "small muted", "Three separate records: " strong { "estimate" } " (calculation) → " strong { "order" } " (doctor authorizes an approved protocol) → " strong { "administration" } " (what was actually given). Response is judged on hourly urine output." }
            if let Some(o) = order.clone() {
                div { class: "order-box",
                    h4 { {format!("✔ Authorized order — {}, {}{}", o.str_("authorizedBy"), fmt_time(o.ostr("authorizedAt").as_deref()), o.ostr("authorizationNote").map(|x| format!(" · “{x}”")).unwrap_or_default())} }
                    FluidResult { plan: o }
                }
            }
            if open && ctx.has("Med1c:burn.assess") {
                div { class: "inline-form",
                    div { class: "seg", aria_label: "Population",
                        span { class: "small strong", "Population (explicit):" }
                        button { class: if population() == "adult" { "on" } else { "" }, onclick: move |_| { population.set("adult".into()); protocol.set(String::new()); }, "Adult" }
                        button { class: if population() == "paediatric" { "on" } else { "" }, onclick: move |_| { population.set("paediatric".into()); protocol.set(String::new()); }, "Paediatric" }
                    }
                    label { "Protocol " select { value: "{protocol}", disabled: population.read().is_empty(), onchange: move |e| protocol.set(e.value()),
                        option { value: "", "choose…" }
                        for p in protos.iter() {
                            option { key: "{p.code}", value: "{p.code}", {format!("{} — {}", p.label, if status_of(&b, p.code, p.version).as_deref() == Some("approved") { "approved" } else { "pending approval" })} }
                        }
                    } }
                    if protocol() == MODIFIED_BROOKE {
                        label { "DNS maintenance " select { value: "{maint}", onchange: move |e| maint.set(e.value()),
                            option { value: "", "choose…" } option { value: "dns_2500_per_day", "2500 mL/day (STG text)" } option { value: "dns_50_per_kg_day", "50 mL/kg/day (STG table)" } } }
                    }
                    NumField { label: "Weight", unit: "kg".to_string(), value: weight(), onchange: move |x| weight.set(x) }
                    button { class: "btn btn-primary", disabled: calc.busy() || protocol.read().is_empty() || population.read().is_empty(),
                        onclick: move |_| {
                            let mut body = json!({ "assessmentId": aid, "protocol": protocol(), "population": population() });
                            if let Some(w) = weight() { body["weightKg"] = json!(w); }
                            if !maint.read().is_empty() { body["adultMaintenance"] = json!(maint()); }
                            let id = e1.clone();
                            spawn(async move { if calc.run(Some("Estimate calculated"), api::post(&format!("/v1/ed/episodes/{id}/burns/fluid-estimate"), body)).await.is_some() { reload.call(()); } });
                        },
                        "Calculate estimate"
                    }
                    ActStatus { act: calc }
                }
            }
            if let Some(c) = current.clone() {
                div { class: "estimate-box",
                    h4 { "Current estimate (not an order)" }
                    ContentBadge { status: current_status.clone(), label: c.str_("protocolCode") }
                    FluidResult { plan: c.clone() }
                    if ctx.has("Med1c:fluid.authorize") && open {
                        div { class: "inline-form",
                            label { class: "grow", {format!("Authorization note {} ", if c["result"].flag("indicated") { "(optional)" } else { "(required — threshold not met)" })}
                                input { value: "{auth_note}", oninput: move |e| auth_note.set(e.value()) } }
                            button { class: "btn btn-primary", disabled: auth.busy() || !approved, onclick: move |_| {
                                let pid = c.str_("id");
                                let body = if auth_note.read().trim().is_empty() { json!({}) } else { json!({ "note": auth_note() }) };
                                spawn(async move { if auth.run(Some("Fluid order authorized"), api::post(&format!("/v1/burns/fluid-plans/{pid}/authorize"), body)).await.is_some() { auth_note.set(String::new()); reload.call(()); } });
                            }, "Authorize as order" }
                            ActStatus { act: auth }
                            if !approved { span { class: "small text-danger", "Blocked: protocol not yet approved by clinical governance (Edu3d)." } }
                        }
                    }
                }
            }
            h4 { {format!("Fluid administration (total recorded {} mL)", n(given_total))} }
            if open && ctx.has("Med1c:fluid.record") {
                div { class: "inline-form",
                    label { "Type " select { value: "{fl_kind}", onchange: move |e| fl_kind.set(e.value()), for k in ["resuscitation", "maintenance", "bolus", "other"] { option { key: "{k}", "{k}" } } } }
                    label { "Fluid " input { value: "{fl_fluid}", oninput: move |e| fl_fluid.set(e.value()) } }
                    NumField { label: "Volume", unit: "mL".to_string(), value: fl_vol(), onchange: move |x| fl_vol.set(x) }
                    label { "Started " input { r#type: "datetime-local", value: "{fl_start}", oninput: move |e| fl_start.set(e.value()) } }
                    button { class: "btn", disabled: give.busy() || fl_vol().is_none(), onclick: move |_| {
                        let Some(started) = from_local_input(&fl_start()) else { give.fail("Enter a valid start time"); return };
                        let body = json!({ "kind": fl_kind(), "fluid": fl_fluid(), "volumeMl": fl_vol().unwrap_or(0.0).round() as i64, "startedAt": started });
                        let id = e2.clone();
                        spawn(async move { if give.run(Some("Recorded"), api::post(&format!("/v1/ed/episodes/{id}/fluids"), body)).await.is_some() { fl_vol.set(None); reload.call(()); } });
                    }, "Record given" }
                    ActStatus { act: give }
                }
            }
            table { class: "table dense", tbody {
                for f in fluids.iter() {
                    {
                        let fid = f.str_("id");
                        let voided = !f["voidedAt"].is_null();
                        let fid2 = fid.clone();
                        rsx! {
                            tr { key: "{fid}", class: if voided { "row-dim" } else { "" },
                                td { {short_time(f.ostr("startedAt").as_deref())} } td { {f.str_("kind")} } td { {f.str_("fluid")} }
                                td { {format!("{} mL", f.num("volumeMl").map(n).unwrap_or_default())} } td { class: "small", {f.str_("recordedBy")} }
                                td {
                                    if voided { span { class: "small", {format!("voided: {}", f.str_("voidReason"))} } }
                                    else if open && ctx.has("Med1c:fluid.record") {
                                        ReasonButton { label: "Void", placeholder: "Reason for voiding (min 5 characters)", onsubmit: move |reason: String| {
                                            let id = fid2.clone();
                                            spawn(async move { if give.run(Some("Voided"), api::post(&format!("/v1/fluids/{id}/void"), json!({ "reason": reason }))).await.is_some() { reload.call(()); } });
                                        } }
                                    }
                                }
                            }
                        }
                    }
                }
            } }
        }
    }
}

#[component]
fn SepsisPanel(b: Value, reload: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut sel = use_signal(Vec::<String>::new);
    let act = use_act();
    let last = b.arr("sepsis").first().cloned();
    let ep_id = b["episode"].str_("id");
    rsx! {
        div { class: "card",
            h3 { "Burn sepsis screen "
                if let Some(l) = &last {
                    span { class: if l.flag("suspected") { "badge badge-bad" } else { "badge" },
                        {format!("{} · {}", if l.flag("suspected") { "SEPSIS SUSPECTED".to_string() } else { format!("{}/6", l.int("counted")) }, short_time(l.ostr("recordedAt").as_deref()))} }
                }
            }
            ContentBadge { status: status_of(&b, "screen.burn-sepsis", "1.0.0"), label: "Burns STG pp. 45–46 (≥3 criteria)".to_string() }
            div { class: "flag-grid",
                for (cid, label) in BURN_SEPSIS_CRITERIA.iter().copied() {
                    label { key: "{cid}", class: "check",
                        input { r#type: "checkbox", checked: sel.read().iter().any(|x| x == cid), onchange: move |e| { let mut s = sel.write(); if e.checked() { s.push(cid.into()) } else { s.retain(|x| x != cid) } } }
                        " {label}"
                    }
                }
            }
            if ctx.has("Med1c:burn.assess") && b["episode"].str_("status") != "departed" {
                div { class: "actions",
                    button { class: "btn", disabled: act.busy(), onclick: move |_| { let id = ep_id.clone(); spawn(async move {
                        if act.run(Some("Screen recorded"), api::post(&format!("/v1/ed/episodes/{id}/burns/sepsis"), json!({ "criteria": sel() }))).await.is_some() { reload.call(()); }
                    }); }, "Record screen" }
                    ActStatus { act }
                }
            }
            if let Some(l) = &last { if !l.arr("notes").is_empty() { p { class: "small muted", {l.arr("notes").iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("; ")} } } }
            p { class: "small muted", "If suspected: cultures, source identification, empirical broad-spectrum antibiotics per local antibiogram, review at 48–72 h. No routine systemic prophylaxis for uninfected acute burns." }
        }
    }
}

#[component]
fn DepthReference() -> Element {
    let label = |id: &str| DEPTHS.iter().find(|d| d.0 == id).map(|d| d.1).unwrap_or("");
    rsx! {
        details { class: "card",
            summary { strong { "Depth reference (Burns STG Table 1)" } }
            table { class: "table dense",
                thead { tr { th { "Depth" } th { "Appearance" } th { "Sensation" } th { "Healing" } } }
                tbody {
                    tr { td { {label("superficial")} } td { "Red, blanching, dry, no blisters" } td { "Very tender" } td { "3–5 days, no scar" } }
                    tr { td { {label("superficial_partial")} } td { "Pink/red, moist, blisters, blanching" } td { "Tender" } td { "2–3 weeks, minimal scar" } }
                    tr { td { {label("deep_partial")} } td { "Waxy, mottled white–pink, sluggish blanching" } td { "Reduced" } td { "4–8 weeks, scarring; often grafting" } }
                    tr { td { {label("full_thickness")} } td { "Dry, leathery, white/brown/charred, thrombosed veins" } td { "Painless" } td { "Excision & grafting" } }
                }
            }
        }
    }
}
