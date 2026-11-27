//! Med1d — resuscitation (code) runner. One accountable scribe writes events; others view or take over
//! with a reason. Events carry client-generated IDs (idempotent retries), a monotonic offset from code
//! start, the derived wall-clock time, and entry mode (live vs back-entry with reason). Nothing is deleted:
//! corrections void an event with a reason.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{P, RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed::{ReasonBody, reason_of};
use crate::modules::ed_common::*;
use crate::modules::tasks::{NewTask, insert_task};
use crate::p;
use crate::platform::audit::{Audit, append_audit, iso_ms, iso_ms_from};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use crate::platform::outbox::{Emit, emit};
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::clinical::*;
use serde::Deserialize;
use serde_json::{Map, Value, json};

const PAEDS_PROTOCOL: (&str, &str) = ("algo.pls.paediatric-arrest", "0.0.0");
const TEAM_ROLES: &[&str] = &["leader", "compressions", "airway", "monitor_defib", "iv_meds", "timer_recorder"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/codes", get(list).post(start))
        .route("/v1/codes/{id}", get(detail))
        .route("/v1/codes/{id}/events", post(events))
        .route("/v1/codes/{id}/events/{event_id}/void", post(void_event))
        .route("/v1/codes/{id}/scribe", post(scribe))
        .route("/v1/codes/{id}/team", post(team))
        .route("/v1/codes/{id}/end", post(end))
        .route("/v1/codes/{id}/debrief", post(debrief))
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EventIn {
    id: String,
    kind: String,
    t_offset_ms: f64,
    #[serde(default)]
    data: Map<String, Value>,
    #[serde(default = "live")]
    entry_mode: String,
    #[serde(default)]
    entry_note: Option<String>,
}
fn live() -> String {
    "live".into()
}

fn validate_event_data(e: &EventIn) -> Option<String> {
    let d = &e.data;
    let s = |k: &str, max: usize| d.get(k).and_then(|v| v.as_str()).is_some_and(|x| !x.trim().is_empty() && x.chars().count() <= max);
    let n = |k: &str| d.get(k).and_then(|v| v.as_f64());
    match e.kind.as_str() {
        "rhythm_check" => {
            let ok_ = d.get("rhythm").and_then(|v| v.as_str()).is_some_and(|r| RHYTHMS.iter().any(|x| x.0 == r));
            (!ok_).then(|| format!("rhythm must be one of {}", RHYTHMS.iter().map(|r| r.0).collect::<Vec<_>>().join(", ")))
        }
        "shock" => (!n("energyJ").is_some_and(|j| j > 0.0 && j <= 400.0)).then(|| "energyJ (1–400) required".into()),
        "drug" => {
            let ok_ = d.get("drug").and_then(|v| v.as_str()).is_some_and(|x| ARREST_DRUGS.iter().any(|a| a.0 == x)) && s("dose", 60);
            (!ok_).then(|| "drug and dose (text with units) required".into())
        }
        "etco2" => (!n("mmHg").is_some_and(|m| (0.0..=150.0).contains(&m))).then(|| "mmHg (0–150) required".into()),
        "airway" => (!(s("device", 60) && d.get("advanced").is_some_and(|v| v.is_boolean()))).then(|| "device and advanced (true/false) required".into()),
        "access" => (!matches!(d.get("route").and_then(|v| v.as_str()), Some("IV" | "IO"))).then(|| "route IV or IO required".into()),
        "reversible_cause" => (!d.get("cause").and_then(|v| v.as_str()).is_some_and(|c| H_AND_T.contains(&c)))
            .then(|| "cause must be one of the H's & T's".into()),
        "note" => (!s("text", 500)).then(|| "text required".into()),
        _ => None,
    }
}

async fn load_session(q: &Tx<'_>, ctx: &Ctx, id: &str, lock: bool) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Code"));
    }
    q.opt(
        &format!("SELECT * FROM code_session WHERE id = $1 AND facility_id = $2 {}", if lock { "FOR UPDATE" } else { "" }),
        &p![id, &ctx.facility_id],
    )
    .await?
    .ok_or_else(|| ApiError::not_found("Code"))
}

