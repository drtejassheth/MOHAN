//! HTTP client for the MOHAN API. The bearer token lives only in this process's memory — it is never
//! written to disk and never reaches the web view's JavaScript (the UI is Rust; the web view only renders).
use dioxus::prelude::*;
use serde_json::{Value, json};
use std::sync::{LazyLock, RwLock};
use std::time::Duration;

static TOKEN: RwLock<Option<String>> = RwLock::new(None);

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("mohan-desktop/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
});

pub fn api_base() -> String {
    let raw = std::env::var("MOHAN_API_URL").unwrap_or_else(|_| "http://127.0.0.1:4310".into());
    raw.trim_end_matches('/').to_string()
}

/// Connection status shown in the top bar (polled every 5 s).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ConnStatus {
    pub checked: bool,
    pub connected: bool,
    pub last_ok_at: Option<String>,
    pub error: Option<String>,
    pub health: Value,
}

pub static STATUS: GlobalSignal<ConnStatus> = Signal::global(ConnStatus::default);
/// Set when the server ends the session (401); the app returns to the sign-in screen with this notice.
pub static SESSION_ENDED: GlobalSignal<Option<String>> = Signal::global(|| None);

#[derive(Clone, Debug, PartialEq)]
pub struct ApiErr {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub correlation_id: Option<String>,
    pub details: Value,
}

impl std::fmt::Display for ApiErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let issues = match self.details.as_array() {
            Some(a) if !a.is_empty() => format!(
                " — {}",
                a.iter()
                    .map(|i| {
                        let p = i.get("path").map(|p| p.as_str().map(String::from).unwrap_or_else(|| p.to_string())).unwrap_or_default();
                        let m = i.get("message").and_then(|m| m.as_str()).unwrap_or("");
                        if p.is_empty() { m.to_string() } else { format!("{p}: {m}") }
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            _ => String::new(),
        };
        let r = self.correlation_id.as_deref().map(|c| format!(" (ref {})", &c[..c.len().min(8)])).unwrap_or_default();
        write!(f, "{}{issues}{r}", self.message)
    }
}

pub type ApiResult = Result<Value, ApiErr>;

fn mark_disconnected(err: String) {
    let mut s = STATUS.write();
    s.checked = true;
    s.connected = false;
    s.error = Some(err);
}

async fn send(method: reqwest::Method, path: &str, body: Option<Value>, idem: Option<&str>, auth: bool) -> ApiResult {
    let corr = uuid::Uuid::new_v4().to_string();
    let mut req = CLIENT
        .request(method, format!("{}{}", api_base(), path))
        .header("x-correlation-id", &corr)
        .header("x-mohan-client", concat!("desktop-rs/", env!("CARGO_PKG_VERSION")));
    if auth {
        let t = TOKEN.read().unwrap().clone();
        match t {
            Some(t) => req = req.bearer_auth(t),
            None => return Err(ApiErr { status: 401, code: "unauthenticated".into(), message: "Not signed in".into(), correlation_id: None, details: Value::Null }),
        }
    }
    if let Some(k) = idem {
        req = req.header("idempotency-key", k);
    }
    if let Some(b) = body {
        req = req.json(&b);
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            mark_disconnected(e.to_string());
            // Never report an unacknowledged write as saved.
            return Err(ApiErr {
                status: 0,
                code: "network_unavailable".into(),
                message: "Server unreachable — not saved. Check connection and retry.".into(),
                correlation_id: Some(corr),
                details: Value::Null,
            });
        }
    };
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let body: Value = if text.is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap_or(Value::Null) };
    if status == 401 && auth {
        *TOKEN.write().unwrap() = None;
        *SESSION_ENDED.write() = Some(body["error"]["message"].as_str().unwrap_or("Session ended").to_string());
    }
    if !(200..300).contains(&status) {
        let e = &body["error"];
        return Err(ApiErr {
            status,
            code: e["code"].as_str().unwrap_or("http_error").into(),
            message: e["message"].as_str().map(String::from).unwrap_or_else(|| format!("HTTP {status}")),
            correlation_id: e["correlationId"].as_str().map(String::from),
            details: e.get("details").cloned().unwrap_or(Value::Null),
        });
    }
    Ok(body)
}

pub async fn get(path: &str) -> ApiResult {
    send(reqwest::Method::GET, path, None, None, true).await
}
pub async fn post(path: &str, body: Value) -> ApiResult {
    send(reqwest::Method::POST, path, Some(body), None, true).await
}
/// POST with an Idempotency-Key. Reuse the same key when retrying after a failure.
pub async fn post_idem(path: &str, body: Value, key: &str) -> ApiResult {
    send(reqwest::Method::POST, path, Some(body), Some(key), true).await
}

pub async fn facilities() -> ApiResult {
    send(reqwest::Method::GET, "/v1/auth/facilities", None, None, false).await
}

pub async fn login(username: &str, password: &str, facility: &str) -> ApiResult {
    let r = send(
        reqwest::Method::POST,
        "/v1/auth/login",
        Some(json!({ "username": username, "password": password, "facilityCode": facility })),
        None,
        false,
    )
    .await?;
    Ok(keep_token(r))
}

/// Store the session token in process memory only and hand the rest to the UI.
fn keep_token(r: Value) -> Value {
    let token = r["token"].as_str().map(String::from);
    *TOKEN.write().unwrap() = token;
    *SESSION_ENDED.write() = None;
    let mut rest = r;
    if let Some(o) = rest.as_object_mut() {
        o.remove("token"); // UI never holds the token
    }
    rest
}

