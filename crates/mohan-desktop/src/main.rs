//! MOHAN desktop client (Rust + Dioxus). The UI is native Rust rendered in a system web view; it talks
//! to the MOHAN API over HTTP and never touches the database.
mod admin;
mod api;
mod appointments;
mod app;
mod billing;
mod chart;
mod forms;
mod icons;
mod journey;
mod lists;
mod med1;
mod orders;
mod patients;
mod placement;
mod platform;
mod print;
mod radha;
mod screens;
mod smoke;
mod stock;
mod theatre;
mod wards;

#[cfg(target_arch = "wasm32")]
fn main() {
    dioxus::launch(app::App);
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use dioxus::desktop::{Config, LogicalSize, WindowBuilder};
    let window = WindowBuilder::new()
        .with_title("MOHAN")
        .with_inner_size(LogicalSize::new(1366.0, 768.0))
        .with_min_inner_size(LogicalSize::new(1024.0, 640.0));
    let cfg = Config::new()
        .with_window(window)
        .with_background_color((15, 23, 42, 255))
        .with_menu(None)
        .with_disable_context_menu(!cfg!(debug_assertions));
    dioxus::LaunchBuilder::desktop().with_cfg(cfg).launch(app::App);
}
