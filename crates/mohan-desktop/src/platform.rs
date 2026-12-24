//! The few things that differ between the desktop app and the web version (Hugging Face Space):
//! timers, small local storage, how requests reach the server, and saving a file for the user.
use std::time::Duration;

/// True in the web version (WebAssembly in a browser).
pub const WEB: bool = cfg!(target_arch = "wasm32");

pub async fn sleep(d: Duration) {
    #[cfg(not(target_arch = "wasm32"))]
    tokio::time::sleep(d).await;
    #[cfg(target_arch = "wasm32")]
    gloo_timers::future::sleep(d).await;
}

/// Where the MOHAN server is (desktop): MOHAN_API_URL or this computer. The web version has no server address —
/// MOHAN's server runs inside the page.
#[cfg(not(target_arch = "wasm32"))]
pub fn api_base() -> String {
    let raw = std::env::var("MOHAN_API_URL").unwrap_or_else(|_| "http://127.0.0.1:4310".into());
    raw.trim_end_matches('/').to_string()
}

// ---------------- small local storage (preferences, code-runner offline queue) ----------------
/// This person's MOHAN folder on this computer: preferences, and for the installed app the database, logs and
/// downloaded updates. macOS: ~/Library/Application Support/MOHAN · Windows: %LOCALAPPDATA%\MOHAN ·
/// Linux: ~/.local/share/MOHAN. MOHAN_DATA_DIR overrides it.
#[cfg(not(target_arch = "wasm32"))]
pub fn data_dir() -> std::path::PathBuf {
    use std::path::PathBuf;
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = || var("HOME").unwrap_or_else(|| PathBuf::from("."));
    let d = if let Some(d) = var("MOHAN_DATA_DIR") {
        d
    } else if cfg!(target_os = "macos") {
        home().join("Library").join("Application Support").join("MOHAN")
    } else if cfg!(windows) {
        var("LOCALAPPDATA").or_else(|| var("USERPROFILE").map(|p| p.join("AppData").join("Local"))).unwrap_or_else(|| PathBuf::from(".")).join("MOHAN")
    } else {
        var("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local").join("share")).join("MOHAN")
    };
    let _ = std::fs::create_dir_all(&d);
    d
}

#[cfg(target_arch = "wasm32")]
fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|w| w.local_storage().ok().flatten())
}

/// Read a stored text item (a file in the app's folder on desktop; browser storage on the web).
pub fn store_read(name: &str) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    return std::fs::read_to_string(data_dir().join(name)).ok();
    #[cfg(target_arch = "wasm32")]
    return local_storage().and_then(|s| s.get_item(&format!("mohan:{name}")).ok().flatten());
}

pub fn store_write(name: &str, text: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = std::fs::write(data_dir().join(name), text);
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(s) = local_storage() {
        let _ = s.set_item(&format!("mohan:{name}"), text);
    }
}

pub fn store_remove(name: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = std::fs::remove_file(data_dir().join(name));
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(s) = local_storage() {
        let _ = s.remove_item(&format!("mohan:{name}"));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn filter_name(file_name: &str) -> &'static str {
    match file_name.rsplit('.').next().unwrap_or("") {
        "radha" => "RADHA share file",
        "csv" => "CSV spreadsheet",
        "json" => "JSON file",
        _ => "File",
    }
}

/// Save a text file for the user. Desktop: a save dialog; Ok(None) if they cancel.
/// Web: the browser downloads it; Ok(Some("Downloads")).
pub async fn save_text_file(title: &str, file_name: &str, text: &str) -> Result<Option<String>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(h) = rfd::AsyncFileDialog::new().set_title(title).set_file_name(file_name).add_filter(filter_name(file_name), &[file_name.rsplit('.').next().unwrap_or("txt")]).save_file().await else {
            return Ok(None);
        };
        h.write(text.as_bytes()).await.map_err(|e| e.to_string())?;
        Ok(Some(h.path().display().to_string()))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = title;
        download(file_name, text).map_err(|e| format!("{e:?}"))?;
        Ok(Some(format!("Downloads/{file_name}")))
    }
}

#[cfg(target_arch = "wasm32")]
fn download(file_name: &str, text: &str) -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast;
    let parts = js_sys::Array::of1(&wasm_bindgen::JsValue::from_str(text));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type("application/octet-stream");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &opts)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let doc = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a")?.dyn_into()?;
    a.set_href(&url);
    a.set_download(file_name);
    a.click();
    web_sys::Url::revoke_object_url(&url)?;
    Ok(())
}

// ---------------- the installed app: its own server, and updates (nothing to do on the web) ----------------
/// What the opening screen says while the server is not answering yet.
pub fn starting_text() -> String {
    #[cfg(target_arch = "wasm32")]
    return "Preparing your hospital in this browser…".into();
    #[cfg(not(target_arch = "wasm32"))]
    {
        if !crate::server::managed() {
            return "Waiting for the MOHAN server to start…".into();
        }
        match crate::server::last_error() {
            Some(e) => format!("MOHAN could not start: {e}"),
            None if data_dir().join("postgres").join("data").is_dir() => "Starting…".into(),
            None => "Starting… the first start takes a minute and needs the internet once.".into(),
        }
    }
}

/// True in the installed app, which starts its own server (so "not connected yet" at start-up is expected).
pub fn own_server() -> bool {
    #[cfg(target_arch = "wasm32")]
    return false;
    #[cfg(not(target_arch = "wasm32"))]
    crate::server::managed()
}

/// Background update checks (installed app with automatic updates on).
pub async fn update_checks() {
    #[cfg(not(target_arch = "wasm32"))]
    crate::update::background().await;
}

/// The bar that asks about automatic updates and says when one is ready.
#[dioxus::prelude::component]
pub fn UpdateBar() -> dioxus::prelude::Element {
    use dioxus::prelude::*;
    #[cfg(not(target_arch = "wasm32"))]
    return rsx! { crate::update::UpdateBar {} };
    #[cfg(target_arch = "wasm32")]
    return rsx! {};
}

/// IT and audit › Updates.
#[dioxus::prelude::component]
pub fn UpdatesScreen() -> dioxus::prelude::Element {
    use dioxus::prelude::*;
    #[cfg(not(target_arch = "wasm32"))]
    return rsx! { crate::update::UpdatesScreen {} };
    #[cfg(target_arch = "wasm32")]
    return rsx! {};
}

/// Ask for a folder and give its full path (never on the web, where a page cannot reach folders).
pub async fn pick_folder(title: &str) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    return rfd::AsyncFileDialog::new().set_title(title).pick_folder().await.map(|f| f.path().display().to_string());
    #[cfg(target_arch = "wasm32")]
    {
        let _ = title;
        None
    }
}
