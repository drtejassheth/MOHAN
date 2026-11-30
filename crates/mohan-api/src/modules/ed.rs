//! Med1a — ED registration, triage, board, flow, checklists, disposition; Med1b — trauma & MTP.
use crate::app::{AppState, Body_, Cx, St, created, ok, take, with_replay};
use crate::db::{P, RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::modules::tasks::{NewTask, insert_task};
use crate::modules::visits::{close_visit_for_episode, open_visit};
use crate::p;
use crate::platform::audit::{Audit, append_audit, audit_standalone};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use crate::platform::idempotency::{Claimed, begin_idempotent, finish, require_idempotency_key};
use crate::platform::outbox::{Emit, emit};
use axum::extract::{Path, Query};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::clinical::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/ed/episodes", post(register))
        .route("/v1/ed/arrivals", post(arrive))
        // The same one-step arrival, for any Medical section (Emergency or not).
        .route("/v1/arrivals", post(arrive))
        .route("/v1/ed/board", get(board))
        .route("/v1/ed/episodes/{id}", get(detail))
        .route("/v1/ed/episodes/{id}/triage", post(triage))
        .route("/v1/ed/triage/preview", post(triage_preview))
        .route("/v1/ed/episodes/{id}/move", post(move_))
        .route("/v1/ed/clinicians", get(clinicians))
        .route("/v1/ed/episodes/{id}/disposition", post(disposition))
        .route("/v1/ed/episodes/{id}/depart", post(depart))
        .route("/v1/ed/episodes/{id}/checklist", post(checklist))
        .route("/v1/ed/episodes/{id}/mlc", post(mlc))
        .route("/v1/ed/episodes/{id}/trauma", post(trauma))
        .route("/v1/ed/episodes/{id}/mtp/activate", post(mtp_activate))
        .route("/v1/ed/episodes/{id}/mtp/deactivate", post(mtp_deactivate))
        .route("/v1/ed/reference", get(reference))
}

fn yes() -> bool {
    true
}

// ---------------- Registration ----------------
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Register {
    known: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    given_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    family_name: Option<String>,
    sex_admin: String,
    #[serde(default)]
    age_years: Option<f64>,
    #[serde(default = "yes")]
    age_is_estimate: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    arrival_at: Option<String>,
    arrival_mode: String,
    presentation: String,
    complaint: String,
    #[serde(default)]
    mlc: bool,
    #[serde(default)]
    mass_casualty: bool,
}

/// Trim and validate a registration; returns the arrival time to record.
fn clean_register(b: &mut Register) -> ApiResult<String> {
    b.given_name = trim_opt(&b.given_name);
    b.family_name = trim_opt(&b.family_name);
    b.phone = trim_opt(&b.phone);
    b.complaint = b.complaint.trim().to_string();
    let mut errs = vec![];
    if let Some(g) = &b.given_name {
        check_len(&mut errs, "givenName", g, 1, 80);
    }
    if let Some(f) = &b.family_name {
        check_len(&mut errs, "familyName", f, 0, 80);
    }
    check_enum(&mut errs, "sexAdmin", &b.sex_admin, &["male", "female", "other", "unknown"]);
    check_num(&mut errs, "ageYears", b.age_years, 0.0, 129.0);
    if let Some(ph) = &b.phone {
        if !regex::Regex::new(r"^[0-9+ -]{6,20}$").unwrap().is_match(ph) {
            errs.push("phone: invalid".into());
        }
    }
    check_enum(&mut errs, "arrivalMode", &b.arrival_mode, &["walk_in", "ambulance", "police", "referred", "other"]);
    check_enum(&mut errs, "presentation", &b.presentation, &["medical", "trauma", "burn", "cardiac_arrest"]);
    check_len(&mut errs, "complaint", &b.complaint, 2, 300);
    finish_checks("Invalid registration", errs)?;
    if b.known && b.given_name.is_none() {
        return Err(ApiError::bad_request("Given name is required for a known patient (use unknown-patient registration otherwise)"));
    }
    if !b.known && (b.given_name.is_some() || b.family_name.is_some()) {
        return Err(ApiError::bad_request("Unknown-patient registration must not carry a name"));
    }
    Ok(plausible_time(b.arrival_at.as_deref(), "Arrival time")?.unwrap_or_else(now_iso))
}

struct Registered {
    patient_id: String,
    episode_id: String,
    episode_no: String,
    uhid: String,
    alias: Option<String>,
    visit_id: String,
    unit: &'static str,
}

/// Facts captured only by the one-step arrival.
#[derive(Default)]
struct ArrivalExtras {
    weight_kg: Option<f64>,
    weight_is_estimate: bool,
    mlc_reason: Option<String>,
}

struct NewPatient {
    id: String,
    uhid: String,
    alias: Option<String>,
}

/// Create the provisional patient (UHID; temporary alias when unidentified).
async fn insert_patient(q: &Tx<'_>, ctx: &Ctx, b: &Register, arrival_at: &str) -> ApiResult<NewPatient> {
    let fac = q.one("SELECT code FROM facility WHERE id = $1", &p![&ctx.facility_id]).await?;
    let yy = &arrival_at[2..4];
    let uhid = mohan_core::records::uhid_with_check(&format!("{}-{yy}-{:06}", fac.s("code"), next_seq(q, &ctx.facility_id, "uhid").await?));
    let alias = if b.known {
        None
    } else {
        let who = if b.sex_admin == "unknown" { "person" } else { b.sex_admin.as_str() };
        Some(format!("Unknown {who} {:04}", next_seq(q, &ctx.facility_id, "unknown_alias").await?))
    };
    let patient = q
        .one(
            "INSERT INTO patient (org_id, registered_facility_id, uhid, name_known, given_name, family_name, alias, sex_admin,
               age_estimate_years, age_is_estimate, phone, is_provisional, created_by, given_phonetic, family_phonetic)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,true,$12,$13,$14) RETURNING id",
            &p![&ctx.org_id, &ctx.facility_id, &uhid, b.known, b.given_name.clone(), b.family_name.clone(), alias.clone(), &b.sex_admin,
                b.age_years, b.age_is_estimate, b.phone.clone(), &ctx.user.id,
                b.given_name.as_deref().map(mohan_core::records::phonetic).filter(|k| !k.is_empty()),
                b.family_name.as_deref().map(mohan_core::records::phonetic).filter(|k| !k.is_empty())],
        )
        .await?;
    Ok(NewPatient { id: patient.s("id"), uhid, alias })
}

/// Open an ED episode for an existing patient (and, for medico-legal cases, the Adm1b task).
#[allow(clippy::too_many_arguments)]
async fn insert_episode(
    q: &Tx<'_>, ctx: &Ctx, patient_id: &str, arrival_at: &str, arrival_mode: &str, presentation: &str, complaint: &str, mlc: bool,
    mass_casualty: bool, x: &ArrivalExtras,
) -> ApiResult<(String, String)> {
    let episode_no = format!("ED-{}{}-{:05}", &arrival_at[2..4], &arrival_at[5..7], next_seq(q, &ctx.facility_id, "ed_episode").await?);
    let ep = match q
        .one(
            "INSERT INTO ed_episode (facility_id, patient_id, episode_no, arrival_at, arrival_mode, presentation, complaint, mlc, mass_casualty, created_by,
               weight_kg, weight_is_estimate, mlc_reason)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) RETURNING id",
            &p![&ctx.facility_id, patient_id, &episode_no, arrival_at, arrival_mode, presentation, complaint, mlc, mass_casualty, &ctx.user.id,
                x.weight_kg, x.weight_is_estimate, x.mlc_reason.clone()],
        )
        .await
    {
        Ok(r) => r,
        Err(e) if e.is_unique_violation() => return Err(ApiError::conflict("episode_open", "This patient already has an open emergency episode")),
        Err(e) => return Err(e),
    };
    let ep_id = ep.s("id");
    emit(q, ctx, Emit {
        kind: "EdEpisodeOpened", aggregate_type: "ed_episode", aggregate_id: &ep_id, aggregate_version: 1, origin_code: "Med1a", target_code: None,
        payload: json!({ "episodeId": ep_id, "presentation": presentation }),
    })
    .await?;
    if mlc {
        open_mlc_task(q, ctx, &ep_id, &episode_no).await?;
    }
    append_audit(q, &Audit::new("ed.register", "success").by(ctx).resource("ed_episode", &ep_id).details(json!({ "patientId": patient_id }))).await?;
    Ok((ep_id, episode_no))
}

