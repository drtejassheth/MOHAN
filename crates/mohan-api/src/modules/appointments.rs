//! Appointments (features modelled on OpenMRS appointments): book a patient into a non-emergency Medical
//! section, optionally with a doctor; reschedule, cancel, check in (which starts the visit and puts the
//! patient in that section's queue). A booking still open after its day is shown as missed. Days are India
//! time (UTC+05:30).
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::modules::visits::open_visit;
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::clinical::{emergency_presentation, is_patient_unit};
use serde::Deserialize;
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/appointments", get(day).post(book))
        .route("/v1/appointments/month", get(month))
        .route("/v1/appointments/{id}/reschedule", post(reschedule))
        .route("/v1/appointments/{id}/cancel", post(cancel))
        .route("/v1/appointments/{id}/check-in", post(check_in))
}

/// Status as shown: a booking still "scheduled" after its (India) day is "missed".
pub(crate) const SHOWN_STATUS: &str = "CASE WHEN a.status = 'scheduled' AND (a.starts_at + interval '330 minutes')::date < (now() + interval '330 minutes')::date
      THEN 'missed' ELSE a.status END";

const COLS: &str = r#"a.id, a.patient_id AS "patientId", a.unit_code AS "unitCode", a.provider_id AS "providerId", u.display_name AS provider,
    a.starts_at AS "startsAt", a.duration_min AS "durationMin", a.reason, a.cancel_reason AS "cancelReason", a.visit_id AS "visitId", a.version"#;

fn ist_day_bounds(day: &str) -> ApiResult<(String, String)> {
    let d = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").map_err(|_| ApiError::bad_request("date: use YYYY-MM-DD"))?;
    let start = d.and_hms_opt(0, 0, 0).unwrap() - chrono::Duration::minutes(330);
    Ok((format!("{}Z", start.format("%Y-%m-%dT%H:%M:%S")), format!("{}Z", (start + chrono::Duration::days(1)).format("%Y-%m-%dT%H:%M:%S"))))
}

fn today_ist() -> String {
    (chrono::Utc::now() + chrono::Duration::minutes(330)).format("%Y-%m-%d").to_string()
}

#[derive(Deserialize)]
struct DayQuery {
    date: Option<String>,
    unit: Option<String>,
}

/// One day's appointments (all sections, or one) with the day's figures.
async fn day(State(st): St, Extension(ctx): Cx, Query(qs): Query<DayQuery>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res("appointment")).await?;
    let date = qs.date.unwrap_or_else(today_ist);
    let (from, to) = ist_day_bounds(&date)?;
    let unit_filter = if qs.unit.is_some() { "AND a.unit_code = $4" } else { "" };
    let mut params = p![&ctx.facility_id, &from, &to];
    if let Some(u) = &qs.unit {
        params.push(u.into());
    }
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT {COLS}, {SHOWN_STATUS} AS status, p.uhid, {PATIENT_LABEL} AS "patientLabel", p.sex_admin AS sex,
                          p.age_estimate_years::float AS "ageYears", p.phone
                     FROM appointment a JOIN patient p ON p.id = a.patient_id LEFT JOIN app_user u ON u.id = a.provider_id
                    WHERE a.facility_id = $1 AND a.starts_at >= $2 AND a.starts_at < $3 {unit_filter}
                    ORDER BY a.starts_at"#
            ),
            &params,
        )
        .await?;
    let count = |s: &str| rows.iter().filter(|r| r.s("status") == s).count();
    let metrics = json!({
        "total": rows.len(), "scheduled": count("scheduled"), "checkedIn": count("checked_in"), "completed": count("completed"),
        "missed": count("missed"), "cancelled": count("cancelled"),
    });
    Ok(ok(json!({ "date": date, "appointments": rows, "metrics": metrics })))
}

#[derive(Deserialize)]
struct MonthQuery {
    month: Option<String>,
}

