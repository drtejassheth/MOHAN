//! HTTP surface: middleware (correlation id, no-store, authentication) and route table.
use crate::db::Db;
use crate::error::{ApiError, ApiResult, CORRELATION_ID};
use crate::modules;
use crate::p;
use crate::platform::auth::{IDENTITY_PROVIDER, LoginInput, login, logout, open_login, open_users, resolve_session};
use crate::platform::authz::{require_permission, res};
use crate::platform::context::Ctx;
use crate::platform::outbox::outbox_status;
use axum::body::Bytes;
use axum::extract::{FromRequest, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use mohan_core::schemas::{LoginRequest, Validate};
use mohan_core::{PERMISSIONS, QueueAccess, queue_permission, ring_catalog_version, rings};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use web_time::Instant;

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    /// DEVELOPMENT ONLY: password-free sign-in (`/v1/auth/open`). Off unless the server turns it on.
    pub open_access: Arc<AtomicBool>,
}

impl AppState {
    pub fn open(&self) -> bool {
        self.open_access.load(Ordering::Relaxed)
    }
}

pub type St = State<AppState>;
pub type Cx = Extension<Arc<Ctx>>;

const PUBLIC_ROUTES: &[&str] = &["/v1/health", "/v1/auth/login", "/v1/auth/facilities", "/v1/auth/open", "/v1/setup"];
/// All that an account may do while it still has to choose its own password.
const MUST_CHANGE_ROUTES: &[&str] = &["/v1/me", "/v1/catalog", "/v1/hospital", "/v1/auth/password", "/v1/auth/logout"];
const BODY_LIMIT: usize = 1_048_576;
/// A RADHA share file can carry the text of many reports, so its import may be larger.
pub const SHARE_IMPORT_PATH: &str = "/v1/radha/import";
pub const SHARE_BODY_LIMIT: usize = 16 * 1_048_576;

/// JSON body extractor that reports problems in the MOHAN error format. An empty body reads as `{}`.
pub struct Body_<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Body_<T> {
    type Rejection = ApiError;
    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = Bytes::from_request(req, state).await.map_err(|e| ApiError::bad_request(format!("Unreadable body: {e}")))?;
        let slice: &[u8] = if bytes.iter().all(|b| b.is_ascii_whitespace()) { b"{}" } else { &bytes };
        serde_json::from_slice(slice).map(Body_).map_err(|e| ApiError::bad_request(format!("Invalid request body: {e}")))
    }
}

/// Unwrap a deferred body extraction (so permission checks can run first), labelling failures.
pub fn take<T>(r: Result<Body_<T>, ApiError>, headline: &str) -> ApiResult<T> {
    r.map(|Body_(b)| b).map_err(|e| ApiError::bad_request(headline).with(json!([{ "message": e.message }])))
}

/// Parse + validate in one step.
pub fn valid<T: Validate>(mut v: T) -> ApiResult<T> {
    v.validate()?;
    Ok(v)
}

pub fn created(v: impl serde::Serialize) -> Response {
    (StatusCode::CREATED, Json(serde_json::to_value(v).unwrap_or(Value::Null))).into_response()
}

pub fn ok(v: impl serde::Serialize) -> Response {
    Json(serde_json::to_value(v).unwrap_or(Value::Null)).into_response()
}

pub fn with_replay(status: u16, body: Value, replayed: bool) -> Response {
    let mut r = (StatusCode::from_u16(status).unwrap_or(StatusCode::OK), Json(body)).into_response();
    r.headers_mut().insert("idempotent-replayed", HeaderValue::from_static(if replayed { "true" } else { "false" }));
    r
}

fn valid_correlation(s: &str) -> bool {
    (8..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

async fn context_mw(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let corr = req
        .headers()
        .get("x-correlation-id")
        .and_then(|v| v.to_str().ok())
        .filter(|s| valid_correlation(s))
        .map(String::from)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let path = req.uri().path().to_string();
    let path_log = path.clone();
    let started = Instant::now();
    let method = req.method().clone();
    let c2 = corr.clone();
    let mut resp = CORRELATION_ID
        .scope(corr.clone(), async move {
            if !PUBLIC_ROUTES.contains(&path.as_str()) {
                let token = req
                    .headers()
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.strip_prefix("Bearer "))
                    .map(String::from);
                match resolve_session(&st.db, token.as_deref(), &c2).await {
                    Ok(ctx) => {
                        if ctx.must_change_password && !MUST_CHANGE_ROUTES.contains(&path.as_str()) {
                            return ApiError::new(403, "password_change_required", "Choose your own password to continue").into_response();
                        }
                        req.extensions_mut().insert(Arc::new(ctx));
                    }
                    Err(e) => return e.into_response(),
                }
            }
            let limit = if path == SHARE_IMPORT_PATH { SHARE_BODY_LIMIT } else { BODY_LIMIT };
            if req.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0) > limit {
                return ApiError::new(413, "payload_too_large", "Request body too large").into_response();
            }
            next.run(req).await
        })
        .await;
    let h = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&corr) {
        h.insert("x-correlation-id", v);
    }
    h.insert("cache-control", HeaderValue::from_static("no-store"));
    // Never log bodies or auth headers (may contain PHI or credentials).
    tracing::info!(target: "mohan_api::http", "{} {} {} {}ms corr={}", method, path_log, resp.status().as_u16(), started.elapsed().as_millis(), corr);
    resp
}

