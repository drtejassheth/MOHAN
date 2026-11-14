//! Database access boundary. Electron/desktop clients never touch this layer; they talk to the API over HTTP.
//!
//! Two ways to get a PostgreSQL server:
//!  - `DATABASE_URL` → a real PostgreSQL server (production target).
//!  - otherwise → an embedded PostgreSQL started for this process (development and tests only). The
//!    binaries are downloaded once (hash-verified) by `postgresql_embedded` into ~/.theseus.
//!
//! Queries are written in SQL with `$n` placeholders. Parameters are sent in PostgreSQL *text* format
//! (like node-postgres), so the server infers each parameter's type from the statement. Rows come back
//! as JSON objects (`row_to_json`), so column aliases such as `AS "createdAt"` define the API shape.
use crate::error::ApiError;
use bytes::BytesMut;
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use postgres_types::{Format, IsNull, ToSql, Type, to_sql_checked};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_postgres::NoTls;

/// A query parameter, always encoded as PostgreSQL text input.
#[derive(Debug, Clone)]
pub enum P {
    Null,
    Text(String),
}

impl ToSql for P {
    fn to_sql(&self, _ty: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        match self {
            P::Null => Ok(IsNull::Yes),
            P::Text(s) => {
                out.extend_from_slice(s.as_bytes());
                Ok(IsNull::No)
            }
        }
    }
    fn accepts(_ty: &Type) -> bool {
        true
    }
    fn encode_format(&self, _ty: &Type) -> Format {
        Format::Text
    }
    to_sql_checked!();
}

impl P {
    /// A JSON value for a json/jsonb column.
    pub fn json(v: &impl serde::Serialize) -> P {
        P::Text(serde_json::to_string(v).unwrap_or_else(|_| "null".into()))
    }
    /// A text[] array literal.
    pub fn arr<S: AsRef<str>>(items: &[S]) -> P {
        let inner: Vec<String> = items
            .iter()
            .map(|s| format!("\"{}\"", s.as_ref().replace('\\', "\\\\").replace('"', "\\\"")))
            .collect();
        P::Text(format!("{{{}}}", inner.join(",")))
    }
    pub fn opt<T: Into<P>>(v: Option<T>) -> P {
        v.map(Into::into).unwrap_or(P::Null)
    }
}

impl From<&str> for P {
    fn from(s: &str) -> Self {
        P::Text(s.to_string())
    }
}
impl From<String> for P {
    fn from(s: String) -> Self {
        P::Text(s)
    }
}
impl From<&String> for P {
    fn from(s: &String) -> Self {
        P::Text(s.clone())
    }
}
impl From<i64> for P {
    fn from(x: i64) -> Self {
        P::Text(x.to_string())
    }
}
impl From<i32> for P {
    fn from(x: i32) -> Self {
        P::Text(x.to_string())
    }
}
impl From<usize> for P {
    fn from(x: usize) -> Self {
        P::Text(x.to_string())
    }
}
impl From<f64> for P {
    fn from(x: f64) -> Self {
        P::Text(x.to_string())
    }
}
impl From<bool> for P {
    fn from(b: bool) -> Self {
        P::Text(if b { "true" } else { "false" }.into())
    }
}
impl<T: Into<P>> From<Option<T>> for P {
    fn from(v: Option<T>) -> Self {
        P::opt(v)
    }
}
impl From<&Value> for P {
    /// Scalars map to their text form; arrays/objects to JSON text.
    fn from(v: &Value) -> Self {
        match v {
            Value::Null => P::Null,
            Value::String(s) => P::Text(s.clone()),
            Value::Bool(b) => (*b).into(),
            Value::Number(n) => P::Text(n.to_string()),
            other => P::json(other),
        }
    }
}

/// Build a parameter list: `p![a, b, c]`.
#[macro_export]
macro_rules! p {
    () => { Vec::<$crate::db::P>::new() };
    ($($x:expr),+ $(,)?) => { vec![$($crate::db::P::from($x)),+] };
}

fn refs(params: &[P]) -> Vec<&(dyn ToSql + Sync)> {
    params.iter().map(|p| p as &(dyn ToSql + Sync)).collect()
}

fn wrap(sql: &str) -> String {
    format!("WITH __r AS ({sql}) SELECT row_to_json(__r)::text FROM __r")
}

