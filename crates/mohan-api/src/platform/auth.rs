//! Adm3a — sessions. Phase 1 uses a DEV-LOCAL identity provider (username + scrypt password) so the
//! platform can run without an IdP. Production must replace login() with OIDC authorization-code + PKCE;
//! session resolution, scope and permission loading below stay the same.
use crate::crypto::{new_token, sha256, verify_password};
use crate::db::{Db, P, RowExt};
use crate::error::{ApiError, ApiResult};
use crate::p;
use crate::platform::audit::{Audit, append_audit, audit_standalone, iso_ms, iso_ms_from};
use crate::platform::context::{ActiveBreakGlass, Ctx, UserRef};
use serde::Serialize;
use serde_json::json;

pub const SESSION_ABSOLUTE_MINUTES: i64 = 8 * 60;
pub const SESSION_IDLE_MINUTES: i64 = 30;
pub const MAX_FAILED_LOGINS: i64 = 5;
pub const IDENTITY_PROVIDER: &str = "dev-local";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginResult {
    pub token: String,
    pub expires_at: String,
    pub identity_provider: &'static str,
    pub user: UserRef,
    pub facility: serde_json::Value,
    pub must_change_password: bool,
}

pub struct LoginInput {
    pub username: String,
    pub password: String,
    pub facility_code: String,
    pub client: Option<String>,
}

pub async fn login(db: &Db, input: &LoginInput, correlation_id: &str) -> ApiResult<LoginResult> {
    let uname: String = input.username.chars().take(64).collect();
    let fail = |reason: &str, user_id: Option<String>, org_id: Option<String>, facility_id: Option<String>, status: u16| {
        let a = Audit {
            action: "auth.login".into(),
            outcome: "denied".into(),
            reason: Some(reason.into()),
            correlation_id: correlation_id.into(),
            org_id,
            facility_id,
            actor_type: Some(if user_id.is_some() { "user" } else { "anonymous" }.into()),
            actor_id: user_id,
            details: Some(json!({ "username": uname })),
            ..Default::default()
        };
        async move {
            audit_standalone(db, &a).await?;
            // Same message for unknown user / bad password / locked, to avoid account enumeration.
            Err::<LoginResult, ApiError>(if status == 403 {
                ApiError::new(403, "no_facility_access", "You have no role at this facility")
            } else {
                ApiError::new(401, "invalid_credentials", "Invalid username, password or facility")
            })
        }
    };

    let Some(fac) = db
        .opt("SELECT f.id, f.org_id, f.code, f.name, o.is_demo FROM facility f JOIN organization o ON o.id = f.org_id WHERE f.code = $1", &p![&input.facility_code])
        .await?
    else {
        return fail("unknown_facility", None, None, None, 401).await;
    };
    let (org, fid) = (fac.s("org_id"), fac.s("id"));
    // The demonstration accounts share one well-known password, so they only work while the demonstration is open.
    if fac.b("is_demo") && !demo_open(db).await? {
        return fail("demo_closed", None, Some(org), Some(fid), 401).await;
    }
    let Some(user) = db
        .opt(
            "SELECT id, username, display_name, password_hash, status, failed_logins, must_change_password FROM app_user WHERE org_id = $1 AND lower(username) = lower($2)",
            &p![&org, &input.username],
        )
        .await?
    else {
        return fail("unknown_user", None, Some(org), Some(fid), 401).await;
    };
    let uid = user.s("id");
    if user.s("status") != "active" {
        return fail(&format!("user_{}", user.s("status")), Some(uid), Some(org), Some(fid), 401).await;
    }
    let hash = user.os("password_hash");
    let pw = input.password.clone();
    let ok = crate::blocking(move || verify_password(&pw, hash.as_deref())).await;
    if !ok {
        db.exec(
            "UPDATE app_user SET failed_logins = failed_logins + 1,
               status = CASE WHEN failed_logins + 1 >= $2 THEN 'locked' ELSE status END WHERE id = $1",
            &p![&uid, MAX_FAILED_LOGINS],
        )
        .await?;
        return fail("bad_password", Some(uid), Some(org), Some(fid), 401).await;
    }
    if !has_role_at(db, &uid, &fid).await? {
        return fail("no_role_at_facility", Some(uid), Some(org), Some(fid), 403).await;
    }
    open_session(db, &fac, &user, input.client.clone(), correlation_id, IDENTITY_PROVIDER).await
}