/// An ED episode for a patient sent into Emergency from another section.
pub(crate) async fn open_episode_for(q: &Tx<'_>, ctx: &Ctx, patient_id: &str, presentation: &str, complaint: &str, arrival_mode: &str) -> ApiResult<(String, String)> {
    let mode = if ["walk_in", "ambulance", "police", "referred", "other"].contains(&arrival_mode) { arrival_mode } else { "other" };
    let complaint: String = complaint.chars().take(300).collect();
    insert_episode(q, ctx, patient_id, &now_iso(), mode, presentation, &complaint, false, false, &ArrivalExtras { weight_is_estimate: true, ..Default::default() })
        .await
}

/// Create the provisional patient (or use a returning one), the ED episode, its Emergency placement and
/// (for medico-legal cases) the Adm1b task.
async fn insert_registration(q: &Tx<'_>, ctx: &Ctx, b: &Register, arrival_at: &str, x: &ArrivalExtras, existing: Option<NewPatient>) -> ApiResult<Registered> {
    let pt = match existing {
        Some(p) => p,
        None => insert_patient(q, ctx, b, arrival_at).await?,
    };
    let (ep_id, episode_no) =
        insert_episode(q, ctx, &pt.id, arrival_at, &b.arrival_mode, &b.presentation, &b.complaint, b.mlc, b.mass_casualty, x).await?;
    let unit = emergency_unit(&b.presentation);
    let visit_id = open_visit(q, ctx, &pt.id, unit, &b.complaint, &b.arrival_mode, arrival_at, x.weight_kg, Some(&ep_id)).await?;
    Ok(Registered { patient_id: pt.id, episode_id: ep_id, episode_no, uhid: pt.uhid, alias: pt.alias, visit_id, unit })
}

async fn register(State(st): St, Extension(ctx): Cx, headers: HeaderMap, body: Result<Body_<Register>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:episode.register", res("ed_episode")).await?;
    let key = require_idempotency_key(&headers)?;
    let mut b = take(body, "Invalid registration")?;
    let arrival_at = clean_register(&mut b)?;
    let req = serde_json::to_value(&b).unwrap();

    let mut conn = st.db.conn().await?;
    let (q, claimed) = begin_idempotent(&mut conn, &ctx, &key, "ed.register", &req).await?;
    let claim = match claimed {
        Claimed::Replay { status, body } => return Ok(with_replay(status, body, true)),
        Claimed::New(c) => c,
    };
    let r = insert_registration(&q, &ctx, &b, &arrival_at, &ArrivalExtras { weight_is_estimate: true, ..Default::default() }, None).await?;
    let body = json!({ "episodeId": r.episode_id, "episodeNo": r.episode_no, "patientId": r.patient_id, "uhid": r.uhid, "alias": r.alias,
        "visitId": r.visit_id, "unit": r.unit });
    finish(&q, &ctx, &claim, 201, &body).await?;
    q.commit().await?;
    Ok(with_replay(201, body, false))
}

// ---------------- One-step arrival ----------------
/// Everything known at the door, entered once. The server then registers the patient, records triage,
/// places them in the right area, raises the cross-ring tasks and (for cardiac arrest) starts the code
/// clock — all in one transaction, so a half-registered arrival cannot exist.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Arrival {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    given_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    family_name: Option<String>,
    #[serde(default = "unknown_sex")]
    sex_admin: String,
    #[serde(default)]
    age_years: Option<f64>,
    #[serde(default = "yes")]
    age_is_estimate: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    arrival_at: Option<String>,
    #[serde(default = "walk_in")]
    arrival_mode: String,
    /// The section the patient goes to (Med1a–Med4d). Emergency sections open an ED episode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
    /// Older clients: an emergency presentation instead of a section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    presentation: Option<String>,
    complaint: String,
    /// A returning patient (found by search): the visit is registered for them instead of a new record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    patient_id: Option<String>,
    /// absent = decide from the medico-legal trigger list
    #[serde(default)]
    mlc: Option<bool>,
    #[serde(default)]
    mass_casualty: bool,
    #[serde(default)]
    weight_kg: Option<f64>,
    #[serde(default = "yes")]
    weight_is_estimate: bool,
    #[serde(default)]
    triage: Option<ArrivalTriage>,
    /// absent = start the code clock when the presentation is cardiac arrest and the user may run codes
    #[serde(default)]
    start_code: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code_location: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArrivalTriage {
    #[serde(default)]
    vitals: Vitals,
    #[serde(default)]
    red_flags: Vec<String>,
    #[serde(default)]
    needs_observation: Option<bool>,
    /// absent = take the protocol's suggestion (cardiac arrest is RED)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    final_category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    override_reason: Option<String>,
}

fn unknown_sex() -> String {
    "unknown".into()
}
fn walk_in() -> String {
    "walk_in".into()
}

async fn arrive(State(st): St, Extension(ctx): Cx, headers: HeaderMap, body: Result<Body_<Arrival>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:episode.register", res("ed_episode")).await?;
    let key = require_idempotency_key(&headers)?;
    let mut a = take(body, "Invalid arrival")?;
    a.given_name = trim_opt(&a.given_name).filter(|s| !s.is_empty());
    a.family_name = trim_opt(&a.family_name).filter(|s| !s.is_empty());
    a.phone = trim_opt(&a.phone).filter(|s| !s.is_empty());
    a.code_location = trim_opt(&a.code_location).filter(|s| !s.is_empty());
    let existing = match a.patient_id.clone() {
        Some(pid) => Some(returning_patient(&st, &ctx, &pid, &mut a).await?),
        None => None,
    };
    let known = a.given_name.is_some();
    if !known && a.family_name.is_some() {
        return Err(ApiError::bad_request("A family name needs a given name — leave both blank for an unidentified patient"));
    }
    let unit = match (&a.unit, &a.presentation) {
        (Some(u), _) => u.trim().to_string(),
        (None, Some(p)) => emergency_unit(p).to_string(),
        (None, None) => return Err(ApiError::bad_request("Choose the section the patient is going to")),
    };
    if !is_patient_unit(&unit) {
        return Err(ApiError::bad_request("unit: must be a Medical section (Med1a–Med4d)"));
    }
    let Some(presentation) = emergency_presentation(&unit) else {
        return arrive_in_section(&st, &ctx, &key, a, &unit, known, existing).await;
    };
    let mlc_hint = mlc_suggestion(presentation, &a.complaint, known);
    let mlc = a.mlc.unwrap_or(mlc_hint.is_some());
    let mut reg = Register {
        known,
        given_name: a.given_name.clone(),
        family_name: a.family_name.clone(),
        sex_admin: a.sex_admin.clone(),
        age_years: a.age_years,
        age_is_estimate: a.age_is_estimate,
        phone: a.phone.clone(),
        arrival_at: a.arrival_at.clone(),
        arrival_mode: a.arrival_mode.clone(),
        presentation: presentation.to_string(),
        complaint: a.complaint.clone(),
        mlc,
        mass_casualty: a.mass_casualty,
    };
    let arrival_at = clean_register(&mut reg)?;
    let mut errs = vec![];
    check_num(&mut errs, "weightKg", a.weight_kg, 0.3, 400.0);
    if let Some(l) = &a.code_location {
        check_len(&mut errs, "codeLocation", l, 2, 80);
    }
    finish_checks("Invalid arrival", errs)?;

    // Triage is recorded only by someone allowed to triage; a registration clerk's arrival stays "waiting".
    let triage = match a.triage.take() {
        Some(mut t) => {
            require_permission(&st.db, &ctx, "Med1a:triage.record", res("ed_triage")).await?;
            let suggestion = suggest_triage(&TriageInput {
                presentation: triage_presentation(&reg.presentation).into(),
                age_years: reg.age_years,
                vitals: t.vitals.core(),
                red_flags: t.red_flags.clone(),
                needs_observation: t.needs_observation,
            });
            let fin = t.final_category.take().or(suggestion.suggested.clone()).or((reg.presentation == "cardiac_arrest").then(|| "RED".to_string()));
            let Some(final_category) = fin else {
                return Err(ApiError::unprocessable(
                    "triage_category_required",
                    "The protocol cannot decide from these observations — choose a triage category, or register without triage",
                )
                .with(json!({ "suggestion": suggestion })));
            };
            let mut tb = TriageBody {
                age_years: reg.age_years,
                vitals: t.vitals,
                red_flags: t.red_flags,
                needs_observation: t.needs_observation,
                final_category,
                override_reason: t.override_reason,
                observed_at: None,
            };
            clean_triage(&mut tb)?;
            Some(tb)
        }
        None => None,
    };
    let start_code = match a.start_code {
        Some(true) => {
            require_permission(&st.db, &ctx, "Med1d:code.run", res("code_session")).await?;
            true
        }
        Some(false) => false,
        None => reg.presentation == "cardiac_arrest" && ctx.has("Med1d:code.run"),
    };

    let mut req = serde_json::to_value(&reg).unwrap();
    req["patientId"] = json!(a.patient_id);
    req["weightKg"] = json!(a.weight_kg);
    req["triage"] = json!(triage);
    req["startCode"] = json!(start_code);
    let mut conn = st.db.conn().await?;
    let (q, claimed) = begin_idempotent(&mut conn, &ctx, &key, "ed.arrive", &req).await?;
    let claim = match claimed {
        Claimed::Replay { status, body } => return Ok(with_replay(status, body, true)),
        Claimed::New(c) => c,
    };
    let mlc_reason = mlc.then(|| mlc_hint.unwrap_or("Marked at registration").to_string());
    let extras = ArrivalExtras { weight_kg: a.weight_kg, weight_is_estimate: a.weight_is_estimate, mlc_reason: mlc_reason.clone() };
    let returning = existing.is_some();
    let r = insert_registration(&q, &ctx, &reg, &arrival_at, &extras, existing).await?;
    let label = r.alias.clone().unwrap_or_else(|| [reg.given_name.clone(), reg.family_name.clone()].into_iter().flatten().collect::<Vec<_>>().join(" "));
    let mut done = vec![if returning { format!("Returning patient {label} · {}", r.uhid) } else { format!("Registered {label} · {}", r.uhid) }];
    let subject = Some(("ed_episode", r.episode_id.as_str()));

    // Unidentified patients: the front office is asked to establish identity; nobody has to remember to ask.
    if !known && !returning {
        insert_task(&q, &ctx, NewTask {
            origin_code: "Med1a", target_code: "Adm1a", priority: "routine",
            title: format!("Identify patient & complete registration — {label}, {}", r.episode_no), subject,
        })
        .await?;
        done.push("Front office: identify patient".into());
    }
    if mlc {
        done.push(format!("MLC ({}) → Medical Records", mlc_reason.clone().unwrap_or_default()));
    }

    let mut triage_out = Value::Null;
    if let Some(tb) = &triage {
        let ep = load_episode(&q, &ctx, &r.episode_id, true).await?;
        let t = apply_triage(&q, &ctx, &ep, tb, &now_iso()).await?;
        done.push(match &t.suggestion.suggested {
            Some(s) if *s == tb.final_category => format!("Triage {} — {}", tb.final_category, t.suggestion.reasons.join("; ")),
            Some(s) => format!("Triage {} (suggested {s})", tb.final_category),
            None => format!("Triage {}", tb.final_category),
        });
        if let Some(area) = triage_area(&tb.final_category) {
            done.push(format!("Moved to {area} area"));
        }
        triage_out = json!({ "id": t.id, "finalCategory": tb.final_category, "suggestion": t.suggestion });
    }

    let mut code_id = Value::Null;
    if start_code {
        let ep = load_episode(&q, &ctx, &r.episode_id, true).await?;
        let population = arrival_code_population(reg.age_years);
        let location = a.code_location.clone().unwrap_or_else(|| "ED resuscitation bay".into());
        let sid = crate::modules::codes::start_session(&q, &ctx, &ep, population, &location, &now_iso()).await?;
        done.push(format!("Code started ({population}) → resus"));
        code_id = json!(sid);
    }

    let ep = load_episode(&q, &ctx, &r.episode_id, false).await?;
    let body = json!({
        "episodeId": r.episode_id, "episodeNo": r.episode_no, "patientId": r.patient_id, "uhid": r.uhid, "alias": r.alias,
        "mlc": mlc, "mlcReason": mlc_reason, "triage": triage_out, "codeId": code_id,
        "status": ep.s("status"), "area": ep.s("area"), "done": done, "visitId": r.visit_id, "unit": r.unit,
    });
    finish(&q, &ctx, &claim, 201, &body).await?;
    q.commit().await?;
    Ok(with_replay(201, body, false))
}

