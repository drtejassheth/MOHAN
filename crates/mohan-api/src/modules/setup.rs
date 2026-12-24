//! Real-hospital use: setting the hospital up for the first time, and passwords.
//!
//! A new copy of MOHAN holds only the demonstration hospital (made-up people; opens without a password on the
//! computer it runs on). `POST /v1/setup` creates the real hospital beside it — its own organization, its
//! facility, a starting price list and the first account (the owner) with a password. From then on staff sign in
//! with a password; password-free sign-in can only ever open the demonstration hospital.
//!
//! Set-up runs once: when a real hospital exists it is refused. On a server other computers can reach, set
//! MOHAN_SETUP_KEY so that only someone who knows the key can run it.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::crypto::{hash_password, verify_password};
use crate::db::RowExt;
use crate::error::{ApiError, ApiResult, CORRELATION_ID};
use crate::modules::ed_common::*;
use crate::p;
use crate::platform::audit::{Audit, append_audit};
use crate::platform::auth::demo_open;
use crate::platform::authz::{require_permission, res, res_id};
use crate::seed::{STARTER_SERVICES, seed_reference};
use axum::extract::{Extension, Path, State};
use axum::response::Response;
use axum::{Router, routing::get, routing::post};
use mohan_core::security::{password_problems, short_code_ok};
use serde::Deserialize;
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/setup", get(status).post(create))
        .route("/v1/setup/demo", post(set_demo))
        .route("/v1/auth/password", post(change_own))
        .route("/v1/admin/users/{id}/password", post(set_for_user))
}

/// The browser copy keeps its data in the browser's own storage, which is easily lost and cannot be backed up:
/// it stays a demonstration. (A test build can switch this on to try the set-up screens.)
fn can_hold_a_hospital() -> bool {
    !cfg!(target_arch = "wasm32") || option_env!("MOHAN_WEB_SETUP").is_some()
}

fn setup_key() -> Option<String> {
    std::env::var("MOHAN_SETUP_KEY").ok().map(|k| k.trim().to_string()).filter(|k| !k.is_empty())
}

