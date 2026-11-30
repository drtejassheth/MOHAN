//! MOHAN desktop client (Rust + Dioxus). The UI is native Rust rendered in a system web view; it talks
//! to the MOHAN API over HTTP and never touches the database.
mod api;
mod app;
mod icons;
mod med1;
mod platform;
mod radha;
mod screens;
mod smoke;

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
