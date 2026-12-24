//! Adm1c — staff credentials and the weekly duty roster (features modelled on OpenMRS provider management);
//! Adm3a — user and role administration (features modelled on OpenMRS admin tools).
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::db::RowExt;
use crate::error::{ApiError, ApiResult};
use crate::modules::chart::opt_text;
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, audit_standalone};
use crate::platform::authz::{require_permission, res, res_id};
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router, extract::State};
use serde::Deserialize;
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/staff", get(staff))
        .route("/v1/staff/{id}/profile", post(profile))
        .route("/v1/roster", get(roster).post(set_shift))
        .route("/v1/admin/users", get(users).post(add_user))
        .route("/v1/admin/users/{id}/roles", post(change_role))
        .route("/v1/admin/users/{id}/status", post(set_status))
        .route("/v1/admin/roles", get(roles))
}

/// Everyone with a role at this facility, with their credentials and whether a licence is expiring.
async fn staff(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    let rows = st
        .db
        .rows(
            r#"SELECT u.id, u.username, u.display_name AS "displayName", u.status,
                      array_agg(DISTINCT r.name ORDER BY r.name) AS roles,
                      s.cadre, s.specialty, s.qualification, s.council, s.registration_no AS "registrationNo", s.valid_until AS "validUntil",
                      s.phone, sup.display_name AS supervisor, s.supervisor_id AS "supervisorId",
                      (s.valid_until IS NOT NULL AND s.valid_until < current_date) AS expired,
                      (s.valid_until IS NOT NULL AND s.valid_until >= current_date AND s.valid_until < current_date + 60) AS "expiringSoon"
                 FROM app_user u JOIN user_role ur ON ur.user_id = u.id AND ur.facility_id = $1 JOIN role r ON r.code = ur.role_code
                 LEFT JOIN staff_profile s ON s.user_id = u.id LEFT JOIN app_user sup ON sup.id = s.supervisor_id
                WHERE u.org_id = $2
                GROUP BY u.id, s.user_id, sup.display_name ORDER BY u.display_name"#,
            &p![&ctx.facility_id, &ctx.org_id],
        )
        .await?;
    Ok(ok(json!({ "staff": rows, "canManage": ctx.has("Adm1c:staff.manage") })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProfileIn {
    cadre: String,
    #[serde(default)]
    specialty: Option<String>,
    #[serde(default)]
    qualification: Option<String>,
    #[serde(default)]
    council: Option<String>,
    #[serde(default)]
    registration_no: Option<String>,
    #[serde(default)]
    valid_until: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    supervisor_id: Option<String>,
}

async fn profile(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<ProfileIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1c:staff.manage", res_id("app_user", &id)).await?;
    let b = take(body, "Invalid profile")?;
    let mut errs = vec![];
    check_enum(&mut errs, "cadre", &b.cadre, &["doctor", "nurse", "technician", "pharmacist", "admin", "support", "other"]);
    let specialty = opt_text(&mut errs, "specialty", &b.specialty, 80);
    let qual = opt_text(&mut errs, "qualification", &b.qualification, 120);
    let council = opt_text(&mut errs, "council", &b.council, 120);
    let reg = opt_text(&mut errs, "registrationNo", &b.registration_no, 40);
    let until = crate::modules::chart::parse_date(&mut errs, "validUntil", &b.valid_until);
    let phone = opt_text(&mut errs, "phone", &b.phone, 20);
    let sup = b.supervisor_id.clone().filter(|s| !s.is_empty());
    if ["doctor", "nurse", "pharmacist"].contains(&b.cadre.as_str()) && reg.is_some() && council.is_none() {
        errs.push("council: name the council the registration is with".into());
    }
    if sup.as_deref() == Some(id.as_str()) {
        errs.push("supervisorId: cannot supervise themselves".into());
    }
    finish_checks("Invalid profile", errs)?;
    for u in std::iter::once(&id).chain(sup.iter()) {
        if !is_uuid(u) || st.db.opt("SELECT 1 AS x FROM app_user WHERE id = $1 AND org_id = $2", &p![u, &ctx.org_id]).await?.is_none() {
            return Err(ApiError::not_found("User"));
        }
    }
    st.db
        .exec(
            "INSERT INTO staff_profile (user_id, cadre, specialty, qualification, council, registration_no, valid_until, phone, supervisor_id, updated_at)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,now())
             ON CONFLICT (user_id) DO UPDATE SET cadre = $2, specialty = $3, qualification = $4, council = $5, registration_no = $6, valid_until = $7,
               phone = $8, supervisor_id = $9, updated_at = now()",
            &p![&id, &b.cadre, specialty, qual, council, reg, until, phone, sup],
        )
        .await?;
    audit_standalone(&st.db, &Audit::new("staff.profile", "success").by(&ctx).resource("app_user", &id)).await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct WeekQ {
    week: Option<String>,
}

fn monday(d: chrono::NaiveDate) -> chrono::NaiveDate {
    use chrono::Datelike;
    d - chrono::Duration::days(d.weekday().num_days_from_monday() as i64)
}

async fn roster(State(st): St, Extension(ctx): Cx, Query(qs): Query<WeekQ>) -> ApiResult<Response> {
    let d = match qs.week.filter(|w| !w.is_empty()) {
        Some(w) => chrono::NaiveDate::parse_from_str(&w, "%Y-%m-%d").map_err(|_| ApiError::bad_request("week: use YYYY-MM-DD"))?,
        None => (chrono::Utc::now() + chrono::Duration::minutes(330)).date_naive(),
    };
    let start = monday(d);
    let end = start + chrono::Duration::days(7);
    let shifts = st
        .db
        .rows(
            r#"SELECT d.id, d.user_id AS "userId", d.day, d.shift, d.unit_code AS "unitCode" FROM duty_shift d
                WHERE d.facility_id = $1 AND d.day >= $2::date AND d.day < $3::date"#,
            &p![&ctx.facility_id, start.to_string(), end.to_string()],
        )
        .await?;
    let days: Vec<String> = (0..7).map(|i| (start + chrono::Duration::days(i)).to_string()).collect();
    Ok(ok(json!({ "weekStart": start.to_string(), "days": days, "shifts": shifts, "canManage": ctx.has("Adm1c:staff.manage") })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShiftIn {
    user_id: String,
    day: String,
    /// morning | evening | night | on_call | off | clear (remove)
    shift: String,
    #[serde(default)]
    unit_code: Option<String>,
}

async fn set_shift(State(st): St, Extension(ctx): Cx, body: Result<Body_<ShiftIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm1c:staff.manage", res("duty_shift")).await?;
    let b = take(body, "Invalid shift")?;
    let mut errs = vec![];
    check_enum(&mut errs, "shift", &b.shift, &["morning", "evening", "night", "on_call", "off", "clear"]);
    let day = crate::modules::chart::parse_date(&mut errs, "day", &Some(b.day.clone()));
    let unit = b.unit_code.clone().filter(|u| !u.is_empty());
    if unit.as_deref().is_some_and(|u| !mohan_core::is_subdivision_code(u)) {
        errs.push("unitCode: not a section".into());
    }
    finish_checks("Invalid shift", errs)?;
    let day = day.ok_or_else(|| ApiError::bad_request("day: required"))?;
    if !is_uuid(&b.user_id)
        || st.db.opt("SELECT 1 AS x FROM user_role WHERE user_id = $1 AND facility_id = $2", &p![&b.user_id, &ctx.facility_id]).await?.is_none()
    {
        return Err(ApiError::not_found("Staff member"));
    }
    if b.shift == "clear" {
        st.db.exec("DELETE FROM duty_shift WHERE facility_id = $1 AND user_id = $2 AND day = $3::date", &p![&ctx.facility_id, &b.user_id, &day]).await?;
    } else {
        st.db
            .exec(
                "INSERT INTO duty_shift (facility_id, user_id, day, shift, unit_code, created_by) VALUES ($1,$2,$3,$4,$5,$6)
                 ON CONFLICT (facility_id, user_id, day) DO UPDATE SET shift = $4, unit_code = $5",
                &p![&ctx.facility_id, &b.user_id, &day, &b.shift, unit, &ctx.user.id],
            )
            .await?;
    }
    Ok(ok(json!({ "ok": true })))
}

// ---------------- user administration ----------------

async fn users(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:user.manage", res("app_user")).await?;
    let rows = st
        .db
        .rows(
            r#"SELECT u.id, u.username, u.display_name AS "displayName", u.status, u.created_at AS "createdAt",
                      COALESCE((SELECT json_agg(json_build_object('role', ur.role_code, 'facility', f.code) ORDER BY f.code, ur.role_code)
                                  FROM user_role ur JOIN facility f ON f.id = ur.facility_id WHERE ur.user_id = u.id), '[]'::json) AS grants
                 FROM app_user u WHERE u.org_id = $1 ORDER BY u.display_name"#,
            &p![&ctx.org_id],
        )
        .await?;
    Ok(ok(json!({ "users": rows })))
}

async fn roles(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:user.manage", res("role")).await?;
    let rows = st
        .db
        .rows(
            r#"SELECT r.code, r.name, r.description,
                      COALESCE((SELECT array_agg(rp.permission_code ORDER BY rp.permission_code) FROM role_permission rp WHERE rp.role_code = r.code AND rp.permission_code NOT LIKE '%:queue.%'), '{}') AS permissions
                 FROM role r ORDER BY r.name"#,
            &[],
        )
        .await?;
    Ok(ok(json!({ "roles": rows })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewUser {
    username: String,
    display_name: String,
    roles: Vec<String>,
    /// A first password; the person must choose their own at their first sign-in.
    #[serde(default)]
    password: Option<String>,
}

/// A new account with roles at this facility. It has no password: it signs in through the hospital's identity
/// provider (or, in development, the password-free sign-in).
async fn add_user(State(st): St, Extension(ctx): Cx, body: Result<Body_<NewUser>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:user.manage", res("app_user")).await?;
    let b = take(body, "Invalid user")?;
    let mut errs = vec![];
    let username = b.username.trim().to_lowercase();
    if !regex::Regex::new(r"^[a-z][a-z0-9._-]{2,39}$").unwrap().is_match(&username) {
        errs.push("username: 3–40 lower-case letters, digits, . _ -".into());
    }
    check_len(&mut errs, "displayName", &b.display_name, 3, 80);
    if b.roles.is_empty() {
        errs.push("roles: choose at least one".into());
    }
    if b.roles.iter().any(|r| r == "dev_master") {
        errs.push("roles: the development master role cannot be given".into());
    }
    if b.roles.iter().any(|r| r == "owner") && !ctx.roles.iter().any(|r| r == "owner") {
        errs.push("roles: only an owner can make another owner".into());
    }
    let password = b.password.as_deref().filter(|p| !p.is_empty());
    if let Some(pw) = password {
        errs.extend(mohan_core::security::password_problems(pw, &username).into_iter().map(|p| format!("password: {p}")));
    }
    finish_checks("Invalid user", errs)?;
    let hash = match password.map(String::from) {
        Some(pw) => Some(crate::blocking(move || crate::crypto::hash_password(&pw)).await),
        None => None,
    };
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    for r in &b.roles {
        if q.opt("SELECT 1 AS x FROM role WHERE code = $1", &p![r]).await?.is_none() {
            return Err(ApiError::bad_request(format!("Unknown role {r}")));
        }
    }
    let u = q
        .one(
            "INSERT INTO app_user (org_id, username, display_name, password_hash, must_change_password) VALUES ($1,$2,$3,$4,$5) RETURNING id",
            &p![&ctx.org_id, &username, b.display_name.trim(), hash.as_deref(), hash.is_some()],
        )
        .await
        .map_err(|e| if e.is_unique_violation() { ApiError::conflict("duplicate_username", "This username is taken") } else { e })?;
    let id = u.s("id");
    for r in &b.roles {
        q.exec("INSERT INTO user_role (user_id, role_code, facility_id) VALUES ($1,$2,$3)", &p![&id, r, &ctx.facility_id]).await?;
    }
    crate::platform::audit::append_audit(&q, &Audit::new("admin.user_add", "success").by(&ctx).resource("app_user", &id).details(json!({ "roles": b.roles }))).await?;
    q.commit().await?;
    Ok(created(json!({ "id": id })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RoleChange {
    role: String,
    grant: bool,
}

async fn change_role(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<RoleChange>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:user.manage", res_id("app_user", &id)).await?;
    let b = take(body, "Invalid role change")?;
    if b.role == "dev_master" {
        return Err(ApiError::forbidden("The development master role cannot be changed here"));
    }
    if b.role == "owner" && !ctx.roles.iter().any(|r| r == "owner") {
        return Err(ApiError::forbidden("Only an owner can give or take away the owner role"));
    }
    if !is_uuid(&id) || st.db.opt("SELECT 1 AS x FROM app_user WHERE id = $1 AND org_id = $2", &p![&id, &ctx.org_id]).await?.is_none() {
        return Err(ApiError::not_found("User"));
    }
    if st.db.opt("SELECT 1 AS x FROM role WHERE code = $1", &p![&b.role]).await?.is_none() {
        return Err(ApiError::bad_request("Unknown role"));
    }
    // Nobody removes their own administration right (the hospital would be left without an administrator).
    if !b.grant && id == ctx.user.id {
        let gives_admin = st.db.opt("SELECT 1 AS x FROM role_permission WHERE role_code = $1 AND permission_code = 'Adm3a:user.manage'", &p![&b.role]).await?.is_some();
        if gives_admin {
            return Err(ApiError::conflict("own_admin_role", "You cannot remove your own administrator role"));
        }
    }
    if b.grant {
        st.db.exec("INSERT INTO user_role (user_id, role_code, facility_id) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING", &p![&id, &b.role, &ctx.facility_id]).await?;
    } else {
        st.db.exec("DELETE FROM user_role WHERE user_id = $1 AND role_code = $2 AND facility_id = $3", &p![&id, &b.role, &ctx.facility_id]).await?;
    }
    audit_standalone(&st.db, &Audit::new(if b.grant { "admin.role_grant" } else { "admin.role_revoke" }, "success").by(&ctx).resource("app_user", &id)
        .details(json!({ "role": b.role }))).await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StatusIn {
    status: String,
}

async fn set_status(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<StatusIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:user.manage", res_id("app_user", &id)).await?;
    let b = take(body, "Invalid status")?;
    let mut errs = vec![];
    check_enum(&mut errs, "status", &b.status, &["active", "disabled"]);
    finish_checks("Invalid status", errs)?;
    if id == ctx.user.id {
        return Err(ApiError::conflict("own_account", "You cannot disable your own account"));
    }
    if !is_uuid(&id) {
        return Err(ApiError::not_found("User"));
    }
    let n = st.db.exec("UPDATE app_user SET status = $3, failed_logins = 0 WHERE id = $1 AND org_id = $2", &p![&id, &ctx.org_id, &b.status]).await?;
    if n == 0 {
        return Err(ApiError::not_found("User"));
    }
    if b.status == "disabled" {
        st.db.exec("UPDATE session SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL", &p![&id]).await?;
    }
    audit_standalone(&st.db, &Audit::new("admin.user_status", "success").by(&ctx).resource("app_user", &id).details(json!({ "status": b.status }))).await?;
    Ok(ok(json!({ "ok": true })))
}
