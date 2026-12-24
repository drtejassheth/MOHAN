//! Client for the MOHAN API. Desktop: HTTP to the MOHAN server. Web (static Space): the same requests go to
//! MOHAN's server compiled into the page. The bearer token lives only in memory — never written to disk.
use dioxus::prelude::*;
use serde_json::{Value, json};
use std::sync::RwLock;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::LazyLock;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

static TOKEN: RwLock<Option<String>> = RwLock::new(None);

#[cfg(not(target_arch = "wasm32"))]
static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    let b = reqwest::Client::builder();
    let b = b.timeout(Duration::from_secs(15)).user_agent(format!("mohan-desktop/{}", env!("CARGO_PKG_VERSION")));
    b.build().expect("http client")
});

#[cfg(not(target_arch = "wasm32"))]
pub use crate::platform::api_base;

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

/// Deliver one request. Desktop: HTTP to the MOHAN server. Web: MOHAN's server running in this browser.
/// Returns (status, body text), or an error message when nothing was delivered.
async fn transport(method: &str, path: &str, headers: Vec<(String, String)>, body: Option<String>) -> Result<(u16, String), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let m = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
        let mut req = CLIENT.request(m, format!("{}{}", api_base(), path));
        for (k, v) in &headers {
            req = req.header(k.as_str(), v.as_str());
        }
        if let Some(b) = body {
            req = req.header("content-type", "application/json").body(b);
        }
        let resp = req.send().await.map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        Ok((status, resp.text().await.unwrap_or_default()))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let r = mohan_api::browser::handle(method, path, &headers, body).await;
        Ok((r.status, r.body))
    }
}

async fn send(method: &str, path: &str, body: Option<Value>, idem: Option<&str>, auth: bool) -> ApiResult {
    let corr = uuid::Uuid::new_v4().to_string();
    let mut headers = vec![
        ("x-correlation-id".to_string(), corr.clone()),
        ("x-mohan-client".to_string(), concat!("desktop-rs/", env!("CARGO_PKG_VERSION")).to_string()),
    ];
    if auth {
        let t = TOKEN.read().unwrap().clone();
        match t {
            Some(t) => headers.push(("authorization".into(), format!("Bearer {t}"))),
            None => return Err(ApiErr { status: 401, code: "unauthenticated".into(), message: "Not signed in".into(), correlation_id: None, details: Value::Null }),
        }
    }
    if let Some(k) = idem {
        headers.push(("idempotency-key".into(), k.to_string()));
    }
    let (status, text) = match transport(method, path, headers, body.map(|b| b.to_string())).await {
        Ok(r) => r,
        Err(e) => {
            mark_disconnected(e);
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
    send("GET", path, None, None, true).await
}
pub async fn post(path: &str, body: Value) -> ApiResult {
    send("POST", path, Some(body), None, true).await
}
/// POST with an Idempotency-Key. Reuse the same key when retrying after a failure.
pub async fn post_idem(path: &str, body: Value, key: &str) -> ApiResult {
    send("POST", path, Some(body), Some(key), true).await
}

/// Before sign-in: is there a real hospital here yet, and can the demonstration be opened.
pub async fn setup_status() -> ApiResult {
    send("GET", "/v1/setup", None, None, false).await
}

/// Create the real hospital and its owner (first-time set-up).
pub async fn setup_create(body: Value) -> ApiResult {
    send("POST", "/v1/setup", Some(body), None, false).await
}

pub async fn facilities() -> ApiResult {
    send("GET", "/v1/auth/facilities", None, None, false).await
}

pub async fn login(username: &str, password: &str, facility: &str) -> ApiResult {
    let r = send(
        "POST",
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
    let r = send("POST", "/v1/auth/open", Some(json!({ "username": username, "facilityCode": facility })), None, false).await?;
    Ok(keep_token(r))
}

/// DEVELOPMENT ONLY: who can be chosen on the password-free sign-in.
pub async fn open_users(facility: &str) -> ApiResult {
    send("GET", &format!("/v1/auth/open?facilityCode={facility}"), None, None, false).await
}

pub async fn logout() {
    let _ = send("POST", "/v1/auth/logout", None, None, true).await;
    *TOKEN.write().unwrap() = None;
}

/// Poll /v1/health and publish the result.
pub async fn poll_health() {
    #[cfg(not(target_arch = "wasm32"))]
    let r = async {
        let resp = CLIENT.get(format!("{}/v1/health", api_base())).timeout(Duration::from_secs(4)).send().await.map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        Ok::<_, String>((status, resp.text().await.unwrap_or_default()))
    }
    .await;
    #[cfg(target_arch = "wasm32")]
    let r = transport("GET", "/v1/health", vec![], None).await;
    match r {
        Ok((status, text)) => {
            let ok = (200..300).contains(&status);
            let health: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let mut s = STATUS.write();
            s.checked = true;
            s.connected = ok;
            if ok {
                s.last_ok_at = Some(chrono::Utc::now().to_rfc3339());
                s.error = None;
            }
            s.health = health;
        }
        Err(e) => mark_disconnected(e),
    }
}

pub fn new_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

// ---------------- time formatting (India Standard Time, UTC+05:30, no DST) ----------------
pub fn ist() -> chrono::FixedOffset {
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

