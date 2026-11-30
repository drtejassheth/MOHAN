//! Adm1a — reminders to patients (features modelled on OpenMRS patient communications). Appointment and
//! vaccination reminders are queued automatically; staff send them by SMS / WhatsApp (a click-to-chat link
//! with the text filled in) and mark them sent, until a messaging gateway is connected.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::{RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, audit_standalone};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::context::Ctx;
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/messages", get(list).post(compose))
        .route("/v1/messages/{id}/sent", post(mark_sent))
        .route("/v1/messages/{id}/cancel", post(cancel))
}

/// 09:00 India time on the day before `date` (YYYY-MM-DD), as an ISO instant; now if that has passed.
pub fn day_before_9am(date: &str) -> String {
    let now = chrono::Utc::now();
    match chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d") {
        Ok(d) => {
            let t = (d - chrono::Duration::days(1)).and_hms_opt(3, 30, 0).map(|x| x.and_utc()).unwrap_or(now);
            crate::platform::audit::iso_ms(t.max(now))
        }
        Err(_) => crate::platform::audit::iso_ms(now),
    }
}

/// Queue a message to a patient (inside the caller's transaction).
#[allow(clippy::too_many_arguments)]
pub async fn queue_message(q: &Tx<'_>, ctx: &Ctx, patient_id: &str, phone: &str, kind: &str, ref_id: Option<&str>, text: &str, send_after: String) -> ApiResult<()> {
    q.exec(
        "INSERT INTO patient_message (facility_id, patient_id, phone, kind, ref_id, text, send_after, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
        &p![&ctx.facility_id, patient_id, phone, kind, ref_id, text, send_after, &ctx.user.id],
    )
    .await?;
    Ok(())
}

/// Cancel queued messages about something that no longer applies (e.g. a cancelled appointment).
pub async fn cancel_for(q: &Tx<'_>, ref_id: &str) -> ApiResult<()> {
    q.exec("UPDATE patient_message SET status = 'cancelled' WHERE ref_id = $1 AND status = 'queued'", &p![ref_id]).await?;
    Ok(())
}

#[derive(Deserialize)]
struct ListQ {
    status: Option<String>,
}

async fn list(State(st): St, Extension(ctx): Cx, Query(qs): Query<ListQ>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:message.send", res("patient_message")).await?;
    let status = qs.status.unwrap_or_else(|| "due".into());
    let filter = match status.as_str() {
        "due" => "m.status = 'queued' AND m.send_after <= now()",
        "later" => "m.status = 'queued' AND m.send_after > now()",
        "sent" => "m.status = 'sent' AND m.sent_at > now() - interval '14 days'",
        _ => return Err(ApiError::bad_request("status: due, later or sent")),
    };
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT m.id, m.kind, m.phone, m.text, m.send_after AS "sendAfter", m.status, m.channel, m.sent_at AS "sentAt",
                          su.display_name AS "sentBy", p.id AS "patientId", {PATIENT_LABEL} AS "patientLabel", p.uhid
                     FROM patient_message m JOIN patient p ON p.id = m.patient_id LEFT JOIN app_user su ON su.id = m.sent_by
                    WHERE m.facility_id = $1 AND {filter} ORDER BY m.send_after LIMIT 300"#
            ),
            &p![&ctx.facility_id],
        )
        .await?;
    let counts = st
        .db
        .one(
            "SELECT count(*) FILTER (WHERE status = 'queued' AND send_after <= now())::int AS due,
                    count(*) FILTER (WHERE status = 'queued' AND send_after > now())::int AS later
               FROM patient_message WHERE facility_id = $1",
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "messages": rows, "due": counts.i("due"), "later": counts.i("later") })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ComposeIn {
    patient_id: String,
    text: String,
    #[serde(default)]
    send_on: Option<String>,
}

async fn compose(State(st): St, Extension(ctx): Cx, body: Result<Body_<ComposeIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:message.send", res("patient_message")).await?;
    let b = take(body, "Invalid message")?;
    let mut errs = vec![];
    check_len(&mut errs, "text", &b.text, 5, 500);
    finish_checks("Invalid message", errs)?;
    let pt = crate::modules::chart::patient_row(&st.db, &ctx, &b.patient_id).await?;
    let Some(phone) = pt.os("phone") else { return Err(ApiError::unprocessable("no_phone", "This patient has no phone number")) };
    let when = match b.send_on.as_deref().filter(|d| !d.is_empty()) {
        Some(d) => {
            let day = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").map_err(|_| ApiError::bad_request("sendOn: use YYYY-MM-DD"))?;
            day_before_9am(&(day + chrono::Duration::days(1)).to_string())
        }
        None => now_iso(),
    };
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    queue_message(&q, &ctx, &b.patient_id, &phone, "other", None, b.text.trim(), when).await?;
    q.commit().await?;
    Ok(created(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SentIn {
    channel: String,
}

async fn mark_sent(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<SentIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:message.send", res_id("patient_message", &id)).await?;
    let b = take(body, "Invalid request")?;
    let mut errs = vec![];
    check_enum(&mut errs, "channel", &b.channel, &["sms", "whatsapp", "call"]);
    finish_checks("Invalid request", errs)?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Message"));
    }
    let n = st
        .db
        .exec(
            "UPDATE patient_message SET status = 'sent', channel = $3, sent_by = $4, sent_at = now() WHERE id = $1 AND facility_id = $2 AND status = 'queued'",
            &p![&id, &ctx.facility_id, &b.channel, &ctx.user.id],
        )
        .await?;
    if n == 0 {
        return Err(ApiError::conflict("not_queued", "This message is no longer waiting to be sent"));
    }
    audit_standalone(&st.db, &Audit::new("message.sent", "success").by(&ctx).resource("patient_message", &id)).await?;
    Ok(ok(json!({ "ok": true })))
}

async fn cancel(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:message.send", res_id("patient_message", &id)).await?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("Message"));
    }
    let n = st.db.exec("UPDATE patient_message SET status = 'cancelled' WHERE id = $1 AND facility_id = $2 AND status = 'queued'", &p![&id, &ctx.facility_id]).await?;
    if n == 0 {
        return Err(ApiError::conflict("not_queued", "This message is no longer waiting to be sent"));
    }
    Ok(ok(json!({ "ok": true })))
}
