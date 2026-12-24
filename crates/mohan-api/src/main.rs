//! `mohan-api [serve|migrate|seed]` — default `serve`.
//! Environment: DATABASE_URL (real PostgreSQL; otherwise embedded dev server under MOHAN_PG_DIR or .data/postgres),
//! HOST (default 127.0.0.1), PORT (default 4310), MOHAN_SEED=1 to seed synthetic data into a real database,
//! MOHAN_OPEN_ACCESS=1/0 to force password-free development sign-in on/off (default: on only for the
//! embedded development database on a loopback address), MOHAN_STOP_WITH_PARENT=1 to shut down cleanly when the
//! program that started it (the installed desktop app) closes.
use mohan_api::platform::outbox::OutboxRelay;
use mohan_api::{Db, build_app_with, migrate::migrate, modules::tasks::task_notifier, seed::seed_all};
use std::sync::Arc;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_target(false)
        .init();
    if let Err(e) = run().await {
        eprintln!("[mohan-api] failed: {e}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let cmd = std::env::args().nth(1).unwrap_or_else(|| "serve".into());
    if !["serve", "migrate", "seed"].contains(&cmd.as_str()) {
        return Err("usage: mohan-api [serve|migrate|seed]".into());
    }
    let port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(4310);
    // Default to loopback. Binding to the hospital LAN requires TLS termination in front of the API (see docs).
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());

    println!("[mohan-api] starting database…");
    let db = Db::open_from_env().await?;
    println!(
        "[mohan-api] database: {}{}",
        db.kind,
        if db.kind == "embedded" { " (DEVELOPMENT ONLY — embedded PostgreSQL)" } else { "" }
    );
    let result = serve(&db, &cmd, &host, port).await;
    db.shutdown().await;
    result
}

async fn serve(db: &Db, cmd: &str, host: &str, port: u16) -> Result<(), String> {
    migrate(db, |m| println!("[mohan-api] migration {m}")).await?;
    if cmd == "migrate" {
        return Ok(());
    }
    if cmd == "seed" || db.kind == "embedded" || std::env::var("MOHAN_SEED").as_deref() == Ok("1") {
        seed_all(db).await.map_err(|e| e.message)?;
        println!("[mohan-api] synthetic seed data ensured");
    }
    if cmd == "seed" {
        return Ok(());
    }
    tokio::spawn(mohan_api::modules::backup::daily(db.clone()));
    let relay = Arc::new(OutboxRelay::new(db.clone(), vec![task_notifier()]));
    let relay_task = relay.start(1000);
    let open_access = open_access_allowed(db.kind, host)?;
    if open_access {
        println!("[mohan-api] PASSWORD-FREE SIGN-IN ENABLED (development only, this computer only)");
    }
    let listener = tokio::net::TcpListener::bind((host, port)).await.map_err(|e| format!("cannot listen on {host}:{port}: {e}"))?;
    println!("[mohan-api] listening on http://{host}:{port}");
    axum::serve(listener, build_app_with(db.clone(), open_access))
        .with_graceful_shutdown(async {
            let ctrl_c = tokio::signal::ctrl_c();
            let parent = parent_closed();
            #[cfg(unix)]
            {
                let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
                tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {}, _ = parent => {} }
            }
            #[cfg(not(unix))]
            {
                tokio::select! { _ = ctrl_c => {}, _ = parent => {} }
            }
            println!("[mohan-api] shutting down…");
        })
        .await
        .map_err(|e| e.to_string())?;
    relay_task.abort();
    Ok(())
}

/// The installed desktop app starts this server with MOHAN_STOP_WITH_PARENT=1 and keeps the server's standard
/// input open. When the app closes — or crashes — the input ends, and the server stops its database and exits.
/// Without the variable this never completes.
async fn parent_closed() {
    if std::env::var("MOHAN_STOP_WITH_PARENT").as_deref() != Ok("1") {
        return std::future::pending().await;
    }
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = [0u8; 64];
        let mut input = std::io::stdin();
        while matches!(input.read(&mut buf), Ok(n) if n > 0) {}
        let _ = tx.send(());
    });
    let _ = rx.await;
    println!("[mohan-api] the app that started this server has closed");
}

/// Password-free sign-in is for building the app on one computer: it is on by default only for the
/// embedded development database, and it can never be combined with a non-loopback address.
fn open_access_allowed(db_kind: &str, host: &str) -> Result<bool, String> {
    let wanted = match std::env::var("MOHAN_OPEN_ACCESS").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => db_kind == "embedded",
    };
    let loopback = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback());
    if wanted && !loopback {
        if std::env::var("MOHAN_OPEN_ACCESS").as_deref() == Ok("1") {
            return Err(format!("MOHAN_OPEN_ACCESS=1 is refused on {host}: password-free sign-in is only allowed on this computer (127.0.0.1)"));
        }
        println!("[mohan-api] password-free sign-in disabled: listening on {host}, not this computer only");
        return Ok(false);
    }
    Ok(wanted)
}
