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
#[cfg(not(target_arch = "wasm32"))]
fn data_dir() -> std::path::PathBuf {
    let base = std::env::var("HOME").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::PathBuf::from("."));
    let d = base.join("Library").join("Application Support").join("MOHAN");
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
