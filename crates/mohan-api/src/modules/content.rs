//! Edu3d — clinical protocol registry: read and approve/retire versions.
use crate::app::{AppState, Body_, Cx, St, ok};
use crate::db::{P, RowExt};
use crate::error::{ApiError, ApiResult};
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::authz::{require_permission, res, res_id};
use crate::platform::outbox::{Emit, emit};
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use mohan_core::clinical::{CHECKLISTS, CONTENT, SOURCE_DOCS};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

// The Indian STG and the Nepal STP disagree on burn fluid coefficients; only one family may be approved.
const STG_FLUID: &[&str] =
    &["calc.burn-fluid.stg-in.modified-brooke", "calc.burn-fluid.stg-in.modified-parkland", "calc.burn-fluid.stg-in.paediatric"];
const NP_FLUID: &[&str] = &["calc.burn-fluid.np-stp.atls10"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/content", get(list))
        .route("/v1/content/{code}/{version}/approve", post(approve))
        .route("/v1/content/{code}/{version}/retire", post(retire))
}

async fn list(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Edu3d:content.read", res("clinical_content")).await?;
    let rows = st
        .db
        .rows(
            r#"SELECT c.code, c.version, c.status, c.approved_at AS "approvedAt", u.display_name AS "approvedBy",
                      c.approval_note AS "approvalNote", c.review_due AS "reviewDue", c.effective_from AS "effectiveFrom"
                 FROM clinical_content_version c LEFT JOIN app_user u ON u.id = c.approved_by"#,
            &[],
        )
        .await?;
    let state: HashMap<String, Value> = rows.into_iter().map(|r| (format!("{}@{}", r.s("code"), r.s("version")), r)).collect();
    let mut defs: Vec<Value> = CONTENT.iter().map(|c| serde_json::to_value(c).unwrap()).collect();
    for c in CHECKLISTS.iter().filter(|c| !CONTENT.iter().any(|d| d.code == c.code)) {
        let n: usize = c.sections.iter().map(|s| s.items.len()).sum();
        defs.push(json!({ "code": c.code, "version": c.version, "title": c.title, "ownerCode": c.owner_code, "kind": "checklist",
            "output": "reference", "population": "", "sources": [], "summary": format!("{n} documented items"), "reviewNotes": [] }));
    }
    let items: Vec<Value> = defs
        .into_iter()
        .map(|mut d| {
            let key = format!("{}@{}", d.s("code"), d.s("version"));
            match state.get(&key) {
                Some(s) => {
                    for (k, v) in s.as_object().unwrap() {
                        d[k] = v.clone();
                    }
                }
                None => d["status"] = json!("unregistered"),
            }
            d
        })
        .collect();
    let sources: serde_json::Map<String, Value> = SOURCE_DOCS
        .iter()
        .map(|s| (s.id.to_string(), json!({ "title": s.title, "publisher": s.publisher, "jurisdiction": s.jurisdiction, "licence": s.licence })))
        .collect();
    Ok(ok(json!({ "sources": sources, "items": items })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Approve {
    note: String,
    review_due: String,
}

async fn approve(State(st): St, Extension(ctx): Cx, Path((code, version)): Path<(String, String)>, body: Result<Body_<Approve>, ApiError>) -> ApiResult<Response> {
    let key = format!("{code}@{version}");
    require_permission(&st.db, &ctx, "Edu3d:content.approve", res_id("clinical_content", &key)).await?;
    let bad = || ApiError::bad_request("Approval note (min 10 chars) and review date are required");
    let Body_(b) = body.map_err(|_| bad())?;
    let note = b.note.trim().to_string();
    let date_ok = regex::Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap().is_match(&b.review_due);
    if !(10..=1000).contains(&note.chars().count()) || !date_ok {
        return Err(bad());
    }
    let due = chrono::NaiveDate::parse_from_str(&b.review_due, "%Y-%m-%d").map_err(|_| bad())?;
    if due.and_hms_opt(0, 0, 0).unwrap().and_utc() <= chrono::Utc::now() {
        return Err(ApiError::bad_request("Review date must be in the future"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let row = q
        .opt("SELECT status FROM clinical_content_version WHERE code = $1 AND version = $2 FOR UPDATE", &p![&code, &version])
        .await?
        .ok_or_else(|| ApiError::not_found("Content version"))?;
    if row.s("status") != "in_review" {
        return Err(ApiError::conflict("not_in_review", format!("Only versions in review can be approved (this one is {})", row.s("status"))));
    }
    let clash: &[&str] = if STG_FLUID.contains(&code.as_str()) {
        NP_FLUID
    } else if NP_FLUID.contains(&code.as_str()) {
        STG_FLUID
    } else {
        &[]
    };
    if !clash.is_empty() {
        let approved = q.rows("SELECT code FROM clinical_content_version WHERE code = ANY($1) AND status = 'approved'", &[P::arr(clash)]).await?;
        if !approved.is_empty() {
            let list: Vec<String> = approved.iter().map(|a| a.s("code")).collect();
            return Err(ApiError::conflict(
                "conflicting_protocol_approved",
                format!("Conflicting burn-fluid protocol already approved: {}. Retire it first.", list.join(", ")),
            ));
        }
    }
    q.exec(
        "UPDATE clinical_content_version SET status = 'approved', approved_by = $3, approved_at = now(), approval_note = $4, review_due = $5, effective_from = now()
          WHERE code = $1 AND version = $2",
        &p![&code, &version, &ctx.user.id, &note, &b.review_due],
    )
    .await?;
    emit(&q, &ctx, Emit {
        kind: "ClinicalContentApproved", aggregate_type: "clinical_content", aggregate_id: &key, aggregate_version: 1,
        origin_code: "Edu3d", target_code: None, payload: json!({ "code": code, "version": version }),
    })
    .await?;
    append_audit(&q, &Audit::new("content.approve", "success").by(&ctx).resource("clinical_content", &key).reason(Some(note))).await?;
    q.commit().await?;
    Ok(ok(json!({ "code": code, "version": version, "status": "approved" })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Retire {
    note: String,
}

async fn retire(State(st): St, Extension(ctx): Cx, Path((code, version)): Path<(String, String)>, body: Result<Body_<Retire>, ApiError>) -> ApiResult<Response> {
    let key = format!("{code}@{version}");
    require_permission(&st.db, &ctx, "Edu3d:content.approve", res_id("clinical_content", &key)).await?;
    let Body_(b) = body.map_err(|_| ApiError::bad_request("Retirement note required"))?;
    let note = b.note.trim().to_string();
    if !(10..=1000).contains(&note.chars().count()) {
        return Err(ApiError::bad_request("Retirement note required"));
    }
    let mut conn = st.db.conn().await?;
    let q = conn.begin().await?;
    let r = q
        .rows(
            "UPDATE clinical_content_version SET status = 'retired', approval_note = $3 WHERE code = $1 AND version = $2 AND status IN ('in_review','approved') RETURNING code",
            &p![&code, &version, &note],
        )
        .await?;
    if r.is_empty() {
        return Err(ApiError::not_found("Active content version"));
    }
    append_audit(&q, &Audit::new("content.retire", "success").by(&ctx).resource("clinical_content", &key).reason(Some(note))).await?;
    q.commit().await?;
    Ok(ok(json!({ "code": code, "version": version, "status": "retired" })))
}
