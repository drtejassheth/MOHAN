//! MOHAN desktop client (Rust + Dioxus). The UI is native Rust rendered in a system web view; it talks
//! to the MOHAN API over HTTP and never touches the database.
//!
//! The installed app also starts its own server (`server`) and keeps itself up to date (`update`).
//! `MOHAN --version` prints the version; `MOHAN --update` checks for and installs an update without the window.
// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod admin;
mod api;
mod appointments;
mod app;
mod billing;
mod chart;
mod forms;
mod hospital;
mod hr;
mod hr_pay;
mod hr_talent;
mod icons;
mod inpatient;
mod journey;
mod lists;
mod med1;
mod orders;
mod patients;
mod placement;
mod platform;
mod print;
mod radha;
mod registers;
mod rx;
mod screens;
#[cfg(not(target_arch = "wasm32"))]
mod server;
mod setup;
mod smoke;
mod stock;
mod theatre;
#[cfg(not(target_arch = "wasm32"))]
mod update;
mod wards;

#[cfg(target_arch = "wasm32")]
fn main() {
    dioxus::launch(app::App);
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use dioxus::desktop::{Config, LogicalSize, WindowBuilder};
    match std::env::args().nth(1).as_deref() {
        Some("--version") => {
            println!("MOHAN {}", update::VERSION);
            return;
        }
        Some("--update") => std::process::exit(update::run_cli()),
        _ => {}
    }
    // The installed app: finish or install a downloaded update, then start its own server.
    update::on_start();
    server::start();
    let window = WindowBuilder::new()
        .with_title("MOHAN")
        .with_inner_size(LogicalSize::new(1366.0, 768.0))
        .with_min_inner_size(LogicalSize::new(1024.0, 640.0));
    let cfg = Config::new()
        .with_window(window)
        .with_background_color((15, 23, 42, 255))
        .with_menu(None)
        .with_disable_context_menu(!cfg!(debug_assertions));
    // Window and taskbar icon (Windows, Linux); a Mac takes it from the app bundle.
    let cfg = match dioxus::desktop::tao::window::Icon::from_rgba(include_bytes!("../assets/icon-128.rgba").to_vec(), 128, 128) {
        Ok(icon) => cfg.with_icon(icon),
        Err(_) => cfg,
    };
    dioxus::LaunchBuilder::desktop().with_cfg(cfg).launch(app::App);
}