/// What the opening screen needs before anyone has signed in: is there a real hospital yet, and is the
/// demonstration hospital available here.
async fn status(State(st): St) -> ApiResult<Response> {
    let hospitals = st
        .db
        .rows("SELECT f.code, f.name FROM facility f JOIN organization o ON o.id = f.org_id AND NOT o.is_demo ORDER BY o.created_at, f.code", &[])
        .await?;
    let demo = st.db.opt("SELECT f.code FROM facility f JOIN organization o ON o.id = f.org_id AND o.is_demo ORDER BY f.code LIMIT 1", &[]).await?;
    let open = demo_open(&st.db).await?;
    Ok(ok(json!({
        "hospitals": hospitals,
        "canSetUp": hospitals.is_empty() && can_hold_a_hospital(),
        "keyNeeded": setup_key().is_some(),
        "demo": { "available": st.open() && demo.is_some() && open, "open": open, "facilityCode": demo.map(|d| d.s("code")) },
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SetupIn {
    hospital_name: String,
    short_code: String,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    admin_name: String,
    username: String,
    password: String,
    #[serde(default)]
    setup_key: Option<String>,
}

fn username_ok(u: &str) -> bool {
    regex::Regex::new(r"^[a-z][a-z0-9._-]{2,39}$").unwrap().is_match(u)
}

async fn create(State(st): St, body: Result<Body_<SetupIn>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid set-up")?;
    if !can_hold_a_hospital() {
        return Err(ApiError::conflict("not_available", "Install MOHAN on a computer to set up your hospital; this browser copy is for demonstration"));
    }
    if let Some(key) = setup_key() {
        if b.setup_key.as_deref().map(str::trim) != Some(key.as_str()) {
            return Err(ApiError::forbidden("The set-up key is not right"));
        }
    }
    let (name, code, username) = (b.hospital_name.trim().to_string(), b.short_code.trim().to_uppercase(), b.username.trim().to_lowercase());
    let mut errs = vec![];
    check_len(&mut errs, "hospitalName", &name, 3, 120);
    if !short_code_ok(&code) {
        errs.push("shortCode: 2 to 8 capital letters or digits, starting with a letter".into());
    }
    check_len(&mut errs, "adminName", &b.admin_name, 3, 80);
    if !username_ok(&username) {
        errs.push("username: 3–40 lower-case letters, digits, . _ -".into());
    }
    errs.extend(password_problems(&b.password, &username).into_iter().map(|p| format!("password: {p}")));
    if let Some(a) = &b.address {
        check_len(&mut errs, "address", a, 0, 300);
    }
    if let Some(ph) = &b.phone {
        check_len(&mut errs, "phone", ph, 0, 40);
    }
    finish_checks("Invalid set-up", errs)?;

    // The sections, permissions, roles and the tests that can be ordered: present on a brand-new server too.
    seed_reference(&st.db).await?;
    let pw = b.password.clone();
    let hash = crate::blocking(move || hash_password(&pw)).await;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    // One at a time: two people pressing the button together must not make two hospitals.
    q.exec("SELECT pg_advisory_xact_lock(770018)", &[]).await?;
    if q.opt("SELECT 1 AS x FROM organization WHERE NOT is_demo LIMIT 1", &[]).await?.is_some() {
        return Err(ApiError::conflict("already_set_up", "This hospital is already set up. Sign in with your username and password."));
    }
    if q.opt("SELECT 1 AS x FROM facility WHERE upper(code) = $1 UNION ALL SELECT 1 FROM organization WHERE upper(code) = $1", &p![&code]).await?.is_some() {
        return Err(ApiError::conflict("code_taken", "This short code is already used. Choose another."));
    }
    let org = q.one("INSERT INTO organization (code, name, is_demo) VALUES ($1,$2,false) RETURNING id", &p![&code, &name]).await?.s("id");
    let address = b.address.as_deref().map(str::trim).filter(|x| !x.is_empty());
    let phone = b.phone.as_deref().map(str::trim).filter(|x| !x.is_empty());
    let fac = q
        .one("INSERT INTO facility (org_id, code, name, address, phone, updated_at) VALUES ($1,$2,$3,$4,$5, now()) RETURNING id", &p![&org, &code, &name, address, phone])
        .await?
        .s("id");
    let user = q
        .one(
            "INSERT INTO app_user (org_id, username, display_name, password_hash, password_changed_at) VALUES ($1,$2,$3,$4, now()) RETURNING id",
            &p![&org, &username, b.admin_name.trim(), &hash],
        )
        .await?
        .s("id");
    q.exec("INSERT INTO user_role (user_id, role_code, facility_id) VALUES ($1,'owner',$2)", &p![&user, &fac]).await?;
    for (svc, svc_name, cat, price, auto) in STARTER_SERVICES.iter().copied() {
        q.exec(
            "INSERT INTO billable_service (facility_id, code, name, category, price_paise, auto_unit_code) VALUES ($1,$2,$3,$4,$5,$6)",
            &p![&fac, svc, svc_name, cat, price, auto],
        )
        .await?;
    }
    let audit = Audit {
        action: "setup.hospital".into(),
        outcome: "success".into(),
        correlation_id: CORRELATION_ID.try_with(|c| c.clone()).unwrap_or_default(),
        org_id: Some(org),
        facility_id: Some(fac.clone()),
        actor_type: Some("user".into()),
        actor_id: Some(user.clone()),
        resource_type: Some("facility".into()),
        resource_id: Some(fac),
        details: Some(json!({ "code": code, "name": name, "owner": username })),
        ..Default::default()
    };
    append_audit(&q, &audit).await?;
    // From now on the demonstration hospital is closed (its accounts open without a password, or with one that is
    // public): anyone still in it is signed out. The owner can open it again for training.
    q.exec("UPDATE session SET revoked_at = now() WHERE revoked_at IS NULL AND user_id IN (SELECT u.id FROM app_user u JOIN organization o ON o.id = u.org_id AND o.is_demo)", &[]).await?;
    q.commit().await?;
    Ok(created(json!({ "facilityCode": code, "username": username })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DemoIn {
    open: bool,
}

/// The real hospital's administrator opens or closes the demonstration hospital (for training new staff).
async fn set_demo(State(st): St, Extension(ctx): Cx, body: Result<Body_<DemoIn>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:hospital.manage", res("system_setting")).await?;
    let b = take(body, "Invalid request")?;
    if crate::modules::hospital::is_demo(&st.db, &ctx).await? {
        return Err(ApiError::forbidden("Sign in to your own hospital to change this"));
    }
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    q.exec(
        "INSERT INTO system_setting (key, value, updated_by) VALUES ('demo_open', $1::jsonb, $2)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now(), updated_by = EXCLUDED.updated_by",
        &p![if b.open { "true" } else { "false" }, &ctx.user.id],
    )
    .await?;
    if !b.open {
        q.exec("UPDATE session SET revoked_at = now() WHERE revoked_at IS NULL AND user_id IN (SELECT u.id FROM app_user u JOIN organization o ON o.id = u.org_id AND o.is_demo)", &[]).await?;
    }
    append_audit(&q, &Audit::new("setup.demo", "success").by(&ctx).details(json!({ "open": b.open }))).await?;
    q.commit().await?;
    Ok(ok(json!({ "open": b.open })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OwnPassword {
    #[serde(default)]
    current_password: Option<String>,
    new_password: String,
}

/// A person changes their own password. Their other sessions are signed out.
async fn change_own(State(st): St, Extension(ctx): Cx, body: Result<Body_<OwnPassword>, ApiError>) -> ApiResult<Response> {
    let b = take(body, "Invalid password change")?;
    let u = st.db.one("SELECT u.password_hash, o.is_demo FROM app_user u JOIN organization o ON o.id = u.org_id WHERE u.id = $1", &p![&ctx.user.id]).await?;
    if u.b("is_demo") {
        return Err(ApiError::conflict("demo_account", "Demonstration accounts keep their password"));
    }
    if let Some(hash) = u.os("password_hash") {
        let cur = b.current_password.clone().unwrap_or_default();
        if !crate::blocking(move || verify_password(&cur, Some(&hash))).await {
            return Err(ApiError::new(403, "wrong_password", "The current password is not right"));
        }
    }
    let problems = password_problems(&b.new_password, &ctx.user.username);
    if !problems.is_empty() {
        return Err(ApiError::bad_request("Choose a stronger password").with(json!(problems)));
    }
    if b.current_password.as_deref() == Some(b.new_password.as_str()) {
        return Err(ApiError::bad_request("The new password must be different from the current one"));
    }
    let pw = b.new_password.clone();
    let hash = crate::blocking(move || hash_password(&pw)).await;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    q.exec("UPDATE app_user SET password_hash = $2, must_change_password = false, password_changed_at = now(), failed_logins = 0 WHERE id = $1", &p![&ctx.user.id, &hash]).await?;
    q.exec("UPDATE session SET revoked_at = now() WHERE user_id = $1 AND id <> $2 AND revoked_at IS NULL", &p![&ctx.user.id, &ctx.session_id]).await?;
    append_audit(&q, &Audit::new("auth.password_change", "success").by(&ctx).resource("app_user", &ctx.user.id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SetPassword {
    new_password: String,
}

/// An administrator gives someone a password (a new account, or a forgotten one). The account is unlocked, signed
/// out everywhere, and must choose its own password at the next sign-in.
async fn set_for_user(State(st): St, Extension(ctx): Cx, Path(id): Path<String>, body: Result<Body_<SetPassword>, ApiError>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3a:user.manage", res_id("app_user", &id)).await?;
    let b = take(body, "Invalid password")?;
    if !is_uuid(&id) {
        return Err(ApiError::not_found("User"));
    }
    if id == ctx.user.id {
        return Err(ApiError::conflict("own_account", "Change your own password from your name at the top of the screen"));
    }
    let u = st
        .db
        .opt("SELECT u.username, o.is_demo FROM app_user u JOIN organization o ON o.id = u.org_id WHERE u.id = $1 AND u.org_id = $2", &p![&id, &ctx.org_id])
        .await?
        .ok_or_else(|| ApiError::not_found("User"))?;
    if u.b("is_demo") {
        return Err(ApiError::conflict("demo_account", "Demonstration accounts keep their password"));
    }
    // Only an owner sets an owner's password.
    let target_owner = st.db.opt("SELECT 1 AS x FROM user_role WHERE user_id = $1 AND role_code = 'owner'", &p![&id]).await?.is_some();
    if target_owner && !ctx.roles.iter().any(|r| r == "owner") {
        return Err(ApiError::forbidden("Only an owner can set an owner's password"));
    }
    let problems = password_problems(&b.new_password, &u.s("username"));
    if !problems.is_empty() {
        return Err(ApiError::bad_request("Choose a stronger password").with(json!(problems)));
    }
    let pw = b.new_password.clone();
    let hash = crate::blocking(move || hash_password(&pw)).await;
    let mut c = st.db.conn().await?;
    let q = c.begin().await?;
    q.exec(
        "UPDATE app_user SET password_hash = $2, must_change_password = true, password_changed_at = now(), failed_logins = 0,
                status = CASE WHEN status = 'locked' THEN 'active' ELSE status END WHERE id = $1",
        &p![&id, &hash],
    )
    .await?;
    q.exec("UPDATE session SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL", &p![&id]).await?;
    append_audit(&q, &Audit::new("admin.password_set", "success").by(&ctx).resource("app_user", &id)).await?;
    q.commit().await?;
    Ok(ok(json!({ "ok": true })))
}
