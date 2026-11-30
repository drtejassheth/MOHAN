//! Patient placement: which Medical-ring section (Med1a–Med4d) each patient is in now, the list of patients in
//! a section, and sending a patient to another section. Emergency sections (Med1a–d) are backed by the ED
//! episode, so moves into, within and out of Emergency keep the episode consistent:
//!  - into Emergency: an ED episode is opened (presentation from the section);
//!  - within Emergency: the episode's presentation follows the section;
//!  - out of Emergency: only after the doctor's disposition, and the move is the patient's departure from the ED.
//! Every move is recorded and the receiving section gets a task, so nobody has to tell them.
use crate::app::{AppState, Body_, Cx, St, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed::{depart_episode, open_episode_for};
use crate::modules::ed_common::*;
use crate::modules::tasks::{NewTask, insert_task};
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res_id};
use crate::platform::context::Ctx;
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::clinical::{emergency_presentation, is_patient_unit};
use mohan_core::{QueueAccess, queue_permission};
use serde::Deserialize;
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/units/{code}/patients", get(unit_patients))
        .route("/v1/visits/{id}/move", post(move_visit))
        .route("/v1/visits/{id}/close", post(close_visit))
        .route("/v1/visits/{id}/queue", post(queue_action))
        .route("/v1/units/{code}/screen", get(queue_screen))
}

/// Place a newly registered patient in a section (inside the caller's transaction).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn open_visit(
    q: &Tx<'_>, ctx: &Ctx, patient_id: &str, unit: &str, reason: &str, arrival_mode: &str, arrived_at: &str, weight_kg: Option<f64>,
    ed_episode_id: Option<&str>,
) -> ApiResult<String> {
    let v = q
        .one(
            "INSERT INTO patient_visit (facility_id, patient_id, unit_code, reason, arrival_mode, arrived_at, unit_since, weight_kg, ed_episode_id, created_by, token)
             VALUES ($1,$2,$3,$4,$5,$6,$6,$7,$8,$9,$10) RETURNING id",
            &p![&ctx.facility_id, patient_id, unit, reason, arrival_mode, arrived_at, weight_kg, ed_episode_id.map(String::from), &ctx.user.id,
                next_token(q, &ctx.facility_id, unit).await?],
        )
        .await?;
    let id = v.s("id");
    q.exec(
        "INSERT INTO patient_visit_move (visit_id, from_unit, to_unit, reason, actor_id) VALUES ($1, NULL, $2, 'Registered', $3)",
        &p![&id, unit, &ctx.user.id],
    )
    .await?;
    crate::modules::billing::charge_section_fee(q, ctx, patient_id, &id, unit).await?;
    Ok(id)
}

/// Close the active placement tied to an ED episode (the patient has left the hospital from Emergency).
pub(crate) async fn close_visit_for_episode(q: &Tx<'_>, episode_id: &str, reason: &str) -> ApiResult<()> {
    q.exec(
        "UPDATE patient_visit SET status = 'closed', closed_at = now(), close_reason = $2, version = version + 1
          WHERE ed_episode_id = $1 AND status = 'active' AND unit_code LIKE 'Med1%'",
        &p![episode_id, reason],
    )
    .await?;
    Ok(())
}

fn can_view(ctx: &Ctx, unit: &str) -> bool {
    ctx.has(&queue_permission(unit, QueueAccess::View)) || ctx.has("Adm3c:task.read_all")
}

