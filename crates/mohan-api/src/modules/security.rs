//! Adm3a (break-glass) + Adm3d (audit read/verify) + Med2a chart placeholder used to exercise access policy.
use crate::app::{AppState, Body_, Cx, St, created, ok, valid};
use crate::db::{P, RowExt};
use crate::error::{ApiError, ApiResult};
use crate::p;
use crate::platform::audit::{Audit, append_audit, audit_standalone, verify_audit_chain};
use crate::platform::authz::{Res, require_permission, res, res_id};
use crate::platform::outbox::{Emit, emit};
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::BREAK_GLASS_ELIGIBLE;
use mohan_core::events::types;
use mohan_core::schemas::{BreakGlassRequest, BreakGlassReview};
use serde::Deserialize;
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/break-glass", post(request))
        .route("/v1/break-glass/reviews", get(reviews))
        .route("/v1/break-glass/{id}/review", post(review))
        .route("/v1/chart/{patient_ref}", get(chart))
        .route("/v1/audit", get(audit))
        .route("/v1/audit/verify", get(verify))
}

async fn request(State(st): St, Extension(ctx): Cx, Body_(body): Body_<BreakGlassRequest>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:breakglass.request", res("break_glass")).await?;
    let b = valid(body).map_err(|e| ApiError::bad_request("Invalid break-glass request").with(e.details.unwrap_or_default()))?;
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let g = q
        .one(
            r#"INSERT INTO break_glass_grant (user_id, facility_id, session_id, patient_ref, reason, permissions, expires_at)
               VALUES ($1,$2,$3,$4,$5,$6, now() + ($7 || ' minutes')::interval)
               RETURNING id, patient_ref AS "patientRef", permissions, granted_at AS "grantedAt", expires_at AS "expiresAt""#,
            &p![&ctx.user.id, &ctx.facility_id, &ctx.session_id, &b.patient_ref, &b.reason, P::arr(BREAK_GLASS_ELIGIBLE), b.minutes.to_string()],
        )
        .await?;
    let gid = g.s("id");
    emit(&q, &ctx, Emit {
        kind: types::BREAK_GLASS_ACTIVATED, aggregate_type: "break_glass", aggregate_id: &gid, aggregate_version: 1,
        origin_code: "Adm3a", target_code: Some("Adm3d"), payload: json!({ "grantId": gid }),
    })
    .await?;
    let mut a = Audit::new("breakglass.activate", "success").by(&ctx).resource("patient", &b.patient_ref).reason(Some(b.reason.clone()))
        .details(json!({ "minutes": b.minutes, "permissions": g["permissions"] }));
    a.break_glass_id = Some(gid.clone());
    append_audit(&q, &a).await?;
    q.commit().await?;
    Ok(created(g))
}

async fn reviews(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:breakglass.review", res("break_glass")).await?;
    let rows = st
        .db
        .rows(
            r#"SELECT g.id, u.display_name AS "user", g.patient_ref AS "patientRef", g.reason, g.granted_at AS "grantedAt",
                      g.expires_at AS "expiresAt", g.review_outcome AS "reviewOutcome", g.reviewed_at AS "reviewedAt",
                      (SELECT count(*)::int FROM audit_event a WHERE a.break_glass_id = g.id) AS "auditedActions"
                 FROM break_glass_grant g JOIN app_user u ON u.id = g.user_id
                WHERE g.facility_id = $1 ORDER BY (g.review_outcome IS NULL) DESC, g.granted_at DESC LIMIT 200"#,
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "grants": rows })))
}

