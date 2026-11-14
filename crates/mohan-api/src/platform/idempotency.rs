//! API-01 idempotency. The key is claimed first (INSERT ... ON CONFLICT DO NOTHING) inside the business
//! transaction; a concurrent duplicate blocks on that row until the first commits, then replays its response.
use crate::crypto::{sha256, stable_stringify};
use crate::db::{Db, P, RowExt, Tx};
use crate::error::{ApiError, ApiResult};
use crate::p;
use crate::platform::context::Ctx;
use axum::http::HeaderMap;
use mohan_core::schemas::UUID_RE;
use serde_json::{Value, json};

pub fn require_idempotency_key(headers: &HeaderMap) -> ApiResult<String> {
    match headers.get("idempotency-key").and_then(|v| v.to_str().ok()) {
        Some(k) if UUID_RE.is_match(k) => Ok(k.to_lowercase()),
        _ => Err(ApiError::new(400, "idempotency_key_required", "Idempotency-Key header (UUID) is required for this operation")),
    }
}

pub struct Claim {
    request_hash: String,
    key: String,
    operation: String,
}

/// Outcome of claiming an idempotency key inside the caller's transaction.
pub enum Claimed {
    /// First use: run the operation, then call `finish`.
    New(Claim),
    /// Replay of an earlier, committed request.
    Replay { status: u16, body: Value },
}

pub async fn claim(q: &Tx<'_>, ctx: &Ctx, key: &str, operation: &str, request: &Value) -> ApiResult<Claimed> {
    let request_hash = sha256(&stable_stringify(&json!({ "operation": operation, "request": request })));
    let claimed = q
        .opt(
            "INSERT INTO idempotency_record (user_id, key, operation, request_hash) VALUES ($1,$2,$3,$4)
             ON CONFLICT DO NOTHING RETURNING key",
            &p![&ctx.user.id, key, operation, &request_hash],
        )
        .await?;
    if claimed.is_none() {
        let prev = q
            .one(
                "SELECT operation, request_hash, status_code, response FROM idempotency_record WHERE user_id = $1 AND key = $2",
                &p![&ctx.user.id, key],
            )
            .await?;
        if prev.s("operation") != operation || prev.s("request_hash") != request_hash {
            return Err(ApiError::conflict("idempotency_key_reused", "This Idempotency-Key was already used for a different request"));
        }
        return Ok(Claimed::Replay { status: prev.i("status_code") as u16, body: prev["response"].clone() });
    }
    Ok(Claimed::New(Claim { request_hash, key: key.into(), operation: operation.into() }))
}

pub async fn finish(q: &Tx<'_>, ctx: &Ctx, c: &Claim, status: u16, body: &Value) -> ApiResult<()> {
    let _ = (&c.request_hash, &c.operation);
    q.exec(
        "UPDATE idempotency_record SET status_code = $3, response = $4 WHERE user_id = $1 AND key = $2",
        &[P::from(&ctx.user.id), P::from(&c.key), P::from(status as i64), P::json(body)],
    )
    .await?;
    Ok(())
}

/// Convenience for handlers: begin a transaction and claim the key.
pub async fn begin_idempotent<'c>(
    conn: &'c mut crate::db::Conn,
    ctx: &Ctx,
    key: &str,
    operation: &str,
    request: &Value,
) -> ApiResult<(Tx<'c>, Claimed)> {
    let q = conn.begin().await?;
    let c = claim(&q, ctx, key, operation, request).await?;
    Ok((q, c))
}

pub fn _db_marker(_: &Db) {}