async fn list(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1d:code.run", res("code_session")).await?;
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT c.id, c.status, c.outcome, c.population, c.location, c.started_at AS "startedAt", c.ended_at AS "endedAt", c.episode_id AS "episodeId",
                          p.uhid, {PATIENT_LABEL} AS "patientLabel", s.display_name AS scribe
                     FROM code_session c JOIN patient p ON p.id = c.patient_id JOIN app_user s ON s.id = c.scribe_id
                    WHERE c.facility_id = $1 AND (c.status = 'active' OR c.started_at > now() - interval '7 days') ORDER BY c.status, c.started_at DESC LIMIT 50"#
            ),
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "codes": rows })))
}

/// Start a code for a locked, open episode: creates the session, moves the patient to resuscitation and
/// records the event. Used by the code panel and by the one-step arrival (cardiac arrest).
pub(crate) async fn start_session(q: &Tx<'_>, ctx: &Ctx, ep: &Value, population: &str, location: &str, started_iso: &str) -> ApiResult<String> {
    let (pc, pv) = if population == "adult" { (ARREST_PROTOCOL.code, ARREST_PROTOCOL.version) } else { PAEDS_PROTOCOL };
    let ep_id = ep.s("id");
    // "One active code per patient" is a unique index; its violation becomes a clear conflict.
    let s = match q
        .one(
            "INSERT INTO code_session (facility_id, patient_id, episode_id, population, location, started_at, started_by, scribe_id, protocol_code, protocol_version)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$7,$8,$9) RETURNING id",
            &p![&ctx.facility_id, ep.s("patient_id"), &ep_id, population, location, started_iso, &ctx.user.id, pc, pv],
        )
        .await
    {
        Ok(s) => s,
        Err(e) if e.is_unique_violation() => {
            return Err(ApiError::conflict("code_already_active", "A code is already active for this patient — join it instead"));
        }
        Err(e) => return Err(e),
    };
    let sid = s.s("id");
    let (status, area) = (ep.s("status"), ep.s("area"));
    if status == "waiting" || status == "triaged" {
        q.exec("UPDATE ed_episode SET status = 'in_treatment', area = 'resus', version = version + 1 WHERE id = $1", &p![&ep_id]).await?;
        q.exec(
            "INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6), ($1,$7,$8,$9,$5,$6)",
            &p![&ep_id, "status", &status, "in_treatment", "Code started", &ctx.user.id, "area", &area, "resus"],
        )
        .await?;
    } else if area != "resus" {
        q.exec("UPDATE ed_episode SET area = 'resus', version = version + 1 WHERE id = $1", &p![&ep_id]).await?;
        q.exec(
            "INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,$2,$3,$4,$5,$6)",
            &p![&ep_id, "area", &area, "resus", "Code started", &ctx.user.id],
        )
        .await?;
    }
    emit(q, ctx, Emit {
        kind: "CodeStarted", aggregate_type: "code_session", aggregate_id: &sid, aggregate_version: 1, origin_code: "Med1d",
        target_code: None, payload: json!({ "codeId": sid, "population": population }),
    })
    .await?;
    append_audit(q, &Audit::new("code.start", "success").by(ctx).resource("code_session", &sid).details(json!({ "episodeId": ep_id }))).await?;
    Ok(sid)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Start {
    episode_id: String,
    population: String,
    location: String,
    #[serde(default)]
    started_at: Option<String>,
}

async fn start(State(st): St, Extension(ctx): Cx, body: Result<Body_<Start>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1d:code.run", res("code_session")).await?;
    let mut b = take(body, "Invalid code start")?;
    b.location = b.location.trim().to_string();
    let mut errs = vec![];
    if !is_uuid(&b.episode_id) {
        errs.push("episodeId: must be a UUID".into());
    }
    check_enum(&mut errs, "population", &b.population, &["adult", "paediatric"]);
    check_len(&mut errs, "location", &b.location, 2, 80);
    finish_checks("Invalid code start", errs)?;
    let now = chrono::Utc::now();
    let started_at = match &b.started_at {
        Some(s) => parse_time(s),
        None => Some(now),
    };
    let Some(started_at) = started_at.filter(|t| *t <= now + chrono::Duration::seconds(60) && *t >= now - chrono::Duration::hours(6)) else {
        return Err(ApiError::bad_request("Code start time must be within the last 6 hours"));
    };
    let started_iso = iso_ms(started_at);
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let ep = load_episode(&q, &ctx, &b.episode_id, true).await?;
    if ep.s("status") == "departed" {
        return Err(ApiError::conflict("episode_closed", "Episode has ended"));
    }
    let sid = start_session(&q, &ctx, &ep, &b.population, &b.location, &started_iso).await?;
    q.commit().await?;
    Ok(created(json!({ "id": sid, "startedAt": started_iso })))
}

async fn detail(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1d:code.run", res_id("code_session", &id)).await?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let s = load_session(&q, &ctx, &id, false).await?;
    let sid = s.s("id");
    let patient = q
        .opt(
            &format!(
                r#"SELECT p.uhid, {PATIENT_LABEL} AS label, p.sex_admin AS sex,
                          p.age_estimate_years::float AS "ageYears", p.is_provisional AS provisional FROM patient p WHERE p.id = $1"#
            ),
            &p![s.s("patient_id")],
        )
        .await?;
    let events = q
        .rows(
            r#"SELECT e.id, e.kind, e.data, e.t_offset_ms::float AS "tOffsetMs", e.occurred_at AS "occurredAt", e.entry_mode AS "entryMode",
                      e.entry_note AS "entryNote", e.recorded_at AS "recordedAt", u.display_name AS "recordedBy", e.voided_at AS "voidedAt", e.void_reason AS "voidReason"
                 FROM code_event e JOIN app_user u ON u.id = e.recorded_by WHERE e.session_id = $1 ORDER BY e.t_offset_ms, e.recorded_at"#,
            &p![&sid],
        )
        .await?;
    let scribe = q.opt("SELECT id, display_name AS name FROM app_user WHERE id = $1", &p![s.s("scribe_id")]).await?;
    let scribe_changes = q
        .rows(
            r#"SELECT f.display_name AS "from", t.display_name AS "to", c.reason, c.at FROM code_scribe_change c
                 JOIN app_user f ON f.id = c.from_user JOIN app_user t ON t.id = c.to_user WHERE c.session_id = $1 ORDER BY c.id"#,
            &p![&sid],
        )
        .await?;
    let debrief = q
        .opt(r#"SELECT went_well AS "wentWell", to_improve AS "toImprove", actions, recorded_at AS "recordedAt" FROM code_debrief WHERE session_id = $1"#, &p![&sid])
        .await?;
    let cs = q
        .opt("SELECT status FROM clinical_content_version WHERE code = $1 AND version = $2", &p![s.s("protocol_code"), s.s("protocol_version")])
        .await?
        .map(|r| r.s("status"));
    let elapsed = q
        .one(
            "SELECT (EXTRACT(EPOCH FROM COALESCE(ended_at, now()) - started_at) * 1000)::float AS ms FROM code_session WHERE id = $1",
            &p![&sid],
        )
        .await?
        .f("ms")
        .unwrap_or(0.0) as i64;
    q.commit().await?;
    let timeline: Vec<TimelineEvent> = events
        .iter()
        .filter(|e| e.os("voidedAt").is_none())
        .map(|e| TimelineEvent { kind: e.s("kind"), t_ms: e.f("tOffsetMs").unwrap_or(0.0) as i64, data: e["data"].clone() })
        .collect();
    let state = arrest_state(&timeline, elapsed, &s.s("population"));
    Ok(ok(json!({
        "session": {
            "id": sid, "status": s.s("status"), "outcome": s["outcome"], "population": s.s("population"), "location": s.s("location"),
            "startedAt": iso_ms_from(&s.s("started_at")), "endedAt": s.os("ended_at").map(|t| iso_ms_from(&t)),
            "episodeId": s["episode_id"], "team": s["team"], "version": s.i("version"),
            "protocol": format!("{}@{}", s.s("protocol_code"), s.s("protocol_version")), "contentStatus": cs,
        },
        "patient": patient, "scribe": scribe, "scribeChanges": scribe_changes, "events": events, "debrief": debrief,
        "serverState": state, "serverTime": now_iso(), "elapsedMs": elapsed, "youAreScribe": s.s("scribe_id") == ctx.user.id,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventsBody {
    events: Vec<EventIn>,
}

async fn events(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<EventsBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1d:code.run", res_id("code_session", &id)).await?;
    let b = take(body, "Invalid events")?;
    let mut errs = vec![];
    if b.events.is_empty() || b.events.len() > 100 {
        errs.push("events: 1–100 required".into());
    }
    for e in &b.events {
        if !is_uuid(&e.id) {
            errs.push("events.id: must be a UUID".into());
        }
        check_enum(&mut errs, "events.kind", &e.kind, CODE_EVENT_KINDS);
        if e.t_offset_ms.fract() != 0.0 || !(0.0..=24.0 * 3_600_000.0).contains(&e.t_offset_ms) {
            errs.push("events.tOffsetMs: integer 0–86400000".into());
        }
        check_enum(&mut errs, "events.entryMode", &e.entry_mode, &["live", "back_entry"]);
        if let Some(n) = &e.entry_note {
            check_len(&mut errs, "events.entryNote", n, 3, 300);
        }
    }
    finish_checks("Invalid events", errs)?;
    for e in &b.events {
        if let Some(err) = validate_event_data(e) {
            return Err(ApiError::bad_request(format!("{}: {err}", e.kind)));
        }
        if e.entry_mode == "back_entry" && e.entry_note.as_ref().is_none_or(|n| n.trim().is_empty()) {
            return Err(ApiError::bad_request("Back-entered events need a note explaining the late entry"));
        }
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let s = load_session(&q, &ctx, &id, true).await?;
    if s.s("scribe_id") != ctx.user.id {
        return Err(ApiError::conflict("not_scribe", "Only the current scribe can document events — take over as scribe (with a reason) first"));
    }
    let sid = s.s("id");
    let started = parse_time(&s.s("started_at")).ok_or_else(|| ApiError::internal("bad started_at"))?;
    let (mut accepted, mut duplicates) = (vec![], vec![]);
    for e in &b.events {
        if s.s("status") == "ended" && e.entry_mode != "back_entry" {
            return Err(ApiError::conflict("code_ended", "Code has ended — use back-entry with a reason for late documentation"));
        }
        let occurred_at = iso_ms(started + chrono::Duration::milliseconds(e.t_offset_ms as i64));
        let ins = q
            .opt(
                "INSERT INTO code_event (id, session_id, kind, data, t_offset_ms, occurred_at, entry_mode, entry_note, recorded_by)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT (id) DO NOTHING RETURNING id",
                &[
                    P::from(&e.id), (&sid).into(), (&e.kind).into(), P::json(&e.data), (e.t_offset_ms as i64).into(), occurred_at.into(),
                    (&e.entry_mode).into(), P::opt(e.entry_note.as_ref().map(|n| n.trim().to_string())), (&ctx.user.id).into(),
                ],
            )
            .await?;
        if ins.is_some() {
            accepted.push(e.id.clone());
            continue;
        }
        let prev = q.one("SELECT session_id, kind, t_offset_ms FROM code_event WHERE id = $1", &p![&e.id]).await?;
        if prev.s("session_id") != sid || prev.s("kind") != e.kind || prev.i("t_offset_ms") != e.t_offset_ms as i64 {
            return Err(ApiError::conflict("event_id_reused", format!("Event id {} already used for a different event", e.id)));
        }
        duplicates.push(e.id.clone());
    }
    if !accepted.is_empty() {
        append_audit(&q, &Audit::new("code.events", "success").by(&ctx).resource("code_session", &sid).details(json!({ "accepted": accepted.len() })))
            .await?;
    }
    q.commit().await?;
    Ok(ok(json!({ "accepted": accepted, "duplicates": duplicates })))
}

async fn void_event(
    State(st): St,
    Extension(ctx): Cx,
    Path((id, event_id)): Path<(String, String)>,
    body: Result<Body_<ReasonBody>, ApiError>,
) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1d:code.run", res_id("code_session", &id)).await?;
    let reason = reason_of(body, "Reason required", 5, 300)?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let s = load_session(&q, &ctx, &id, true).await?;
    if s.s("scribe_id") != ctx.user.id {
        return Err(ApiError::conflict("not_scribe", "Only the current scribe can correct events"));
    }
    if !is_uuid(&event_id) {
        return Err(ApiError::not_found("Event"));
    }
    let sid = s.s("id");
    let r = q
        .rows(
            "UPDATE code_event SET voided_at = now(), voided_by = $3, void_reason = $4 WHERE id = $1 AND session_id = $2 AND voided_at IS NULL RETURNING id",
            &p![&event_id, &sid, &ctx.user.id, &reason],
        )
        .await?;
    if r.is_empty() {
        return Err(ApiError::not_found("Event (or already voided)"));
    }
    append_audit(&q, &Audit::new("code.event_void", "success").by(&ctx).resource("code_session", &sid).reason(Some(reason))
        .details(json!({ "eventId": event_id }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "voided": event_id })))
}

async fn scribe(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ReasonBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1d:code.run", res_id("code_session", &id)).await?;
    let reason = reason_of(body, "Reason required", 5, 300)?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let s = load_session(&q, &ctx, &id, true).await?;
    if s.s("scribe_id") == ctx.user.id {
        return Err(ApiError::conflict("already_scribe", "You are already the scribe"));
    }
    let sid = s.s("id");
    q.exec("UPDATE code_session SET scribe_id = $2, version = version + 1 WHERE id = $1", &p![&sid, &ctx.user.id]).await?;
    q.exec(
        "INSERT INTO code_scribe_change (session_id, from_user, to_user, reason) VALUES ($1,$2,$3,$4)",
        &p![&sid, s.s("scribe_id"), &ctx.user.id, &reason],
    )
    .await?;
    append_audit(&q, &Audit::new("code.scribe_takeover", "success").by(&ctx).resource("code_session", &sid).reason(Some(reason))).await?;
    q.commit().await?;
    Ok(ok(json!({ "scribe": ctx.user.id })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TeamBody {
    team: Map<String, Value>,
}

async fn team(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<TeamBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1d:code.run", res_id("code_session", &id)).await?;
    let b = take(body, "Invalid team")?;
    let mut team = Map::new();
    for (k, v) in &b.team {
        let Some(name) = v.as_str().map(|s| s.trim().to_string()).filter(|s| s.chars().count() <= 80) else {
            return Err(ApiError::bad_request("Invalid team"));
        };
        if !TEAM_ROLES.contains(&k.as_str()) {
            return Err(ApiError::bad_request("Invalid team"));
        }
        team.insert(k.clone(), json!(name));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let s = load_session(&q, &ctx, &id, true).await?;
    if s.s("scribe_id") != ctx.user.id {
        return Err(ApiError::conflict("not_scribe", "Only the scribe can update team roles"));
    }
    q.exec("UPDATE code_session SET team = $2, version = version + 1 WHERE id = $1", &[P::from(s.s("id")), P::json(&team)]).await?;
    q.commit().await?;
    Ok(ok(json!({ "team": team })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EndBody {
    outcome: String,
    expected_version: i64,
    #[serde(default)]
    note: Option<String>,
}

async fn end(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<EndBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1d:code.run", res_id("code_session", &id)).await?;
    let b = take(body, "Invalid end")?;
    let note = trim_opt(&b.note).filter(|n| !n.is_empty());
    let mut errs = vec![];
    check_enum(&mut errs, "outcome", &b.outcome, &["rosc_sustained", "death", "transferred_ongoing", "stopped_other"]);
    if b.expected_version < 1 {
        errs.push("expectedVersion: must be positive".into());
    }
    if let Some(n) = &note {
        check_len(&mut errs, "note", n, 0, 500);
    }
    finish_checks("Invalid end", errs)?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let s = load_session(&q, &ctx, &id, true).await?;
    if s.s("status") == "ended" {
        return Err(ApiError::conflict("code_ended", "Code already ended"));
    }
    if s.i("version") != b.expected_version {
        return Err(ApiError::conflict("version_conflict", "Code was updated — reload").with(json!({ "currentVersion": s.i("version") })));
    }
    if s.s("scribe_id") != ctx.user.id {
        return Err(ApiError::conflict("not_scribe", "Only the scribe can end the code"));
    }
    let sid = s.s("id");
    q.exec(
        "UPDATE code_session SET status = 'ended', outcome = $2, ended_at = now(), ended_by = $3, version = version + 1 WHERE id = $1",
        &p![&sid, &b.outcome, &ctx.user.id],
    )
    .await?;
    insert_task(&q, &ctx, NewTask {
        origin_code: "Med1d", target_code: "Edu2d", priority: "routine",
        title: format!("Resuscitation debrief due — code {} ({})", &sid[..8], b.outcome),
        subject: Some(("code_session", &sid)),
    })
    .await?;
    emit(&q, &ctx, Emit {
        kind: "CodeEnded", aggregate_type: "code_session", aggregate_id: &sid, aggregate_version: s.i("version") + 1, origin_code: "Med1d",
        target_code: None, payload: json!({ "outcome": b.outcome }),
    })
    .await?;
    append_audit(&q, &Audit::new("code.end", "success").by(&ctx).resource("code_session", &sid).reason(note).details(json!({ "outcome": b.outcome })))
        .await?;
    q.commit().await?;
    Ok(ok(json!({ "status": "ended", "outcome": b.outcome })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DebriefBody {
    went_well: String,
    to_improve: String,
    actions: String,
}

async fn debrief(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<DebriefBody>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med1d:code.run", res_id("code_session", &id)).await?;
    let b = take(body, "Invalid debrief")?;
    let (w, t, a) = (b.went_well.trim().to_string(), b.to_improve.trim().to_string(), b.actions.trim().to_string());
    if [&w, &t, &a].iter().any(|s| s.chars().count() > 2000) {
        return Err(ApiError::bad_request("Invalid debrief"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let s = load_session(&q, &ctx, &id, false).await?;
    if s.s("status") != "ended" {
        return Err(ApiError::conflict("code_active", "Debrief after the code has ended"));
    }
    let sid = s.s("id");
    q.exec(
        "INSERT INTO code_debrief (session_id, went_well, to_improve, actions, recorded_by) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (session_id) DO UPDATE SET went_well = EXCLUDED.went_well, to_improve = EXCLUDED.to_improve, actions = EXCLUDED.actions, recorded_by = EXCLUDED.recorded_by, recorded_at = now()",
        &p![&sid, &w, &t, &a, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("code.debrief", "success").by(&ctx).resource("code_session", &sid)).await?;
    q.commit().await?;
    Ok(created(json!({ "ok": true })))
}
