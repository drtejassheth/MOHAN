//! Med1d — code runner. Events are queued on this workstation (survives a crash or a network outage) and
//! sent with client-generated IDs, so retries never duplicate. The clock is monotonic: anchored once from
//! server times, then advanced with `Instant` (immune to wall-clock changes).
use crate::api::{self, J, fmt_clock, fmt_time, human, new_key, parse_iso};
use crate::app::{Ctx, Route};
use crate::med1::common::*;
use dioxus::prelude::*;
use mohan_core::clinical::*;
use serde_json::{Value, json};
use web_time::Instant;

fn kind_label(k: &str) -> &'static str {
    match k {
        "cpr_start" => "CPR started",
        "cpr_pause" => "CPR paused",
        "rhythm_check" => "Rhythm check",
        "shock" => "Shock",
        "drug" => "Drug",
        "airway" => "Airway",
        "access" => "Access",
        "etco2" => "ETCO₂",
        "rosc" => "ROSC",
        "reversible_cause" => "Reversible cause",
        "note" => "Note",
        "termination" => "Resuscitation stopped",
        _ => "Event",
    }
}

fn describe(e: &Value) -> String {
    let d = &e["data"];
    match e.str_("kind").as_str() {
        "rhythm_check" => format!("Rhythm: {}", rhythm_label(&d.str_("rhythm")).map(String::from).unwrap_or_else(|| d.str_("rhythm"))),
        "shock" => format!("Shock {} J", d.str_("energyJ")),
        "drug" => {
            let label = ARREST_DRUGS.iter().find(|x| x.0 == d.str_("drug")).map(|x| x.1.split(" (").next().unwrap_or(x.1).to_string()).unwrap_or_else(|| d.str_("drug"));
            format!("{label} — {}", d.str_("dose"))
        }
        "etco2" => format!("ETCO₂ {} mmHg", d.str_("mmHg")),
        "airway" => format!("Airway: {}{}", d.str_("device"), if d.flag("advanced") { " (advanced)" } else { "" }),
        "access" => format!("Access: {}", d.str_("route")),
        "reversible_cause" => format!("Cause addressed: {}", d.str_("cause")),
        "note" => format!("Note: {}", d.str_("text")),
        k => kind_label(k).to_string(),
    }
}

