//! Backups of the hospital's data, for a copy of MOHAN that runs its own database (the installed app).
//! A backup is one file made with PostgreSQL's own tool. One is made every day by itself (the last 14 are kept)
//! and one whenever the administrator asks. Putting a backup back happens when the app next starts, and the data
//! from before is itself backed up first.
//!
//! A hospital whose database is a PostgreSQL server of its own backs that server up with its own tools.
use crate::app::{AppState, Body_, Cx, St, created, ok, take};
use crate::error::{ApiError, ApiResult};
use crate::platform::audit::{Audit, audit_standalone};
use crate::platform::authz::{require_permission, res};
use crate::platform::context::Ctx;
use axum::extract::{Extension, State};
use axum::response::Response;
use axum::{Router, routing::get, routing::post};
use serde::Deserialize;
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/admin/backups", get(list).post(make))
        .route("/v1/admin/backups/restore", post(restore))
        .route("/v1/admin/backups/folder", post(set_folder))
}

/// A setting kept for the whole installation (text).
async fn setting(db: &crate::db::Db, key: &str) -> Option<String> {
    use crate::db::RowExt;
    db.opt("SELECT value #>> '{}' AS v FROM system_setting WHERE key = $1", &crate::p![key]).await.ok().flatten().and_then(|r| r.os("v")).filter(|v| !v.is_empty())
}

async fn set_setting(db: &crate::db::Db, key: &str, value: &str) {
    let _ = db
        .exec(
            "INSERT INTO system_setting (key, value) VALUES ($1, to_jsonb($2::text)) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
            &crate::p![key, value],
        )
        .await;
}