async fn review(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, Body_(body): Body_<BreakGlassReview>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:breakglass.review", res_id("break_glass", &id)).await?;
    let b = valid(body).map_err(|e| ApiError::bad_request("Invalid review").with(e.details.unwrap_or_default()))?;
    if !crate::modules::ed_common::is_uuid(&id) {
        return Err(ApiError::not_found("Break-glass grant"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let g = q
        .opt("SELECT id, user_id, review_outcome FROM break_glass_grant WHERE id = $1 AND facility_id = $2 FOR UPDATE", &p![&id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("Break-glass grant"))?;
    if g.s("user_id") == ctx.user.id {
        return Err(ApiError::new(403, "self_review", "You cannot review your own break-glass access"));
    }
    if g.os("review_outcome").is_some() {
        return Err(ApiError::new(409, "already_reviewed", "Already reviewed"));
    }
    q.exec(
        "UPDATE break_glass_grant SET review_outcome = $2, review_note = $3, reviewed_by = $4, reviewed_at = now() WHERE id = $1",
        &p![g.s("id"), &b.outcome, &b.note, &ctx.user.id],
    )
    .await?;
    append_audit(&q, &Audit::new("breakglass.review", "success").by(&ctx).resource("break_glass", g.s("id")).details(json!({ "outcome": b.outcome })))
        .await?;
    q.commit().await?;
    Ok(ok(json!({ "id": g.s("id"), "reviewOutcome": b.outcome })))
}

/// Med2a chart (Phase 2 placeholder). Real chart content arrives with the Phase 2 clinical workspace.
async fn chart(State(st): St, Extension(ctx): Cx, Path(patient_ref): Path<String>) -> ApiResult<Response> {
    let d = require_permission(&st.db, &ctx, "Med2a:chart.read", Res { ty: "patient", id: None, patient_ref: Some(&patient_ref) }).await?;
    let bg = d.via_break_glass.clone();
    let a = Audit::new("chart.read", "success")
        .by(&ctx)
        .resource("patient", &patient_ref)
        .break_glass(bg.as_ref().map(|g| g.id.clone()))
        .reason(bg.as_ref().map(|_| "break-glass"));
    audit_standalone(&st.db, &a).await?;
    Ok(ok(json!({
        "patientRef": patient_ref,
        "viaBreakGlass": bg.is_some(),
        "breakGlassExpiresAt": bg.as_ref().map(|g| g.expires_at.clone()),
        "status": "not_implemented",
        "note": "Clinical chart (Med2a) is delivered in Phase 2. This endpoint exists to verify access policy and audit.",
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuditQuery {
    limit: Option<String>,
    resource_id: Option<String>,
    actor_id: Option<String>,
}

async fn audit(State(st): St, Extension(ctx): Cx, Query(qs): Query<AuditQuery>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3d:audit.read", res("audit")).await?;
    let limit = qs.limit.and_then(|l| l.parse::<f64>().ok()).filter(|l| *l != 0.0 && l.is_finite()).unwrap_or(100.0).clamp(1.0, 500.0) as i64;
    let mut params: Vec<P> = p![&ctx.facility_id, limit];
    let mut where_ = vec!["(a.facility_id = $1 OR a.facility_id IS NULL)".to_string()];
    if let Some(r) = qs.resource_id.filter(|s| !s.is_empty()) {
        params.push(r.into());
        where_.push(format!("a.resource_id = ${}", params.len()));
    }
    if let Some(a) = qs.actor_id.filter(|s| !s.is_empty()) {
        params.push(a.into());
        where_.push(format!("a.actor_id = ${}", params.len()));
    }
    let rows = st
        .db
        .rows(
            &format!(
                r#"SELECT a.id::text AS id, a.occurred_at AS "occurredAt", a.actor_type AS "actorType", a.actor_id AS "actorId",
                          u.display_name AS "actorName", a.actor_roles AS "actorRoles", a.action, a.resource_type AS "resourceType",
                          a.resource_id AS "resourceId", a.outcome, a.reason, a.break_glass_id AS "breakGlassId",
                          a.correlation_id AS "correlationId", a.details
                     FROM audit_event a LEFT JOIN app_user u ON u.id::text = a.actor_id
                    WHERE {} ORDER BY a.id DESC LIMIT $2"#,
                where_.join(" AND ")
            ),
            &params,
        )
        .await?;
    // Reading the audit log is itself audited.
    audit_standalone(&st.db, &Audit::new("audit.read", "success").by(&ctx).resource_type("audit").details(json!({ "limit": limit }))).await?;
    Ok(ok(json!({ "events": rows })))
}

async fn verify(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3d:audit.read", res("audit")).await?;
    Ok(ok(verify_audit_chain(&st.db).await?))
}
