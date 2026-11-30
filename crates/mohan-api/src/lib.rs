//! MOHAN API server (Rust). Modular monolith over PostgreSQL with server-side default-deny
//! authorization, hash-chained audit, transactional outbox and idempotent writes.
pub mod app;
#[cfg(target_arch = "wasm32")]
pub mod browser;
pub mod crypto;
pub mod db;
pub mod error;
pub mod migrate;
pub mod modules;
pub mod platform;
pub mod radha_share;
pub mod seed;

pub use app::{build_app, build_app_with};
pub use db::Db;

/// Run CPU-heavy work (password hashing) off the async threads on a server; directly in the browser.
pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    #[cfg(not(target_arch = "wasm32"))]
    return tokio::task::spawn_blocking(f).await.expect("blocking task");
    #[cfg(target_arch = "wasm32")]
    return f();
}
