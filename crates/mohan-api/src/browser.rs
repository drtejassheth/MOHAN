//! MOHAN's server running inside the browser (static Hugging Face Space). The web app calls `handle()`
//! instead of sending HTTP; the same router, rules, audit and outbox run here against PGlite stored in this
//! browser. Each visitor therefore has a private hospital of their own, with nothing sent anywhere.
use crate::app::build_app_with;
use crate::db::{Db, RowExt, rollback_open_transaction};
use crate::migrate::migrate;
use crate::modules::tasks::task_notifier;
use crate::platform::outbox::OutboxRelay;
use crate::seed::seed_all;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use futures_util::lock::Mutex;
use std::cell::RefCell;
use std::sync::Arc;
use tower::ServiceExt;

/// Changes whenever anything the seed writes changes (accounts, roles, catalog, permissions, protocols).
static SEED_FINGERPRINT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    crate::crypto::sha256(&[
        include_str!("seed.rs"),
        include_str!("../../../taxonomy/catalog.json"),
        include_str!("../../mohan-core/src/permissions.rs"),
        include_str!("../../mohan-core/src/clinical/registry.rs"),
        include_str!("../../mohan-core/src/clinical/checklists.rs"),
    ]
    .concat())
});

/// One database connection → one request (or relay pass) at a time.
static LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static SERVER: RefCell<Option<(Router, Arc<OutboxRelay>)>> = const { RefCell::new(None) };
}

/// A response for the web app: status, headers and body text.
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// Open the database, apply migrations, seed the synthetic hospital and start the outbox relay — once.
async fn ensure_started() -> Result<(Router, Arc<OutboxRelay>), String> {
    if let Some(s) = SERVER.with(|s| s.borrow().clone()) {
        return Ok(s);
    }
    let t0 = web_time::Instant::now();
    let db = Db::open_browser("mohan").await?;
    let t1 = t0.elapsed().as_millis();
    let ran = migrate(&db, |_| {}).await?;
    let t2 = t0.elapsed().as_millis();
    // Seeding is idempotent but takes seconds in a browser: run it only when the seed data changed.
    db.batch("CREATE TABLE IF NOT EXISTS browser_meta (k text PRIMARY KEY, v text NOT NULL)").await.map_err(|e| e.message)?;
    let seeded = db.opt("SELECT v FROM browser_meta WHERE k = 'seed'", &[]).await.map_err(|e| e.message)?;
    if seeded.as_ref().map(|r| r.s("v")).as_deref() != Some(SEED_FINGERPRINT.as_str()) {
        seed_all(&db).await.map_err(|e| e.message)?;
        db.exec(
            "INSERT INTO browser_meta (k, v) VALUES ('seed', $1) ON CONFLICT (k) DO UPDATE SET v = EXCLUDED.v",
            &crate::p![SEED_FINGERPRINT.as_str()],
        )
        .await
        .map_err(|e| e.message)?;
    }
    tracing::info!("[browser] database ready: open {t1} ms, migrations {} ms ({} applied), seed {} ms", t2 - t1, ran.len(), t0.elapsed().as_millis() - t2);
    // Each browser holds its own synthetic hospital, so the development "no password" sign-in is safe here.
    let router = build_app_with(db.clone(), true);
    let relay = Arc::new(OutboxRelay::new(db, vec![task_notifier()]));
    SERVER.with(|s| *s.borrow_mut() = Some((router.clone(), relay.clone())));
    wasm_bindgen_futures::spawn_local(relay_loop(relay.clone()));
    Ok((router, relay))
}

async fn relay_loop(relay: Arc<OutboxRelay>) {
    loop {
        gloo_timers::future::sleep(std::time::Duration::from_secs(1)).await;
        let _g = LOCK.lock().await;
        if let Err(e) = relay.run_once().await {
            tracing::error!("[outbox] relay error: {}", e.message);
        }
        rollback_open_transaction().await;
    }
}

/// Handle one API request (method, path with query, headers, JSON body) exactly as the HTTP server would.
pub async fn handle(method: &str, path: &str, headers: &[(String, String)], body: Option<String>) -> Reply {
    let _g = LOCK.lock().await;
    let router = match ensure_started().await {
        Ok((r, _)) => r,
        Err(e) => {
            return Reply {
                status: 503,
                headers: vec![],
                body: serde_json::json!({ "error": { "code": "database_unavailable", "message": format!("Could not open the database in this browser: {e}") } })
                    .to_string(),
            };
        }
    };
    let mut req = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let req = match body {
        Some(b) => req.header("content-type", "application/json").body(Body::from(b)),
        None => req.body(Body::empty()),
    };
    let reply = match req {
        Ok(req) => match router.oneshot(req).await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let headers = resp.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
                let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1_048_576).await.unwrap_or_default();
                Reply { status, headers, body: String::from_utf8_lossy(&bytes).into_owned() }
            }
            Err(e) => match e {},
        },
        Err(e) => Reply { status: 400, headers: vec![], body: serde_json::json!({ "error": { "code": "bad_request", "message": e.to_string() } }).to_string() },
    };
    rollback_open_transaction().await;
    reply
}