async fn rows_on<C: tokio_postgres::GenericClient + Sync>(c: &C, sql: &str, params: &[P]) -> Result<Vec<Value>, ApiError> {
    let rows = c.query(&wrap(sql), &refs(params)).await?;
    rows.iter()
        .map(|r| {
            let s: String = r.get(0);
            serde_json::from_str(&s).map_err(|e| ApiError::internal(format!("row decode: {e}")))
        })
        .collect()
}

async fn exec_on<C: tokio_postgres::GenericClient + Sync>(c: &C, sql: &str, params: &[P]) -> Result<u64, ApiError> {
    Ok(c.execute(sql, &refs(params)).await?)
}

/// Connection pool plus the embedded server handle (kept alive for the process lifetime).
#[derive(Clone)]
pub struct Db {
    pool: Pool,
    pub kind: &'static str,
    _embedded: Option<Arc<EmbeddedPg>>,
}

/// A transaction. Dropping it without `commit()` rolls back.
pub struct Tx<'a> {
    t: deadpool_postgres::Transaction<'a>,
}

pub struct Conn {
    c: deadpool_postgres::Object,
}

impl Conn {
    pub async fn begin(&mut self) -> Result<Tx<'_>, ApiError> {
        Ok(Tx { t: self.c.transaction().await? })
    }
}

impl Tx<'_> {
    pub async fn rows(&self, sql: &str, params: &[P]) -> Result<Vec<Value>, ApiError> {
        rows_on(&*self.t, sql, params).await
    }
    pub async fn opt(&self, sql: &str, params: &[P]) -> Result<Option<Value>, ApiError> {
        Ok(self.rows(sql, params).await?.into_iter().next())
    }
    pub async fn one(&self, sql: &str, params: &[P]) -> Result<Value, ApiError> {
        self.opt(sql, params).await?.ok_or_else(|| ApiError::internal("expected a row"))
    }
    pub async fn exec(&self, sql: &str, params: &[P]) -> Result<u64, ApiError> {
        exec_on(&*self.t, sql, params).await
    }
    pub async fn batch(&self, sql: &str) -> Result<(), ApiError> {
        Ok(self.t.batch_execute(sql).await?)
    }
    pub async fn commit(self) -> Result<(), ApiError> {
        Ok(self.t.commit().await?)
    }
}

impl Db {
    pub async fn conn(&self) -> Result<Conn, ApiError> {
        Ok(Conn { c: self.pool.get().await.map_err(|e| ApiError::internal(format!("database pool: {e}")))? })
    }
    pub async fn rows(&self, sql: &str, params: &[P]) -> Result<Vec<Value>, ApiError> {
        let c = self.conn().await?;
        rows_on(&**c.c, sql, params).await
    }
    pub async fn opt(&self, sql: &str, params: &[P]) -> Result<Option<Value>, ApiError> {
        Ok(self.rows(sql, params).await?.into_iter().next())
    }
    pub async fn one(&self, sql: &str, params: &[P]) -> Result<Value, ApiError> {
        self.opt(sql, params).await?.ok_or_else(|| ApiError::internal("expected a row"))
    }
    pub async fn exec(&self, sql: &str, params: &[P]) -> Result<u64, ApiError> {
        let c = self.conn().await?;
        exec_on(&**c.c, sql, params).await
    }
    pub async fn batch(&self, sql: &str) -> Result<(), ApiError> {
        let c = self.conn().await?;
        Ok(c.c.batch_execute(sql).await?)
    }

    /// Connect to a PostgreSQL URL. Every session runs in UTC so timestamps serialize consistently.
    pub async fn connect(url: &str, kind: &'static str) -> Result<Db, String> {
        Self::connect_with(url, kind, None).await
    }

    async fn connect_with(url: &str, kind: &'static str, embedded: Option<Arc<EmbeddedPg>>) -> Result<Db, String> {
        let mut cfg: tokio_postgres::Config = url.parse().map_err(|e| format!("invalid DATABASE_URL: {e}"))?;
        cfg.options("-c TimeZone=UTC");
        cfg.application_name("mohan-api");
        let mgr = Manager::from_config(cfg, NoTls, ManagerConfig { recycling_method: RecyclingMethod::Fast });
        let pool = Pool::builder(mgr).max_size(20).build().map_err(|e| e.to_string())?;
        let db = Db { pool, kind, _embedded: embedded };
        // Fail fast if the server is unreachable.
        db.exec("SELECT 1", &[]).await.map_err(|e| format!("database unreachable: {}", e.message))?;
        Ok(db)
    }

