//! Native backend: a real PostgreSQL server (DATABASE_URL) or an embedded development server.
use super::{P, wrap};
use crate::error::ApiError;
use bytes::BytesMut;
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use postgres_types::{Format, IsNull, ToSql, Type, to_sql_checked};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_postgres::NoTls;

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

fn refs(params: &[P]) -> Vec<&(dyn ToSql + Sync)> {
    params.iter().map(|p| p as &(dyn ToSql + Sync)).collect()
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

    /// The built-in database server, when this process runs one that keeps its data (backups are possible).
    pub fn embedded(&self) -> Option<Arc<EmbeddedPg>> {
        self._embedded.clone().filter(|e| e.backup_dir().is_some())
    }

    /// A built-in server that keeps its data in `dir` (tests of backup and restore).
    pub async fn open_embedded_at(dir: PathBuf) -> Result<Db, String> {
        let pg = EmbeddedPg::start(Some(dir)).await?;
        let url = pg.url("mohan");
        Db::connect_with(&url, "embedded", Some(Arc::new(pg))).await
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
    /// Where this server keeps its data between runs (None for a throw-away test server).
    dir: Option<PathBuf>,
}

/// One backup file in the backups folder.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFile {
    pub name: String,
    pub size_bytes: u64,
    pub made_at: String,
    /// Made by the daily timer (the oldest of these are removed) rather than by a person.
    pub automatic: bool,
}

/// Automatic backups kept; older ones are removed. Backups a person made are never removed.
pub const AUTO_BACKUPS_KEPT: usize = 14;
const RESTORE_MARKER: &str = "restore-pending";
const RESTORE_RESULT: &str = "restore-result.txt";

fn backup_name_ok(name: &str) -> bool {
    name.ends_with(".dump") && name.len() <= 80 && !name.starts_with('.') && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c == b'.')
}

fn run_tool(mut cmd: std::process::Command, what: &str) -> Result<(), String> {
    let out = cmd.output().map_err(|e| format!("{what} could not start: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!("{what} failed: {}", err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown error").trim()))
    }
}

impl EmbeddedPg {
    pub async fn start(persist_dir: Option<PathBuf>) -> Result<EmbeddedPg, String> {
        use postgresql_embedded::{PostgreSQL, Settings};
        let mut settings = Settings::new();
        settings.timeout = Some(std::time::Duration::from_secs(60));
        if let Some(dir) = &persist_dir {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            // An absolute path without Windows' `\\?\` prefix, which the PostgreSQL tools do not accept.
            let dir = std::path::absolute(dir).map_err(|e| e.to_string())?;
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
        let dir = match &persist_dir {
            Some(d) => Some(std::path::absolute(d).map_err(|e| e.to_string())?),
            None => None,
        };
        let server = EmbeddedPg { pg, dir };
        server.restore_if_asked().await;
        Ok(server)
    }

    /// One of PostgreSQL's own tools, pointed at this server.
    fn tool(&self, name: &str) -> std::process::Command {
        let s = self.pg.settings();
        let mut c = std::process::Command::new(s.binary_dir().join(format!("{name}{}", std::env::consts::EXE_SUFFIX)));
        c.env("PGPASSWORD", &s.password).arg("-h").arg(&s.host).arg("-p").arg(s.port.to_string()).arg("-U").arg(&s.username);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // no console window
        }
        c
    }