async fn unit_patients(State(st): St, Extension(ctx): Cx, Path(code): Path<String>) -> ApiResult<Response> {
    if !is_patient_unit(&code) {
        return Err(ApiError::not_found("Section"));
    }
    if !can_view(&ctx, &code) {
        require_permission(&st.db, &ctx, &queue_permission(&code, QueueAccess::View), res_id("unit", &code)).await?;
    }
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT v.id, v.unit_code AS "unitCode", v.reason, v.arrival_mode AS "arrivalMode", v.arrived_at AS "arrivedAt",
                          v.unit_since AS "unitSince", v.version, v.ed_episode_id AS "edEpisodeId", v.weight_kg::float AS "weightKg",
                          p.id AS "patientId", p.uhid, {PATIENT_LABEL} AS "patientLabel", p.sex_admin AS sex,
                          p.age_estimate_years::float AS "ageYears", p.age_is_estimate AS "ageIsEstimate", p.is_provisional AS provisional,
                          (SELECT m.from_unit FROM patient_visit_move m WHERE m.visit_id = v.id ORDER BY m.id DESC LIMIT 1) AS "cameFrom",
                          v.queue_status AS "queueStatus", v.priority, v.token, v.room, v.called_at AS "calledAt"
                     FROM patient_visit v JOIN patient p ON p.id = v.patient_id
                    WHERE v.facility_id = $1 AND v.unit_code = $2 AND v.status = 'active'
                    ORDER BY (v.queue_status = 'in_service') DESC, CASE v.priority WHEN 'emergency' THEN 0 WHEN 'urgent' THEN 1 ELSE 2 END, v.unit_since"#
            ),
            &p![&ctx.facility_id, &code],
        )
        .await?;
    let metrics = queue_metrics(&st.db, &ctx.facility_id, &code).await?;
    Ok(ok(json!({ "unit": code, "patients": rows, "metrics": metrics, "serverTime": now_iso() })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MoveBody {
    to: String,
    expected_version: i64,
    #[serde(default)]
    reason: Option<String>,
}

async fn load_visit(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<serde_json::Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Patient placement"));
    }
    q.opt(
        &format!(
            "SELECT v.*, p.uhid, {PATIENT_LABEL} AS patient_label FROM patient_visit v JOIN patient p ON p.id = v.patient_id
              WHERE v.id = $1 AND v.facility_id = $2 FOR UPDATE OF v"
        ),
        &p![id, &ctx.facility_id],
    )
    .await?
    .ok_or_else(|| ApiError::not_found("Patient placement"))
}

async fn require_work(st: &AppState, ctx: &Ctx, unit: &str, id: &str) -> ApiResult<()> {
    require_permission(&st.db, ctx, &queue_permission(unit, QueueAccess::Work), res_id("patient_visit", id)).await.map(|_| ())
}

async fn move_visit(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<MoveBody>, ApiError>) -> ApiResult<Response> {
    let mut b = take(body, "Invalid move")?;
    b.reason = trim_opt(&b.reason).filter(|r| !r.is_empty());
    let mut errs = vec![];
    if !is_patient_unit(&b.to) {
        errs.push("to: must be a Medical section (Med1a–Med4d)".into());
    }
    if let Some(r) = &b.reason {
        check_len(&mut errs, "reason", r, 0, 300);
    }
    finish_checks("Invalid move", errs)?;

    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let v = load_visit(&q, &ctx, &id).await?;
    let from = v.s("unit_code");
    // Whoever works in the patient's current section may send them on.
    require_work(&st, &ctx, &from, &id).await?;
    if v.s("status") != "active" {
        return Err(ApiError::conflict("visit_closed", "This patient has already left"));
    }
    if v.i("version") != b.expected_version {
        return Err(ApiError::conflict("version_conflict", "The patient was moved by someone else; reload and retry").with(json!({ "currentVersion": v.i("version") })));
    }
    if from == b.to {
        return Err(ApiError::bad_request("The patient is already in that section"));
    }
    let vid = v.s("id");
    let (episode, notes, task_id) = move_in_tx(&q, &ctx, &v, &b.to, b.reason.clone()).await?;
    append_audit(&q, &Audit::new("visit.move", "success").by(&ctx).resource("patient_visit", &vid).reason(b.reason.clone())
        .details(json!({ "from": from, "to": b.to }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": vid, "unitCode": b.to, "version": v.i("version") + 1, "edEpisodeId": episode, "taskId": task_id, "notes": notes })))
}

/// Move a locked, active placement to another section inside the caller's transaction (Send to, ward
/// admission): keeps the ED episode consistent, resets the queue entry, frees any bed, records the move and
/// tells the receiving section. Returns (ED episode, notes, task id).
pub(crate) async fn move_in_tx(q: &Tx<'_>, ctx: &Ctx, v: &serde_json::Value, to: &str, reason: Option<String>) -> ApiResult<(Option<String>, Vec<String>, String)> {
    let from = v.s("unit_code");
    let vid = v.s("id");
    let label = v.s("patient_label");
    let (from_ed, to_ed) = (emergency_presentation(&from), emergency_presentation(&to));
    let mut episode = v.os("ed_episode_id");
    let mut notes = vec![];

    match (from_ed, to_ed) {
        // Within Emergency: the episode follows the section (e.g. ED board → Trauma).
        (Some(_), Some(pres)) => {
            if let Some(eid) = &episode {
                let ep = load_episode(q, ctx, eid, true).await?;
                assert_open(&ep)?;
                q.exec("UPDATE ed_episode SET presentation = $2, version = version + 1 WHERE id = $1", &p![eid, pres]).await?;
                q.exec(
                    "INSERT INTO ed_movement (episode_id, field, from_value, to_value, reason, actor_id) VALUES ($1,'section',$2,$3,$4,$5)",
                    &p![eid, &from, to, reason.clone(), &ctx.user.id],
                )
                .await?;
            }
        }
        // Out of Emergency: allowed once the doctor has decided; the move is the departure from the ED.
        (Some(_), None) => {
            if let Some(eid) = &episode {
                let ep = load_episode(q, ctx, eid, true).await?;
                match ep.s("status").as_str() {
                    "disposition_decided" => {
                        depart_episode(q, ctx, &ep).await?;
                        notes.push("Left the emergency department — bay cleaning requested".to_string());
                    }
                    "departed" => {}
                    _ => {
                        return Err(ApiError::unprocessable(
                            "disposition_required",
                            "Record the emergency disposition first (Disposition tab) — then send the patient on",
                        ));
                    }
                }
            }
        }
        // Into Emergency: open an ED episode so triage and the emergency tools work.
        (None, Some(pres)) => {
            let (eid, no) = open_episode_for(q, ctx, &v.s("patient_id"), pres, &v.s("reason"), "other").await?;
            q.exec("UPDATE patient_visit SET ed_episode_id = $2 WHERE id = $1", &p![&vid, &eid]).await?;
            notes.push(format!("Emergency episode {no} opened"));
            episode = Some(eid);
        }
        (None, None) => {}
    }

    // A new section means a new place in its queue: new token, waiting, routine unless already more urgent.
    let token = next_token(q, &ctx.facility_id, to).await?;
    q.exec(
        "UPDATE patient_visit SET unit_code = $2, unit_since = now(), queue_status = 'waiting', token = $3, room = NULL, called_at = NULL,
            called_by = NULL, version = version + 1 WHERE id = $1",
        &p![&vid, to, token],
    )
    .await?;
    release_bed(q, &vid).await?;
    q.exec(
        "INSERT INTO patient_visit_move (visit_id, from_unit, to_unit, reason, actor_id) VALUES ($1,$2,$3,$4,$5)",
        &p![&vid, &from, to, reason.clone(), &ctx.user.id],
    )
    .await?;
    crate::modules::billing::charge_section_fee(q, ctx, &v.s("patient_id"), &vid, to).await?;
    let task_id = insert_task(q, ctx, NewTask {
        origin_code: &from,
        target_code: to,
        priority: if to_ed.is_some() { "urgent" } else { "routine" },
        title: format!("Patient sent to you: {label} ({}) from {from}{}", v.s("uhid"), reason.as_deref().map(|r| format!(" — {r}")).unwrap_or_default()),
        subject: Some(("patient_visit", &vid)),
    })
    .await?;
    Ok((episode, notes, task_id))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CloseBody {
    expected_version: i64,
    reason: String,
}

/// A patient leaves from a non-emergency section (emergency patients leave through disposition and departure).
async fn close_visit(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<CloseBody>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid discharge")?;
    let reason = b.reason.trim().to_string();
    let mut errs = vec![];
    check_len(&mut errs, "reason", &reason, 2, 300);
    finish_checks("Invalid discharge", errs)?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let v = load_visit(&q, &ctx, &id).await?;
    let unit = v.s("unit_code");
    require_work(&st, &ctx, &unit, &id).await?;
    if v.s("status") != "active" {
        return Err(ApiError::conflict("visit_closed", "This patient has already left"));
    }
    if v.i("version") != b.expected_version {
        return Err(ApiError::conflict("version_conflict", "The patient was moved by someone else; reload and retry").with(json!({ "currentVersion": v.i("version") })));
    }
    if emergency_presentation(&unit).is_some() {
        return Err(ApiError::unprocessable(
            "use_disposition",
            "Emergency patients leave through the Disposition tab (decision, then departure)",
        ));
    }
    let vid = v.s("id");
    q.exec(
        "UPDATE patient_visit SET status = 'closed', closed_at = now(), close_reason = $2, version = version + 1 WHERE id = $1",
        &p![&vid, &reason],
    )
    .await?;
    release_bed(&q, &vid).await?;
    // A checked-in appointment is complete once the patient leaves.
    q.exec("UPDATE appointment SET status = 'completed', version = version + 1 WHERE visit_id = $1 AND status = 'checked_in'", &p![&vid]).await?;
    append_audit(&q, &Audit::new("visit.close", "success").by(&ctx).resource("patient_visit", &vid).reason(Some(reason)).details(json!({ "unit": unit })))
        .await?;
    q.commit().await?;
    Ok(ok(json!({ "id": vid, "status": "closed" })))
}

/// Today's next token number in a section (restarts at 1 each day, India time).
pub(crate) async fn next_token(q: &Tx<'_>, facility_id: &str, unit: &str) -> ApiResult<i64> {
    let day = (chrono::Utc::now() + chrono::Duration::minutes(330)).format("%Y%m%d").to_string();
    next_seq(q, facility_id, &format!("token:{unit}:{day}")).await
}

/// Free the bed a placement holds (moved on, discharged).
pub(crate) async fn release_bed(q: &Tx<'_>, visit_id: &str) -> ApiResult<()> {
    q.exec("UPDATE bed_assignment SET released_at = now() WHERE visit_id = $1 AND released_at IS NULL", &p![visit_id]).await?;
    Ok(())
}

// ---------------- Service queues ----------------
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QueueBody {
    expected_version: i64,
    /// call | wait | priority
    action: String,
    #[serde(default)]
    room: Option<String>,
    #[serde(default)]
    priority: Option<String>,
}

/// Call a patient to a room (waiting → in service), send them back to waiting, or change their priority.
async fn queue_action(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<QueueBody>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid queue action")?;
    let room = trim_opt(&b.room).filter(|r| !r.is_empty());
    let mut errs = vec![];
    check_enum(&mut errs, "action", &b.action, &["call", "wait", "priority"]);
    if let Some(r) = &room {
        check_len(&mut errs, "room", r, 1, 40);
    }
    if let Some(p_) = &b.priority {
        check_enum(&mut errs, "priority", p_, &["emergency", "urgent", "routine"]);
    }
    finish_checks("Invalid queue action", errs)?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let v = load_visit(&q, &ctx, &id).await?;
    let unit = v.s("unit_code");
    require_work(&st, &ctx, &unit, &id).await?;
    if v.s("status") != "active" {
        return Err(ApiError::conflict("visit_closed", "This patient has already left"));
    }
    if v.i("version") != b.expected_version {
        return Err(ApiError::conflict("version_conflict", "The queue changed; reload and retry").with(json!({ "currentVersion": v.i("version") })));
    }
    if emergency_presentation(&unit).is_some() {
        return Err(ApiError::unprocessable("use_ed_board", "Emergency patients are ordered by triage on the ED board"));
    }
    let vid = v.s("id");
    match b.action.as_str() {
        "call" => {
            let room = room.ok_or_else(|| ApiError::bad_request("Say which room the patient is called to"))?;
            q.exec(
                "UPDATE patient_visit SET queue_status = 'in_service', room = $2, called_at = now(), called_by = $3, version = version + 1 WHERE id = $1",
                &p![&vid, &room, &ctx.user.id],
            )
            .await?;
            q.exec(
                "INSERT INTO queue_call (facility_id, visit_id, unit_code, waited_from, room, called_by) VALUES ($1,$2,$3,$4,$5,$6)",
                &p![&ctx.facility_id, &vid, &unit, v.s("unit_since"), &room, &ctx.user.id],
            )
            .await?;
        }
        "wait" => {
            q.exec(
                "UPDATE patient_visit SET queue_status = 'waiting', room = NULL, called_at = NULL, called_by = NULL, version = version + 1 WHERE id = $1",
                &p![&vid],
            )
            .await?;
        }
        _ => {
            let pr = b.priority.clone().ok_or_else(|| ApiError::bad_request("priority required"))?;
            q.exec("UPDATE patient_visit SET priority = $2, version = version + 1 WHERE id = $1", &p![&vid, &pr]).await?;
        }
    }
    append_audit(&q, &Audit::new("queue.action", "success").by(&ctx).resource("patient_visit", &vid)
        .details(json!({ "action": b.action, "unit": unit, "priority": b.priority }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": vid, "version": v.i("version") + 1 })))
}

/// Queue figures for a section: waiting, in service, seen today and average wait today (minutes).
pub(crate) async fn queue_metrics(db: &crate::db::Db, facility_id: &str, unit: &str) -> ApiResult<serde_json::Value> {
    let r = db
        .one(
            "SELECT (SELECT count(*)::int FROM patient_visit WHERE facility_id = $1 AND unit_code = $2 AND status = 'active' AND queue_status = 'waiting') AS waiting,
                    (SELECT count(*)::int FROM patient_visit WHERE facility_id = $1 AND unit_code = $2 AND status = 'active' AND queue_status = 'in_service') AS in_service,
                    count(c.id)::int AS seen_today,
                    COALESCE(round(avg(EXTRACT(EPOCH FROM c.called_at - c.waited_from)) / 60), 0)::int AS avg_wait
               FROM queue_call c
              WHERE c.facility_id = $1 AND c.unit_code = $2
                AND (c.called_at + interval '330 minutes')::date = (now() + interval '330 minutes')::date",
            &p![facility_id, unit],
        )
        .await?;
    Ok(json!({ "waiting": r.i("waiting"), "inService": r.i("in_service"), "seenToday": r.i("seen_today"), "avgWaitMinutes": r.i("avg_wait") }))
}

/// Waiting-room screen: tokens being called and tokens waiting — numbers and rooms only, no names.
async fn queue_screen(State(st): St, Extension(ctx): Cx, Path(code): Path<String>) -> ApiResult<Response> {
    if !is_patient_unit(&code) {
        return Err(ApiError::not_found("Section"));
    }
    if !can_view(&ctx, &code) {
        require_permission(&st.db, &ctx, &queue_permission(&code, QueueAccess::View), res_id("unit", &code)).await?;
    }
    let called = st
        .db
        .rows(
            r#"SELECT token, room, called_at AS "calledAt" FROM patient_visit
                WHERE facility_id = $1 AND unit_code = $2 AND status = 'active' AND queue_status = 'in_service' ORDER BY called_at DESC LIMIT 12"#,
            &p![&ctx.facility_id, &code],
        )
        .await?;
    let waiting = st
        .db
        .rows(
            r#"SELECT token, priority FROM patient_visit WHERE facility_id = $1 AND unit_code = $2 AND status = 'active' AND queue_status = 'waiting'
                ORDER BY CASE priority WHEN 'emergency' THEN 0 WHEN 'urgent' THEN 1 ELSE 2 END, unit_since LIMIT 30"#,
            &p![&ctx.facility_id, &code],
        )
        .await?;
    Ok(ok(json!({ "unit": code, "called": called, "waiting": waiting, "serverTime": now_iso() })))
}