/// The API with password sign-in only (production behaviour).
pub fn build_app(db: Db) -> Router {
    build_app_with(db, false)
}

/// The API; `open_access` additionally allows password-free development sign-in.
pub fn build_app_with(db: Db, open_access: bool) -> Router {
    let st = AppState { db, open_access: Arc::new(AtomicBool::new(open_access)) };
    let api = Router::new()
        .route("/v1/health", get(health))
        .route("/v1/auth/facilities", get(facilities))
        .route("/v1/auth/login", post(login_route))
        .route("/v1/auth/open", get(open_list).post(open_route))
        .route("/v1/auth/logout", post(logout_route))
        .route("/v1/me", get(me))
        .route("/v1/catalog", get(catalog))
        .route("/v1/permissions", get(permissions))
        .route("/v1/outbox", get(outbox))
        .merge(modules::items::routes())
        .merge(modules::tasks::routes())
        .merge(modules::security::routes())
        .merge(modules::ed::routes())
        .merge(modules::burns::routes())
        .merge(modules::codes::routes())
        .merge(modules::content::routes())
        .merge(modules::radha::routes())
        .merge(modules::visits::routes())
        .merge(modules::patients::routes())
        .merge(modules::appointments::routes())
        .merge(modules::wards::routes())
        .merge(modules::lists::routes())
        .merge(modules::chart::routes())
        .merge(modules::orders::routes())
        .merge(modules::prescriptions::routes())
        .merge(modules::hospital::routes())
        .merge(modules::printouts::routes())
        .merge(modules::setup::routes())
        .merge(modules::registers::routes())
        .merge(modules::inpatient::routes())
        .merge(modules::backup::routes())
        .merge(modules::stock::routes())
        .merge(modules::billing::routes())
        .merge(modules::theatre::routes())
        .merge(modules::forms::routes())
        .merge(modules::messages::routes())
        .merge(modules::staff::routes())
        .merge(modules::hr_people::routes())
        .merge(modules::hr_leave::routes())
        .merge(modules::hr_pay::routes())
        .merge(modules::hr_talent::routes())
        .merge(modules::reports::routes())
        .merge(modules::fhir::routes())
        .fallback(|| async { ApiError::not_found("Route") });
    api.layer(middleware::from_fn_with_state(st.clone(), context_mw))
        .layer(axum::extract::DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(st)
}

// ---- Public ----
async fn health(State(st): St) -> Response {
    let started = Instant::now();
    let (db_ok, outbox) = match outbox_status(&st.db).await {
        Ok(o) => (true, json!(o)),
        Err(_) => (false, json!({ "pending": 0, "retrying": 0, "deadLettered": 0, "oldestPendingSeconds": 0 })),
    };
    let status = if !db_ok {
        "down"
    } else if outbox["deadLettered"].as_i64().unwrap_or(0) > 0 {
        "degraded"
    } else {
        "ok"
    };
    ok(json!({
        "status": status,
        "database": { "ok": db_ok, "kind": st.db.kind, "latencyMs": started.elapsed().as_millis() as u64 },
        "outbox": outbox,
        "catalogVersion": ring_catalog_version(),
        "serverTime": crate::platform::audit::iso_ms(chrono::Utc::now()),
    }))
}

async fn facilities(State(st): St) -> ApiResult<Response> {
    let rows = st.db.rows("SELECT f.code, f.name, o.is_demo AS demo FROM facility f JOIN organization o ON o.id = f.org_id ORDER BY o.is_demo, f.code", &[]).await?;
    Ok(ok(json!({ "facilities": rows, "identityProvider": IDENTITY_PROVIDER, "openAccess": st.open() })))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenQuery {
    facility_code: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpenBody {
    username: String,
    #[serde(default)]
    facility_code: Option<String>,
}

fn require_open(st: &AppState) -> ApiResult<()> {
    if st.open() { Ok(()) } else { Err(ApiError::not_found("Route")) }
}

/// DEVELOPMENT ONLY: who can be chosen on the password-free sign-in.
async fn open_list(State(st): St, axum::extract::Query(qs): axum::extract::Query<OpenQuery>) -> ApiResult<Response> {
    require_open(&st)?;
    let fac = qs.facility_code.unwrap_or_else(|| "FAC-01".into());
    Ok(ok(json!({ "facilityCode": fac, "users": open_users(&st.db, &fac).await? })))
}

/// DEVELOPMENT ONLY: sign in as a chosen user without a password.
async fn open_route(State(st): St, headers: HeaderMap, body: Result<Body_<OpenBody>, ApiError>) -> ApiResult<Response> {
    require_open(&st)?;
    let b = take(body, "Invalid sign-in request")?;
    let client = headers.get("x-mohan-client").and_then(|v| v.to_str().ok()).map(|s| s.chars().take(64).collect());
    let corr = CORRELATION_ID.try_with(|c| c.clone()).unwrap_or_default();
    let fac = b.facility_code.unwrap_or_else(|| "FAC-01".into());
    Ok(created(open_login(&st.db, b.username.trim(), &fac, client, &corr).await?))
}

async fn login_route(State(st): St, headers: HeaderMap, Body_(body): Body_<LoginRequest>) -> ApiResult<Response> {
    let b = valid(body).map_err(|e| ApiError::bad_request("Invalid login request").with(e.details.unwrap_or(Value::Null)))?;
    let client = headers.get("x-mohan-client").and_then(|v| v.to_str().ok()).map(|s| s.chars().take(64).collect());
    let corr = CORRELATION_ID.try_with(|c| c.clone()).unwrap_or_default();
    let r = login(&st.db, &LoginInput { username: b.username, password: b.password, facility_code: b.facility_code, client }, &corr).await?;
    Ok(created(r))
}

// ---- Authenticated ----
async fn logout_route(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    logout(&st.db, &ctx).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn me(State(st): St, Extension(ctx): Cx) -> Response {
    let mut perms: Vec<&String> = ctx.permissions.iter().collect();
    perms.sort();
    // Whether this is the demonstration hospital (made-up people), shown on the screen and on printed pages.
    let demo = st.db.opt("SELECT is_demo FROM organization WHERE id = $1", &p![&ctx.org_id]).await.ok().flatten().is_some_and(|o| crate::db::RowExt::b(&o, "is_demo"));
    ok(json!({
        "user": ctx.user,
        "demo": demo,
        "mustChangePassword": ctx.must_change_password,
        "facility": { "id": ctx.facility_id, "code": ctx.facility_code },
        "roles": ctx.roles,
        "permissions": perms,
        "breakGlass": ctx.break_glass,
        "identityProvider": IDENTITY_PROVIDER,
    }))
}

/// Full 4x4x4 taxonomy, never renumbered; each subdivision says whether this user can open its queue.
async fn catalog(Extension(ctx): Cx) -> Response {
    let read_all = ctx.has("Adm3c:task.read_all");
    let rings: Vec<Value> = rings()
        .iter()
        .map(|r| {
            json!({
                "code": r.code, "name": r.name,
                "divisions": r.divisions.iter().map(|d| json!({
                    "code": d.code, "name": d.name, "formalName": d.formal_name,
                    "subdivisions": d.subdivisions.iter().map(|s| json!({
                        "code": s.code, "name": s.name, "formalName": s.formal_name, "phase": s.phase,
                        "canView": ctx.has(&queue_permission(&s.code, QueueAccess::View)) || read_all,
                        "canWork": ctx.has(&queue_permission(&s.code, QueueAccess::Work)),
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    ok(json!({ "version": ring_catalog_version(), "rings": rings }))
}

async fn permissions() -> Response {
    let m: serde_json::Map<String, Value> = PERMISSIONS.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    ok(json!({ "permissions": m }))
}

async fn outbox(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3c:outbox.read", res("outbox")).await?;
    let rows = st
        .db
        .rows(
            r#"SELECT event_id AS "eventId", type, origin_code AS "originCode", target_code AS "targetCode", recorded_at AS "recordedAt",
                      published_at AS "publishedAt", attempts, last_error AS "lastError", dead_lettered_at AS "deadLetteredAt"
                 FROM outbox_event WHERE facility_id = $1 ORDER BY seq DESC LIMIT 100"#,
            &p![&ctx.facility_id],
        )
        .await?;
    Ok(ok(json!({ "status": outbox_status(&st.db).await?, "events": rows })))
}

