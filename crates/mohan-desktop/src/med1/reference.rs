//! Med1d codes list and ACLS reference; Med1b trauma pathways; Edu3d protocol registry.
use crate::api::{self, J, fmt_time, human};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, ReasonButton, use_act};
use dioxus::prelude::*;
use mohan_core::clinical::{CONTENT, H_AND_T, INJURY_PATHWAYS};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

const ACLS_DRUGS: &[(&str, &str, &str)] = &[
    ("Epinephrine", "Arrest: 1 mg IV/IO every 3–5 min. Infusion (bradycardia/shock): 2–10 mcg/min. Anaphylaxis: 0.3–0.5 mg IM.", "Distinguish 1:1000 vs 1:10 000 concentrations."),
    ("Amiodarone", "Pulseless VF/VT: 300 mg, then 150 mg (max 450 mg). VT with pulse: 150 mg over 10 min then infusion.", "Hypotension, bradycardia; not via ET tube; avoid in 2nd/3rd-degree block."),
    ("Lidocaine", "Arrest: 1–1.5 mg/kg, then 0.5–0.75 mg/kg in 5–10 min; maintenance 1–4 mg/min.", "Alternative when amiodarone unavailable; caution renal failure."),
    ("Atropine", "Symptomatic bradycardia: 0.5–1 mg IV, repeat every 3–5 min to max 3 mg.", "Ineffective in denervated hearts; avoid in glaucoma/tachyarrhythmia."),
    ("Adenosine", "Stable narrow regular SVT: 6 mg rapid IV push + flush; 12 mg if needed.", "Flushing, chest heaviness; caution asthma."),
    ("Magnesium sulfate", "Torsades: 1–2 g IV (push in arrest; over 5–60 min with pulse).", "Caution renal failure."),
    ("Dopamine", "Bradycardia/shock: 2–20 mcg/kg/min titrated.", "Fluid-resuscitate first."),
    ("Procainamide", "Stable wide-QRS tachycardia: 20–50 mg/min until response, hypotension, QRS +50% or 17 mg/kg.", "Not with amiodarone; avoid long QT / CHF."),
];

