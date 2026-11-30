//! Med3b — operation theatre list (features modelled on the OpenMRS operation theater module): book an
//! operation into a theatre slot (no double-booking of a theatre or a patient), start, finish, cancel.
//! Automatic steps: booking makes a pre-operative checklist to-do for the patient; finishing writes a
//! procedure note into the chart and bills the theatre charge.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::{active_visit, opt_text, patient_row};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};

pub const THEATRES: &[&str] = &["OT-1", "OT-2", "OT-3"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/theatre", get(day).post(book))
        .route("/v1/theatre/{id}/start", post(start))
        .route("/v1/theatre/{id}/finish", post(finish))
        .route("/v1/theatre/{id}/cancel", post(cancel))
}

async fn can_view(st: &AppState, ctx: &Ctx) -> ApiResult<()> {
    if ctx.has("Med3b:theatre.schedule") || ctx.has("Med3b:queue.view") {
        return Ok(());
    }
    require_permission(&st.db, ctx, "Med3b:theatre.schedule", res("surgery")).await.map(|_| ())
}

#[derive(Deserialize)]
struct DayQ {
    date: Option<String>,
}

async fn day(State(st): St, Extension(ctx): Cx, Query(qs): Query<DayQ>) -> ApiResult<Response> {
    can_view(&st, &ctx).await?;
    let d = match qs.date.filter(|d| !d.is_empty()) {
        Some(d) => chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").map_err(|_| ApiError::bad_request("date: use YYYY-MM-DD"))?,
        None => (chrono::Utc::now() + chrono::Duration::minutes(330)).date_naive(),
    };
    let from = d.and_hms_opt(0, 0, 0).unwrap().and_utc() - chrono::Duration::minutes(330);
    let to = from + chrono::Duration::days(1);
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT s.id, s.procedure_name AS "procedure", s.theatre, s.surgeon, s.anaesthesia, s.starts_at AS "startsAt", s.duration_min AS "durationMin",
                          s.status, s.started_at AS "startedAt", s.ended_at AS "endedAt", s.cancel_reason AS "cancelReason", s.notes, s.version,
                          p.id AS "patientId", {PATIENT_LABEL} AS "patientLabel", p.uhid, p.sex_admin AS sex, p.age_estimate_years::float AS "ageYears",
                          (SELECT v.unit_code FROM patient_visit v WHERE v.patient_id = p.id AND v.status = 'active') AS "unitCode"
                     FROM surgery s JOIN patient p ON p.id = s.patient_id
                    WHERE s.facility_id = $1 AND s.starts_at >= $2 AND s.starts_at < $3 ORDER BY s.theatre, s.starts_at"#
            ),
            &p![&ctx.facility_id, crate::platform::audit::iso_ms(from), crate::platform::audit::iso_ms(to)],
        )
        .await?;
    Ok(ok(json!({ "date": d.to_string(), "theatres": THEATRES, "surgeries": rows, "canSchedule": ctx.has("Med3b:theatre.schedule") })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BookIn {
    patient_id: String,
    procedure: String,
    theatre: String,
    surgeon: String,
    anaesthesia: String,
    starts_at: String,
    duration_min: i64,
    #[serde(default)]
    notes: Option<String>,
}

async fn clash(q: &Tx<'_>, ctx: &Ctx, theatre: &str, patient_id: &str, start: &str, minutes: i64) -> ApiResult<()> {
    let overlap = "s.status IN ('scheduled','in_theatre') AND s.starts_at < ($2::timestamptz + make_interval(mins => $3::int))
                   AND $2::timestamptz < s.starts_at + make_interval(mins => s.duration_min)";
    if let Some(c) = q
        .opt(&format!("SELECT s.procedure_name FROM surgery s WHERE s.facility_id = $1 AND s.theatre = $4 AND {overlap}"), &p![&ctx.facility_id, start, minutes, theatre])
        .await?
    {
        return Err(ApiError::conflict("theatre_busy", format!("{theatre} is booked then ({})", c.s("procedure_name"))));
    }
    if q.opt(&format!("SELECT 1 AS x FROM surgery s WHERE s.patient_id = $1 AND {overlap}"), &p![patient_id, start, minutes]).await?.is_some() {
        return Err(ApiError::conflict("patient_busy", "This patient already has an operation booked at that time"));
    }
    Ok(())
}

async fn book(State(st): St, Extension(ctx): Cx, body: Result<Body_<BookIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med3b:theatre.schedule", res("surgery")).await?;
    let b = take(body, "Invalid booking")?;
    let mut errs = vec![];
    check_len(&mut errs, "procedure", &b.procedure, 3, 160);
    check_enum(&mut errs, "theatre", &b.theatre, THEATRES);
    check_len(&mut errs, "surgeon", &b.surgeon, 3, 80);
    check_enum(&mut errs, "anaesthesia", &b.anaesthesia, &["general", "spinal", "regional", "local", "sedation"]);
    check_num(&mut errs, "durationMin", Some(b.duration_min as f64), 10.0, 720.0);
    let notes = opt_text(&mut errs, "notes", &b.notes, 500);
    let t = parse_time(&b.starts_at);
    match t {
        None => errs.push("startsAt: not a valid time".into()),
        Some(t) if t < chrono::Utc::now() - chrono::Duration::minutes(30) => errs.push("startsAt: cannot be in the past".into()),
        Some(t) if t > chrono::Utc::now() + chrono::Duration::days(180) => errs.push("startsAt: within 6 months".into()),
        _ => {}
    }
    finish_checks("Invalid booking", errs)?;
    let pt = patient_row(&st.db, &ctx, &b.patient_id).await?;
    let start = crate::platform::audit::iso_ms(t.unwrap());
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    clash(&q, &ctx, &b.theatre, &b.patient_id, &start, b.duration_min).await?;
    let r = q
        .one(
            "INSERT INTO surgery (facility_id, patient_id, procedure_name, theatre, surgeon, anaesthesia, starts_at, duration_min, notes, created_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING id",
            &p![&ctx.facility_id, &b.patient_id, b.procedure.trim(), &b.theatre, b.surgeon.trim(), &b.anaesthesia, &start, b.duration_min, notes, &ctx.user.id],
        )
        .await?;
    let id = r.s("id");
    // The ward gets the pre-operative checklist as a to-do, due two hours before the operation.
    let visit = active_visit(&q, &ctx, &b.patient_id).await?;
    let due = crate::platform::audit::iso_ms(t.unwrap() - chrono::Duration::hours(2));
    q.exec(
        "INSERT INTO clinical_task (facility_id, patient_id, title, due_at, unit_code, priority, source, created_by) VALUES ($1,$2,$3,$4,$5,'routine','system',$6)",
        &p![&ctx.facility_id, &b.patient_id,
            format!("Pre-op checks for {} ({}): consent signed, fasting, site marked, blood grouped, anaesthesia review", b.procedure.trim(), b.theatre),
            due, visit.map(|v| v.1), &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("theatre.book", "success").by(&ctx).resource("surgery", &id).details(json!({ "patientId": pt.s("id"), "theatre": b.theatre }))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": id, "startsAt": start })))
}

async fn lock(q: &Tx<'_>, ctx: &Ctx, id: &str) -> ApiResult<Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Operation"));
    }
    q.opt("SELECT * FROM surgery WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![id, &ctx.facility_id]).await?.ok_or_else(|| ApiError::not_found("Operation"))
}

async fn start(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med3b:theatre.schedule", res_id("surgery", &id)).await?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let s = lock(&q, &ctx, &id).await?;
    if s.s("status") != "scheduled" {
        return Err(ApiError::conflict("invalid_transition", "Only a scheduled operation can start"));
    }
    if q.opt("SELECT 1 AS x FROM surgery WHERE facility_id = $1 AND theatre = $2 AND status = 'in_theatre'", &p![&ctx.facility_id, s.s("theatre")]).await?.is_some() {
        return Err(ApiError::conflict("theatre_busy", format!("Another operation is still in {}", s.s("theatre"))));
    }
    q.exec("UPDATE surgery SET status = 'in_theatre', started_at = now(), version = version + 1 WHERE id = $1", &p![&id]).await?;
    append_audit(&q, &Audit::new("theatre.start", "success").by(&ctx).resource("surgery", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FinishIn {
    notes: String,
}

async fn finish(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<FinishIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med3b:theatre.schedule", res_id("surgery", &id)).await?;
    let b = take(body, "Invalid operation note")?;
    let mut errs = vec![];
    check_len(&mut errs, "notes", &b.notes, 5, 4000);
    finish_checks("Invalid operation note", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let s = lock(&q, &ctx, &id).await?;
    if s.s("status") != "in_theatre" {
        return Err(ApiError::conflict("invalid_transition", "Start the operation first"));
    }
    q.exec("UPDATE surgery SET status = 'done', ended_at = now(), notes = $2, version = version + 1 WHERE id = $1", &p![&id, b.notes.trim()]).await?;
    let pid = s.s("patient_id");
    let visit = active_visit(&q, &ctx, &pid).await?;
    q.exec(
        "INSERT INTO clinical_note (facility_id, patient_id, visit_id, unit_code, kind, objective, plan, recorded_by) VALUES ($1,$2,$3,'Med3b','procedure',$4,$5,$6)",
        &p![&ctx.facility_id, &pid, visit.as_ref().map(|v| v.0.clone()),
            format!("{} in {} — surgeon {}, {} anaesthesia", s.s("procedure_name"), s.s("theatre"), s.s("surgeon"), s.s("anaesthesia")), b.notes.trim(), &ctx.user.id],
    )
    .await?;
    if let Some(fee) = q.opt("SELECT name, price_paise FROM billable_service WHERE facility_id = $1 AND code = 'THEATRE' AND active", &p![&ctx.facility_id]).await? {
        crate::modules::billing::add_charge(&q, &ctx, &pid, visit.as_ref().map(|v| v.0.as_str()), "service", Some(&id),
            &format!("{} — {}", fee.s("name"), s.s("procedure_name")), 1.0, fee.i("price_paise")).await?;
    }
    append_audit(&q, &Audit::new("theatre.finish", "success").by(&ctx).resource("surgery", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CancelIn {
    reason: String,
}

async fn cancel(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<CancelIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Med3b:theatre.schedule", res_id("surgery", &id)).await?;
    let b = take(body, "Invalid cancellation")?;
    let mut errs = vec![];
    check_len(&mut errs, "reason", &b.reason, 3, 200);
    finish_checks("Invalid cancellation", errs)?;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    let s = lock(&q, &ctx, &id).await?;
    if s.s("status") != "scheduled" {
        return Err(ApiError::conflict("invalid_transition", "Only a scheduled operation can be cancelled"));
    }
    q.exec("UPDATE surgery SET status = 'cancelled', cancel_reason = $2, version = version + 1 WHERE id = $1", &p![&id, b.reason.trim()]).await?;
    append_audit(&q, &Audit::new("theatre.cancel", "success").by(&ctx).resource("surgery", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}