/// Bookings per day for a month (calendar view), cancelled ones excluded.
async fn month(State(st): St, Extension(ctx): Cx, Query(qs): Query<MonthQuery>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res("appointment")).await?;
    let month = qs.month.unwrap_or_else(|| today_ist()[..7].to_string());
    let first = chrono::NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").map_err(|_| ApiError::bad_request("month: use YYYY-MM"))?;
    let next = if first.month0() == 11 { first.with_year(first.year() + 1).and_then(|d| d.with_month(1)) } else { first.with_month(first.month() + 1) }.unwrap();
    let (from, _) = ist_day_bounds(&first.to_string())?;
    let (to, _) = ist_day_bounds(&next.to_string())?;
    let rows = st
        .db
        .rows(
            r#"SELECT to_char(a.starts_at + interval '330 minutes', 'YYYY-MM-DD') AS day, count(*)::int AS n
                 FROM appointment a WHERE a.facility_id = $1 AND a.starts_at >= $2 AND a.starts_at < $3 AND a.status <> 'cancelled'
                GROUP BY 1 ORDER BY 1"#,
            &p![&ctx.facility_id, &from, &to],
        )
        .await?;
    Ok(ok(json!({ "month": month, "days": rows })))
}
use chrono::Datelike;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Book {
    patient_id: String,
    unit_code: String,
    #[serde(default)]
    provider_id: Option<String>,
    starts_at: String,
    #[serde(default = "fifteen")]
    duration_min: i64,
    #[serde(default)]
    reason: Option<String>,
}
fn fifteen() -> i64 {
    15
}

fn check_slot(unit: &str, starts_at: &str, duration: i64, reason: &Option<String>) -> ApiResult<chrono::DateTime<chrono::Utc>> {
    let mut errs = vec![];
    if !is_patient_unit(unit) || emergency_presentation(unit).is_some() {
        errs.push("unitCode: appointments are for Outpatients, Inpatients and Diagnostics sections".to_string());
    }
    if !(5..=240).contains(&duration) {
        errs.push("durationMin: 5–240".into());
    }
    if let Some(r) = reason {
        check_len(&mut errs, "reason", r, 0, 300);
    }
    finish_checks("Invalid appointment", errs)?;
    let t = parse_time(starts_at).ok_or_else(|| ApiError::bad_request("startsAt: not a valid time"))?;
    let now = chrono::Utc::now();
    if t < now - chrono::Duration::minutes(10) {
        return Err(ApiError::bad_request("An appointment cannot be booked in the past"));
    }
    if t > now + chrono::Duration::days(366) {
        return Err(ApiError::bad_request("Appointments can be booked up to a year ahead"));
    }
    Ok(t)
}

/// The doctor (if any) and the patient must be free for the whole slot.
async fn assert_free(q: &Tx<'_>, ctx: &Ctx, patient: &str, provider: Option<&str>, start: &str, duration: i64, except: Option<&str>) -> ApiResult<()> {
    let clash = q
        .opt(
            &format!(
                r#"SELECT a.patient_id = $2 AS same_patient, {PATIENT_LABEL} AS who FROM appointment a JOIN patient p ON p.id = a.patient_id
                    WHERE a.facility_id = $1 AND a.status IN ('scheduled','checked_in') AND a.id::text <> $6
                      AND (a.patient_id = $2 OR ($3::uuid IS NOT NULL AND a.provider_id = $3::uuid))
                      AND a.starts_at < $4::timestamptz + make_interval(mins => $5::int)
                      AND $4::timestamptz < a.starts_at + make_interval(mins => a.duration_min)
                    LIMIT 1"#
            ),
            &p![&ctx.facility_id, patient, provider.map(String::from), start, duration, except.unwrap_or("")],
        )
        .await?;
    match clash {
        Some(c) if c.b("same_patient") => Err(ApiError::conflict("patient_busy", "The patient already has an appointment at that time")),
        Some(c) => Err(ApiError::conflict("provider_busy", format!("The doctor is already booked then (with {})", c.s("who")))),
        None => Ok(()),
    }
}

async fn assert_provider(q: &Tx<'_>, ctx: &Ctx, provider: &str) -> ApiResult<()> {
    if !is_uuid(provider)
        || q.opt(
            "SELECT 1 AS ok FROM user_role ur JOIN role_permission rp ON rp.role_code = ur.role_code
              WHERE ur.user_id = $1 AND ur.facility_id = $2 AND rp.permission_code = 'Med1a:disposition.record'",
            &p![provider, &ctx.facility_id],
        )
        .await?
        .is_none()
    {
        return Err(ApiError::bad_request("providerId: not a doctor at this facility"));
    }
    Ok(())
}

