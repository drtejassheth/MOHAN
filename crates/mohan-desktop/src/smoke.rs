//! Scripted walk-through for verification (development only). Enabled when MOHAN_SMOKE_DIR is set:
//! signs in as MOHAN_SMOKE_USER (with MOHAN_SMOKE_PASSWORD, or password-free on a development server), runs MOHAN_SMOKE_STEPS and saves each requested page snapshot
//! (`{"snap":"name"}` → <dir>/name.html, a self-contained copy of the rendered page), then exits.
//! Steps: {"click":"text"} {"wait":ms} {"theme":"light"} {"eval":"js"} {"snap":"name"}.
use crate::app::Ctx;
#[cfg(not(target_arch = "wasm32"))]
use {crate::api, crate::app::refresh_me, dioxus::prelude::*, serde_json::Value};

pub fn enabled() -> bool {
    !crate::platform::WEB && std::env::var("MOHAN_SMOKE_DIR").is_ok()
}

/// The walk-through signs in itself (otherwise the app's normal start-up sign-in is exercised).
pub fn signs_in() -> bool {
    enabled() && std::env::var("MOHAN_SMOKE_USER").is_ok()
}

#[cfg(target_arch = "wasm32")]
pub async fn run(_ctx: Ctx) {}

#[cfg(not(target_arch = "wasm32"))]
pub async fn run(ctx: Ctx) {
    let dir = std::path::PathBuf::from(std::env::var("MOHAN_SMOKE_DIR").unwrap_or_default());
    let _ = std::fs::create_dir_all(&dir);
    let mut report = vec![];
    crate::platform::sleep(std::time::Duration::from_millis(1500)).await;
    if let Ok(u) = std::env::var("MOHAN_SMOKE_USER") {
        let fac = std::env::var("MOHAN_SMOKE_FACILITY").unwrap_or_else(|_| "FAC-01".into());
        // With a password: password sign-in. Without: the development server's password-free sign-in.
        let r = match std::env::var("MOHAN_SMOKE_PASSWORD") {
            Ok(p) => api::login(&u, &p, &fac).await,
            Err(_) => api::open_login(&u, &fac).await,
        };
        match r {
            Ok(_) => {
                refresh_me(ctx).await;
                report.push("login ok".to_string());
            }
            Err(e) => report.push(format!("login failed: {e}")),
        }
    }
    crate::platform::sleep(std::time::Duration::from_millis(1200)).await;
    let steps: Vec<Value> = std::env::var("MOHAN_SMOKE_STEPS").ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    for s in steps {
        if let Some(t) = s["click"].as_str() {
            let js = format!(
                r#"const t = {t}; const els = [...document.querySelectorAll('button, tr.clickable, [role=tab], summary')];
                   const el = els.find(b => b.textContent.trim().startsWith(t)) || els.find(b => b.textContent.includes(t));
                   if (el) el.click(); return !!el;"#,
                t = serde_json::to_string(t).unwrap()
            );
            let found: bool = document::eval(&js).join().await.unwrap_or(false);
            report.push(format!("click {t}: {found}"));
            crate::platform::sleep(std::time::Duration::from_millis(700)).await;
        }
        if let Some(t) = s["theme"].as_str() {
            let mut th = ctx.theme;
            th.set(t.to_string());
            crate::platform::sleep(std::time::Duration::from_millis(300)).await;
        }
        if let Some(js) = s["eval"].as_str() {
            let _ = document::eval(js).join::<Value>().await;
            crate::platform::sleep(std::time::Duration::from_millis(600)).await;
        }
        if let Some(ms) = s["wait"].as_u64() {
            crate::platform::sleep(std::time::Duration::from_millis(ms)).await;
        }
        if let Some(name) = s["snap"].as_str() {
            let html: String = document::eval(r#"return '<!doctype html><meta charset="utf-8">' + document.documentElement.outerHTML;"#).join().await.unwrap_or_default();
            let _ = std::fs::write(dir.join(format!("{name}.html")), html);
            report.push(format!("snap {name}"));
        }
    }
    let text: String = document::eval("return document.body.innerText.slice(0, 600);").join().await.unwrap_or_default();
    report.push(format!("text: {text}"));
    let _ = std::fs::write(dir.join("report.txt"), report.join("\n"));
    std::process::exit(0);
}