fn pending_name(id: &str) -> String {
    format!("code-{id}-pending.json")
}
fn load_pending(id: &str) -> Vec<Value> {
    crate::platform::store_read(&pending_name(id)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
fn save_pending(id: &str, evs: &[Value]) {
    if evs.is_empty() {
        crate::platform::store_remove(&pending_name(id));
    } else {
        crate::platform::store_write(&pending_name(id), &serde_json::to_string(evs).unwrap_or_default());
    }
}

#[component]
pub fn CodeRunner(id: Option<String>, practice: Option<String>) -> Element {
    let ctx = use_context::<Ctx>();
    let live = practice.is_none();
    let id_sig = use_signal(|| id.clone().unwrap_or_default());
    let mut data = use_signal(|| None::<Value>);
    let mut server = use_signal(Vec::<Value>::new);
    let mut pending = use_signal(|| id.as_deref().map(load_pending).unwrap_or_default());
    let mut sync_err = use_signal(|| None::<String>);
    let mut act_err = use_signal(|| None::<String>);
    let mut anchor = use_signal(|| if live { None } else { Some((Instant::now(), 0i64)) });
    let mut practice_ended = use_signal(|| false);
    let mut tick = use_signal(|| 0u64);
    let act = use_act();

    let load = move || {
        spawn(async move {
            if !live {
                return;
            }
            match api::get(&format!("/v1/codes/{}", id_sig())).await {
                Ok(r) => {
                    server.set(r.arr("events"));
                    if anchor.peek().is_none() {
                        anchor.set(Some((Instant::now(), r.int("elapsedMs"))));
                    }
                    data.set(Some(r));
                }
                Err(e) => sync_err.set(Some(e.to_string())),
            }
        });
    };
    let flush = move || {
        spawn(async move {
            let id = id_sig();
            let q = load_pending(&id);
            if q.is_empty() {
                return;
            }
            let events: Vec<Value> = q
                .iter()
                .map(|e| {
                    let mut o = json!({ "id": e["id"], "kind": e["kind"], "tOffsetMs": e["tOffsetMs"], "data": e["data"], "entryMode": e["entryMode"] });
                    if let Some(n) = e.ostr("entryNote") { o["entryNote"] = json!(n); }
                    o
                })
                .collect();
            match api::post(&format!("/v1/codes/{id}/events"), json!({ "events": events })).await {
                Ok(r) => {
                    let done: Vec<String> = r.arr("accepted").iter().chain(r.arr("duplicates").iter()).filter_map(|x| x.as_str().map(String::from)).collect();
                    let rest: Vec<Value> = load_pending(&id).into_iter().filter(|e| !done.contains(&e.str_("id"))).collect();
                    save_pending(&id, &rest);
                    pending.set(rest);
                    sync_err.set(None);
                    load();
                }
                Err(e) => sync_err.set(Some(if e.status == 0 { "Server unreachable — events are held on this workstation and will be sent automatically".into() } else { e.to_string() })),
            }
        });
    };
    use_hook(move || {
        load();
        flush();
    });
    use_future(move || async move {
        let mut n = 0u64;
        loop {
            crate::platform::sleep(std::time::Duration::from_millis(500)).await;
            tick += 1;
            n += 1;
            if live && n % 6 == 0 {
                flush();
            }
        }
    });
    let _ = tick();

    if live && data.read().is_none() {
        return rsx! { p { class: "muted", {sync_err().unwrap_or_else(|| "Loading code…".into())} } };
    }
    let d = data().unwrap_or_default();
    let session = d["session"].clone();
    let ended = if live { session.str_("status") == "ended" } else { practice_ended() };
    let elapsed: i64 = if live && ended {
        match (session.ostr("endedAt").as_deref().and_then(parse_iso), session.ostr("startedAt").as_deref().and_then(parse_iso)) {
            (Some(e), Some(s)) => (e - s).num_milliseconds(),
            _ => 0,
        }
    } else {
        anchor().map(|(i, base)| base + i.elapsed().as_millis() as i64).unwrap_or(0)
    };
    let is_scribe = !live || d.flag("youAreScribe");
    let population = practice.clone().unwrap_or_else(|| session.ostr("population").unwrap_or_else(|| "adult".into()));

    let mut merged: Vec<Value> = server();
    for p in pending() {
        if !merged.iter().any(|e| e["id"] == p["id"]) {
            merged.push(p);
        }
    }
    merged.sort_by_key(|e| e.int("tOffsetMs"));
    let timeline: Vec<TimelineEvent> = merged.iter().filter(|e| e["voidedAt"].is_null()).map(|e| TimelineEvent { kind: e.str_("kind"), t_ms: e.int("tOffsetMs"), data: e["data"].clone() }).collect();
    let state = arrest_state(&timeline, elapsed, &population);

    let mut add = move |kind: &str, data: Value, t_offset: Option<i64>, back_note: Option<String>| {
        act_err.set(None);
        if !is_scribe {
            act_err.set(Some("Only the scribe documents events. Take over as scribe first.".into()));
            return;
        }
        if ended && back_note.is_none() {
            act_err.set(Some("Code has ended — use back-entry for late documentation.".into()));
            return;
        }
        let mut ev = json!({
            "id": new_key(), "kind": kind, "tOffsetMs": t_offset.unwrap_or(elapsed).max(0), "data": data,
            "entryMode": if back_note.is_some() { "back_entry" } else { "live" },
            "sync": if live { "pending" } else { "saved" },
        });
        if let Some(n) = back_note { ev["entryNote"] = json!(n); }
        if !live {
            ev["recordedBy"] = json!("you (practice)");
            server.write().push(ev);
            return;
        }
        let id = id_sig();
        let mut next = load_pending(&id);
        next.push(ev);
        save_pending(&id, &next);
        pending.set(next);
        flush();
    };

    // Quick-entry state
    let mut energy = use_signal(|| 200i64);
    let mut etco2 = use_signal(|| None::<f64>);
    let mut cause = use_signal(|| H_AND_T[0].to_string());
    let mut airway = use_signal(|| "Bag-valve-mask".to_string());
    let mut note = use_signal(String::new);
    let mut other_drug = use_signal(|| "lidocaine".to_string());
    let mut other_dose = use_signal(String::new);

    let patient = if live { d["patient"].clone() } else { json!({ "label": "PRACTICE MANIKIN", "uhid": "—" }) };
    let npend = pending.read().len();
    let amio_first = state.amiodarone_doses == 0;
    rsx! {
        section { class: if live { "code-runner" } else { "code-runner practice" },
            if !live { div { class: "practice-banner", "PRACTICE / SIMULATION — NOT A REAL PATIENT — NOTHING IS SAVED OR SENT" } }
            div { class: "code-head",
                div {
                    div { class: "code-patient", {patient.str_("label")} " " span { class: "code", {patient.str_("uhid")} } " "
                        if live && patient.flag("provisional") { span { class: "badge badge-warn", "PROVISIONAL ID" } } }
                    div { class: "small", {format!("{} · {} · started {}", if population == "adult" { "Adult" } else { "Paediatric" },
                        if live { session.str_("location") } else { "practice".into() },
                        if live { fmt_time(session.ostr("startedAt").as_deref()) } else { "just now".into() })} }
                }
                div { class: if ended { "code-clock ended" } else { "code-clock" }, aria_live: "off", {fmt_clock(elapsed)} span { if ended { "ENDED" } else { "elapsed" } } }
                div { class: "code-scribe",
                    if live {
                        if is_scribe { span { class: "badge badge-ok", "You are the scribe" } } else {
                            span { class: "badge", {format!("Scribe: {}", d["scribe"].str_("name"))} }
                            if !ended {
                                ReasonButton { label: "Take over", placeholder: "Reason for taking over as scribe", onsubmit: move |reason: String| { spawn(async move {
                                    act.run(Some("You are now the scribe"), api::post(&format!("/v1/codes/{}/scribe", id_sig()), json!({ "reason": reason }))).await;
                                    load();
                                }); } }
                            }
                        }
                        button { class: "link small", onclick: move |_| { if let Some(e) = data().and_then(|x| x["session"].ostr("episodeId")) { ctx.go(Route::Episode(e)) } }, "← episode" }
                    }
                }
            }
            if live { ContentBadge { status: session.ostr("contentStatus"), label: format!("Prompts: {}", session.str_("protocol")) } }
            ActStatus { act }
            if npend > 0 {
                div { class: "alert alert-error", role: "alert",
                    {format!("⏳ {npend} event{} NOT YET SAVED on the server{}", if npend > 1 { "s" } else { "" }, sync_err().map(|e| format!(" — {e}")).unwrap_or_else(|| " — sending…".into()))}
                }
            }
            if npend == 0 { if let Some(e) = sync_err() { div { class: "alert alert-error", "{e}" } } }
            if let Some(e) = act_err() { div { class: "alert alert-error", "{e}" } }

            div { class: "code-grid",
                div { class: "card prompts",
                    h3 { "Prompts " Info { text: "Reminders only — nothing is recorded until you press a button.".to_string() } }
                    for p in state.prompts.iter() {
                        div { key: "{p.id}", class: format!("prompt prompt-{}", serde_json::to_value(p.level).unwrap().as_str().unwrap_or("info")), "{p.text}" }
                    }
                    div { class: "counters small",
                        {format!("Shocks {} · Epinephrine {} · Amiodarone {} · Lidocaine {} · Last rhythm {}{}", state.shocks, state.epinephrine_doses, state.amiodarone_doses, state.lidocaine_doses,
                            state.last_rhythm.as_deref().and_then(rhythm_label).unwrap_or("—"), if state.advanced_airway { " · advanced airway" } else { "" })}
                    }
                }
                if !ended && is_scribe {
                    div { class: "card actions-card",
                        div { class: "qa-row",
                            button { class: "qa qa-cpr", onclick: move |_| add("cpr_start", json!({}), None, None), "CPR START" }
                            button { class: "qa", onclick: move |_| add("cpr_pause", json!({}), None, None), "CPR pause" }
                            ConfirmButton { label: "ROSC", class: "qa qa-rosc", question: "Document ROSC (pulse and BP present)?", onconfirm: move |_| add("rosc", json!({}), None, None) }
                        }
                        div { class: "qa-label", "Rhythm check result" }
                        div { class: "qa-row",
                            for (rid, label, shockable) in RHYTHMS.iter().copied() {
                                button { key: "{rid}", class: if shockable { "qa qa-shockable" } else { "qa" }, onclick: move |_| add("rhythm_check", json!({ "rhythm": rid }), None, None), "{label}" }
                            }
                        }
                        div { class: "qa-label", "Defibrillation" }
                        div { class: "qa-row",
                            for j in [120i64, 150, 200, 360] {
                                button { key: "{j}", class: if energy() == j { "qa-sm on" } else { "qa-sm" }, onclick: move |_| energy.set(j), "{j} J" }
                            }
                            button { class: "qa qa-shock", onclick: move |_| add("shock", json!({ "energyJ": energy() }), None, None), {format!("⚡ SHOCK DELIVERED {} J", energy())} }
                        }
                        div { class: "qa-label", "Drugs (record only when given)" }
                        div { class: "qa-row",
                            button { class: "qa qa-drug", onclick: move |_| add("drug", json!({ "drug": "epinephrine", "dose": "1 mg IV/IO" }), None, None), "Epinephrine 1 mg" }
                            button { class: "qa qa-drug", onclick: move |_| add("drug", json!({ "drug": "amiodarone", "dose": if amio_first { "300 mg IV/IO" } else { "150 mg IV/IO" } }), None, None),
                                {format!("Amiodarone {} mg", if amio_first { 300 } else { 150 })} }
                            select { aria_label: "Other drug", value: "{other_drug}", onchange: move |e| other_drug.set(e.value()),
                                for (did, label) in ARREST_DRUGS.iter().copied().filter(|d| d.0 != "epinephrine" && d.0 != "amiodarone") { option { key: "{did}", value: "{did}", "{label}" } } }
                            input { aria_label: "Dose with units", placeholder: "dose + units, e.g. 100 mg IV", value: "{other_dose}", oninput: move |e| other_dose.set(e.value()) }
                            button { class: "qa-sm", disabled: other_dose.read().trim().is_empty(), onclick: move |_| { add("drug", json!({ "drug": other_drug(), "dose": other_dose.read().trim() }), None, None); other_dose.set(String::new()); }, "Record" }
                        }
                        div { class: "qa-label", "Airway · access · capnography · causes" }
                        div { class: "qa-row",
                            select { aria_label: "Airway device", value: "{airway}", onchange: move |e| airway.set(e.value()),
                                for d in ["Bag-valve-mask", "OPA", "NPA", "LMA / supraglottic", "Endotracheal tube"] { option { key: "{d}", "{d}" } } }
                            button { class: "qa-sm", onclick: move |_| { let dev = airway(); let adv = dev == "Endotracheal tube" || dev == "LMA / supraglottic"; add("airway", json!({ "device": dev, "advanced": adv }), None, None); }, "Airway placed" }
                            button { class: "qa-sm", onclick: move |_| add("access", json!({ "route": "IV" }), None, None), "IV access" }
                            button { class: "qa-sm", onclick: move |_| add("access", json!({ "route": "IO" }), None, None), "IO access" }
                            input { aria_label: "ETCO2 mmHg", r#type: "number", placeholder: "ETCO₂", style: "width: 80px", value: etco2().map(|x| x.to_string()).unwrap_or_default(), oninput: move |e| etco2.set(e.value().parse().ok()) }
                            button { class: "qa-sm", disabled: etco2().is_none(), onclick: move |_| { add("etco2", json!({ "mmHg": etco2() }), None, None); etco2.set(None); }, "Record ETCO₂" }
                        }
                        div { class: "qa-row",
                            select { aria_label: "Reversible cause", value: "{cause}", onchange: move |e| cause.set(e.value()), for h in H_AND_T.iter() { option { key: "{h}", "{h}" } } }
                            button { class: "qa-sm", onclick: move |_| add("reversible_cause", json!({ "cause": cause() }), None, None), "Cause addressed" }
                            input { class: "grow", aria_label: "Note", placeholder: "Free-text note", value: "{note}", oninput: move |e| note.set(e.value()) }
                            button { class: "qa-sm", disabled: note.read().trim().is_empty(), onclick: move |_| { add("note", json!({ "text": note.read().trim() }), None, None); note.set(String::new()); }, "Add note" }
                        }
                    }
                }
                div { class: "card timeline",
                    h3 { "Timeline" }
                    table { class: "table dense", tbody {
                        if merged.is_empty() { tr { td { class: "muted", "No events documented yet." } } }
                        for e in merged.iter() {
                            {
                                let eid = e.str_("id");
                                let voided = !e["voidedAt"].is_null();
                                let saved = e.ostr("sync").as_deref() != Some("pending");
                                let eid2 = eid.clone();
                                rsx! {
                                    tr { key: "{eid}", class: if voided { "row-voided" } else { "" },
                                        td { class: "code", {fmt_clock(e.int("tOffsetMs"))} }
                                        td { {describe(e)}
                                            if e.str_("entryMode") == "back_entry" { span { class: "badge badge-warn", {format!("back-entry: {}", e.str_("entryNote"))} } }
                                            if voided { div { class: "small", {format!("VOIDED: {}", e.str_("voidReason"))} } }
                                        }
                                        td { class: "small", if saved { span { class: "muted", {format!("✓ {}", e.str_("recordedBy"))} } } else { span { class: "text-danger", "⏳ not saved" } } }
                                        td {
                                            if live && is_scribe && saved && !voided {
                                                ReasonButton { label: "Void", placeholder: "Why is this entry wrong? (entry is kept, marked void)", onsubmit: move |reason: String| {
                                                    let ev = eid2.clone();
                                                    spawn(async move {
                                                        act.run(Some("Entry voided"), api::post(&format!("/v1/codes/{}/events/{ev}/void", id_sig()), json!({ "reason": reason }))).await;
                                                        load();
                                                    });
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
            if is_scribe { BackEntry { onadd: move |(k, data, off, n): (String, Value, i64, String)| add(&k, data, Some(off), Some(n)) } }
            if live && !ended && is_scribe { EndCode { version: session.int("version"), id: id_sig(), ondone: move |_| load() } }
            if !live && !practice_ended() {
                div { class: "actions",
                    button { class: "btn", onclick: move |_| practice_ended.set(true), "End practice" }
                    button { class: "btn", onclick: move |_| ctx.go(Route::Sub("Med1d".into())), "Exit" }
                }
            }
            if ended { Summary { events: merged.clone(), elapsed, outcome: if live { session.str_("outcome") } else { "practice".into() } } }
            if live && ended { Debrief { id: id_sig(), existing: d["debrief"].clone(), ondone: move |_| load() } }
        }
    }
}

#[component]
fn BackEntry(onadd: EventHandler<(String, Value, i64, String)>) -> Element {
    let mut open = use_signal(|| false);
    let mut at = use_signal(String::new);
    let mut kind = use_signal(|| "drug".to_string());
    let mut detail = use_signal(String::new);
    let mut note = use_signal(String::new);
    if !open() {
        return rsx! { button { class: "link small", onclick: move |_| open.set(true), "+ Back-enter an event from paper / memory (actual time + reason)" } };
    }
    let offset = {
        let s = at.read().trim().to_string();
        s.split_once(':').and_then(|(m, sec)| {
            let (m, sec): (i64, i64) = (m.parse().ok()?, sec.parse().ok()?);
            (sec < 60 && m >= 0 && sec >= 0).then_some((m * 60 + sec) * 1000)
        })
    };
    let det = detail.read().trim().to_string();
    let data: Option<Value> = match kind().as_str() {
        "drug" => det.split_once(':').filter(|(d, dose)| ARREST_DRUGS.iter().any(|x| x.0 == *d) && !dose.trim().is_empty()).map(|(d, dose)| json!({ "drug": d, "dose": dose.trim() })),
        "shock" => det.parse::<f64>().ok().filter(|j| *j > 0.0).map(|j| json!({ "energyJ": j })),
        "rhythm_check" => RHYTHMS.iter().any(|r| r.0 == det).then(|| json!({ "rhythm": det })),
        "access" => (det == "IV" || det == "IO").then(|| json!({ "route": det })),
        _ => (!det.is_empty()).then(|| json!({ "text": det })),
    };
    let hint = match kind().as_str() {
        "drug" => "drug:dose — e.g. epinephrine:1 mg IV",
        "shock" => "energy in J — e.g. 200",
        "rhythm_check" => "vf | pvt | pea | asystole | pulse",
        "access" => "IV or IO",
        _ => "text",
    };
    let ok = offset.is_some() && data.is_some() && note.read().trim().chars().count() >= 3;
    rsx! {
        div { class: "card inline-form",
            label { "Actual time (mm:ss from start) " input { value: "{at}", placeholder: "03:30", size: 6, oninput: move |e| at.set(e.value()) } }
            label { "Event " select { value: "{kind}", onchange: move |e| kind.set(e.value()),
                for k in ["drug", "shock", "rhythm_check", "access", "note"] { option { key: "{k}", value: "{k}", selected: kind().to_string() == k.to_string(), {kind_label(k)} } } } }
            label { class: "grow", "Detail " input { value: "{detail}", placeholder: "{hint}", oninput: move |e| detail.set(e.value()) } }
            label { class: "grow", "Why entered late (required) " input { value: "{note}", oninput: move |e| note.set(e.value()) } }
            button { class: "btn", disabled: !ok, onclick: move |_| {
                if let (Some(o), Some(d)) = (offset, data.clone()) {
                    onadd.call((kind(), d, o, note.read().trim().to_string()));
                    at.set(String::new()); detail.set(String::new()); note.set(String::new());
                }
            }, "Add back-entry" }
            button { class: "link small", onclick: move |_| open.set(false), "close" }
        }
    }
}

#[component]
fn EndCode(id: String, version: i64, ondone: EventHandler<()>) -> Element {
    let mut outcome = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "card inline-form",
            label { "End code — outcome "
                select { value: "{outcome}", onchange: move |e| outcome.set(e.value()),
                    option { value: "", "choose…" } option { value: "rosc_sustained", "Sustained ROSC" } option { value: "death", "Death (resuscitation stopped)" }
                    option { value: "transferred_ongoing", "Transferred with CPR ongoing" } option { value: "stopped_other", "Stopped — other" } }
            }
            ConfirmButton { label: "End code", class: "btn btn-danger", disabled: outcome.read().is_empty(), question: "End this code? Further entries will require back-entry with a reason.",
                onconfirm: move |_| { let id = id.clone(); spawn(async move {
                    act.run(Some("Code ended"), api::post(&format!("/v1/codes/{id}/end"), json!({ "outcome": outcome(), "expectedVersion": version }))).await;
                    ondone.call(());
                }); } }
            ActStatus { act }
        }
    }
}

#[component]
fn Summary(events: Vec<Value>, elapsed: i64, outcome: String) -> Element {
    let valid: Vec<&Value> = events.iter().filter(|e| e["voidedAt"].is_null()).collect();
    let shocks = valid.iter().filter(|e| e.str_("kind") == "shock").count();
    let drugs = valid.iter().filter(|e| e.str_("kind") == "drug").count();
    let voided = events.len() - valid.len();
    rsx! {
        div { class: "card print-area",
            div { class: "card-head", h3 { "Summary" } button { class: "btn", onclick: move |_| { document::eval("window.print()"); }, "Print" } }
            p { {format!("Duration {} · outcome ", fmt_clock(elapsed))} strong { {human(&outcome)} } {format!(" · {shocks} shocks · {drugs} drug doses · {voided} voided entries")} }
            ol { class: "small",
                for e in valid.iter() {
                    li { key: "{e.str_(\"id\")}", {format!("{} — {}{}", fmt_clock(e.int("tOffsetMs")), describe(e), if e.str_("entryMode") == "back_entry" { " (back-entered)" } else { "" })} }
                }
            }
        }
    }
}

#[component]
fn Debrief(id: String, existing: Value, ondone: EventHandler<()>) -> Element {
    let mut went = use_signal(|| existing.str_("wentWell"));
    let mut improve = use_signal(|| existing.str_("toImprove"));
    let mut actions = use_signal(|| existing.str_("actions"));
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "Debrief " if !existing.is_null() { span { class: "small muted", {format!("saved {}", fmt_time(existing.ostr("recordedAt").as_deref()))} } } }
            div { class: "three-col",
                label { "What went well " textarea { rows: 3, value: "{went}", oninput: move |e| went.set(e.value()) } }
                label { "To improve " textarea { rows: 3, value: "{improve}", oninput: move |e| improve.set(e.value()) } }
                label { "Actions / owners " textarea { rows: 3, value: "{actions}", oninput: move |e| actions.set(e.value()) } }
            }
            button { class: "btn", onclick: move |_| { let id = id.clone(); spawn(async move {
                act.run(Some("Saved"), api::post(&format!("/v1/codes/{id}/debrief"), json!({ "wentWell": went(), "toImprove": improve(), "actions": actions() }))).await;
                ondone.call(());
            }); }, "Save debrief" }
            " " ActStatus { act }
        }
    }
}