    pub fn backup_dir(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("backups"))
    }

    /// Writes the whole database into one file in the backups folder and returns its name.
    pub fn backup(&self, prefix: &str) -> Result<String, String> {
        let dir = self.backup_dir().ok_or("This server does not keep its data, so there is nothing to back up")?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        // Never write over an earlier backup (two made within the same second).
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let mut name = format!("{prefix}-{stamp}.dump");
        let mut n = 2;
        while dir.join(&name).exists() {
            name = format!("{prefix}-{stamp}-{n}.dump");
            n += 1;
        }
        let (file, part) = (dir.join(&name), dir.join(format!("{name}.part")));
        let mut cmd = self.tool("pg_dump");
        cmd.arg("-Fc").arg("-f").arg(&part).arg("mohan");
        if let Err(e) = run_tool(cmd, "The backup") {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        std::fs::rename(&part, &file).map_err(|e| e.to_string())?;
        if prefix == "auto" {
            let mut autos: Vec<BackupFile> = self.backups().into_iter().filter(|b| b.automatic).collect();
            autos.sort_by(|a, b| b.name.cmp(&a.name));
            for old in autos.into_iter().skip(AUTO_BACKUPS_KEPT) {
                let _ = std::fs::remove_file(dir.join(old.name));
            }
        }
        Ok(name)
    }

    /// The backup files, newest first.
    pub fn backups(&self) -> Vec<BackupFile> {
        let Some(dir) = self.backup_dir() else { return vec![] };
        let mut out: Vec<BackupFile> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                let meta = e.metadata().ok()?;
                (backup_name_ok(&name) && meta.is_file()).then(|| BackupFile {
                    automatic: name.starts_with("auto-"),
                    size_bytes: meta.len(),
                    made_at: meta.modified().ok().map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)).unwrap_or_default(),
                    name,
                })
            })
            .collect();
        out.sort_by(|a, b| b.made_at.cmp(&a.made_at).then(b.name.cmp(&a.name)));
        out
    }

    /// Asks for a backup to be put back the next time this server starts (nothing changes until then).
    pub fn ask_restore(&self, name: Option<&str>) -> Result<(), String> {
        let dir = self.dir.as_ref().ok_or("This server does not keep its data")?;
        let marker = dir.join(RESTORE_MARKER);
        match name {
            None => {
                let _ = std::fs::remove_file(marker);
                Ok(())
            }
            Some(n) if backup_name_ok(n) && dir.join("backups").join(n).is_file() => std::fs::write(marker, n).map_err(|e| e.to_string()),
            Some(_) => Err("That backup file is not in the backups folder".into()),
        }
    }

    /// (backup waiting to be put back at the next start, what happened to the last one).
    pub fn restore_state(&self) -> (Option<String>, Option<String>) {
        let Some(dir) = &self.dir else { return (None, None) };
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        (read(RESTORE_MARKER), read(RESTORE_RESULT))
    }

    /// At start: if a backup was asked for, put it back. The backup is first loaded into a spare database; only
    /// when that worked is the present data set aside (after a backup of its own) and the spare one takes its
    /// place. If anything fails the present data stays exactly as it was.
    async fn restore_if_asked(&self) {
        let Some(dir) = self.dir.clone() else { return };
        let marker = dir.join(RESTORE_MARKER);
        let Ok(name) = std::fs::read_to_string(&marker) else { return };
        let name = name.trim().to_string();
        let _ = std::fs::remove_file(&marker);
        println!("[mohan-api] putting back the backup {name}…");
        let result = self.restore(&dir, &name).await;
        let line = match &result {
            Ok(kept) => format!("ok: {name} was put back on {}. The data from before is kept as {kept}.", chrono::Local::now().format("%d %b %Y, %I:%M %P")),
            Err(e) => format!("failed: {name} could not be put back ({e}). Nothing was changed."),
        };
        println!("[mohan-api] restore {line}");
        let _ = std::fs::write(dir.join(RESTORE_RESULT), line);
    }

    async fn restore(&self, dir: &std::path::Path, name: &str) -> Result<String, String> {
        const SPARE: &str = "mohan_restore";
        let file = dir.join("backups").join(name);
        if !backup_name_ok(name) || !file.is_file() {
            return Err("the backup file is missing".into());
        }
        if self.pg.database_exists(SPARE).await.map_err(|e| e.to_string())? {
            self.pg.drop_database(SPARE).await.map_err(|e| e.to_string())?;
        }
        self.pg.create_database(SPARE).await.map_err(|e| e.to_string())?;
        let mut load = self.tool("pg_restore");
        load.arg("--no-owner").arg("--exit-on-error").arg("-d").arg(SPARE).arg(&file);
        if let Err(e) = run_tool(load, "Reading the backup") {
            let _ = self.pg.drop_database(SPARE).await;
            return Err(e);
        }
        let kept = match self.backup("before-restore") {
            Ok(k) => k,
            Err(e) => {
                let _ = self.pg.drop_database(SPARE).await;
                return Err(format!("the present data could not be backed up first: {e}"));
            }
        };
        self.pg.drop_database("mohan").await.map_err(|e| e.to_string())?;
        let mut rename = self.tool("psql");
        rename.arg("-d").arg("postgres").arg("-v").arg("ON_ERROR_STOP=1").arg("-c").arg(format!("ALTER DATABASE {SPARE} RENAME TO mohan"));
        run_tool(rename, "Switching to the restored data")?;
        Ok(kept)
    }

    pub fn url(&self, db: &str) -> String {
        self.pg.settings().url(db)
    }

    pub async fn stop(&self) {
        let _ = self.pg.stop().await;
    }
}