/// Arrival to a non-emergency section (Outpatients, Inpatients, Diagnostics): register the patient and put
/// them on that section's list. Triage, medico-legal flags and codes belong to Emergency.
async fn arrive_in_section(st: &AppState, ctx: &Ctx, key: &str, a: Arrival, unit: &str, known: bool, existing: Option<NewPatient>) -> ApiResult<Response> {
    if a.triage.is_some() || a.start_code == Some(true) {
        return Err(ApiError::bad_request("Triage and codes are recorded in Emergency — choose an Emergency section, or leave them out"));
    }
    let mut reg = Register {
        known,
        given_name: a.given_name.clone(),
        family_name: a.family_name.clone(),
        sex_admin: a.sex_admin.clone(),
        age_years: a.age_years,
        age_is_estimate: a.age_is_estimate,
        phone: a.phone.clone(),
        arrival_at: a.arrival_at.clone(),
        arrival_mode: a.arrival_mode.clone(),
        presentation: "medical".into(), // validation only; no ED episode is opened
        complaint: a.complaint.clone(),
        mlc: false,
        mass_casualty: false,
    };
    let arrival_at = clean_register(&mut reg)?;
    let mut errs = vec![];
    check_num(&mut errs, "weightKg", a.weight_kg, 0.3, 400.0);
    finish_checks("Invalid arrival", errs)?;
    let mut req = serde_json::to_value(&reg).unwrap();
    req["unit"] = json!(unit);
    req["patientId"] = json!(a.patient_id);
    req["weightKg"] = json!(a.weight_kg);
    let mut conn = st.db.conn().await?;
    let (q, claimed) = begin_idempotent(&mut conn, ctx, key, "ed.arrive", &req).await?;
    let claim = match claimed {
        Claimed::Replay { status, body } => return Ok(with_replay(status, body, true)),
        Claimed::New(c) => c,
    };
    let returning = existing.is_some();
    let pt = match existing {
        Some(p) => p,
        None => insert_patient(&q, ctx, &reg, &arrival_at).await?,
    };
    let visit_id = open_visit(&q, ctx, &pt.id, unit, &reg.complaint, &reg.arrival_mode, &arrival_at, a.weight_kg, None).await?;
    let label = pt.alias.clone().unwrap_or_else(|| [reg.given_name.clone(), reg.family_name.clone()].into_iter().flatten().collect::<Vec<_>>().join(" "));
    let unit_name = mohan_core::subdivision_name(unit);
    let mut done = vec![if returning { format!("Returning patient {label} · {}", pt.uhid) } else { format!("Registered {label} · {}", pt.uhid) }];
    if !known && !returning {
        insert_task(&q, ctx, NewTask {
            origin_code: "Adm1a", target_code: "Adm1a", priority: "routine",
            title: format!("Identify patient & complete registration — {label} (in {unit_name})"),
            subject: Some(("patient_visit", &visit_id)),
        })
        .await?;
        done.push("Front office: identify patient".into());
    }
    done.push(format!("Added to {unit_name}"));
    append_audit(&q, &Audit::new("patient.register", "success").by(ctx).resource("patient_visit", &visit_id)
        .details(json!({ "patientId": pt.id, "unit": unit, "known": known }))).await?;
    let body = json!({
        "visitId": visit_id, "unit": unit, "patientId": pt.id, "uhid": pt.uhid, "alias": pt.alias,
        "episodeId": null, "codeId": null, "done": done,
    });
    finish(&q, ctx, &claim, 201, &body).await?;
    q.commit().await?;
    Ok(with_replay(201, body, false))
}

/// Load a returning patient for an arrival: their recorded details stand in for the form's, and a patient
/// who is still in the hospital is not registered twice.
async fn returning_patient(st: &AppState, ctx: &Ctx, id: &str, a: &mut Arrival) -> ApiResult<NewPatient> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Patient"));
    }
    require_permission(&st.db, ctx, "Adm1a:patient.read", res_id("patient", id)).await?;
    let p = st
        .db
        .opt(
            "SELECT id, uhid, alias, name_known, given_name, family_name, sex_admin, age_estimate_years::float AS age, age_is_estimate, phone
               FROM patient WHERE id = $1 AND org_id = $2",
            &p![id, &ctx.org_id],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("Patient"))?;
    if let Some(v) = st.db.opt("SELECT unit_code FROM patient_visit WHERE patient_id = $1 AND status = 'active'", &p![id]).await? {
        return Err(ApiError::conflict(
            "already_here",
            format!("This patient is already in {} — open them there, or send them on from that list", mohan_core::subdivision_name(&v.s("unit_code"))),
        ));
    }
    a.given_name = p.os("given_name");
    a.family_name = p.os("family_name");
    a.sex_admin = p.s("sex_admin");
    a.age_years = p.f("age").or(a.age_years);
    a.age_is_estimate = p.b("age_is_estimate");
    a.phone = p.os("phone");
    Ok(NewPatient { id: p.s("id"), uhid: p.s("uhid"), alias: p.os("alias") })
}

