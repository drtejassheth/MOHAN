//! MOHAN API server (Rust). Modular monolith over PostgreSQL with server-side default-deny
//! authorization, hash-chained audit, transactional outbox and idempotent writes.
pub mod app;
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