/// DEVELOPMENT ONLY: password-free sign-in, offered by the local development server.
pub async fn open_login(username: &str, facility: &str) -> ApiResult {
    let r = send(reqwest::Method::POST, "/v1/auth/open", Some(json!({ "username": username, "facilityCode": facility })), None, false).await?;
    Ok(keep_token(r))
}

/// DEVELOPMENT ONLY: who can be chosen on the password-free sign-in.
pub async fn open_users(facility: &str) -> ApiResult {
    send(reqwest::Method::GET, &format!("/v1/auth/open?facilityCode={facility}"), None, None, false).await
}

pub async fn logout() {
    let _ = send(reqwest::Method::POST, "/v1/auth/logout", None, None, true).await;
    *TOKEN.write().unwrap() = None;
}

/// Poll /v1/health and publish the result.
pub async fn poll_health() {
    match CLIENT.get(format!("{}/v1/health", api_base())).timeout(Duration::from_secs(4)).send().await {
        Ok(r) => {
            let ok = r.status().is_success();
            let health: Value = r.json().await.unwrap_or(Value::Null);
            let mut s = STATUS.write();
            s.checked = true;
            s.connected = ok;
            if ok {
                s.last_ok_at = Some(chrono::Utc::now().to_rfc3339());
                s.error = None;
            }
            s.health = health;
        }
        Err(e) => mark_disconnected(e.to_string()),
    }
}

pub fn new_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

// ---------------- time formatting (India Standard Time, UTC+05:30, no DST) ----------------
fn ist() -> chrono::FixedOffset {
    chrono::FixedOffset::east_opt(5 * 3600 + 30 * 60).unwrap()
}

pub fn parse_iso(iso: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|t| t.with_timezone(&chrono::Utc))
}

/// "14 Nov 2026, 10:30:15 am"
pub fn fmt_time(iso: Option<&str>) -> String {
    iso.and_then(parse_iso).map(|t| t.with_timezone(&ist()).format("%d %b %Y, %I:%M:%S %P").to_string()).unwrap_or_else(|| "—".into())
}

/// "10:30 am"
pub fn short_time(iso: Option<&str>) -> String {
    iso.and_then(parse_iso).map(|t| t.with_timezone(&ist()).format("%I:%M %P").to_string()).unwrap_or_else(|| "—".into())
}

pub fn now_ist() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::Utc::now().with_timezone(&ist())
}

/// Value of a `datetime-local` input (machine-local time) from an ISO string.
pub fn to_local_input(iso: Option<&str>) -> String {
    iso.and_then(parse_iso).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%dT%H:%M").to_string()).unwrap_or_default()
}

/// ISO (UTC) from a `datetime-local` input value.
pub fn from_local_input(v: &str) -> Option<String> {
    use chrono::TimeZone;
    let naive = chrono::NaiveDateTime::parse_from_str(v, "%Y-%m-%dT%H:%M").ok()?;
    chrono::Local.from_local_datetime(&naive).single().map(|t| t.with_timezone(&chrono::Utc).to_rfc3339())
}

pub fn minutes_since(iso: Option<&str>, offset_ms: i64) -> Option<i64> {
    let t = parse_iso(iso?)?;
    Some((chrono::Utc::now().timestamp_millis() + offset_ms - t.timestamp_millis()).div_euclid(60_000))
}

pub fn fmt_dur(min: Option<i64>) -> String {
    match min {
        None => "—".into(),
        Some(m) if m < 60 => format!("{m} min"),
        Some(m) => format!("{} h {} m", m / 60, m % 60),
    }
}

/// m:ss, or h:mm:ss once past an hour.
pub fn fmt_clock(ms: i64) -> String {
    let s = (ms / 1000).max(0);
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m:02}:{sec:02}") }
}

// ---------------- JSON helpers ----------------
pub trait J {
    fn str_(&self, k: &str) -> String;
    fn ostr(&self, k: &str) -> Option<String>;
    fn num(&self, k: &str) -> Option<f64>;
    fn int(&self, k: &str) -> i64;
    fn flag(&self, k: &str) -> bool;
    fn arr(&self, k: &str) -> Vec<Value>;
}

impl J for Value {
    fn str_(&self, k: &str) -> String {
        self.ostr(k).unwrap_or_default()
    }
    fn ostr(&self, k: &str) -> Option<String> {
        match self.get(k)? {
            Value::String(s) => Some(s.clone()),
            Value::Null => None,
            other => Some(other.to_string()),
        }
    }
    fn num(&self, k: &str) -> Option<f64> {
        self.get(k).and_then(|v| v.as_f64())
    }
    fn int(&self, k: &str) -> i64 {
        self.get(k).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))).unwrap_or(0)
    }
    fn flag(&self, k: &str) -> bool {
        self.get(k).and_then(|v| v.as_bool()).unwrap_or(false)
    }
    fn arr(&self, k: &str) -> Vec<Value> {
        self.get(k).and_then(|v| v.as_array()).cloned().unwrap_or_default()
    }
}

/// "in_treatment" → "in treatment"
pub fn human(s: &str) -> String {
    s.replace('_', " ")
}

/// Small per-user preferences file (theme) and the code-runner offline queue live here.
pub fn data_dir() -> std::path::PathBuf {
    let base = std::env::var("HOME").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::PathBuf::from("."));
    let d = base.join("Library").join("Application Support").join("MOHAN");
    let _ = std::fs::create_dir_all(&d);
    d
}
