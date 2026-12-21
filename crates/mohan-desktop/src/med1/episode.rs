//! ED episode workspace: triage, ABCDE, trauma & MTP, burns, code, flow & disposition.
use crate::api::{self, J, fmt_time, from_local_input, human, short_time, to_local_input};
use crate::app::{Ctx, Route};
use crate::med1::arrival::{ArrivalSummary, GENERAL_FLAGS, care_steps};
use crate::med1::burns::BurnsPanel;
use crate::placement::{SendTo, unit_name};
use crate::med1::common::*;
use dioxus::prelude::*;
use mohan_core::clinical::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Triage,
    Abcde,
    Trauma,
    Burns,
    Code,
    Flow,
}

#[component]
pub fn EpisodeView(id: String) -> Element {
    let ctx = use_context::<Ctx>();
    let id_sig = use_signal(|| id.clone());
    let mut bundle = use_signal(|| None::<Value>);
    let mut err = use_signal(|| None::<String>);
    let mut tab = use_signal(|| None::<Tab>);
    let load = move || {
        spawn(async move {
            match api::get(&format!("/v1/ed/episodes/{}", id_sig())).await {
                Ok(b) => {
                    if tab.read().is_none() {
                        let e = &b["episode"];
                        let p = e.str_("presentation");
                        tab.set(Some(match p.as_str() {
                            "burn" => Tab::Burns,
                            "cardiac_arrest" => Tab::Code,
                            _ if !e["triageCategory"].is_null() => if p == "trauma" { Tab::Trauma } else { Tab::Abcde },
                            _ => Tab::Triage,
                        }));
                    }
                    bundle.set(Some(b));
                    err.set(None);
                }
                Err(e) => err.set(Some(e.message)),
            }
        });
    };
    use_hook(move || load());

    if let Some(e) = err() {
        return rsx! { div { class: "card alert alert-error", "{e}" } };
    }
    let Some(b) = bundle() else { return rsx! { p { class: "muted", "Loading…" } } };
    let closed = b["episode"].str_("status") == "departed";
    let cur = tab().unwrap_or(Tab::Triage);
    let tabs = [(Tab::Triage, "Triage"), (Tab::Abcde, "ABCDE"), (Tab::Trauma, "Trauma"), (Tab::Burns, "Burns"), (Tab::Code, "Code"), (Tab::Flow, "Disposition")];
    let reload = move |_| load();
    rsx! {
        section {
            button { class: "link small", onclick: move |_| ctx.go(Route::Sub("Med1a".into())), "← Board" }
            PatientBanner { b: b.clone() }
            ArrivalSummary { episode_id: Some(b["episode"].str_("id")) }
            if !closed { NextSteps { b: b.clone(), ontab: move |t: &'static str| tab.set(Some(tab_of(t))), reload } }
            if closed { p { class: "alert alert-info", {format!("Episode ended {} — read-only.", fmt_time(b["episode"].ostr("departedAt").as_deref()))} } }
            div { class: "tabs", role: "tablist",
                for (t, label) in tabs {
                    button { key: "{label}", role: "tab", aria_selected: cur == t, class: if cur == t { "on" } else { "" }, onclick: move |_| tab.set(Some(t)), "{label}" }
                }
            }
            match cur {
                Tab::Triage => rsx! { TriagePanel { b: b.clone(), reload } },
                Tab::Abcde => rsx! { ChecklistPanel { b: b.clone(), codes: vec!["checklist.abcde-ed".to_string()], reload } },
                Tab::Trauma => rsx! { TraumaPanel { b: b.clone(), reload } },
                Tab::Burns => rsx! { BurnsPanel { b: b.clone(), reload } },
                Tab::Code => rsx! { CodePanel { b: b.clone(), reload } },
                Tab::Flow => rsx! { FlowPanel { b: b.clone(), reload } },
            }
        }
    }
}

fn tab_of(name: &str) -> Tab {
    match name {
        "abcde" => Tab::Abcde,
        "trauma" => Tab::Trauma,
        "burns" => Tab::Burns,
        "code" => Tab::Code,
        "flow" => Tab::Flow,
        _ => Tab::Triage,
    }
}

// ---------------- Care pathway ----------------
/// The pathway strip: what is done, what is next, and a one-click "take this patient" for doctors.
#[component]
fn NextSteps(b: Value, ontab: EventHandler<&'static str>, reload: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let act = use_act();
    let steps = care_steps(&b);
    let visit = b["visit"].as_object().filter(|v| v.get("status").and_then(|s| s.as_str()) == Some("active"))
        .map(|v| (v["id"].as_str().unwrap_or("").to_string(), v["version"].as_i64().unwrap_or(0), v["unitCode"].as_str().unwrap_or("").to_string()));
    let next = steps.iter().position(|s| !s.done);
    let e = b["episode"].clone();
    let me_id = ctx.me.read().as_ref().map(|m| m["user"].str_("id")).unwrap_or_default();
    let status = e.str_("status");
    let untreated = status == "waiting" || status == "triaged";
    let mine = e.ostr("assignedDoctorId").as_deref() == Some(me_id.as_str());
    // Treatment can start in the same click once the patient is triaged (or is a cardiac arrest).
    let can_start = untreated && (!e["triageCategory"].is_null() || e.str_("presentation") == "cardiac_arrest");
    let can_take = ctx.has("Med1a:disposition.record") && ctx.has("Med1a:episode.update") && !me_id.is_empty() && (!mine || can_start)
        && status != "disposition_decided";
    let (id, version) = (e.str_("id"), e.int("version"));
    let take = move |_| {
        let mut body = json!({ "expectedVersion": version });
        if !mine {
            body["assignedDoctorId"] = json!(me_id.clone());
        }
        if can_start {
            body["toTreatment"] = json!(true);
        }
        let id = id.clone();
        spawn(async move {
            let msg = if can_start { "Treating" } else { "Taken" };
            if act.run(Some(msg), api::post(&format!("/v1/ed/episodes/{id}/move"), body)).await.is_some() {
                reload.call(());
            }
        });
    };
    rsx! {
        div { class: "pathway", aria_label: "Care pathway",
            for (i, s) in steps.iter().enumerate() {
                {
                    let tab = s.tab;
                    let cls = if s.done { "path-step done" } else if Some(i) == next { "path-step next" } else { "path-step" };
                    rsx! {
                        button { key: "{i}", class: cls, title: if s.done { "Done" } else { "Open" }, onclick: move |_| ontab.call(tab),
                            span { class: "path-mark", aria_hidden: "true", if s.done { "✓" } else { {(i + 1).to_string()} } }
                            
                            "{s.label}"
                        }
                    }
                }
            }
            if let Some((vid, vv, vu)) = visit.clone() {
                span { class: "path-section", title: "Section the patient is in", {unit_name(&ctx, &vu)} }
                if ctx.has(&format!("{vu}:queue.work")) {
                    SendTo { visit_id: vid, version: vv, current: vu, ondone: move |to: String| {
                        if to.starts_with("Med1") { reload.call(()) } else { ctx.go(Route::Sub(to)) }
                    } }
                }
            }
            if can_take {
                button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: take,
                    if can_start { if mine { "Treat" } else { "Take & Treat" } } else { "Take" } }
            }
            ActStatus { act }
        }
    }
}

// ---------------- Triage ----------------
#[component]
fn TriagePanel(b: Value, reload: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let ep = b["episode"].clone();
    let presentation = if ["trauma", "burn"].contains(&ep.str_("presentation").as_str()) { "trauma" } else { "medical" };
    let mut spo2 = use_signal(|| None::<f64>);
    let mut sbp = use_signal(|| None::<f64>);
    let mut hr = use_signal(|| None::<f64>);
    let mut rr = use_signal(|| None::<f64>);
    let mut gcs_v = use_signal(|| None::<f64>);
    let mut temp = use_signal(|| None::<f64>);
    let mut flags = use_signal(Vec::<String>::new);
    let mut obs = use_signal(|| None::<bool>);
    let mut final_cat = use_signal(|| None::<String>);
    let mut reason = use_signal(String::new);
    let act = use_act();
    let can = ctx.has("Med1a:triage.record") && ep.str_("status") != "departed";
    let age = b["patient"].num("ageYears");

    // Live suggestion, computed locally with the same rules the server re-applies.
    let preview = suggest_triage(&TriageInput {
        presentation: presentation.into(),
        age_years: age,
        vitals: TriageVitals { spo2: spo2(), sbp: sbp(), hr: hr(), rr: rr(), gcs: gcs_v() },
        red_flags: flags(),
        needs_observation: obs(),
    });
    let sug = preview.suggested.clone();
    let mut last_sug = use_signal(|| None::<String>);
    if *last_sug.peek() != sug {
        last_sug.set(sug.clone());
        if sug.is_some() {
            final_cat.set(sug.clone());
        }
    }
    let overriding = matches!((&sug, final_cat()), (Some(s), Some(f)) if *s != f);

    let ep_id = ep.str_("id");
    let submit = move |_| {
        let Some(fc) = final_cat() else { return };
        let mut vitals = serde_json::Map::new();
        for (k, v) in [("spo2", spo2()), ("sbp", sbp()), ("hr", hr()), ("rr", rr()), ("gcs", gcs_v()), ("temp", temp())] {
            if let Some(x) = v {
                vitals.insert(k.into(), json!(x));
            }
        }
        let mut body = json!({ "vitals": vitals, "redFlags": flags(), "needsObservation": obs(), "finalCategory": fc });
        let r = reason.read().trim().to_string();
        if !r.is_empty() {
            body["overrideReason"] = json!(r);
        }
        let id = ep_id.clone();
        spawn(async move {
            let msg = format!("Triage {fc} recorded");
            if act.run(Some(&msg), api::post(&format!("/v1/ed/episodes/{id}/triage"), body)).await.is_some() {
                reason.set(String::new());
                reload.call(());
            }
        });
    };

    let flag_list: Vec<(&str, &str)> = TRAUMA_RED_FLAGS.iter().copied().filter(|(id, _)| presentation == "trauma" || GENERAL_FLAGS.contains(id)).collect();
    let fc = final_cat();
    rsx! {
        div { class: "two-col wide-left",
            div { class: "card",
                h3 { "Triage" }
                ContentBadge { status: status_of(&b, "triage.ed-instability", "1.0.0"), label: "ED triage (STG Trauma pp. 6–7). Target: RED immediate · YELLOW within 30 min · GREEN within 60 min. Triage and stabilisation never wait for payment".to_string() }
                if can {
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
                    if presentation == "trauma" {
                        div { class: "seg", role: "radiogroup", aria_label: "Needs investigation or observation",
                            span { class: "small strong", title: "Stable ABCD — does the patient need investigation or observation?", "Observation?" }
                            for (val, l) in [(Some(true), "Yes"), (Some(false), "No"), (None, "Unsure")] {
                                button { key: "{l}", r#type: "button", class: if obs() == val { "on" } else { "" }, onclick: move |_| obs.set(val), "{l}" }
                            }
                        }
                    }
                    div { class: format!("suggest suggest-{}", sug.clone().unwrap_or_else(|| "none".into()).to_lowercase()),
                        div { strong { "Suggested: " }
                            if let Some(s) = sug.clone() { TriagePill { cat: Some(s) } } else {
                                em { title: if preview.status == "incomplete" { "Incomplete — assessor decides" } else { "Clinical assessment required" }, "You decide" }
                            }
                        }
                        ul { for r in preview.reasons.iter() { li { key: "{r}", "{r}" } } }
                        if !preview.missing.is_empty() { p { class: "small", title: "Missing observations are not assumed normal", strong { "Missing: " } {preview.missing.join(", ")} } }
                    }
                    div { class: "seg", role: "radiogroup", aria_label: "Final triage category",
                        span { class: "small strong", "Final:" }
                        for c in ["RED", "YELLOW", "GREEN"] {
                            button { key: "{c}", r#type: "button", class: format!("tri-btn tri-{} {}", c.to_lowercase(), if fc.as_deref() == Some(c) { "on" } else { "" }),
                                onclick: move |_| final_cat.set(Some(c.to_string())), "{c}" }
                        }
                    }
                    if overriding || (sug.is_none() && fc.is_some()) {
                        label { class: "grow",
                            {if overriding { format!("Reason for {} (required)", fc.clone().unwrap_or_default()) } else { "Reason".to_string() }}
                            input { value: "{reason}", oninput: move |e| reason.set(e.value()) }
                        }
                    }
                    div { class: "actions",
                        button { class: "btn btn-primary", disabled: act.busy() || fc.is_none() || (overriding && reason.read().trim().chars().count() < 5), onclick: submit, "Save" }
                        ActStatus { act }
                    }
                } else {
                    p { class: "muted", if ep.str_("status") == "departed" { "Closed" } else { "View only" } }
                }
            }
            div { class: "card",
                h3 { "History" }
                if b.arr("triage").is_empty() { p { class: "muted", "None" } }
                for t in b.arr("triage") {
                    {
                        let vit = t["inputs"]["vitals"].as_object().map(|o| o.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(" · ")).filter(|s| !s.is_empty()).unwrap_or_else(|| "no vitals".into());
                        rsx! {
                            div { key: "{t.str_(\"id\")}", class: "hist",
                                div { TriagePill { cat: t.ostr("finalCategory") } " " span { class: "small", {format!("{} · {}", short_time(t.ostr("observedAt").as_deref()), t.str_("assessedBy"))} } }
                                div { class: "small",
                                    {format!("Suggested {}", t.ostr("suggested").unwrap_or_else(|| "—".into()))}
                                    if let Some(o) = t.ostr("overrideReason") { " · " strong { "Reason:" } " {o}" }
                                }
                                div { class: "small muted", "{vit}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------------- Checklists ----------------
#[component]
pub fn ChecklistPanel(b: Value, codes: Vec<String>, reload: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let act = use_act();
    let closed = b["episode"].str_("status") == "departed";
    let state: std::collections::HashMap<String, Value> =
        b.arr("checklist").into_iter().map(|c| (format!("{}:{}", c.str_("checklistCode"), c.str_("itemId")), c)).collect();
    let ep_id = b["episode"].str_("id");
    rsx! {
        for code in codes.iter() {
            {
                let Some(def) = find_checklist(code) else { return rsx! {} };
                let perm = match def.owner_code { "Med1b" => "Med1b:trauma.record", "Med1c" => "Med1c:burn.assess", _ => "Med1a:episode.update" };
                let can = ctx.has(perm) && !closed;
                rsx! {
                    div { key: "{code}", class: "card",
                        div { class: "card-head", h3 { "{def.title}" } ActStatus { act } }
                        ContentBadge { status: status_of(&b, code, def.version), label: None }
                        div { class: "checklist-grid",
                            for s in def.sections.iter() {
                                div { key: "{s.id}", class: "ck-section",
                                    h4 { "{s.title}" }
                                    for i in s.items.iter() {
                                        {
                                            let cur = state.get(&format!("{code}:{}", i.id)).cloned();
                                            let cur_state = cur.as_ref().map(|c| c.str_("state"));
                                            rsx! {
                                                div { key: "{i.id}", class: format!("ck-item ck-{}", cur_state.clone().unwrap_or_else(|| "none".into())),
                                                    div { "{i.text}"
                                                        if let Some(c) = &cur { div { class: "small muted", {format!("{} · {} · {}", human(&c.str_("state")), c.str_("recordedBy"), short_time(c.ostr("recordedAt").as_deref()))} } }
                                                    }
                                                    if can {
                                                        div { class: "ck-actions",
                                                            for (st, label) in [("done", "✓ Done"), ("not_applicable", "N/A"), ("not_done", "✕ No")] {
                                                                {
                                                                    let (eid, cc, item) = (ep_id.clone(), def.code, i.id);
                                                                    let on = cur_state.as_deref() == Some(st);
                                                                    rsx! {
                                                                        button { key: "{st}", class: if on { "btn btn-sm btn-primary" } else { "btn btn-sm" }, aria_pressed: on,
                                                                            onclick: move |_| { let eid = eid.clone(); spawn(async move {
                                                                                let body = json!({ "checklistCode": cc, "itemId": item, "state": st });
                                                                                if act.run(None, api::post(&format!("/v1/ed/episodes/{eid}/checklist"), body)).await.is_some() { reload.call(()); }
                                                                            }); },
                                                                            "{label}"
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
            }
        }
    }
}

// ---------------- Trauma ----------------
fn gcs_part(s: &str) -> Option<GcsComponent> {
    if s == "NT" { Some(GcsComponent::Nt) } else { s.parse().ok().map(GcsComponent::Score) }
}
fn gcs_json(s: &str) -> Value {
    if s == "NT" { json!("NT") } else { json!(s.parse::<i64>().unwrap_or(0)) }
}

#[component]
fn TraumaPanel(b: Value, reload: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let ep = b["episode"].clone();
    let last = b.arr("trauma").first().cloned();
    let l = last.clone().unwrap_or_default();
    // Entered once at arrival: the reason for coming is the mechanism, and the triage pulse feeds the shock class.
    let from_arrival = last.is_none() && ep.str_("presentation") == "trauma";
    let arrival_hr = b.arr("triage").first().and_then(|t| t["inputs"]["vitals"].num("hr"));
    let mut mechanism = use_signal(|| if from_arrival { ep.str_("complaint") } else { l.str_("mechanism") });
    let mut injury_at = use_signal(|| to_local_input(l.ostr("injuryAt").as_deref()));
    let mut place = use_signal(|| l.str_("injuryPlace"));
    let mut occupational = use_signal(|| l.flag("occupational"));
    let mut e = use_signal(|| l.str_("gcsE"));
    let mut v = use_signal(|| l.str_("gcsV"));
    let mut m = use_signal(|| l.str_("gcsM"));
    let mut under4 = use_signal(|| false);
    let mut loss = use_signal(|| None::<f64>);
    let mut bd = use_signal(|| None::<f64>);
    let mut hrv = use_signal(|| arrival_hr);
    let mut response = use_signal(String::new);
    let mut pathways = use_signal(|| l.arr("pathways").iter().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>());
    let mut notes = use_signal(String::new);
    let act = use_act();
    let mtp_act = use_act();
    let mut mtp_reason = use_signal(String::new);
    let open = ep.str_("status") != "departed";
    let can = ctx.has("Med1b:trauma.record") && open;
    let gcs_complete = !e.read().is_empty() && !v.read().is_empty() && !m.read().is_empty();
    let gc = if gcs_complete {
        match (gcs_part(&e()), gcs_part(&v()), gcs_part(&m())) {
            (Some(a), Some(b2), Some(c)) => gcs(&GcsInput { e: a, v: b2, m: c, child_under4: under4() }).ok(),
            _ => None,
        }
    } else {
        None
    };
    let sh = shock_class(&ShockInput { estimated_loss_pct: loss(), base_deficit: bd(), hr: hrv() });
    let active_mtp = b.arr("mtp").into_iter().find(|x| x["deactivatedAt"].is_null());
    let verbal = if under4() { GCS_VERBAL_UNDER4 } else { GCS_VERBAL };
    let ep_id = ep.str_("id");
    let (id1, id2, id3) = (ep_id.clone(), ep_id.clone(), ep_id.clone());

    let submit = move |_| {
        let mut body = json!({
            "mechanism": mechanism(), "occupational": occupational(), "pathways": pathways(),
            "gcs": { "e": gcs_json(&e()), "v": gcs_json(&v()), "m": gcs_json(&m()), "childUnder4": under4() },
            "shock": { "estimatedLossPct": loss(), "baseDeficit": bd(), "hr": hrv() },
        });
        if let Some(t) = from_local_input(&injury_at()) { body["injuryAt"] = json!(t); }
        if !place.read().trim().is_empty() { body["injuryPlace"] = json!(place()); }
        if !response.read().is_empty() { body["response"] = json!(response()); }
        if !notes.read().trim().is_empty() { body["notes"] = json!(notes()); }
        let id = id1.clone();
        spawn(async move {
            if act.run(Some("Trauma assessment recorded"), api::post(&format!("/v1/ed/episodes/{id}/trauma"), body)).await.is_some() { reload.call(()); }
        });
    };
    let resp = RESUSCITATION_RESPONSE.iter().find(|r| r.0 == response());
    let shown_pathways: Vec<_> = if pathways.read().is_empty() { INJURY_PATHWAYS.iter().take(2).collect() } else { INJURY_PATHWAYS.iter().filter(|p| pathways.read().iter().any(|x| x == p.id)).collect() };

    rsx! {
        div { class: if active_mtp.is_some() { "card mtp-card mtp-on" } else { "card mtp-card" },
            div { class: "card-head",
                h3 { "MTP "
                    if let Some(a) = &active_mtp { span { class: "badge badge-bad blink", {format!("ACTIVE since {}", short_time(a.ostr("activatedAt").as_deref()))} } } else { span { class: "badge", "Off" } }
                    " " Info { text: "Massive transfusion protocol. STG: initiate for class III/IV shock; if crossmatched blood unavailable, O-neg PRBCs for females of reproductive age, O-pos for others, AB plasma. ATLS 11: balanced 1:1:1 transfusion, minimise crystalloid. Activation creates the request; it does not mean blood has been issued.".to_string() }
                }
                ActStatus { act: mtp_act }
            }
            if ctx.has("Med1b:mtp.activate") && open {
                div { class: "inline-form",
                    label { class: "grow", "Reason "
                        input { value: "{mtp_reason}", placeholder: if active_mtp.is_some() { "e.g. haemorrhage controlled" } else { "e.g. class III shock, transient responder" }, oninput: move |x| mtp_reason.set(x.value()) } }
                    if active_mtp.is_some() {
                        button { class: "btn", disabled: mtp_reason.read().trim().chars().count() < 5, onclick: move |_| { let id = id2.clone(); spawn(async move {
                            if mtp_act.run(Some("MTP deactivated"), api::post(&format!("/v1/ed/episodes/{id}/mtp/deactivate"), json!({ "reason": mtp_reason() }))).await.is_some() { mtp_reason.set(String::new()); reload.call(()); }
                        }); }, "Deactivate MTP" }
                    } else {
                        ConfirmButton { label: "ACTIVATE MTP", class: "btn btn-danger", disabled: mtp_reason.read().trim().chars().count() < 5,
                            question: "Activate the MASSIVE TRANSFUSION PROTOCOL? The blood bank (Med4c) receives an emergency task immediately.",
                            onconfirm: move |_| { let id = id3.clone(); spawn(async move {
                                if mtp_act.run(Some("MTP activated — blood bank notified"), api::post(&format!("/v1/ed/episodes/{id}/mtp/activate"), json!({ "reason": mtp_reason() }))).await.is_some() { mtp_reason.set(String::new()); reload.call(()); }
                            }); } }
                    }
                }
            } else { p { class: "small muted", title: "MTP activation requires doctor privileges", "Doctor only" } }
        }
        div { class: "two-col wide-left",
            div { class: "card",
                div { class: "card-head",
                    h3 { "Assessment" }
                    ContentBadge { status: status_of(&b, "calc.hemorrhagic-shock-class", "1.0.0"), label: "Shock class / GCS (STG Trauma pp. 22–24, 34)".to_string() }
                }
                if can && (from_arrival || arrival_hr.is_some()) {
                    p { class: "small muted", title: "Mechanism and pulse are carried over from arrival — correct them if they have changed", "From arrival" }
                }
                if can {
                    div { class: "inline-form",
                        label { class: "grow", "Mechanism " input { value: "{mechanism}", placeholder: "e.g. RTA — two-wheeler vs truck", oninput: move |x| mechanism.set(x.value()) } }
                        label { "Injury time " input { r#type: "datetime-local", value: "{injury_at}", oninput: move |x| injury_at.set(x.value()) } }
                        label { "Place " input { value: "{place}", oninput: move |x| place.set(x.value()) } }
                        label { class: "check", input { r#type: "checkbox", checked: occupational(), onchange: move |x| occupational.set(x.checked()) } " Occupational injury" }
                    }
                    fieldset {
                        legend { "GCS "
                            if let Some(g) = &gc { strong { {format!("— {}{}", g.text, g.severity.as_ref().map(|s| format!(" ({s})")).unwrap_or_default())} } } else { em { title: "Not assessed — no default is assumed", "— not assessed" } }
                            if let Some(lt) = &last { span { class: "small muted", title: "Pre-filled from the last assessment — re-assess", {format!(" · from {}", short_time(lt.ostr("recordedAt").as_deref()))} } }
                        }
                        div { class: "inline-form",
                            label { "Eye " select { value: "{e}", onchange: move |x| e.set(x.value()), option { value: "", "— select —" } for (n, lbl) in GCS_EYE.iter() { option { key: "{n}", value: "{n}", selected: e().to_string() == n.to_string(), "{n} {lbl}" } } option { value: "NT", "NT non-testable" } } }
                            label { "Verbal " select { value: "{v}", onchange: move |x| v.set(x.value()), option { value: "", "— select —" } for (n, lbl) in verbal.iter() { option { key: "{n}", value: "{n}", selected: v().to_string() == n.to_string(), "{n} {lbl}" } } option { value: "NT", "NT non-testable" } } }
                            label { "Motor " select { value: "{m}", onchange: move |x| m.set(x.value()), option { value: "", "— select —" } for (n, lbl) in GCS_MOTOR.iter() { option { key: "{n}", value: "{n}", selected: m().to_string() == n.to_string(), "{n} {lbl}" } } option { value: "NT", "NT non-testable" } } }
                            label { class: "check", input { r#type: "checkbox", checked: under4(), onchange: move |x| under4.set(x.checked()) } " Child <4 y (modified verbal)" }
                        }
                    }
                    fieldset {
                        legend { "Shock "
                            if let Some(c) = sh.shock_class { strong { {format!("— Class {} · blood: {}", ["", "I", "II", "III", "IV"][c as usize], sh.blood_products)} } }
                        }
                        div { class: "inline-form",
                            NumField { label: "Est. blood loss", unit: "%".to_string(), value: loss(), onchange: move |x| loss.set(x) }
                            NumField { label: "Base deficit", unit: "mEq/L".to_string(), value: bd(), onchange: move |x| bd.set(x) }
                            NumField { label: "Heart rate", unit: "/min".to_string(), value: hrv(), onchange: move |x| hrv.set(x) }
                            label { "Response to resuscitation "
                                select { value: "{response}", onchange: move |x| response.set(x.value()),
                                    option { value: "", "not yet assessed" }
                                    for r in RESUSCITATION_RESPONSE.iter() { option { key: "{r.0}", value: "{r.0}", "{r.1}" } }
                                }
                            }
                        }
                        ul { class: "small", for c in sh.criteria.iter() { li { key: "{c}", "{c}" } } }
                        if let Some(r) = resp { p { class: "small", strong { "{r.1}:" } {format!(" blood loss {}; {}; surgery {}.", r.2, r.3, r.4)} } }
                        if sh.mtp_indicated && active_mtp.is_none() { p { class: "alert alert-error", title: "Class III/IV pattern — STG advises initiating the massive haemorrhage protocol (doctor decision above)", "Consider MTP" } }
                    }
                    fieldset {
                        legend { "Injuries" }
                        div { class: "flag-grid",
                            for p in INJURY_PATHWAYS.iter() {
                                label { key: "{p.id}", class: "check",
                                    input { r#type: "checkbox", checked: pathways.read().iter().any(|x| x == p.id),
                                        onchange: move |x| { let mut ps = pathways.write(); if x.checked() { ps.push(p.id.to_string()) } else { ps.retain(|y| y != p.id) } } }
                                    " {p.title}"
                                }
                            }
                        }
                    }
                    label { class: "grow", "Notes " textarea { rows: 2, value: "{notes}", oninput: move |x| notes.set(x.value()) } }
                    div { class: "actions",
                        button { class: "btn btn-primary", disabled: act.busy() || mechanism.read().trim().chars().count() < 3 || !gcs_complete, onclick: submit, "Save" }
                        ActStatus { act }
                    }
                } else { p { class: "muted", "View only" } }
                if !b.arr("trauma").is_empty() {
                    h4 { "History" }
                    for t in b.arr("trauma") {
                        div { key: "{t.str_(\"id\")}", class: "hist small",
                            {format!("{} · {} · GCS E{} V{} M{}{} · shock {}{} · {}",
                                short_time(t.ostr("recordedAt").as_deref()), t.str_("recordedBy"), t.str_("gcsE"), t.str_("gcsV"), t.str_("gcsM"),
                                t.ostr("gcsTotal").map(|x| format!(" = {x}")).unwrap_or_default(),
                                t.ostr("shockClass").map(|c| format!("class {c}")).unwrap_or_else(|| "—".into()),
                                t.ostr("response").map(|r| format!(" · {r}")).unwrap_or_default(), t.str_("mechanism"))}
                        }
                    }
                }
            }
            div {
                for p in shown_pathways {
                    div { key: "{p.id}", class: "card ref-card", h4 { "{p.title} " span { class: "muted small", "STG {p.chapter}" } } ul { for x in p.points.iter() { li { key: "{x}", "{x}" } } } }
                }
            }
        }
        ChecklistPanel { b: b.clone(), codes: vec!["checklist.xabcde-trauma".to_string(), "checklist.trauma-transfer".to_string()], reload }
    }
}

// ---------------- Code ----------------
#[component]
fn CodePanel(b: Value, reload: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let child = b["patient"].num("ageYears").is_some_and(|a| a < 12.0);
    let mut population = use_signal(|| if child { "paediatric".to_string() } else { "adult".to_string() });
    let mut location = use_signal(|| "ED resuscitation bay".to_string());
    let act = use_act();
    let active = b.arr("codes").into_iter().find(|c| c.str_("status") == "active");
    let ep_id = b["episode"].str_("id");
    let open = b["episode"].str_("status") != "departed";
    rsx! {
        div { class: "card",
            h3 { "Code" }
            if let Some(a) = active.clone() {
                div { class: "alert alert-error",
                    {format!("In progress since {} ", short_time(a.ostr("startedAt").as_deref()))}
                    button { class: "btn btn-danger", onclick: move |_| ctx.go(Route::Code(a.str_("id"))), "Open" }
                }
            } else if ctx.has("Med1d:code.run") && open {
                div { class: "inline-form",
                    div { class: "seg",
                        button { class: if population() == "adult" { "on" } else { "" }, onclick: move |_| population.set("adult".into()), "Adult" }
                        button { class: if population() == "paediatric" { "on" } else { "" }, onclick: move |_| population.set("paediatric".into()), "Paediatric" }
                    }
                    label { class: "grow", "Location " input { value: "{location}", oninput: move |e| location.set(e.value()) } }
                    button { class: "btn btn-danger big", disabled: act.busy(), onclick: move |_| { let eid = ep_id.clone(); spawn(async move {
                        let body = json!({ "episodeId": eid, "population": population(), "location": location() });
                        if let Some(r) = act.run(None, api::post("/v1/codes", body)).await { reload.call(()); ctx.go(Route::Code(r.str_("id"))); }
                    }); }, "▶ START" }
                    ActStatus { act }
                }
            } else { p { class: "muted", "View only" } }
            if population() == "paediatric" && active.is_none() {
                p { class: "alert alert-info", title: "No approved paediatric arrest algorithm is configured — the runner will time cycles and record events but show no paediatric drug/energy prompts", "No paediatric prompts" }
            }
            if !b.arr("codes").is_empty() {
                table { class: "table",
                    thead { tr { th { "Started" } th { "Status" } th { "Outcome" } th {} } }
                    tbody {
                        for c in b.arr("codes") {
                            {
                                let cid = c.str_("id");
                                let c2 = cid.clone();
                                rsx! {
                                    tr { key: "{cid}",
                                        td { {fmt_time(c.ostr("startedAt").as_deref())} } td { {c.str_("status")} } td { {c.ostr("outcome").unwrap_or_else(|| "—".into())} }
                                        td { button { class: "btn btn-sm", onclick: move |_| ctx.go(Route::Code(c2.clone())), "Open" } }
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

// ---------------- Flow & disposition ----------------
#[component]
fn FlowPanel(b: Value, reload: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let e = b["episode"].clone();
    let mut clin = use_signal(Vec::<Value>::new);
    let mut area = use_signal(|| e.str_("area"));
    let mut doc = use_signal(|| e.str_("assignedDoctorId"));
    let mut reason = use_signal(String::new);
    let mut disp = use_signal(|| "admit".to_string());
    let mut admit_to = use_signal(|| "Med3a".to_string());
    let mut note = use_signal(String::new);
    let act = use_act();
    use_hook(move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/ed/clinicians").await {
                clin.set(r.arr("clinicians"));
            }
        });
    });
    let status = e.str_("status");
    let can = ctx.has("Med1a:episode.update") && status != "departed";
    let (id, version) = (e.str_("id"), e.int("version"));
    let cur_area = e.str_("area");
    let cur_doc = e.str_("assignedDoctorId");
    let mv = move |extra: Value, msg: &'static str, id: String| {
        let mut body = json!({ "expectedVersion": version });
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        let r = reason.read().trim().to_string();
        if !r.is_empty() {
            body["reason"] = json!(r);
        }
        spawn(async move {
            if act.run(Some(msg), api::post(&format!("/v1/ed/episodes/{id}/move"), body)).await.is_some() {
                reason.set(String::new());
                reload.call(());
            }
        });
    };
    let (i1, i2, i3, i4, i5, i6) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
    rsx! {
        div { class: "two-col",
            div { class: "card",
                div { class: "card-head", h3 { "Flow" } ActStatus { act } }
                if can {
                    div { class: "inline-form",
                        label { "Area " select { value: "{area}", onchange: move |x| area.set(x.value()), for a in ["triage", "red", "yellow", "green", "resus", "observation"] { option { key: "{a}", "{a}" } } } }
                        button { class: "btn", disabled: act.busy() || area() == cur_area, onclick: move |_| mv(json!({ "area": area() }), "Moved", i1.clone()), "Move" }
                        label { "Doctor " select { value: "{doc}", onchange: move |x| doc.set(x.value()),
                            option { value: "", "unassigned" }
                            for c in clin.read().iter() { option { key: "{c.str_(\"id\")}", value: c.str_("id"), selected: doc().to_string() == c.str_("id"), {c.str_("name")} } } } }
                        button { class: "btn", disabled: act.busy() || doc() == cur_doc,
                            onclick: move |_| mv(json!({ "assignedDoctorId": if doc().is_empty() { Value::Null } else { json!(doc()) } }), "Doctor assigned", i2.clone()), "Assign" }
                    }
                    div { class: "inline-form",
                        label { class: "grow", title: "Required to start treatment before triage", "Reason " input { value: "{reason}", oninput: move |x| reason.set(x.value()) } }
                        if status == "waiting" || status == "triaged" {
                            button { class: "btn btn-primary", disabled: act.busy(), onclick: move |_| mv(json!({ "toTreatment": true }), "Treatment started", i3.clone()), "Start treatment" }
                        }
                        if !e.flag("mlc") {
                            button { class: "btn", disabled: act.busy() || reason.read().trim().chars().count() < 5, onclick: move |_| { let id = i4.clone(); spawn(async move {
                                if act.run(Some("Marked MLC — MRD task created"), api::post(&format!("/v1/ed/episodes/{id}/mlc"), json!({ "reason": reason() }))).await.is_some() { reason.set(String::new()); reload.call(()); }
                            }); }, "Mark MLC" }
                        }
                    }
                } else { p { class: "muted", "View only" } }
                h4 { "Decision" }
                if let Some(d) = e.ostr("disposition") {
                    p { strong { {human(&d)} } {format!(" — {} ", e.str_("dispositionNote"))} span { class: "small muted", {format!("({})", fmt_time(e.ostr("dispositionAt").as_deref()))} } }
                } else if ctx.has("Med1a:disposition.record") && status != "departed" {
                    div { class: "inline-form",
                        label { "Decision " select { value: "{disp}", onchange: move |x| disp.set(x.value()),
                            for d in ["admit", "to_ot", "transfer_out", "discharge", "lama", "absconded", "death"] { option { key: "{d}", value: "{d}", selected: disp().to_string() == d.to_string(), {human(d)} } } } }
                        if disp() == "admit" {
                            label { "Admit to " select { value: "{admit_to}", onchange: move |x| admit_to.set(x.value()),
                                for (c, n) in ctx.all_subs().iter().filter(|s| s.str_("code").starts_with("Med3")).map(|s| (s.str_("code"), s.str_("name"))) {
                                    option { key: "{c}", value: "{c}", selected: admit_to().to_string() == c.to_string(), "{n}" } } } }
                        }
                        label { class: "grow", "Note " input { value: "{note}", oninput: move |x| note.set(x.value()) } }
                        button { class: "btn btn-primary", disabled: act.busy() || note.read().trim().chars().count() < 3, onclick: move |_| { let id = i5.clone(); spawn(async move {
                            let mut body = json!({ "expectedVersion": version, "disposition": disp(), "note": note() });
                            if disp() == "admit" { body["admitTo"] = json!(admit_to()); }
                            if act.run(Some("Disposition recorded"), api::post(&format!("/v1/ed/episodes/{id}/disposition"), body)).await.is_some() { note.set(String::new()); reload.call(()); }
                        }); }, "Save" }
                    }
                } else { p { class: "muted small", "Doctor only" } }
                if status == "disposition_decided" && can {
                    div { class: "actions",
                        ConfirmButton { label: "Departed", class: "btn btn-primary", disabled: act.busy(),
                            question: "Confirm the patient has physically left the ED? This starts bay cleaning.",
                            onconfirm: move |_| { let id = i6.clone(); spawn(async move {
                                if act.run(Some("Departed"), api::post(&format!("/v1/ed/episodes/{id}/depart"), json!({ "expectedVersion": version }))).await.is_some() { reload.call(()); }
                            }); } }
                    }
                }
            }
            div { class: "card",
                h3 { "Tasks" }
                if b.arr("tasks").is_empty() { p { class: "muted", "None" } } else {
                    table { class: "table dense", tbody {
                        for t in b.arr("tasks") {
                            tr { key: "{t.str_(\"id\")}",
                                td { class: "code", {format!("{}→{}", t.str_("originCode"), t.str_("targetCode"))} } td { {t.str_("title")} }
                                td { span { class: "badge prio-{t.str_(\"priority\")}", {t.str_("priority")} } }
                                td { span { class: "badge st-{t.str_(\"status\")}", {human(&t.str_("status"))} } }
                            }
                        }
                    } }
                }
                h3 { "History" }
                table { class: "table dense", tbody {
                    for (i, mv) in b.arr("movements").into_iter().enumerate() {
                        tr { key: "{i}",
                            td { class: "small", {short_time(mv.ostr("at").as_deref())} } td { {mv.str_("field")} }
                            td { {format!("{} → ", mv.ostr("from").unwrap_or_else(|| "—".into()))} strong { {mv.ostr("to").unwrap_or_else(|| "—".into())} } }
                            td { class: "small", {format!("{}{}", mv.str_("actor"), mv.ostr("reason").map(|r| format!(" · {r}")).unwrap_or_default())} }
                        }
                    }
                } }
            }
        }
    }
}