async fn book(State(st): St, Extension(ctx): Cx, body: Result<Body_<Book>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:appointment.manage", res("appointment")).await?;
    let mut b = take(body, "Invalid appointment")?;
    b.reason = trim_opt(&b.reason).filter(|r| !r.is_empty());
    let t = check_slot(&b.unit_code, &b.starts_at, b.duration_min, &b.reason)?;
    let start = crate::platform::audit::iso_ms(t);
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    if !is_uuid(&b.patient_id) || q.opt("SELECT 1 AS ok FROM patient WHERE id = $1 AND org_id = $2", &p![&b.patient_id, &ctx.org_id]).await?.is_none() {
        return Err(ApiError::not_found("Patient"));
    }
    if let Some(pr) = &b.provider_id {
        assert_provider(&q, &ctx, pr).await?;
    }
    assert_free(&q, &ctx, &b.patient_id, b.provider_id.as_deref(), &start, b.duration_min, None).await?;
    let a = q
        .one(
            "INSERT INTO appointment (facility_id, patient_id, unit_code, provider_id, starts_at, duration_min, reason, created_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id",
            &p![&ctx.facility_id, &b.patient_id, &b.unit_code, b.provider_id.clone(), &start, b.duration_min, b.reason.clone(), &ctx.user.id],
        )
        .await?;
    let id = a.s("id");
    remind(&q, &ctx, &b.patient_id, &id, &b.unit_code, t).await?;
    append_audit(&q, &Audit::new("appointment.book", "success").by(&ctx).resource("appointment", &id)
        .details(json!({ "unit": b.unit_code, "startsAt": start }))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": id, "startsAt": start, "status": "scheduled" })))
}

/// Queue a reminder for the day before (09:00 India time), if the patient has a phone number.
async fn remind(q: &Tx<'_>, ctx: &Ctx, patient_id: &str, appointment_id: &str, unit: &str, t: chrono::DateTime<chrono::Utc>) -> ApiResult<()> {
    let pt = q.one(&format!("SELECT p.phone, {PATIENT_LABEL} AS label FROM patient p WHERE p.id = $1"), &p![patient_id]).await?;
    let Some(phone) = pt.os("phone") else { return Ok(()) };
    let local = t + chrono::Duration::minutes(330);
    let fac = q.one("SELECT name FROM facility WHERE id = $1", &p![&ctx.facility_id]).await?;
    let text = format!(
        "Reminder: {} has an appointment at {} ({}) on {}. Please bring this message and any old reports.",
        pt.s("label"), fac.s("name"), mohan_core::subdivision_name(unit), local.format("%d %b %Y, %I:%M %p")
    );
    crate::modules::messages::queue_message(q, ctx, patient_id, &phone, "appointment", Some(appointment_id), &text,
        crate::modules::messages::day_before_9am(&local.date_naive().to_string())).await
}

async fn load(q: &Tx<'_>, ctx: &Ctx, id: &str, version: i64) -> ApiResult<serde_json::Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("Appointment"));
    }
    let a = q
        .opt(&format!("SELECT a.*, {SHOWN_STATUS} AS shown FROM appointment a WHERE a.id = $1 AND a.facility_id = $2 FOR UPDATE"), &p![id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Appointment"))?;
    if a.i("version") != version {
        return Err(ApiError::conflict("version_conflict", "This appointment was changed by someone else; reload and retry")
            .with(json!({ "currentVersion": a.i("version") })));
    }
    Ok(a)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Reschedule {
    expected_version: i64,
    starts_at: String,
    #[serde(default)]
    duration_min: Option<i64>,
    /// absent = keep; null = no particular doctor
    #[serde(default, deserialize_with = "some")]
    provider_id: Option<Option<String>>,
}
fn some<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Ok(Some(Option::<String>::deserialize(d)?))
}

async fn reschedule(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Reschedule>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:appointment.manage", res_id("appointment", &id)).await?;
    let b = take(body, "Invalid reschedule")?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let a = load(&q, &ctx, &id, b.expected_version).await?;
    if !matches!(a.s("shown").as_str(), "scheduled" | "missed") {
        return Err(ApiError::unprocessable("invalid_transition", "Only an open booking can be rescheduled"));
    }
    let duration = b.duration_min.unwrap_or(a.i("duration_min"));
    let t = check_slot(&a.s("unit_code"), &b.starts_at, duration, &None)?;
    let start = crate::platform::audit::iso_ms(t);
    let provider = match &b.provider_id {
        Some(p_) => p_.clone(),
        None => a.os("provider_id"),
    };
    if let Some(pr) = &provider {
        assert_provider(&q, &ctx, pr).await?;
    }
    assert_free(&q, &ctx, &a.s("patient_id"), provider.as_deref(), &start, duration, Some(&id)).await?;
    q.exec(
        "UPDATE appointment SET starts_at = $2, duration_min = $3, provider_id = $4, version = version + 1 WHERE id = $1",
        &p![&id, &start, duration, provider],
    )
    .await?;
    crate::modules::messages::cancel_for(&q, &id).await?;
    remind(&q, &ctx, &a.s("patient_id"), &id, &a.s("unit_code"), t).await?;
    append_audit(&q, &Audit::new("appointment.reschedule", "success").by(&ctx).resource("appointment", &id).details(json!({ "startsAt": start }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": id, "startsAt": start, "version": a.i("version") + 1 })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Cancel {
    expected_version: i64,
    reason: String,
}

async fn cancel(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<Cancel>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:appointment.manage", res_id("appointment", &id)).await?;
    let b = take(body, "Invalid cancellation")?;
    let reason = b.reason.trim().to_string();
    if reason.chars().count() < 2 {
        return Err(ApiError::bad_request("Give a reason for cancelling"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let a = load(&q, &ctx, &id, b.expected_version).await?;
    if !matches!(a.s("shown").as_str(), "scheduled" | "missed") {
        return Err(ApiError::unprocessable("invalid_transition", "Only an open booking can be cancelled"));
    }
    q.exec("UPDATE appointment SET status = 'cancelled', cancel_reason = $2, version = version + 1 WHERE id = $1", &p![&id, &reason]).await?;
    crate::modules::messages::cancel_for(&q, &id).await?;
    append_audit(&q, &Audit::new("appointment.cancel", "success").by(&ctx).resource("appointment", &id).reason(Some(reason))).await?;
    q.commit().await?;
    Ok(ok(json!({ "id": id, "status": "cancelled", "version": a.i("version") + 1 })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CheckIn {
    expected_version: i64,
}

/// The patient has arrived: start their visit in the booked section (they join its queue).
async fn check_in(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<CheckIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:appointment.manage", res_id("appointment", &id)).await?;
    let b = take(body, "Invalid check-in")?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let a = load(&q, &ctx, &id, b.expected_version).await?;
    match a.s("shown").as_str() {
        "scheduled" => {}
        "missed" => return Err(ApiError::unprocessable("missed", "This appointment's day has passed — book a new one, or register the patient as an arrival")),
        _ => return Err(ApiError::unprocessable("invalid_transition", "Only a booked appointment can be checked in")),
    }
    let day = (parse_time(&a.s("starts_at")).unwrap() + chrono::Duration::minutes(330)).format("%Y-%m-%d").to_string();
    if day != today_ist() {
        return Err(ApiError::unprocessable("not_today", "Check-in is on the day of the appointment — reschedule it to today first"));
    }
    let pid = a.s("patient_id");
    if let Some(v) = q.opt("SELECT unit_code FROM patient_visit WHERE patient_id = $1 AND status = 'active'", &p![&pid]).await? {
        return Err(ApiError::conflict("already_here", format!("The patient is already in {} — send them on from there", mohan_core::subdivision_name(&v.s("unit_code")))));
    }
    let unit = a.s("unit_code");
    let reason = a.os("reason").map(|r| format!("Appointment: {r}")).unwrap_or_else(|| "Appointment".into());
    let visit = open_visit(&q, &ctx, &pid, &unit, &reason, "other", &now_iso(), None, None).await?;
    q.exec("UPDATE appointment SET status = 'checked_in', visit_id = $2, version = version + 1 WHERE id = $1", &p![&id, &visit]).await?;
    append_audit(&q, &Audit::new("appointment.check_in", "success").by(&ctx).resource("appointment", &id).details(json!({ "visitId": visit, "unit": unit })))
        .await?;
    q.commit().await?;
    Ok(ok(json!({ "id": id, "status": "checked_in", "visitId": visit, "unitCode": unit, "version": a.i("version") + 1 })))
}