async fn has_role_at(db: &Db, user_id: &str, facility_id: &str) -> ApiResult<bool> {
    Ok(db
        .opt(
            "SELECT 1 AS ok FROM user_role WHERE user_id = $1 AND facility_id = $2 AND valid_from <= now() AND (valid_to IS NULL OR valid_to > now())",
            &p![user_id, facility_id],
        )
        .await?
        .is_some())
}

/// Create a session for an already-identified user and audit the sign-in with how they were identified.
async fn open_session(
    db: &Db, fac: &serde_json::Value, user: &serde_json::Value, client: Option<String>, correlation_id: &str, provider: &'static str,
) -> ApiResult<LoginResult> {
    let (org, fid, uid) = (fac.s("org_id"), fac.s("id"), user.s("id"));
    let token = new_token();
    let expires_at = iso_ms(chrono::Utc::now() + chrono::Duration::minutes(SESSION_ABSOLUTE_MINUTES));
    let mut c = db.conn().await?;
    let q = c.begin().await?;
    q.exec("UPDATE app_user SET failed_logins = 0 WHERE id = $1", &p![&uid]).await?;
    let s = q
        .one(
            "INSERT INTO session (token_hash, user_id, facility_id, client, expires_at) VALUES ($1,$2,$3,$4,$5) RETURNING id",
            &p![sha256(&token), &uid, &fid, client, expires_at.as_str()],
        )
        .await?;
    let a = Audit {
        action: "auth.login".into(),
        outcome: "success".into(),
        correlation_id: correlation_id.into(),
        org_id: Some(org.clone()),
        facility_id: Some(fid.clone()),
        actor_type: Some("user".into()),
        actor_id: Some(uid.clone()),
        session_id: Some(s.s("id")),
        details: Some(json!({ "identityProvider": provider })),
        ..Default::default()
    };
    append_audit(&q, &a).await?;
    q.commit().await?;
    Ok(LoginResult {
        token,
        expires_at,
        identity_provider: provider,
        user: UserRef { id: uid, username: user.s("username"), display_name: user.s("display_name") },
        facility: json!({ "code": fac.s("code"), "name": fac.s("name") }),
        must_change_password: user.b("must_change_password"),
    })
}

/// Whether the demonstration hospital may be entered: always while it is the only hospital here; once a real
/// hospital is set up, only if its owner has opened the demonstration again for training.
pub async fn demo_open(db: &Db) -> ApiResult<bool> {
    Ok(db
        .one(
            "SELECT (NOT EXISTS (SELECT 1 FROM organization WHERE NOT is_demo)
                     OR COALESCE((SELECT value = 'true'::jsonb FROM system_setting WHERE key = 'demo_open'), false)) AS open",
            &[],
        )
        .await?
        .b("open"))
}

/// Identity provider recorded for password-free development sign-ins.
pub const OPEN_ACCESS_PROVIDER: &str = "dev-open";

/// DEVELOPMENT ONLY — sign in as a named user without a password. The server enables this only for the
/// local development server (see `main.rs`); everything after sign-in — roles, permissions, audit — is
/// unchanged, and the audit trail records these sessions as `dev-open`.
pub async fn open_login(db: &Db, username: &str, facility_code: &str, client: Option<String>, correlation_id: &str) -> ApiResult<LoginResult> {
    let denied = || ApiError::new(401, "invalid_credentials", "Unknown user or facility");
    if !demo_open(db).await? {
        return Err(denied());
    }
    let fac = db
        .opt("SELECT f.id, f.org_id, f.code, f.name FROM facility f JOIN organization o ON o.id = f.org_id AND o.is_demo WHERE f.code = $1", &p![facility_code])
        .await?
        .ok_or_else(denied)?;
    let user = db
        .opt(
            "SELECT id, username, display_name, status FROM app_user WHERE org_id = $1 AND lower(username) = lower($2)",
            &p![fac.s("org_id"), username],
        )
        .await?
        .filter(|u| u.s("status") == "active")
        .ok_or_else(denied)?;
    if !has_role_at(db, &user.s("id"), &fac.s("id")).await? {
        return Err(ApiError::new(403, "no_facility_access", "You have no role at this facility"));
    }
    open_session(db, &fac, &user, client, correlation_id, OPEN_ACCESS_PROVIDER).await
}

