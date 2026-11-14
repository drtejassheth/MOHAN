//! `mohan-api [serve|migrate|seed]` — default `serve`.
//! Environment: DATABASE_URL (real PostgreSQL; otherwise embedded dev server under MOHAN_PG_DIR or .data/postgres),
//! HOST (default 127.0.0.1), PORT (default 4310), MOHAN_SEED=1 to seed synthetic data into a real database.
use mohan_api::platform::outbox::OutboxRelay;
use mohan_api::{Db, build_app, migrate::migrate, modules::tasks::task_notifier, seed::seed_all};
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
    let relay = Arc::new(OutboxRelay::new(db.clone(), vec![task_notifier()]));
    let relay_task = relay.start(1000);
    let listener = tokio::net::TcpListener::bind((host, port)).await.map_err(|e| format!("cannot listen on {host}:{port}: {e}"))?;
    println!("[mohan-api] listening on http://{host}:{port}");
    axum::serve(listener, build_app(db.clone()))
        .with_graceful_shutdown(async {
            let ctrl_c = tokio::signal::ctrl_c();
            #[cfg(unix)]
            {
                let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
                tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
            }
            #[cfg(not(unix))]
            {
                let _ = ctrl_c.await;
            }
            println!("[mohan-api] shutting down…");
        })
        .await
        .map_err(|e| e.to_string())?;
    relay_task.abort();
    Ok(())
}