/// The triage rules distinguish only trauma-type and medical-type presentations.
fn triage_presentation(episode_presentation: &str) -> &'static str {
    if episode_presentation == "medical" || episode_presentation == "cardiac_arrest" { "medical" } else { "trauma" }
}

// ---------------- Board ----------------
#[derive(Deserialize)]
struct BoardQuery {
    include: Option<String>,
    /// Emergency section (Med1a–d). Med1a or absent = the whole department.
    unit: Option<String>,
}

async fn board(State(st): St, Extension(ctx): Cx, Query(qs): Query<BoardQuery>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:board.view", res("ed_board")).await?;
    let recent = if qs.include.as_deref() == Some("recent") { "OR e.departed_at > now() - interval '24 hours'" } else { "" };
    let unit = qs.unit.filter(|u| emergency_presentation(u).is_some() && u != "Med1a");
    let unit_filter = if unit.is_some() { "AND v.unit_code = $2" } else { "" };
    let mut params = p![&ctx.facility_id];
    if let Some(u) = &unit {
        params.push(u.into());
    }
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT e.id, e.episode_no AS "episodeNo", e.arrival_at AS "arrivalAt", e.arrival_mode AS "arrivalMode", e.presentation, e.complaint,
                          e.mlc, e.status, e.area, e.triage_category AS "triageCategory", e.triaged_at AS "triagedAt", e.version,
                          e.disposition, e.departed_at AS "departedAt",
                          p.uhid, {PATIENT_LABEL} AS "patientLabel", p.name_known AS "nameKnown", p.is_provisional AS "provisional",
                          p.age_estimate_years::float AS "ageYears", p.age_is_estimate AS "ageIsEstimate", p.sex_admin AS "sex",
                          d.display_name AS "doctor", v.unit_code AS "unitCode", v.id AS "visitId", v.version AS "visitVersion",
                          EXISTS (SELECT 1 FROM mtp_activation m WHERE m.episode_id = e.id AND m.deactivated_at IS NULL) AS "mtpActive",
                          (SELECT c.id FROM code_session c WHERE c.episode_id = e.id AND c.status = 'active' LIMIT 1) AS "activeCodeId",
                          (SELECT b.care_level FROM burn_assessment b WHERE b.episode_id = e.id ORDER BY b.recorded_at DESC LIMIT 1) AS "burnCareLevel",
                          (SELECT count(*)::int FROM task t WHERE t.subject_type = 'ed_episode' AND t.subject_id = e.id AND t.status NOT IN ('completed','cancelled','compensated')) AS "openTasks"
                     FROM ed_episode e JOIN patient p ON p.id = e.patient_id LEFT JOIN app_user d ON d.id = e.assigned_doctor_id
                     LEFT JOIN LATERAL (SELECT pv.id, pv.unit_code, pv.version FROM patient_visit pv WHERE pv.ed_episode_id = e.id ORDER BY pv.status = 'active' DESC LIMIT 1) v ON true
                    WHERE e.facility_id = $1 AND (e.status <> 'departed' {recent}) {unit_filter}
                    ORDER BY (e.status = 'departed'), CASE e.triage_category WHEN 'RED' THEN 0 WHEN 'YELLOW' THEN 2 WHEN 'GREEN' THEN 3 ELSE 1 END, e.arrival_at"#
            ),
            &params,
        )
        .await?;
    Ok(ok(json!({ "episodes": rows, "serverTime": now_iso() })))
}