/// People who can be chosen on the password-free sign-in, with their roles at the facility.
pub async fn open_users(db: &Db, facility_code: &str) -> ApiResult<Vec<serde_json::Value>> {
    if !demo_open(db).await? {
        return Ok(vec![]);
    }
    db.rows(
        r#"SELECT u.username, u.display_name AS "displayName", array_agg(DISTINCT r.name ORDER BY r.name) AS roles
             FROM app_user u JOIN user_role ur ON ur.user_id = u.id JOIN facility f ON f.id = ur.facility_id JOIN organization o ON o.id = f.org_id AND o.is_demo
             JOIN role r ON r.code = ur.role_code
            WHERE f.code = $1 AND u.status = 'active' AND ur.valid_from <= now() AND (ur.valid_to IS NULL OR ur.valid_to > now())
            GROUP BY u.username, u.display_name ORDER BY u.display_name"#,
        &p![facility_code],
    )
    .await
}

/// Resolve a bearer token into a request context, enforcing absolute and idle expiry.
pub async fn resolve_session(db: &Db, token: Option<&str>, correlation_id: &str) -> ApiResult<Ctx> {
    let Some(token) = token else { return Err(ApiError::unauthenticated("Authentication required")) };
    let s = db
        .opt(
            "SELECT s.id, s.user_id, s.facility_id, s.revoked_at,
                    s.expires_at <= now() AS expired,
                    s.last_seen_at + make_interval(mins => $2) <= now() AS idle,
                    u.username, u.display_name, u.status, u.must_change_password, f.org_id, f.code AS facility_code
               FROM session s JOIN app_user u ON u.id = s.user_id JOIN facility f ON f.id = s.facility_id
              WHERE s.token_hash = $1",
            &p![sha256(token), SESSION_IDLE_MINUTES as i32],
        )
        .await?;
    let Some(s) = s.filter(|s| s.os("revoked_at").is_none() && s.s("status") == "active") else {
        return Err(ApiError::unauthenticated("Session invalid"));
    };
    if s.b("expired") {
        return Err(ApiError::unauthenticated("Session expired"));
    }
    let sid = s.s("id");
    if s.b("idle") {
        db.exec("UPDATE session SET revoked_at = now() WHERE id = $1", &p![&sid]).await?;
        return Err(ApiError::unauthenticated("Session locked after inactivity"));
    }
    db.exec("UPDATE session SET last_seen_at = now() WHERE id = $1", &p![&sid]).await?;

    let (uid, fid) = (s.s("user_id"), s.s("facility_id"));
    let roles: Vec<String> = db
        .rows(
            "SELECT role_code FROM user_role WHERE user_id = $1 AND facility_id = $2
                AND valid_from <= now() AND (valid_to IS NULL OR valid_to > now()) ORDER BY role_code",
            &p![&uid, &fid],
        )
        .await?
        .iter()
        .map(|r| r.s("role_code"))
        .collect();
    let perms = if roles.is_empty() {
        Default::default()
    } else {
        db.rows("SELECT DISTINCT permission_code FROM role_permission WHERE role_code = ANY($1)", &[P::arr(&roles)])
            .await?
            .iter()
            .map(|r| r.s("permission_code"))
            .collect()
    };
    let bg = db
        .rows(
            "SELECT id, patient_ref, permissions, expires_at FROM break_glass_grant
              WHERE user_id = $1 AND facility_id = $2 AND revoked_at IS NULL AND expires_at > now()",
            &p![&uid, &fid],
        )
        .await?;
    Ok(Ctx {
        correlation_id: correlation_id.into(),
        user: UserRef { id: uid, username: s.s("username"), display_name: s.s("display_name") },
        org_id: s.s("org_id"),
        facility_id: fid,
        facility_code: s.s("facility_code"),
        session_id: sid,
        must_change_password: s.b("must_change_password"),
        roles,
        permissions: perms,
        break_glass: bg
            .iter()
            .map(|b| ActiveBreakGlass {
                id: b.s("id"),
                patient_ref: b.s("patient_ref"),
                permissions: serde_json::from_value(b["permissions"].clone()).unwrap_or_default(),
                expires_at: iso_ms_from(&b.s("expires_at")),
            })
            .collect(),
    })
}

pub async fn logout(db: &Db, ctx: &Ctx) -> ApiResult<()> {
    let mut c = db.conn().await?;
    let q = c.begin().await?;
    q.exec("UPDATE session SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL", &p![&ctx.session_id]).await?;
    append_audit(&q, &Audit::new("auth.logout", "success").by(ctx)).await?;
    q.commit().await
}