    /// `DATABASE_URL` if set; otherwise an embedded development server persisted under `data_dir`.
    pub async fn open_from_env() -> Result<Db, String> {
        if let Ok(url) = std::env::var("DATABASE_URL") {
            return Db::connect(&url, "postgres").await;
        }
        let dir = std::env::var("MOHAN_PG_DIR").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(".data/postgres"));
        let pg = EmbeddedPg::start(Some(dir)).await?;
        let url = pg.url("mohan");
        Db::connect_with(&url, "embedded", Some(Arc::new(pg))).await
    }

    /// Stop the embedded server (if any). Call on shutdown so the data directory is left clean.
    pub async fn shutdown(&self) {
        self.pool.close();
        if let Some(pg) = &self._embedded {
            pg.stop().await;
        }
    }

    /// A throw-away embedded server with an empty database (tests).
    pub async fn open_temporary() -> Result<Db, String> {
        let pg = EmbeddedPg::start(None).await?;
        let url = pg.url("mohan");
        Db::connect_with(&url, "embedded", Some(Arc::new(pg))).await
    }
}

/// Embedded PostgreSQL (development/test only).
pub struct EmbeddedPg {
    pg: postgresql_embedded::PostgreSQL,
}

impl EmbeddedPg {
    pub async fn start(persist_dir: Option<PathBuf>) -> Result<EmbeddedPg, String> {
        use postgresql_embedded::{PostgreSQL, Settings};
        let mut settings = Settings::new();
        settings.timeout = Some(std::time::Duration::from_secs(60));
        if let Some(dir) = &persist_dir {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            let dir = std::fs::canonicalize(dir).map_err(|e| e.to_string())?;
            // The superuser password is created once and kept next to the data (owner-only permissions).
            let pw_file = dir.join("superuser-password");
            let password = match std::fs::read_to_string(&pw_file) {
                Ok(p) if !p.trim().is_empty() => p.trim().to_string(),
                _ => {
                    let p = crate::crypto::new_token();
                    std::fs::write(&pw_file, &p).map_err(|e| e.to_string())?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(&pw_file, std::fs::Permissions::from_mode(0o600));
                    }
                    p
                }
            };
            settings.data_dir = dir.join("data");
            settings.password_file = dir.join(".pgpass");
            settings.password = password;
            settings.temporary = false;
        }
        settings.host = "127.0.0.1".into();
        let mut pg = PostgreSQL::new(settings);
        pg.setup().await.map_err(|e| format!("embedded PostgreSQL setup failed: {e}"))?;
        // A server left running by a previous process that was killed holds the data directory; stop it first.
        if persist_dir.is_some() && pg.settings().data_dir.join("postmaster.pid").exists() {
            let _ = pg.stop().await;
        }
        pg.start().await.map_err(|e| format!("embedded PostgreSQL start failed: {e}"))?;
        if !pg.database_exists("mohan").await.map_err(|e| e.to_string())? {
            pg.create_database("mohan").await.map_err(|e| e.to_string())?;
        }
        Ok(EmbeddedPg { pg })
    }

    pub fn url(&self, db: &str) -> String {
        self.pg.settings().url(db)
    }

    pub async fn stop(&self) {
        let _ = self.pg.stop().await;
    }
}

/// Read a field from a JSON row.
pub trait RowExt {
    fn s(&self, k: &str) -> String;
    fn os(&self, k: &str) -> Option<String>;
    fn i(&self, k: &str) -> i64;
    fn oi(&self, k: &str) -> Option<i64>;
    fn f(&self, k: &str) -> Option<f64>;
    fn b(&self, k: &str) -> bool;
}

impl RowExt for Value {
    fn s(&self, k: &str) -> String {
        self.os(k).unwrap_or_default()
    }
    fn os(&self, k: &str) -> Option<String> {
        match self.get(k)? {
            Value::String(s) => Some(s.clone()),
            Value::Null => None,
            other => Some(other.to_string()),
        }
    }
    fn i(&self, k: &str) -> i64 {
        self.oi(k).unwrap_or(0)
    }
    fn oi(&self, k: &str) -> Option<i64> {
        match self.get(k)? {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }
    fn f(&self, k: &str) -> Option<f64> {
        match self.get(k)? {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }
    fn b(&self, k: &str) -> bool {
        matches!(self.get(k), Some(Value::Bool(true)))
    }
}