#[component]
pub fn CodesHome(can_run: bool) -> Element {
    let ctx = use_context::<Ctx>();
    let mut codes = use_signal(Vec::<Value>::new);
    let mut err = use_signal(|| None::<String>);
    use_hook(move || {
        if can_run {
            spawn(async move {
                match api::get("/v1/codes").await {
                    Ok(r) => codes.set(r.arr("codes")),
                    Err(e) => err.set(Some(e.to_string())),
                }
            });
        }
    });
    rsx! {
        if can_run {
            div { class: "card",
                div { class: "card-head", h3 { "Codes (last 7 days)" }
                    div { class: "actions", button { class: "btn", onclick: move |_| ctx.go(Route::Practice("adult".into())), "Practice code (adult)" } } }
                if let Some(e) = err() { p { class: "alert alert-error", "{e}" } }
                p { class: "small muted", "Start a real code from the patient's ED episode (Code / ACLS tab) so every event is tied to the correct identity." }
                table { class: "table",
                    thead { tr { th { "Patient" } th { "Location" } th { "Started" } th { "Status" } th { "Scribe" } th {} } }
                    tbody {
                        if codes.read().is_empty() { tr { td { colspan: 6, class: "muted", "No codes." } } }
                        for c in codes.read().iter() {
                            {
                                let id = c.str_("id");
                                let active = c.str_("status") == "active";
                                let id2 = id.clone();
                                rsx! {
                                    tr { key: "{id}", class: if active { "row-bg" } else { "" },
                                        td { {c.str_("patientLabel")} " " span { class: "small muted", {c.str_("uhid")} } }
                                        td { {c.str_("location")} }
                                        td { {fmt_time(c.ostr("startedAt").as_deref())} }
                                        td { if active { span { class: "badge badge-bad blink", "ACTIVE" } } else { {human(&c.str_("outcome"))} } }
                                        td { {c.str_("scribe")} }
                                        td { button { class: "btn btn-sm", onclick: move |_| ctx.go(Route::Code(id2.clone())), "Open" } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        AclsReference {}
    }
}

#[component]
pub fn AclsReference() -> Element {
    rsx! {
        div { class: "card",
            h3 { "ACLS reference" }
            p { class: "small muted", "Structured from the supplied ACLS Provider Handbook (2020–2025; AHA/ILCOR 2020). Reference only — local approval status is shown in the Edu3d registry." }
            div { class: "ref-grid",
                for a in CONTENT.iter().filter(|c| c.owner_code == "Med1d") {
                    div { key: "{a.code}", class: "ref-card", h4 { "{a.title}" } p { class: "small", "{a.summary}" } }
                }
                div { class: "ref-card", h4 { "Reversible causes — H's & T's" } ul { class: "small cols-2", for h in H_AND_T.iter() { li { key: "{h}", "{h}" } } } }
                div { class: "ref-card", h4 { "High-quality CPR" }
                    ul { class: "small",
                        li { "Rate 100–120/min, depth 5–6 cm, full recoil, minimal interruptions (<10 s)." }
                        li { "30:2 without advanced airway; 1 breath every 6 s with advanced airway." }
                        li { "ETCO₂ target 10–20 mmHg during CPR; <10 → improve quality." }
                        li { "Avoid hyperventilation." }
                    }
                }
            }
            h4 { "Drugs" }
            table { class: "table dense",
                thead { tr { th { "Drug" } th { "Dose (adult)" } th { "Cautions" } } }
                tbody { for (d, dose, c) in ACLS_DRUGS.iter() { tr { key: "{d}", td { strong { "{d}" } } td { "{dose}" } td { class: "small", "{c}" } } } }
            }
        }
    }
}

#[component]
pub fn TraumaReference() -> Element {
    rsx! {
        div { class: "card",
            h3 { "Trauma injury pathways (STG Trauma)" }
            div { class: "ref-grid",
                for p in INJURY_PATHWAYS.iter() {
                    div { key: "{p.id}", class: "ref-card",
                        h4 { "{p.title} " span { class: "small muted", "{p.chapter}" } }
                        ul { class: "small", for x in p.points.iter() { li { key: "{x}", "{x}" } } }
                    }
                }
            }
        }
    }
}

// ---------------- Edu3d protocol registry ----------------
#[component]
pub fn ContentRegistry(can_approve: bool) -> Element {
    let mut data = use_signal(|| None::<Value>);
    let mut form = use_signal(HashMap::<String, (String, String)>::new);
    let act = use_act();
    let load = move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/content").await {
                data.set(Some(r));
            }
        });
    };
    use_hook(move || load());
    let Some(d) = data() else { return rsx! {} };
    let items = d.arr("items");
    let owners: BTreeSet<String> = items.iter().map(|i| i.str_("ownerCode")).collect();
    let one_year = (chrono::Utc::now() + chrono::Duration::days(365)).format("%Y-%m-%d").to_string();
    let sources = d["sources"].clone();
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { "Clinical protocol registry" } ActStatus { act } }
            p { class: "small muted", "Every calculator, score, checklist and algorithm used by the Medical ring, with its source, version and approval state. Unapproved content is shown as reference with a warning; a burn fluid plan cannot become an order until its protocol is approved here." }
            for o in owners.iter() {
                div { key: "{o}",
                    h4 { class: "code", "{o}" }
                    for i in items.iter().filter(|i| i.str_("ownerCode") == *o) {
                        {
                            let k = format!("{}@{}", i.str_("code"), i.str_("version"));
                            let st = i.str_("status");
                            let (note, due) = form.read().get(&k).cloned().unwrap_or_else(|| (String::new(), one_year.clone()));
                            let srcs: Vec<String> = i.arr("sources").iter().map(|s| format!("{} — p. {}", sources[s.str_("doc")].str_("title"), s.str_("pages"))).collect();
                            let (code, version) = (i.str_("code"), i.str_("version"));
                            let (k1, k2, k3, k4) = (k.clone(), k.clone(), k.clone(), k.clone());
                            let (c1, v1, c2, v2) = (code.clone(), version.clone(), code.clone(), version.clone());
                            let (due1, due2) = (due.clone(), one_year.clone());
                            rsx! {
                                div { key: "{k}", class: "reg-item st-{st}",
                                    div { class: "reg-head",
                                        strong { {i.str_("title")} } " " span { class: "code small", "{k}" } " "
                                        span { class: "badge reg-{st}", {human(&st)} }
                                        if let Some(by) = i.ostr("approvedBy") {
                                            span { class: "small muted", {format!(" by {by} · review due {}", i.str_("reviewDue").chars().take(10).collect::<String>())} }
                                        }
                                    }
                                    p { class: "small", {i.str_("summary")} }
                                    if !srcs.is_empty() { p { class: "small muted", {format!("Source: {}", srcs.join("; "))} } }
                                    for n in i.arr("reviewNotes") { p { key: "{n}", class: "small review-note", {format!("⚠ {}", n.as_str().unwrap_or(""))} } }
                                    if can_approve && st == "in_review" {
                                        div { class: "inline-form",
                                            label { class: "grow", "Approval note (committee, date) "
                                                input { value: "{note}", oninput: move |e| { let mut f = form.write(); let ent = f.entry(k1.clone()).or_insert((String::new(), due2.clone())); ent.0 = e.value(); } } }
                                            label { "Review due "
                                                input { r#type: "date", value: "{due1}", oninput: move |e| { let mut f = form.write(); let ent = f.entry(k2.clone()).or_insert((String::new(), String::new())); ent.1 = e.value(); } } }
                                            button { class: "btn btn-primary btn-sm", disabled: note.trim().chars().count() < 10,
                                                onclick: move |_| {
                                                    let (n, dd) = form.read().get(&k3).cloned().unwrap_or_default();
                                                    let (c, v, kk) = (c1.clone(), v1.clone(), k3.clone());
                                                    spawn(async move {
                                                        let msg = format!("Approved {kk}");
                                                        if act.run(Some(&msg), api::post(&format!("/v1/content/{c}/{v}/approve"), json!({ "note": n, "reviewDue": dd }))).await.is_some() { load(); }
                                                    });
                                                },
                                                "Approve"
                                            }
                                        }
                                    }
                                    if can_approve && st == "approved" {
                                        ReasonButton { label: "Retire", placeholder: "Reason for retiring (min 10 characters)", min: 10,
                                            onsubmit: move |note: String| {
                                                let (c, v, kk) = (c2.clone(), v2.clone(), k4.clone());
                                                spawn(async move {
                                                    let msg = format!("Retired {kk}");
                                                    if act.run(Some(&msg), api::post(&format!("/v1/content/{c}/{v}/retire"), json!({ "note": note }))).await.is_some() { load(); }
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            h4 { "Sources" }
            ul { class: "small",
                for (k, s) in sources.as_object().cloned().unwrap_or_default() {
                    li { key: "{k}", strong { {s.str_("title")} } {format!(" — {} ({}). ", s.str_("publisher"), s.str_("jurisdiction"))} em { {s.str_("licence")} } }
                }
            }
        }
    }
}
