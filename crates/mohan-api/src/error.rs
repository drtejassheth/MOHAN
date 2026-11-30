//! API error type: every failure becomes `{ error: { code, message, correlationId, details? } }`.
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub details: Option<Value>,
    /// PostgreSQL SQLSTATE when the error came from the database (e.g. "23505" unique_violation).
    pub pg_code: Option<String>,
}

impl ApiError {
    pub fn new(status: u16, code: &str, message: impl Into<String>) -> Self {
        ApiError { status, code: code.into(), message: message.into(), details: None, pg_code: None }
    }
    pub fn with(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
    pub fn unauthenticated(msg: &str) -> Self {
        Self::new(401, "unauthenticated", msg)
    }
    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self::new(403, "forbidden", msg)
    }
    pub fn not_found(what: &str) -> Self {
        Self::new(404, "not_found", format!("{what} not found"))
    }
    pub fn conflict(code: &str, msg: impl Into<String>) -> Self {
        Self::new(409, code, msg)
    }
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::new(400, "validation_failed", msg)
    }
    pub fn unprocessable(code: &str, msg: impl Into<String>) -> Self {
        Self::new(422, code, msg)
    }
    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(500, "internal", msg)
    }
    pub fn is_unique_violation(&self) -> bool {
        self.pg_code.as_deref() == Some("23505")
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl From<tokio_postgres::Error> for ApiError {
    fn from(e: tokio_postgres::Error) -> Self {
        let pg_code = e.code().map(|c| c.code().to_string());
        let detail = e.as_db_error().map(|d| d.message().to_string()).unwrap_or_else(|| e.to_string());
        ApiError { status: 500, code: "internal".into(), message: format!("database: {detail}"), details: None, pg_code }
    }
}

impl From<Vec<mohan_core::schemas::Issue>> for ApiError {
    fn from(issues: Vec<mohan_core::schemas::Issue>) -> Self {
        let msg = issues.iter().map(|i| format!("{}: {}", i.path, i.message)).collect::<Vec<_>>().join("; ");
        ApiError::bad_request(msg).with(serde_json::to_value(&issues).unwrap_or(Value::Null))
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

tokio::task_local! {
    /// The current request's correlation id (set by the request middleware).
    pub static CORRELATION_ID: String;
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let correlation_id = CORRELATION_ID.try_with(|c| c.clone()).unwrap_or_else(|_| uuid::Uuid::new_v4().to_string());
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        if status.is_server_error() {
            // Never return internal details (may include data); log them with the correlation id.
            tracing::error!(correlation_id = %correlation_id, pg_code = ?self.pg_code, "unhandled error: {}", self.message);
            let body = json!({ "error": { "code": "internal", "message": "Internal error", "correlationId": correlation_id } });
            return (status, axum::Json(body)).into_response();
        }
        let mut err = json!({ "code": self.code, "message": self.message, "correlationId": correlation_id });
        if let Some(d) = self.details {
            err["details"] = d;
        }
        (status, axum::Json(json!({ "error": err }))).into_response()
    }
}