// ---------------- Episode detail ----------------
async fn detail(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:board.view", res_id("ed_episode", &id)).await?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, false).await?;
    let id = ep.s("id");
    let q1 = |sql: String| {
        let id = id.clone();
        let q = &q;
        async move { q.rows(&sql, &p![id]).await }
    };
    let episode = q1(r#"SELECT e.id, e.episode_no AS "episodeNo", e.arrival_at AS "arrivalAt", e.arrival_mode AS "arrivalMode",
        e.presentation, e.complaint, e.mlc, e.mlc_reason AS "mlcReason", e.weight_kg::float AS "weightKg", e.weight_is_estimate AS "weightIsEstimate",
        e.mass_casualty AS "massCasualty", e.status, e.area, e.triage_category AS "triageCategory",
        e.triaged_at AS "triagedAt", e.assigned_doctor_id AS "assignedDoctorId", d.display_name AS "doctor", e.disposition,
        e.disposition_note AS "dispositionNote", e.disposition_at AS "dispositionAt", e.departed_at AS "departedAt", e.version
      FROM ed_episode e LEFT JOIN app_user d ON d.id = e.assigned_doctor_id WHERE e.id = $1"#.into()).await?;
    let patient = q1(format!(r#"SELECT p.id, p.uhid, {PATIENT_LABEL} AS label, p.name_known AS "nameKnown", p.given_name AS "givenName",
        p.family_name AS "familyName", p.sex_admin AS sex, p.age_estimate_years::float AS "ageYears", p.age_is_estimate AS "ageIsEstimate",
        p.is_provisional AS provisional FROM patient p JOIN ed_episode e ON e.patient_id = p.id WHERE e.id = $1"#)).await?;
    let triage = q1(r#"SELECT t.id, t.inputs, t.suggested, t.suggestion_status AS "suggestionStatus", t.reasons, t.missing,
        t.final_category AS "finalCategory", t.override_reason AS "overrideReason", t.observed_at AS "observedAt", t.recorded_at AS "recordedAt",
        t.protocol_code AS "protocolCode", t.protocol_version AS "protocolVersion", u.display_name AS "assessedBy"
      FROM triage_assessment t JOIN app_user u ON u.id = t.assessed_by WHERE t.episode_id = $1 ORDER BY t.recorded_at DESC"#.into()).await?;
    let movements = q1(r#"SELECT m.field, m.from_value AS "from", m.to_value AS "to", m.reason, m.at, u.display_name AS actor
      FROM ed_movement m JOIN app_user u ON u.id = m.actor_id WHERE m.episode_id = $1 ORDER BY m.id"#.into()).await?;
    let checklist = q1(r#"SELECT DISTINCT ON (c.checklist_code, c.item_id) c.checklist_code AS "checklistCode", c.item_id AS "itemId",
        c.state, c.note, c.recorded_at AS "recordedAt", u.display_name AS "recordedBy"
      FROM checklist_entry c JOIN app_user u ON u.id = c.recorded_by WHERE c.episode_id = $1 ORDER BY c.checklist_code, c.item_id, c.id DESC"#.into()).await?;
    let trauma = q1(r#"SELECT t.id, t.mechanism, t.injury_at AS "injuryAt", t.injury_place AS "injuryPlace", t.occupational,
        t.gcs_e AS "gcsE", t.gcs_v AS "gcsV", t.gcs_m AS "gcsM", t.gcs_total AS "gcsTotal", t.shock_inputs AS "shockInputs",
        t.shock_class AS "shockClass", t.response, t.pathways, t.notes, t.recorded_at AS "recordedAt", u.display_name AS "recordedBy"
      FROM trauma_assessment t JOIN app_user u ON u.id = t.recorded_by WHERE t.episode_id = $1 ORDER BY t.recorded_at DESC"#.into()).await?;
    let mtp = q1(r#"SELECT m.id, m.reason, m.shock_class AS "shockClass", m.activated_at AS "activatedAt", a.display_name AS "activatedBy",
        m.deactivated_at AS "deactivatedAt", m.deactivation_reason AS "deactivationReason", m.task_id AS "taskId"
      FROM mtp_activation m JOIN app_user a ON a.id = m.activated_by WHERE m.episode_id = $1 ORDER BY m.activated_at DESC"#.into()).await?;
    let burns = q1(r#"SELECT b.id, b.injury_at AS "injuryAt", b.mechanism, b.age_years::float AS "ageYears", b.weight_kg::float AS "weightKg",
        b.method, b.age_band AS "ageBand", b.regions, b.palms, b.tbsa::float AS tbsa, b.tbsa_detail AS "tbsaDetail", b.flags,
        b.regular_dressing AS "regularDressing", b.care_level AS "careLevel", b.care_reasons AS "careReasons", b.recorded_at AS "recordedAt",
        u.display_name AS "recordedBy" FROM burn_assessment b JOIN app_user u ON u.id = b.recorded_by WHERE b.episode_id = $1 ORDER BY b.recorded_at DESC"#.into()).await?;
    let fluid_plans = q1(r#"SELECT f.id, f.assessment_id AS "assessmentId", f.protocol_code AS "protocolCode", f.protocol_version AS "protocolVersion",
        f.inputs, f.result, f.status, f.created_at AS "createdAt", c.display_name AS "createdBy", f.authorized_at AS "authorizedAt",
        a.display_name AS "authorizedBy", f.authorization_note AS "authorizationNote"
      FROM burn_fluid_plan f JOIN app_user c ON c.id = f.created_by LEFT JOIN app_user a ON a.id = f.authorized_by
      WHERE f.episode_id = $1 ORDER BY f.created_at DESC"#.into()).await?;
    let fluids = q1(r#"SELECT f.id, f.kind, f.fluid, f.volume_ml AS "volumeMl", f.started_at AS "startedAt", f.ended_at AS "endedAt",
        u.display_name AS "recordedBy", f.recorded_at AS "recordedAt", f.voided_at AS "voidedAt", f.void_reason AS "voidReason"
      FROM fluid_administration f JOIN app_user u ON u.id = f.recorded_by WHERE f.episode_id = $1 ORDER BY f.started_at"#.into()).await?;
    let sepsis = q1(r#"SELECT s.criteria, s.counted, s.suspected, s.notes, s.recorded_at AS "recordedAt", u.display_name AS "recordedBy"
      FROM burn_sepsis_screen s JOIN app_user u ON u.id = s.recorded_by WHERE s.episode_id = $1 ORDER BY s.recorded_at DESC"#.into()).await?;
    let codes = q1(r#"SELECT c.id, c.status, c.outcome, c.started_at AS "startedAt", c.ended_at AS "endedAt", c.location
      FROM code_session c WHERE c.episode_id = $1 ORDER BY c.started_at DESC"#.into()).await?;
    let tasks = q1(r#"SELECT t.id, t.origin_code AS "originCode", t.target_code AS "targetCode", t.title, t.priority, t.status,
        t.updated_at AS "updatedAt" FROM task t WHERE t.subject_type = 'ed_episode' AND t.subject_id = $1 ORDER BY t.created_at"#.into()).await?;
    let visit = q1(r#"SELECT v.id, v.unit_code AS "unitCode", v.status, v.version, v.unit_since AS "unitSince" FROM patient_visit v
      WHERE v.ed_episode_id = $1 ORDER BY v.status = 'active' DESC LIMIT 1"#.into()).await?;
    let content = q.rows("SELECT code, version, status FROM clinical_content_version", &[]).await?;
    q.commit().await?;
    drop(conn);
    audit_standalone(&st.db, &Audit::new("ed_episode.read", "success").by(&ctx).resource("ed_episode", &id)).await?;
    Ok(ok(json!({
        "episode": episode.first(), "patient": patient.first(), "triage": triage, "movements": movements, "checklist": checklist,
        "trauma": trauma, "mtp": mtp, "burns": burns, "fluidPlans": fluid_plans, "fluids": fluids, "sepsis": sepsis,
        "codes": codes, "tasks": tasks, "content": content, "visit": visit.first(),
    })))
}

// ---------------- Triage ----------------
#[derive(Deserialize, Serialize, Clone, Default)]
#[serde(deny_unknown_fields)]
struct Vitals {
    #[serde(default)]
    spo2: Option<f64>,
    #[serde(default)]
    sbp: Option<f64>,
    #[serde(default)]
    hr: Option<f64>,
    #[serde(default)]
    rr: Option<f64>,
    #[serde(default)]
    gcs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    temp: Option<f64>,
}

impl Vitals {
    fn check(&self, errs: &mut Vec<String>) {
        check_num(errs, "vitals.spo2", self.spo2, 0.0, 100.0);
        check_num(errs, "vitals.sbp", self.sbp, 0.0, 350.0);
        check_num(errs, "vitals.hr", self.hr, 0.0, 350.0);
        check_num(errs, "vitals.rr", self.rr, 0.0, 120.0);
        check_num(errs, "vitals.gcs", self.gcs, 3.0, 15.0);
        check_num(errs, "vitals.temp", self.temp, 25.0, 45.0);
    }
    fn core(&self) -> TriageVitals {
        TriageVitals { spo2: self.spo2, sbp: self.sbp, hr: self.hr, rr: self.rr, gcs: self.gcs }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TriageBody {
    #[serde(default)]
    age_years: Option<f64>,
    vitals: Vitals,
    #[serde(default)]
    red_flags: Vec<String>,
    #[serde(default)]
    needs_observation: Option<bool>,
    final_category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    override_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    observed_at: Option<String>,
}

fn check_flags(errs: &mut Vec<String>, flags: &[String]) {
    if flags.len() > 20 || flags.iter().any(|f| f.chars().count() > 40) {
        errs.push("redFlags: too many or too long".into());
    }
}

/// Trim and validate a triage body (shared by the triage screen and the one-step arrival).
fn clean_triage(b: &mut TriageBody) -> ApiResult<()> {
    b.override_reason = trim_opt(&b.override_reason).filter(|r| !r.is_empty());
    let mut errs = vec![];
    check_num(&mut errs, "ageYears", b.age_years, 0.0, 129.0);
    b.vitals.check(&mut errs);
    check_flags(&mut errs, &b.red_flags);
    check_enum(&mut errs, "finalCategory", &b.final_category, TRIAGE_CATEGORIES);
    if let Some(r) = &b.override_reason {
        check_len(&mut errs, "overrideReason", r, 5, 500);
    }
    finish_checks("Invalid triage", errs)?;
    let v_err = validate_vitals(&b.vitals.core());
    if !v_err.is_empty() {
        return Err(ApiError::bad_request(v_err.join("; ")));
    }
    if let Some(f) = b.red_flags.iter().find(|f| !TRAUMA_RED_FLAGS.iter().any(|(id, _)| id == f)) {
        return Err(ApiError::bad_request(format!("Unknown red flag {f}")));
    }
    Ok(())
}

struct TriageDone {
    id: String,
    suggestion: TriageSuggestion,
}

/// Record a triage assessment against a locked, open episode and move the patient accordingly.
async fn apply_triage(q: &Tx<'_>, ctx: &Ctx, ep: &Value, b: &TriageBody, observed_at: &str) -> ApiResult<TriageDone> {
    let presentation = triage_presentation(&ep.s("presentation"));
    let age = b.age_years.or(ep.f("age_estimate_years"));
    let s = suggest_triage(&TriageInput {
        presentation: presentation.into(),
        age_years: age,
        vitals: b.vitals.core(),
        red_flags: b.red_flags.clone(),
        needs_observation: b.needs_observation,
    });
    if let Some(sug) = &s.suggested {
        if *sug != b.final_category && b.override_reason.is_none() {
            return Err(ApiError::unprocessable(
                "override_reason_required",
                format!("Protocol suggests {sug}; a reason is required to assign {}", b.final_category),
            )
            .with(json!({ "suggestion": s })));
        }
    }
    let mut inputs = serde_json::to_value(b).unwrap();
    inputs["presentation"] = json!(presentation);
    inputs["ageYears"] = json!(age);
    let ep_id = ep.s("id");
    let t = q
        .one(
            "INSERT INTO triage_assessment (episode_id, protocol_code, protocol_version, inputs, suggested, suggestion_status, reasons, missing,
               final_category, override_reason, assessed_by, observed_at)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) RETURNING id",
            &[
                P::from(&ep_id), TRIAGE_PROTOCOL.code.into(), TRIAGE_PROTOCOL.version.into(), P::json(&inputs), P::opt(s.suggested.clone()),
                (&s.status).into(), P::arr(&s.reasons), P::arr(&s.missing), (&b.final_category).into(), P::opt(b.override_reason.clone()),
                (&ctx.user.id).into(), observed_at.into(),
            ],
        )
        .await?;
    let mut changes: Vec<(&str, Option<String>, String)> = vec![];
    let mut status = ep.s("status");
    if status == "waiting" {
        status = "triaged".into();
        changes.push(("status", Some("waiting".into()), "triaged".into()));
    }
    let mut area = ep.s("area");
    let target_area = triage_area(&b.final_category).unwrap_or("triage").to_string();
    if ["triage", "red", "yellow", "green"].contains(&area.as_str()) && area != target_area && area != "resus" {
        changes.push(("area", Some(area.clone()), target_area.clone()));
        area = target_area;
    }
    q.exec(
        "UPDATE ed_episode SET triage_category = $2, triaged_at = COALESCE(triaged_at, $3), status = $4, area = $5, version = version + 1 WHERE id = $1",
        &p![&ep_id, &b.final_category, observed_at, &status, &area],
    )
    .await?;
    for (field, from, to) in &changes {
        q.exec(
            "INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6)",
            &p![&ep_id, *field, from.clone(), to, format!("Triage {}", b.final_category), &ctx.user.id],
        )
        .await?;
    }
    if let Some(prev) = ep.os("triage_category").filter(|c| *c != b.final_category) {
        emit(q, ctx, Emit {
            kind: "TriageCategoryChanged", aggregate_type: "ed_episode", aggregate_id: &ep_id, aggregate_version: ep.i("version") + 1,
            origin_code: "Med1a", target_code: None, payload: json!({ "from": prev, "to": b.final_category }),
        })
        .await?;
    }
    append_audit(q, &Audit::new("ed.triage", "success").by(ctx).resource("ed_episode", &ep_id).reason(b.override_reason.clone())
        .details(json!({ "suggested": s.suggested, "final": b.final_category }))).await?;
    Ok(TriageDone { id: t.s("id"), suggestion: s })
}

async fn triage(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<TriageBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:triage.record", res_id("ed_episode", &id)).await?;
    let mut b = take(body, "Invalid triage")?;
    clean_triage(&mut b)?;
    let observed_at = plausible_time(b.observed_at.as_deref(), "Observation time")?.unwrap_or_else(now_iso);

    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, true).await?;
    assert_open(&ep)?;
    let t = apply_triage(&q, &ctx, &ep, &b, &observed_at).await?;
    let cs = content_status(&q, TRIAGE_PROTOCOL.code, TRIAGE_PROTOCOL.version).await?;
    q.commit().await?;
    Ok(created(json!({ "id": t.id, "suggestion": t.suggestion, "finalCategory": b.final_category, "contentStatus": cs })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Preview {
    presentation: String,
    #[serde(default)]
    age_years: Option<f64>,
    vitals: Vitals,
    red_flags: Vec<String>,
    needs_observation: Option<bool>,
}

/// Preview a triage suggestion without recording it (for live UI feedback).
async fn triage_preview(State(st): St, Extension(ctx): Cx, body: Result<Body_<Preview>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:triage.record", res("ed_triage")).await?;
    let b = take(body, "Invalid triage preview")?;
    let mut errs = vec![];
    check_enum(&mut errs, "presentation", &b.presentation, &["medical", "trauma"]);
    b.vitals.check(&mut errs);
    check_flags(&mut errs, &b.red_flags);
    finish_checks("Invalid triage preview", errs)?;
    Ok(ok(suggest_triage(&TriageInput {
        presentation: b.presentation,
        age_years: b.age_years,
        vitals: b.vitals.core(),
        red_flags: b.red_flags,
        needs_observation: b.needs_observation,
    })))
}

// ---------------- Flow ----------------
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Move {
    expected_version: i64,
    #[serde(default)]
    area: Option<String>,
    #[serde(default)]
    to_treatment: Option<bool>,
    /// absent = unchanged; null = unassign
    #[serde(default, deserialize_with = "double_option")]
    assigned_doctor_id: Option<Option<String>>,
    #[serde(default)]
    reason: Option<String>,
}

fn double_option<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Ok(Some(Option::<String>::deserialize(d)?))
}

async fn move_(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Move>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:episode.update", res_id("ed_episode", &id)).await?;
    let mut b = take(body, "Invalid move")?;
    b.reason = trim_opt(&b.reason).filter(|r| !r.is_empty());
    let mut errs = vec![];
    if b.expected_version < 1 {
        errs.push("expectedVersion: must be positive".into());
    }
    if let Some(a) = &b.area {
        check_enum(&mut errs, "area", a, &["triage", "red", "yellow", "green", "resus", "observation"]);
    }
    if let Some(Some(d)) = &b.assigned_doctor_id {
        if !is_uuid(d) {
            errs.push("assignedDoctorId: must be a UUID".into());
        }
    }
    if let Some(r) = &b.reason {
        check_len(&mut errs, "reason", r, 0, 300);
    }
    finish_checks("Invalid move", errs)?;

    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, true).await?;
    assert_open(&ep)?;
    assert_version(&ep, b.expected_version)?;
    let ep_id = ep.s("id");
    let mut changes: Vec<(&str, Option<String>, Option<String>)> = vec![];
    let (mut area, mut status, mut doctor) = (ep.s("area"), ep.s("status"), ep.os("assigned_doctor_id"));
    if let Some(a) = &b.area {
        if *a != area {
            changes.push(("area", Some(area.clone()), Some(a.clone())));
            area = a.clone();
        }
    }
    if b.to_treatment == Some(true) {
        if !["waiting", "triaged"].contains(&status.as_str()) {
            return Err(ApiError::unprocessable("invalid_transition", format!("Cannot start treatment from {status}")));
        }
        if status == "waiting" && ep.os("triage_category").is_none() && ep.s("presentation") != "cardiac_arrest" && b.reason.is_none() {
            // Resuscitation never waits for triage paperwork, but the skip is recorded.
            return Err(ApiError::bad_request("Reason required to start treatment before triage"));
        }
        changes.push(("status", Some(status.clone()), Some("in_treatment".into())));
        status = "in_treatment".into();
    }
    if let Some(new_doc) = &b.assigned_doctor_id {
        if *new_doc != doctor {
            if let Some(d) = new_doc {
                let ok_ = q
                    .opt(
                        "SELECT 1 AS ok FROM user_role ur JOIN role_permission rp ON rp.role_code = ur.role_code
                          WHERE ur.user_id = $1 AND ur.facility_id = $2 AND rp.permission_code = 'Med1a:disposition.record'",
                        &p![d, &ctx.facility_id],
                    )
                    .await?;
                if ok_.is_none() {
                    return Err(ApiError::bad_request("Assigned clinician must hold ED doctor privileges at this facility"));
                }
            }
            changes.push(("doctor", doctor.clone(), new_doc.clone()));
            doctor = new_doc.clone();
        }
    }
    if changes.is_empty() {
        return Err(ApiError::bad_request("Nothing to change"));
    }
    q.exec("UPDATE ed_episode SET area = $2, status = $3, assigned_doctor_id = $4, version = version + 1 WHERE id = $1", &p![&ep_id, &area, &status, doctor.clone()])
        .await?;
    for (field, from, to) in &changes {
        q.exec(
            "INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6)",
            &p![&ep_id, *field, from.clone(), to.clone(), b.reason.clone(), &ctx.user.id],
        )
        .await?;
    }
    let details: serde_json::Map<String, Value> = changes.iter().map(|(f, _, t)| (f.to_string(), json!(t))).collect();
    append_audit(&q, &Audit::new("ed.move", "success").by(&ctx).resource("ed_episode", &ep_id).reason(b.reason.clone()).details(Value::Object(details)))
        .await?;
    q.commit().await?;
    Ok(ok(json!({ "version": ep.i("version") + 1, "area": area, "status": status, "assignedDoctorId": doctor })))
}

async fn clinicians(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:board.view", res("ed_board")).await?;
    let rows = st
        .db
        .rows(
            "SELECT DISTINCT u.id, u.display_name AS name FROM app_user u JOIN user_role ur ON ur.user_id = u.id
               JOIN role_permission rp ON rp.role_code = ur.role_code
              WHERE ur.facility_id = $1 AND rp.permission_code = 'Med1a:disposition.record' AND u.status = 'active' ORDER BY name",
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "clinicians": rows })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Disposition {
    expected_version: i64,
    disposition: String,
    note: String,
    /// For "admit": the section asked to take the patient (default Wards, Med3a).
    #[serde(default)]
    admit_to: Option<String>,
}

async fn disposition(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Disposition>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:disposition.record", res_id("ed_episode", &id)).await?;
    let mut b = take(body, "Invalid disposition")?;
    b.note = b.note.trim().to_string();
    let mut errs = vec![];
    check_enum(&mut errs, "disposition", &b.disposition, &["admit", "transfer_out", "discharge", "lama", "absconded", "death", "to_ot"]);
    check_len(&mut errs, "note", &b.note, 3, 1000);
    if b.expected_version < 1 {
        errs.push("expectedVersion: must be positive".into());
    }
    finish_checks("Invalid disposition", errs)?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, true).await?;
    assert_open(&ep)?;
    assert_version(&ep, b.expected_version)?;
    if ep.s("status") == "disposition_decided" {
        return Err(ApiError::conflict("already_decided", "Disposition already recorded — revise via a new decision after review"));
    }
    let ep_id = ep.s("id");
    let active_code = q.opt("SELECT 1 AS x FROM code_session WHERE episode_id = $1 AND status = 'active'", &p![&ep_id]).await?.is_some();
    if active_code && b.disposition != "death" {
        return Err(ApiError::conflict("code_active", "End the active code before recording disposition"));
    }
    q.exec(
        "UPDATE ed_episode SET disposition = $2, disposition_note = $3, disposition_at = now(), status = 'disposition_decided', version = version + 1 WHERE id = $1",
        &p![&ep_id, &b.disposition, &b.note],
    )
    .await?;
    q.exec(
        "INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6)",
        &p![&ep_id, "disposition", P::Null, &b.disposition, &b.note, &ctx.user.id],
    )
    .await?;
    let no = ep.s("episode_no");
    let subject = Some(("ed_episode", ep_id.as_str()));
    match b.disposition.as_str() {
        "admit" => {
            let pr = if ep.os("triage_category").as_deref() == Some("RED") { "urgent" } else { "routine" };
            insert_task(&q, &ctx, NewTask { origin_code: "Med1a", target_code: "Adm1a", priority: pr, title: format!("Admission & bed allocation — {no}"), subject }).await?;
            // The ward sees the request on its screen and admits the patient into a bed from there.
            let target = b.admit_to.clone().unwrap_or_else(|| "Med3a".into());
            crate::modules::wards::request_admission(&q, &ctx, &ep_id, &target, &b.note).await?;
        }
        "to_ot" => {
            insert_task(&q, &ctx, NewTask { origin_code: "Med1a", target_code: "Med3b", priority: "urgent", title: format!("Emergency OT request — {no}"), subject }).await?;
        }
        "death" => {
            insert_task(&q, &ctx, NewTask {
                origin_code: "Med1a", target_code: "Adm1b", priority: "urgent",
                title: format!("Death in ED — MCCD / registration / mortuary handover — {no}"), subject,
            })
            .await?;
        }
        _ => {}
    }
    emit(&q, &ctx, Emit {
        kind: "EdDispositionDecided", aggregate_type: "ed_episode", aggregate_id: &ep_id, aggregate_version: ep.i("version") + 1,
        origin_code: "Med1a", target_code: None, payload: json!({ "disposition": b.disposition }),
    })
    .await?;
    append_audit(&q, &Audit::new("ed.disposition", "success").by(&ctx).resource("ed_episode", &ep_id).details(json!({ "disposition": b.disposition })))
        .await?;
    q.commit().await?;
    Ok(ok(json!({ "version": ep.i("version") + 1, "status": "disposition_decided" })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Versioned {
    expected_version: i64,
}

/// Record that the patient has physically left the ED (locked episode with a disposition): status, movement,
/// bay-cleaning task (Mnt3a) and event. Used by the Departed button and by sending a patient on to another section.
pub(crate) async fn depart_episode(q: &Tx<'_>, ctx: &Ctx, ep: &Value) -> ApiResult<()> {
    let ep_id = ep.s("id");
    let area = ep.s("area");
    q.exec("UPDATE ed_episode SET status = 'departed', departed_at = now(), version = version + 1 WHERE id = $1", &p![&ep_id]).await?;
    q.exec(
        "INSERT INTO ed_movement (episode_id, field, from_value, to_value, actor_id) VALUES ($1,$2,$3,$4,$5)",
        &p![&ep_id, "status", ep.s("status"), "departed", &ctx.user.id],
    )
    .await?;
    insert_task(q, ctx, NewTask {
        origin_code: "Med1a", target_code: "Mnt3a",
        priority: if area == "red" || area == "resus" { "urgent" } else { "routine" },
        title: format!("Clean ED {area} bay after departure ({})", ep.s("episode_no")),
        subject: Some(("ed_episode", &ep_id)),
    })
    .await?;
    emit(q, ctx, Emit {
        kind: "EdPatientDeparted", aggregate_type: "ed_episode", aggregate_id: &ep_id, aggregate_version: ep.i("version") + 1,
        origin_code: "Med1a", target_code: None, payload: json!({ "area": area }),
    })
    .await?;
    Ok(())
}

/// Actual departure is a separate fact from the disposition decision; it triggers bay cleaning (Mnt3a).
async fn depart(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Versioned>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:episode.update", res_id("ed_episode", &id)).await?;
    let b = take(body, "Invalid departure")?;
    if b.expected_version < 1 {
        return Err(ApiError::bad_request("Invalid departure"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, true).await?;
    assert_version(&ep, b.expected_version)?;
    if ep.s("status") != "disposition_decided" {
        return Err(ApiError::unprocessable("invalid_transition", "Record a disposition before departure"));
    }
    let ep_id = ep.s("id");
    depart_episode(&q, &ctx, &ep).await?;
    close_visit_for_episode(&q, &ep_id, &format!("Left ED: {}", ep.s("disposition"))).await?;
    append_audit(&q, &Audit::new("ed.depart", "success").by(&ctx).resource("ed_episode", &ep_id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "version": ep.i("version") + 1, "status": "departed" })))
}

// ---------------- Checklists ----------------
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChecklistEntry {
    checklist_code: String,
    item_id: String,
    state: String,
    #[serde(default)]
    note: Option<String>,
}

async fn checklist(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ChecklistEntry>, ApiError>) -> ApiResult<Response> {
    let mut b = take(body, "Invalid checklist entry")?;
    b.note = trim_opt(&b.note);
    let mut errs = vec![];
    check_len(&mut errs, "checklistCode", &b.checklist_code, 0, 60);
    check_len(&mut errs, "itemId", &b.item_id, 0, 40);
    check_enum(&mut errs, "state", &b.state, &["done", "not_done", "not_applicable"]);
    if let Some(n) = &b.note {
        check_len(&mut errs, "note", n, 0, 300);
    }
    finish_checks("Invalid checklist entry", errs)?;
    let Some(def) = find_checklist(&b.checklist_code).filter(|_| checklist_item_ids(&b.checklist_code).contains(&b.item_id.as_str())) else {
        return Err(ApiError::bad_request("Unknown checklist or item"));
    };
    let perm = match def.owner_code {
        "Med1b" => "Med1b:trauma.record",
        "Med1c" => "Med1c:burn.assess",
        _ => "Med1a:episode.update",
    };
    require_permission(&st.db, &ctx, perm, res_id("ed_episode", &id)).await?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, false).await?;
    assert_open(&ep)?;
    let ep_id = ep.s("id");
    q.exec(
        "INSERT INTO checklist_entry (episode_id, checklist_code, checklist_version, item_id, state, note, recorded_by) VALUES ($1,$2,$3,$4,$5,$6,$7)",
        &p![&ep_id, def.code, def.version, &b.item_id, &b.state, b.note.clone(), &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("ed.checklist", "success").by(&ctx).resource("ed_episode", &ep_id)
        .details(json!({ "checklist": def.code, "item": b.item_id, "state": b.state }))).await?;
    q.commit().await?;
    Ok(created(json!({ "ok": true })))
}

// ---------------- MLC ----------------
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReasonBody {
    pub reason: String,
}

pub fn reason_of(body: Result<Body_<ReasonBody>, ApiError>, headline: &str, min: usize, max: usize) -> ApiResult<String> {
    let b = take(body, headline)?;
    let r = b.reason.trim().to_string();
    if !(min..=max).contains(&r.chars().count()) {
        return Err(ApiError::bad_request(headline));
    }
    Ok(r)
}

async fn mlc(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReasonBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:episode.update", res_id("ed_episode", &id)).await?;
    let reason = reason_of(body, "A reason is required", 5, 500)?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, true).await?;
    assert_open(&ep)?;
    if ep.b("mlc") {
        return Err(ApiError::conflict("already_mlc", "Already marked as a medico-legal case"));
    }
    let ep_id = ep.s("id");
    q.exec("UPDATE ed_episode SET mlc = true, version = version + 1 WHERE id = $1", &p![&ep_id]).await?;
    open_mlc_task(&q, &ctx, &ep_id, &ep.s("episode_no")).await?;
    append_audit(&q, &Audit::new("ed.mlc_flag", "success").by(&ctx).resource("ed_episode", &ep_id).reason(Some(reason))).await?;
    q.commit().await?;
    Ok(ok(json!({ "version": ep.i("version") + 1, "mlc": true })))
}

// ---------------- Med1b trauma ----------------
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GcsBody {
    e: GcsComponent,
    v: GcsComponent,
    m: GcsComponent,
    #[serde(default)]
    child_under4: Option<bool>,
}

#[derive(Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShockBody {
    #[serde(default)]
    estimated_loss_pct: Option<f64>,
    #[serde(default)]
    base_deficit: Option<f64>,
    #[serde(default)]
    hr: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TraumaBody {
    mechanism: String,
    #[serde(default)]
    injury_at: Option<String>,
    #[serde(default)]
    injury_place: Option<String>,
    #[serde(default)]
    occupational: bool,
    gcs: GcsBody,
    shock: ShockBody,
    #[serde(default)]
    response: Option<String>,
    #[serde(default)]
    pathways: Vec<String>,
    #[serde(default)]
    notes: Option<String>,
}

async fn trauma(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<TraumaBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1b:trauma.record", res_id("ed_episode", &id)).await?;
    let mut b = take(body, "Invalid trauma assessment")?;
    b.mechanism = b.mechanism.trim().to_string();
    b.injury_place = trim_opt(&b.injury_place);
    b.notes = trim_opt(&b.notes);
    let mut errs = vec![];
    check_len(&mut errs, "mechanism", &b.mechanism, 3, 300);
    if let Some(p_) = &b.injury_place {
        check_len(&mut errs, "injuryPlace", p_, 0, 200);
    }
    if let Some(n) = &b.notes {
        check_len(&mut errs, "notes", n, 0, 2000);
    }
    for (k, c) in [("gcs.e", b.gcs.e), ("gcs.v", b.gcs.v), ("gcs.m", b.gcs.m)] {
        if let GcsComponent::Score(x) = c {
            if !(1..=6).contains(&x) {
                errs.push(format!("{k}: must be 1–6 or NT"));
            }
        }
    }
    check_num(&mut errs, "shock.estimatedLossPct", b.shock.estimated_loss_pct, 0.0, 100.0);
    check_num(&mut errs, "shock.baseDeficit", b.shock.base_deficit, -40.0, 10.0);
    check_num(&mut errs, "shock.hr", b.shock.hr, 0.0, 350.0);
    if let Some(r) = &b.response {
        check_enum(&mut errs, "response", r, &["rapid", "transient", "none"]);
    }
    if b.pathways.len() > 10 || b.pathways.iter().any(|p| p.chars().count() > 30) {
        errs.push("pathways: too many or too long".into());
    }
    finish_checks("Invalid trauma assessment", errs)?;
    let g = gcs(&GcsInput { e: b.gcs.e, v: b.gcs.v, m: b.gcs.m, child_under4: b.gcs.child_under4.unwrap_or(false) }).map_err(ApiError::bad_request)?;
    let s = shock_class(&ShockInput { estimated_loss_pct: b.shock.estimated_loss_pct, base_deficit: b.shock.base_deficit, hr: b.shock.hr });
    let injury_at = plausible_time(b.injury_at.as_deref(), "Injury time")?;

    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, false).await?;
    assert_open(&ep)?;
    let ep_id = ep.s("id");
    let row = q
        .one(
            "INSERT INTO trauma_assessment (episode_id, mechanism, injury_at, injury_place, occupational, gcs_e, gcs_v, gcs_m, gcs_total,
               shock_inputs, shock_class, response, pathways, notes, protocols, recorded_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16) RETURNING id",
            &[
                P::from(&ep_id), (&b.mechanism).into(), P::opt(injury_at), P::opt(b.injury_place.clone()), b.occupational.into(),
                b.gcs.e.to_string().into(), b.gcs.v.to_string().into(), b.gcs.m.to_string().into(), P::opt(g.total),
                P::json(&b.shock), P::opt(s.shock_class), P::opt(b.response.clone()), P::arr(&b.pathways), P::opt(b.notes.clone()),
                P::json(&json!({ "gcs": "score.gcs@1.0.0", "shock": "calc.hemorrhagic-shock-class@1.0.0" })), (&ctx.user.id).into(),
            ],
        )
        .await?;
    let mtp_active = q.opt("SELECT 1 AS x FROM mtp_activation WHERE episode_id = $1 AND deactivated_at IS NULL", &p![&ep_id]).await?.is_some();
    append_audit(&q, &Audit::new("trauma.assess", "success").by(&ctx).resource("ed_episode", &ep_id)).await?;
    q.commit().await?;
    let response = b.response.as_deref().and_then(|r| RESUSCITATION_RESPONSE.iter().find(|x| x.0 == r)).map(|x| {
        json!({ "label": x.1, "loss": x.2, "blood": x.3, "surgery": x.4 })
    });
    Ok(created(json!({ "id": row.s("id"), "gcs": g, "shock": s, "response": response, "mtpSuggested": s.mtp_indicated && !mtp_active })))
}

async fn mtp_activate(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReasonBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1b:mtp.activate", res_id("ed_episode", &id)).await?;
    let reason = reason_of(body, "Activation reason required", 5, 500)?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, true).await?;
    assert_open(&ep)?;
    let ep_id = ep.s("id");
    if q.opt("SELECT 1 AS x FROM mtp_activation WHERE episode_id = $1 AND deactivated_at IS NULL", &p![&ep_id]).await?.is_some() {
        return Err(ApiError::conflict("mtp_already_active", "Massive transfusion protocol is already active for this patient"));
    }
    let last_shock = q.opt("SELECT shock_class FROM trauma_assessment WHERE episode_id = $1 ORDER BY recorded_at DESC LIMIT 1", &p![&ep_id]).await?;
    let task_id = insert_task(&q, &ctx, NewTask {
        origin_code: "Med1b", target_code: "Med4c", priority: "emergency",
        title: format!(
            "MASSIVE TRANSFUSION PROTOCOL ACTIVATED — {} ({}), {}, ED {}",
            ep.s("patient_label"), ep.s("uhid"), ep.s("episode_no"), ep.s("area")
        ),
        subject: Some(("ed_episode", &ep_id)),
    })
    .await?;
    let m = q
        .one(
            r#"INSERT INTO mtp_activation (episode_id, reason, shock_class, activated_by, task_id) VALUES ($1,$2,$3,$4,$5) RETURNING id, activated_at AS "activatedAt""#,
            &p![&ep_id, &reason, last_shock.and_then(|r| r.oi("shock_class")), &ctx.user.id, &task_id],
        )
        .await?;
    let mid = m.s("id");
    emit(&q, &ctx, Emit {
        kind: "MassiveTransfusionActivated", aggregate_type: "mtp_activation", aggregate_id: &mid, aggregate_version: 1,
        origin_code: "Med1b", target_code: Some("Med4c"), payload: json!({ "mtpId": mid, "episodeId": ep_id }),
    })
    .await?;
    append_audit(&q, &Audit::new("mtp.activate", "success").by(&ctx).resource("ed_episode", &ep_id).reason(Some(reason))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": mid, "taskId": task_id, "activatedAt": m["activatedAt"] })))
}

async fn mtp_deactivate(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReasonBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1b:mtp.activate", res_id("ed_episode", &id)).await?;
    let reason = reason_of(body, "Deactivation reason required", 5, 500)?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &id, true).await?;
    let ep_id = ep.s("id");
    let m = q
        .opt("SELECT id FROM mtp_activation WHERE episode_id = $1 AND deactivated_at IS NULL FOR UPDATE", &p![&ep_id])
        .await?
        .ok_or_else(|| ApiError::conflict("mtp_not_active", "No active massive transfusion protocol"))?;
    let mid = m.s("id");
    q.exec("UPDATE mtp_activation SET deactivated_at = now(), deactivated_by = $2, deactivation_reason = $3 WHERE id = $1", &p![&mid, &ctx.user.id, &reason])
        .await?;
    insert_task(&q, &ctx, NewTask {
        origin_code: "Med1b", target_code: "Med4c", priority: "urgent",
        title: format!("MTP DEACTIVATED — stop further MTP packs; reconcile issued units ({})", ep.s("episode_no")),
        subject: Some(("ed_episode", &ep_id)),
    })
    .await?;
    append_audit(&q, &Audit::new("mtp.deactivate", "success").by(&ctx).resource("ed_episode", &ep_id).reason(Some(reason))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": mid, "deactivated": true })))
}

async fn reference(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1a:board.view", res("ed_reference")).await?;
    let flags: Vec<Value> = TRAUMA_RED_FLAGS.iter().map(|(id, label)| json!({ "id": id, "label": label })).collect();
    Ok(ok(json!({ "checklists": CHECKLISTS, "redFlags": flags, "injuryPathways": INJURY_PATHWAYS, "mlcTriggers": MLC_TRIGGERS })))
}

async fn open_mlc_task(q: &Tx<'_>, ctx: &Ctx, episode_id: &str, episode_no: &str) -> ApiResult<()> {
    // Creating the task does NOT mean police intimation is done — Adm1b completes it after documentation.
    insert_task(q, ctx, NewTask {
        origin_code: "Med1a", target_code: "Adm1b", priority: "urgent",
        title: format!("Medico-legal case review & police intimation — {episode_no}"),
        subject: Some(("ed_episode", episode_id)),
    })
    .await?;
    Ok(())
}