/// Copies a finished backup to the second folder the hospital chose (a USB drive, another disk, a synced
/// folder), so that a broken computer does not take the backups with it. The result is kept to show on screen.
#[cfg(not(target_arch = "wasm32"))]
async fn copy_out(db: &crate::db::Db, pg: &crate::db::EmbeddedPg, name: &str) {
    let Some(folder) = setting(db, "backup_copy_dir").await else { return };
    let Some(from) = pg.backup_dir().map(|d| d.join(name)) else { return };
    let (to_dir, file) = (std::path::PathBuf::from(&folder), name.to_string());
    let done = tokio::task::spawn_blocking(move || -> Result<(), String> {
        if !to_dir.is_dir() {
            return Err("the folder is not there (is the drive connected?)".into());
        }
        std::fs::copy(&from, to_dir.join(&file)).map_err(|e| e.to_string())?;
        // Keep the same number of daily copies there as here.
        let mut autos: Vec<String> = std::fs::read_dir(&to_dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("auto-") && n.ends_with(".dump")).collect();
        autos.sort_by(|a, b| b.cmp(a));
        for old in autos.into_iter().skip(crate::db::AUTO_BACKUPS_KEPT) {
            let _ = std::fs::remove_file(to_dir.join(old));
        }
        Ok(())
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let when = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let line = match done {
        Ok(()) => format!("ok|{when}|{name}"),
        Err(e) => format!("failed|{when}|{name}: {e}"),
    };
    set_setting(db, "backup_copy_result", &line).await;
}

/// Backups hold every hospital in this database, so once a real hospital exists only its own administrator
/// (never a demonstration account) may make or restore them.
async fn allowed(st: &AppState, ctx: &Ctx) -> ApiResult<()> {
    require_permission(&st.db, ctx, "Adm3a:hospital.manage", res("backup")).await?;
    let real = st.db.opt("SELECT 1 AS x FROM organization WHERE NOT is_demo LIMIT 1", &[]).await?.is_some();
    if real && crate::modules::hospital::is_demo(&st.db, ctx).await? {
        return Err(ApiError::forbidden("Sign in to your own hospital to manage backups"));
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
async fn list(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    allowed(&st, &ctx).await?;
    let Some(pg) = st.db.embedded() else {
        return Ok(ok(json!({ "available": false, "backups": [], "why": "This hospital's data is on its own PostgreSQL server; back that server up with its own tools." })));
    };
    let (pending, last) = pg.restore_state();
    Ok(ok(json!({
        "available": true,
        "folder": pg.backup_dir().map(|d| d.display().to_string()),
        "backups": pg.backups(),
        "kept": crate::db::AUTO_BACKUPS_KEPT,
        "restorePending": pending,
        "lastRestore": last,
        "copyFolder": setting(&st.db, "backup_copy_dir").await,
        "lastCopy": setting(&st.db, "backup_copy_result").await,
    })))
}

#[cfg(not(target_arch = "wasm32"))]
async fn make(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    allowed(&st, &ctx).await?;
    let pg = st.db.embedded().ok_or_else(|| ApiError::conflict("not_available", "Backups are made on the database server for this hospital"))?;
    let pg2 = pg.clone();
    let name = tokio::task::spawn_blocking(move || pg2.backup("manual")).await.map_err(|e| ApiError::internal(e.to_string()))?.map_err(|e| ApiError::new(500, "backup_failed", e))?;
    copy_out(&st.db, &pg, &name).await;
    audit_standalone(&st.db, &Audit::new("admin.backup", "success").by(&ctx).details(json!({ "file": name }))).await?;
    Ok(created(json!({ "name": name })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RestoreIn {
    /// The backup to put back at the next start; null withdraws the request.
    name: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
async fn restore(State(st): St, Extension(ctx): Cx, body: Result<Body_<RestoreIn>, ApiError>) -> ApiResult<Response> {
    allowed(&st, &ctx).await?;
    let b = take(body, "Invalid request")?;
    let pg = st.db.embedded().ok_or_else(|| ApiError::conflict("not_available", "Backups are restored on the database server for this hospital"))?;
    pg.ask_restore(b.name.as_deref()).map_err(|e| ApiError::bad_request(e))?;
    audit_standalone(&st.db, &Audit::new(if b.name.is_some() { "admin.restore_asked" } else { "admin.restore_withdrawn" }, "success").by(&ctx).details(json!({ "file": b.name }))).await?;
    Ok(ok(json!({ "restorePending": b.name })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FolderIn {
    /// A folder on the computer that runs MOHAN's database; null stops the copies.
    path: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
async fn set_folder(State(st): St, Extension(ctx): Cx, body: Result<Body_<FolderIn>, ApiError>) -> ApiResult<Response> {
    allowed(&st, &ctx).await?;
    let b = take(body, "Invalid request")?;
    let path = b.path.as_deref().map(str::trim).filter(|p| !p.is_empty()).map(String::from);
    if let Some(p) = &path {
        let dir = std::path::Path::new(p);
        if p.chars().count() > 500 || !dir.is_absolute() || !dir.is_dir() {
            return Err(ApiError::bad_request("Give the full path of a folder that exists on the computer that runs MOHAN"));
        }
        if st.db.embedded().and_then(|pg| pg.backup_dir()).is_some_and(|own| dir.starts_with(&own) || own.starts_with(dir)) {
            return Err(ApiError::bad_request("Choose a folder on another drive, not MOHAN's own backups folder"));
        }
    }
    set_setting(&st.db, "backup_copy_dir", path.as_deref().unwrap_or("")).await;
    set_setting(&st.db, "backup_copy_result", "").await;
    audit_standalone(&st.db, &Audit::new("admin.backup_folder", "success").by(&ctx).details(json!({ "folder": path }))).await?;
    Ok(ok(json!({ "copyFolder": path })))
}

/// Once a day, while a real hospital exists, make a backup. Runs for the life of the server.
#[cfg(not(target_arch = "wasm32"))]
pub async fn daily(db: crate::db::Db) {
    let Some(pg) = db.embedded() else { return };
    loop {
        let real = db.opt("SELECT 1 AS x FROM organization WHERE NOT is_demo LIMIT 1", &[]).await.ok().flatten().is_some();
        let newest = pg.backups().into_iter().filter(|b| b.automatic).map(|b| b.made_at).max();
        let due = newest.and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok()).is_none_or(|t| chrono::Utc::now().signed_duration_since(t) > chrono::Duration::hours(23));
        if real && due {
            let pg2 = pg.clone();
            match tokio::task::spawn_blocking(move || pg2.backup("auto")).await {
                Ok(Ok(name)) => {
                    println!("[mohan-api] daily backup made: {name}");
                    copy_out(&db, &pg, &name).await;
                }
                Ok(Err(e)) => eprintln!("[mohan-api] daily backup failed: {e}"),
                Err(e) => eprintln!("[mohan-api] daily backup failed: {e}"),
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(1800)).await;
    }
}

// In the browser copy the data lives in the browser's own storage: there is nothing to back up to a file.
#[cfg(target_arch = "wasm32")]
async fn list(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    allowed(&st, &ctx).await?;
    Ok(ok(json!({ "available": false, "backups": [], "why": "This copy runs in the browser for demonstration; install MOHAN on a computer to keep and back up real data." })))
}
#[cfg(target_arch = "wasm32")]
async fn make(State(st): St, Extension(ctx): Cx) -> ApiResult<Response> {
    allowed(&st, &ctx).await?;
    let _ = created(json!({}));
    Err(ApiError::conflict("not_available", "Backups are not available in the browser copy"))
}
#[cfg(target_arch = "wasm32")]
async fn set_folder(State(st): St, Extension(ctx): Cx, body: Result<Body_<FolderIn>, ApiError>) -> ApiResult<Response> {
    allowed(&st, &ctx).await?;
    let _ = (take(body, "Invalid request")?.path, setting(&st.db, "x").await, set_setting);
    Err(ApiError::conflict("not_available", "Backups are not available in the browser copy"))
}
#[cfg(target_arch = "wasm32")]
async fn restore(State(st): St, Extension(ctx): Cx, body: Result<Body_<RestoreIn>, ApiError>) -> ApiResult<Response> {
    allowed(&st, &ctx).await?;
    let _ = take(body, "Invalid request")?.name;
    let _ = audit_standalone;
    let _ = Audit::new;
    Err(ApiError::conflict("not_available", "Backups are not available in the browser copy"))
}
