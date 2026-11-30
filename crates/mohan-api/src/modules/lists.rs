//! Patient lists (features modelled on OpenMRS patient list management): named lists of patients shared
//! within a facility — e.g. "Diabetes follow-up", "Awaiting reports" — with add / remove, showing where
//! each patient is now. Anyone who can find patients can use lists; only the owner renames or deletes one.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::RowExt;
use crate::error::{ApiError, ApiResult};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, audit_standalone};
use crate::platform::authz::{require_permission, res, res_id};
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/lists", get(all).post(create))
        .route("/v1/lists/{id}", get(one).post(update))
        .route("/v1/lists/{id}/delete", post(delete))
        .route("/v1/lists/{id}/members", post(add))
        .route("/v1/lists/{id}/members/{patient_id}/remove", post(remove))
}

async fn all(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res("patient_list")).await?;
    let rows = st
        .db
        .rows(
            r#"SELECT l.id, l.name, l.description, u.display_name AS owner, l.owner_id = $2 AS mine, l.created_at AS "createdAt",
                      (SELECT count(*)::int FROM patient_list_member m WHERE m.list_id = l.id) AS size
                 FROM patient_list l JOIN app_user u ON u.id = l.owner_id
                WHERE l.facility_id = $1 AND l.deleted_at IS NULL ORDER BY l.name"#,
            &p![&ctx.facility_id, &ctx.user.id],
        )
        .await?;
    Ok(ok(json!({ "lists": rows })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListIn {
    name: String,
    #[serde(default)]
    description: Option<String>,
}

fn clean(b: &ListIn) -> ApiResult<(String, Option<String>)> {
    let name = b.name.trim().to_string();
    let desc = trim_opt(&b.description).filter(|d| !d.is_empty());
    let mut errs = vec![];
    check_len(&mut errs, "name", &name, 2, 80);
    if let Some(d) = &desc {
        check_len(&mut errs, "description", d, 0, 300);
    }
    finish_checks("Invalid list", errs)?;
    Ok((name, desc))
}

fn name_taken(e: ApiError) -> ApiError {
    if e.is_unique_violation() { ApiError::conflict("duplicate_list", "A list with that name already exists") } else { e }
}

async fn create(State(st): St, Extension(ctx): Cx, body: Result<Body_<ListIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res("patient_list")).await?;
    let (name, desc) = clean(&take(body, "Invalid list")?)?;
    let r = st
        .db
        .one(
            "INSERT INTO patient_list (facility_id, name, description, owner_id) VALUES ($1,$2,$3,$4) RETURNING id",
            &p![&ctx.facility_id, &name, desc, &ctx.user.id],
        )
        .await
        .map_err(name_taken)?;
    let id = r.s("id");
    audit_standalone(&st.db, &Audit::new("list.create", "success").by(&ctx).resource("patient_list", &id)).await?;
    Ok(created(json!({ "id": id, "name": name })))
}

async fn load(st: &AppState, ctx: &crate::platform::context::Ctx, id: &str) -> ApiResult<serde_json::Value> {
    if !is_uuid(id) {
        return Err(ApiError::not_found("List"));
    }
    st.db
        .opt("SELECT * FROM patient_list WHERE id = $1 AND facility_id = $2 AND deleted_at IS NULL", &p![id, &ctx.facility_id])
        .await?
        .ok_or_else(|| ApiError::not_found("List"))
}

async fn one(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res_id("patient_list", &id)).await?;
    let l = load(&st, &ctx, &id).await?;
    let members = st
        .db
        .rows(
            &format!(
                r#"SELECT p.id, p.uhid, {PATIENT_LABEL} AS label, p.sex_admin AS sex, p.age_estimate_years::float AS "ageYears",
                          p.age_is_estimate AS "ageIsEstimate", p.phone, p.is_provisional AS provisional, m.added_at AS "addedAt",
                          u.display_name AS "addedBy", v.unit_code AS "unitCode"
                     FROM patient_list_member m JOIN patient p ON p.id = m.patient_id JOIN app_user u ON u.id = m.added_by
                     LEFT JOIN patient_visit v ON v.patient_id = p.id AND v.status = 'active'
                    WHERE m.list_id = $1 ORDER BY m.added_at DESC"#
            ),
            &p![&id],
        )
        .await?;
    let owner = st.db.one("SELECT display_name FROM app_user WHERE id = $1", &p![l.s("owner_id")]).await?;
    audit_standalone(&st.db, &Audit::new("list.read", "success").by(&ctx).resource("patient_list", &id)).await?;
    Ok(ok(json!({
        "list": { "id": id, "name": l.s("name"), "description": l.os("description"), "owner": owner.s("display_name"), "mine": l.s("owner_id") == ctx.user.id },
        "members": members,
    })))
}

async fn update(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ListIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res_id("patient_list", &id)).await?;
    let (name, desc) = clean(&take(body, "Invalid list")?)?;
    let l = load(&st, &ctx, &id).await?;
    if l.s("owner_id") != ctx.user.id {
        return Err(ApiError::forbidden("Only the person who made a list can rename it"));
    }
    st.db.exec("UPDATE patient_list SET name = $2, description = $3 WHERE id = $1", &p![&id, &name, desc]).await.map_err(name_taken)?;
    Ok(ok(json!({ "id": id, "name": name })))
}

async fn delete(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res_id("patient_list", &id)).await?;
    let l = load(&st, &ctx, &id).await?;
    if l.s("owner_id") != ctx.user.id {
        return Err(ApiError::forbidden("Only the person who made a list can delete it"));
    }
    st.db.exec("UPDATE patient_list SET deleted_at = now() WHERE id = $1", &p![&id]).await?;
    audit_standalone(&st.db, &Audit::new("list.delete", "success").by(&ctx).resource("patient_list", &id)).await?;
    Ok(ok(json!({ "id": id, "deleted": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AddIn {
    patient_id: String,
}

async fn add(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<AddIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res_id("patient_list", &id)).await?;
    let b = take(body, "Invalid list entry")?;
    load(&st, &ctx, &id).await?;
    if !is_uuid(&b.patient_id) || st.db.opt("SELECT 1 AS x FROM patient WHERE id = $1 AND org_id = $2", &p![&b.patient_id, &ctx.org_id]).await?.is_none() {
        return Err(ApiError::not_found("Patient"));
    }
    let n = st
        .db
        .exec(
            "INSERT INTO patient_list_member (list_id, patient_id, added_by) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING",
            &p![&id, &b.patient_id, &ctx.user.id],
        )
        .await?;
    if n == 0 {
        return Err(ApiError::conflict("already_on_list", "This patient is already on the list"));
    }
    audit_standalone(&st.db, &Audit::new("list.add", "success").by(&ctx).resource("patient_list", &id).details(json!({ "patientId": b.patient_id }))).await?;
    Ok(created(json!({ "ok": true })))
}

async fn remove(State(st): St, Extension(ctx): Cx, Path((id, patient_id)): Path<(String, String)>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1a:patient.read", res_id("patient_list", &id)).await?;
    load(&st, &ctx, &id).await?;
    if !is_uuid(&patient_id) {
        return Err(ApiError::not_found("Patient"));
    }
    st.db.exec("DELETE FROM patient_list_member WHERE list_id = $1 AND patient_id = $2", &p![&id, &patient_id]).await?;
    audit_standalone(&st.db, &Audit::new("list.remove", "success").by(&ctx).resource("patient_list", &id).details(json!({ "patientId": patient_id }))).await?;
    Ok(ok(json!({ "ok": true })))
}
