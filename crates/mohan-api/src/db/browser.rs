//! Browser backend (static Hugging Face Space): PostgreSQL compiled to WebAssembly (PGlite), stored in this
//! browser's IndexedDB. Same SQL, same text-format parameters and JSON rows as the native backend.
//!
//! There is one database connection, so the whole API runs one request at a time (see `crate::browser`);
//! a transaction is plain BEGIN … COMMIT on that connection, rolled back if a request ends without COMMIT.
use super::{P, wrap};
use crate::error::ApiError;
use serde_json::Value;
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/js/pg.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = pgOpen)]
    fn pg_open(name: &str) -> Result<js_sys::Promise, JsValue>;
    #[wasm_bindgen(catch, js_name = pgQuery)]
    fn pg_query(sql: &str, params: js_sys::Array) -> Result<js_sys::Promise, JsValue>;
    #[wasm_bindgen(catch, js_name = pgExec)]
    fn pg_exec(sql: &str) -> Result<js_sys::Promise, JsValue>;
}

/// The browser is single-threaded, so a JS future can safely be awaited inside the API's `Send` futures.
struct SendFut<F>(F);
// SAFETY: wasm32-unknown-unknown without threads — nothing is ever sent to another thread.
unsafe impl<F> Send for SendFut<F> {}
impl<F: Future + Unpin> Future for SendFut<F> {
    type Output = F::Output;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        Pin::new(&mut self.0).poll(cx)
    }
}

fn js_err(e: JsValue) -> ApiError {
    let get = |k: &str| js_sys::Reflect::get(&e, &JsValue::from_str(k)).ok().and_then(|v| v.as_string());
    let msg = get("message").or_else(|| e.as_string()).unwrap_or_else(|| "database error".into());
    ApiError { status: 500, code: "internal".into(), message: format!("database: {msg}"), details: None, pg_code: get("code") }
}

async fn run(p: Result<js_sys::Promise, JsValue>) -> Result<JsValue, ApiError> {
    let p = p.map_err(js_err)?;
    SendFut(wasm_bindgen_futures::JsFuture::from(p)).await.map_err(js_err)
}

fn params(ps: &[P]) -> js_sys::Array {
    ps.iter()
        .map(|p| match p {
            P::Null => JsValue::NULL,
            P::Text(s) => JsValue::from_str(s),
        })
        .collect()
}

thread_local! {
    static IN_TX: Cell<bool> = const { Cell::new(false) };
}

async fn rows(sql: &str, ps: &[P]) -> Result<Vec<Value>, ApiError> {
    let r = run(pg_query(&wrap(sql), params(ps))).await?;
    let list = js_sys::Reflect::get(&r, &JsValue::from_str("rows")).map_err(js_err)?;
    js_sys::Array::from(&list)
        .iter()
        .map(|v| {
            let s = v.as_string().unwrap_or_default();
            serde_json::from_str(&s).map_err(|e| ApiError::internal(format!("row decode: {e}")))
        })
        .collect()
}

async fn exec(sql: &str, ps: &[P]) -> Result<u64, ApiError> {
    let r = run(pg_query(sql, params(ps))).await?;
    Ok(js_sys::Reflect::get(&r, &JsValue::from_str("affected")).ok().and_then(|v| v.as_f64()).unwrap_or(0.0) as u64)
}

async fn batch(sql: &str) -> Result<(), ApiError> {
    run(pg_exec(sql)).await.map(|_| ())
}

/// End any transaction a request left open (a handler returned early with an error).
pub async fn rollback_open_transaction() {
    if IN_TX.with(|t| t.replace(false)) {
        let _ = batch("ROLLBACK").await;
    }
}

#[derive(Clone)]
pub struct Db {
    pub kind: &'static str,
}

pub struct Conn {
    _p: (),
}

pub struct Tx<'a> {
    _c: std::marker::PhantomData<&'a mut Conn>,
}

impl Conn {
    pub async fn begin(&mut self) -> Result<Tx<'_>, ApiError> {
        rollback_open_transaction().await;
        batch("BEGIN").await?;
        IN_TX.with(|t| t.set(true));
        Ok(Tx { _c: std::marker::PhantomData })
    }
}

impl Tx<'_> {
    pub async fn rows(&self, sql: &str, params: &[P]) -> Result<Vec<Value>, ApiError> {
        rows(sql, params).await
    }
    pub async fn opt(&self, sql: &str, params: &[P]) -> Result<Option<Value>, ApiError> {
        Ok(self.rows(sql, params).await?.into_iter().next())
    }
    pub async fn one(&self, sql: &str, params: &[P]) -> Result<Value, ApiError> {
        self.opt(sql, params).await?.ok_or_else(|| ApiError::internal("expected a row"))
    }
    pub async fn exec(&self, sql: &str, params: &[P]) -> Result<u64, ApiError> {
        exec(sql, params).await
    }
    pub async fn batch(&self, sql: &str) -> Result<(), ApiError> {
        batch(sql).await
    }
    pub async fn commit(self) -> Result<(), ApiError> {
        IN_TX.with(|t| t.set(false));
        batch("COMMIT").await
    }
}

impl Db {
    pub async fn conn(&self) -> Result<Conn, ApiError> {
        Ok(Conn { _p: () })
    }
    pub async fn rows(&self, sql: &str, params: &[P]) -> Result<Vec<Value>, ApiError> {
        rows(sql, params).await
    }
    pub async fn opt(&self, sql: &str, params: &[P]) -> Result<Option<Value>, ApiError> {
        Ok(self.rows(sql, params).await?.into_iter().next())
    }
    pub async fn one(&self, sql: &str, params: &[P]) -> Result<Value, ApiError> {
        self.opt(sql, params).await?.ok_or_else(|| ApiError::internal("expected a row"))
    }
    pub async fn exec(&self, sql: &str, params: &[P]) -> Result<u64, ApiError> {
        exec(sql, params).await
    }
    pub async fn batch(&self, sql: &str) -> Result<(), ApiError> {
        batch(sql).await
    }

    /// Open (or create) the database stored in this browser under `name`. Every session runs in UTC.
    pub async fn open_browser(name: &str) -> Result<Db, String> {
        run(pg_open(name)).await.map_err(|e| e.message)?;
        batch("SET TimeZone = 'UTC'").await.map_err(|e| e.message)?;
        Ok(Db { kind: "browser" })
    }

    pub async fn shutdown(&self) {}
}
