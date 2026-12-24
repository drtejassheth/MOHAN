//! Updates for the installed app.
//!
//! New versions are published on the project's GitHub Releases page together with a small feed file
//! (`latest.json`) that names the installer for each system and its SHA-256. The app downloads the installer,
//! checks it against the feed, and installs it the next time MOHAN starts — or at once on "Restart". It never
//! restarts by itself while someone is working.
//!
//! Whether this happens automatically is the person's choice: the Windows installer asks, the Mac app asks the
//! first time it opens, and IT and audit › Updates changes it later. The choice is the one-word file
//! `auto-update` (`on` / `off`) in the MOHAN data folder.
//!
//! Nothing here runs in the web version. A developer build can check, but has nothing to replace.
use crate::med1::common::Info;
use crate::platform::{data_dir, store_read, store_write};
use dioxus::prelude::*;
use serde_json::{Value, json};
use std::path::PathBuf;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_PAGE: &str = "https://github.com/drtejassheth/MOHAN/releases/latest";
const FEED_BASE: &str = "https://github.com/drtejassheth/MOHAN/releases/latest/download";
const MAX_BYTES: u64 = 400 * 1024 * 1024;

#[derive(Clone, PartialEq, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    file: String,
    sha256: String,
    size: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading(String, u8),
    /// Downloaded and checked; installs on restart.
    Ready(String),
    Failed(String),
}

pub static STATE: GlobalSignal<State> = Signal::global(|| match staged() {
    Some(s) if newer(&s.version) => State::Ready(s.version),
    _ => State::Idle,
});

// ---------------- the choice ----------------
/// Some(true/false) once the person has chosen; None until then.
pub fn auto() -> Option<bool> {
    match store_read("auto-update")?.trim() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// The choice as the screens show it (the bar and the Updates page stay in step).
static AUTO: GlobalSignal<Option<bool>> = Signal::global(auto);

/// Record the choice. Called from the screens only.
pub fn set_auto(on: bool) {
    store_write("auto-update", if on { "on" } else { "off" });
    *AUTO.write() = Some(on);
}

// ---------------- versions and the feed ----------------
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v.trim().trim_start_matches('v').split('.');
    let mut part = || -> Option<u64> {
        let p = it.next()?;
        let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    };
    Some((part()?, part()?, part()?))
}

/// Is `v` a later version than this program?
fn newer(v: &str) -> bool {
    matches!((parse_version(v), parse_version(VERSION)), (Some(a), Some(b)) if a > b)
}

fn platform_key() -> Option<(&'static str, &'static str)> {
    if cfg!(target_os = "macos") {
        Some(("mac", ".zip"))
    } else if cfg!(windows) {
        Some(("windows", ".exe"))
    } else {
        None
    }
}

/// The installer for this system from a feed, if the feed is well-formed. File names are restricted to plain
/// characters so a feed can never point the download somewhere else.
fn release_from_feed(feed: &Value, key: &str, ext: &str) -> Result<Release, String> {
    let version = feed["version"].as_str().unwrap_or_default().trim().trim_start_matches('v').to_string();
    if parse_version(&version).is_none() {
        return Err("The update feed has no version".into());
    }
    let asset = &feed[key];
    let file = asset["file"].as_str().unwrap_or_default().to_string();
    let sha256 = asset["sha256"].as_str().unwrap_or_default().to_ascii_lowercase();
    let plain = !file.is_empty() && file.len() <= 120 && !file.starts_with('.') && file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !plain || !file.ends_with(ext) {
        return Err("The update feed has no installer for this system".into());
    }
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("The update feed has no checksum".into());
    }
    Ok(Release { version, notes: feed["notes"].as_str().unwrap_or_default().to_string(), file, sha256, size: asset["size"].as_u64().unwrap_or(0) })
}

/// Where the feed and installers are read from. MOHAN_UPDATE_URL can point at a mirror (https, or http on this
/// computer for testing).
fn base() -> Result<String, String> {
    match std::env::var("MOHAN_UPDATE_URL") {
        Ok(u) if !u.trim().is_empty() => {
            let u = u.trim().trim_end_matches('/').to_string();
            let local = u.starts_with("http://127.0.0.1") || u.starts_with("http://localhost");
            if u.starts_with("https://") || local { Ok(u) } else { Err("MOHAN_UPDATE_URL must be an https address".into()) }
        }
        _ => Ok(FEED_BASE.to_string()),
    }
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("MOHAN/{VERSION}"))
        .connect_timeout(std::time::Duration::from_secs(20))
        .read_timeout(std::time::Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())
}

/// The plain message for the screen. The cause goes to the error stream, where `MOHAN --update` shows it.
fn unreachable(e: reqwest::Error) -> String {
    eprintln!("update: {e:?}");
    "Could not reach the update server".to_string()
}

async fn fetch_release() -> Result<Option<Release>, String> {
    let Some((key, ext)) = platform_key() else { return Err("There is no installer for this system".into()) };
    let url = format!("{}/latest.json", base()?);
    let resp = client()?.get(&url).send().await.map_err(unreachable)?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None); // nothing published yet
    }
    if !resp.status().is_success() {
        return Err(format!("The update server answered {}", resp.status().as_u16()));
    }
    let feed: Value = resp.json().await.map_err(|_| "The update feed could not be read".to_string())?;
    let rel = release_from_feed(&feed, key, ext)?;
    Ok(newer(&rel.version).then_some(rel))
}

/// Look for a newer version. `quiet` (background checks) leaves no error on screen.
pub async fn check(quiet: bool) -> Option<Release> {
    *STATE.write() = State::Checking;
    match fetch_release().await {
        Ok(Some(rel)) => {
            // Already downloaded and checked? Then it is ready.
            let ready = staged().is_some_and(|s| s.version == rel.version && s.sha256 == rel.sha256 && updates_dir().join(&s.file).is_file());
            *STATE.write() = if ready { State::Ready(rel.version.clone()) } else { State::Available(rel.clone()) };
            (!ready).then_some(rel)
        }
        Ok(None) => {
            *STATE.write() = State::Current;
            None
        }
        Err(e) => {
            *STATE.write() = if quiet { State::Idle } else { State::Failed(e) };
            None
        }
    }
}

// ---------------- download ----------------
fn updates_dir() -> PathBuf {
    let d = data_dir().join("updates");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// `progress` is told each new percentage (the window shows it; the command line prints nothing).
async fn fetch_file(rel: &Release, mut progress: impl FnMut(u8)) -> Result<(), String> {
    use std::io::Write;
    let dir = updates_dir();
    let part = dir.join(format!("{}.part", rel.file));
    let url = format!("{}/{}", base()?, rel.file);
    let mut resp = client()?.get(&url).send().await.map_err(unreachable)?;
    if !resp.status().is_success() {
        return Err(format!("The download answered {}", resp.status().as_u16()));
    }
    let total = resp.content_length().unwrap_or(rel.size);
    if total > MAX_BYTES {
        return Err("The update is larger than expected".into());
    }
    let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let (mut got, mut shown) = (0u64, 0u8);
    while let Some(chunk) = resp.chunk().await.map_err(|_| "The download was interrupted".to_string())? {
        got += chunk.len() as u64;
        if got > MAX_BYTES {
            return Err("The update is larger than expected".into());
        }
        out.write_all(&chunk).map_err(|e| e.to_string())?;
        let pct = if total > 0 { (got * 100 / total).min(100) as u8 } else { 0 };
        if pct != shown {
            shown = pct;
            progress(pct);
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    drop(out);
    // The file must be exactly the one the feed describes.
    if sha256_file(&part)? != rel.sha256 {
        let _ = std::fs::remove_file(&part);
        return Err("The download did not match its checksum and was discarded".into());
    }
    std::fs::rename(&part, dir.join(&rel.file)).map_err(|e| e.to_string())?;
    store_write_updates("ready.json", &json!({ "version": rel.version, "file": rel.file, "sha256": rel.sha256, "attempts": 0 }).to_string());
    Ok(())
}

/// Download and check a release; afterwards it is ready to install.
pub async fn download(rel: Release, quiet: bool) -> bool {
    *STATE.write() = State::Downloading(rel.version.clone(), 0);
    // Older downloads are no longer needed.
    if let Ok(entries) = std::fs::read_dir(updates_dir()) {
        for e in entries.flatten() {
            let p = e.path();
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
    }
    let version = rel.version.clone();
    match fetch_file(&rel, |pct| *STATE.write() = State::Downloading(version.clone(), pct)).await {
        Ok(()) => {
            *STATE.write() = State::Ready(rel.version);
            true
        }
        Err(e) => {
            *STATE.write() = if quiet { State::Available(rel) } else { State::Failed(e) };
            false
        }
    }
}

// ---------------- a downloaded update ----------------
#[derive(Clone, Debug)]
struct Staged {
    version: String,
    file: String,
    sha256: String,
    attempts: u64,
}

fn store_write_updates(name: &str, text: &str) {
    let _ = std::fs::write(updates_dir().join(name), text);
}

fn staged() -> Option<Staged> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(data_dir().join("updates").join("ready.json")).ok()?).ok()?;
    Some(Staged {
        version: v["version"].as_str()?.to_string(),
        file: v["file"].as_str()?.to_string(),
        sha256: v["sha256"].as_str()?.to_string(),
        attempts: v["attempts"].as_u64().unwrap_or(0),
    })
}

/// A downloaded update that two automatic attempts could not install (it then waits for the person).
pub fn stuck() -> bool {
    staged().is_some_and(|s| newer(&s.version) && s.attempts >= 2)
}

/// The installed app's folder that an update replaces: `MOHAN.app` on a Mac, the install folder on Windows.
fn install_target() -> Result<PathBuf, String> {
    if !crate::server::managed() {
        return Err("Updates install only in the installed app".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(target_os = "macos") {
        let app = exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app")).ok_or("MOHAN is not running from its app")?.to_path_buf();
        let s = app.to_string_lossy();
        if s.starts_with("/Volumes/") || s.contains("/AppTranslocation/") {
            return Err("Move MOHAN to the Applications folder, then open it from there".into());
        }
        // The folder holding the app must accept changes (Applications does, for an administrator).
        let probe = app.with_file_name(".mohan-update-check");
        if std::fs::write(&probe, b"").is_err() {
            return Err("This account cannot change the folder MOHAN is in".into());
        }
        let _ = std::fs::remove_file(&probe);
        Ok(app)
    } else if cfg!(windows) {
        Ok(exe.parent().ok_or("no install folder")?.to_path_buf())
    } else {
        Err("There is no installer for this system".into())
    }
}

#[cfg(target_os = "macos")]
const APPLY_SH: &str = r#"#!/bin/sh
# Replaces MOHAN.app with a downloaded version once the running app has closed, then opens it again.
# $1 = process id of the running app, $2 = the new MOHAN.app, $3 = the installed MOHAN.app
PID="$1"; NEW="$2"; APP="$3"; OLD="$APP.previous"
i=0
while kill -0 "$PID" 2>/dev/null && [ "$i" -lt 150 ]; do sleep 0.2; i=$((i+1)); done
rm -rf "$OLD"
if mv "$APP" "$OLD"; then
  if /usr/bin/ditto "$NEW" "$APP"; then
    rm -rf "$OLD" "$NEW"
  else
    rm -rf "$APP"; mv "$OLD" "$APP"
  fi
fi
# A data folder or update address given to the old app (tests, managed set-ups) is passed on to the new one.
set --
[ -n "${MOHAN_DATA_DIR:-}" ] && set -- "$@" --env "MOHAN_DATA_DIR=$MOHAN_DATA_DIR"
[ -n "${MOHAN_UPDATE_URL:-}" ] && set -- "$@" --env "MOHAN_UPDATE_URL=$MOHAN_UPDATE_URL"
/usr/bin/open "$@" "$APP"
"#;

/// Install the downloaded update and start the new version. On success this does not return: the app closes
/// and a helper (a shell script on a Mac, the installer on Windows) finishes the job.
pub fn install_and_restart() -> Result<(), String> {
    let st = staged().ok_or("No update has been downloaded")?;
    let target = install_target()?;
    let file = updates_dir().join(&st.file);
    if sha256_file(&file)? != st.sha256 {
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_file(updates_dir().join("ready.json"));
        return Err("The downloaded update is damaged and was discarded".into());
    }
    store_write_updates("ready.json", &json!({ "version": st.version, "file": st.file, "sha256": st.sha256, "attempts": st.attempts + 1 }).to_string());
    hand_over(&file, &target)?;
    std::process::exit(0);
}

/// Mac: unpack the new MOHAN.app and leave a small script to swap it in once this app has closed.
#[cfg(target_os = "macos")]
fn hand_over(file: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let unpack = updates_dir().join("unpacked");
    let _ = std::fs::remove_dir_all(&unpack);
    let ok = Command::new("/usr/bin/ditto").arg("-x").arg("-k").arg(file).arg(&unpack).status().map(|s| s.success()).unwrap_or(false);
    let new_app = unpack.join("MOHAN.app");
    if !ok || !new_app.join("Contents").join("MacOS").join("MOHAN").is_file() {
        return Err("The downloaded update could not be opened".into());
    }
    let script = updates_dir().join("apply.sh");
    std::fs::write(&script, APPLY_SH).map_err(|e| e.to_string())?;
    Command::new("/bin/sh")
        .arg(&script)
        .arg(std::process::id().to_string())
        .arg(&new_app)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not start the update: {e}"))
}

/// Windows: run the downloaded installer silently into this copy's folder. `/UPDATE` makes it wait for MOHAN
/// to close and open it again afterwards. `/D=` must come last and unquoted.
#[cfg(windows)]
fn hand_over(file: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    Command::new(file)
        .arg("/S")
        .arg("/UPDATE")
        .raw_arg(format!("/D={}", target.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0000_0008 | 0x0000_0200) // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not start the installer: {e}"))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn hand_over(_file: &std::path::Path, _target: &std::path::Path) -> Result<(), String> {
    Err("There is no installer for this system".into())
}

/// Called before the window opens. Tidies up after a finished update, and — if the person chose automatic
/// updates — installs one that was downloaded earlier. Two failed attempts and it is left for the Updates page.
pub fn on_start() {
    if !crate::server::managed() {
        return;
    }
    let Some(st) = staged() else { return };
    if !newer(&st.version) {
        let _ = std::fs::remove_dir_all(data_dir().join("updates")); // this version (or a later one) is running
        return;
    }
    if auto() == Some(true) && st.attempts < 2 && install_target().is_ok() {
        if let Err(e) = install_and_restart() {
            eprintln!("[mohan] update not installed: {e}");
        }
    }
}

/// `MOHAN --update`: check, download and install in one go, without opening the window (for IT, and for the
/// installer tests). Exit code 0 = up to date; otherwise the app closes and the new version opens.
pub fn run_cli() -> i32 {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let found = rt.block_on(async {
        match fetch_release().await {
            Ok(Some(rel)) => {
                println!("MOHAN {VERSION}: version {} is available, downloading…", rel.version);
                fetch_file(&rel, |_| ()).await.map(|_| true)
            }
            Ok(None) => Ok(false),
            Err(e) => Err(e),
        }
    });
    match found {
        Ok(false) => {
            println!("MOHAN {VERSION} is up to date");
            0
        }
        Ok(true) => match install_and_restart() {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("update not installed: {e}");
                1
            }
        },
        Err(e) => {
            eprintln!("update check failed: {e}");
            1
        }
    }
}

/// Background checks for the installed app when automatic updates are on: shortly after start, then every six
/// hours. A found update is downloaded and left ready; it installs on the next start.
pub async fn background() {
    if !crate::server::managed() {
        return;
    }
    crate::platform::sleep(std::time::Duration::from_secs(45)).await;
    let mut last: Option<std::time::Instant> = None;
    loop {
        // Looked at once a minute, so switching automatic updates on takes effect straight away.
        let due = last.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(6 * 3600));
        let busy = matches!(*STATE.peek(), State::Ready(_) | State::Downloading(..) | State::Checking);
        if due && !busy && auto() == Some(true) {
            last = Some(std::time::Instant::now());
            if let Some(rel) = check(true).await {
                download(rel, true).await;
            }
        }
        crate::platform::sleep(std::time::Duration::from_secs(60)).await;
    }
}

fn open_in_browser(url: &str) {
    use std::process::Command;
    let _ = if cfg!(target_os = "macos") {
        Command::new("open").arg(url).spawn()
    } else if cfg!(windows) {
        Command::new("cmd").args(["/C", "start", "", url]).spawn()
    } else {
        Command::new("xdg-open").arg(url).spawn()
    };
}

// ---------------- screens ----------------
/// A thin bar under the top bar: asks once whether to update automatically, and says when an update is ready.
#[component]
pub fn UpdateBar() -> Element {
    let mut later = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    if !crate::server::managed() {
        return rsx! {};
    }
    let state = STATE.read().clone();
    rsx! {
        if AUTO.read().is_none() {
            div { class: "update-bar", role: "note",
                strong { "Updates" }
                span { "Install new versions automatically?" }
                button { class: "btn btn-primary btn-sm", onclick: move |_| set_auto(true), "Yes" }
                button { class: "btn btn-sm", onclick: move |_| set_auto(false), "No" }
            }
        } else if let State::Ready(v) = state {
            if !later() {
                div { class: "update-bar", role: "note",
                    strong { "Update ready" }
                    span { title: "Installs when MOHAN next starts, or now on Restart", "Version {v}" }
                    button { class: "btn btn-primary btn-sm", onclick: move |_| { if let Err(e) = install_and_restart() { error.set(Some(e)); } }, "Restart" }
                    button { class: "btn btn-sm", onclick: move |_| later.set(true), "Later" }
                    if let Some(e) = error() { span { class: "update-error", "{e}" } }
                }
            }
        }
    }
}

/// IT and audit › Updates.
#[component]
pub fn UpdatesScreen() -> Element {
    let auto_on = AUTO.read().unwrap_or(false);
    let mut error = use_signal(|| None::<String>);
    let state = STATE.read().clone();
    let installed = crate::server::managed();
    let busy = matches!(state, State::Checking | State::Downloading(..));
    let (badge, text) = match &state {
        State::Idle => ("badge badge-muted", "Not checked".to_string()),
        State::Checking => ("badge badge-muted", "Checking…".to_string()),
        State::Current => ("badge badge-ok", "Up to date".to_string()),
        State::Available(r) => ("badge badge-warn", format!("Version {} available", r.version)),
        State::Downloading(v, pct) => ("badge badge-warn", format!("Downloading {v} · {pct}%")),
        State::Ready(v) => ("badge badge-ok", format!("Version {v} ready")),
        State::Failed(_) => ("badge badge-bad", "Check failed".to_string()),
    };
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "MOHAN {VERSION} " Info { text: "New versions come from the project's GitHub Releases page. Each download is checked against its published checksum before it is installed.".to_string() } }
                span { class: "{badge}", "{text}" }
            }
            div { class: "inline-form",
                button { class: "btn btn-sm", disabled: busy, onclick: move |_| { error.set(None); spawn(async move { check(false).await; }); }, "Check now" }
                if let State::Available(rel) = state.clone() {
                    if installed {
                        button { class: "btn btn-primary btn-sm", onclick: move |_| { let rel = rel.clone(); spawn(async move { download(rel, false).await; }); }, "Download" }
                    }
                }
                if matches!(state, State::Ready(_)) {
                    button { class: "btn btn-primary btn-sm", title: "Closes MOHAN, installs the new version and opens it again",
                        onclick: move |_| { if let Err(e) = install_and_restart() { error.set(Some(e)); } }, "Restart" }
                }
                button { class: "link small", onclick: move |_| open_in_browser(RELEASES_PAGE), "Download page" }
            }
            if let State::Available(rel) = &state {
                if !rel.notes.is_empty() { p { class: "muted update-notes", {rel.notes.clone()} } }
            }
            if let State::Failed(e) = &state { p { class: "alert alert-error", role: "alert", "{e}" } }
            if let Some(e) = error() { p { class: "alert alert-error", role: "alert", "{e}" } }
            if stuck() { p { class: "alert alert-info", "This update did not install by itself. Press Restart to try again, or get the installer from the download page." } }
            if !installed { p { class: "muted small", "Developer copy — it can check, but only the installed app updates itself." } }
        }
        if installed {
            div { class: "card",
                h3 { "Automatic " Info { text: "On: MOHAN downloads a new version in the background and installs it the next time it starts. It never restarts while you are working. Off: nothing is downloaded until you press Check now.".to_string() } }
                label { class: "check",
                    input { r#type: "checkbox", checked: auto_on, onchange: move |e| set_auto(e.checked()) }
                    " Update automatically"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.10.0-beta"), Some((0, 10, 0)));
        assert_eq!(parse_version("1.2"), None);
        assert!(parse_version("0.10.0") > parse_version("0.9.9"));
        assert!(newer("999.0.0"));
        assert!(!newer(VERSION));
        assert!(!newer("0.0.1"));
        assert!(!newer("not a version"));
    }

    #[test]
    fn feed_is_checked_before_use() {
        let sha = "a".repeat(64);
        let feed = json!({ "version": "v9.1.0", "notes": "n", "mac": { "file": "MOHAN-9.1.0-mac.zip", "sha256": sha.to_uppercase(), "size": 5 } });
        let r = release_from_feed(&feed, "mac", ".zip").unwrap();
        assert_eq!((r.version.as_str(), r.file.as_str(), r.sha256.as_str(), r.size), ("9.1.0", "MOHAN-9.1.0-mac.zip", sha.as_str(), 5));
        // No installer for the other system.
        assert!(release_from_feed(&feed, "windows", ".exe").is_err());
        // A file name may not carry a path, an address or the wrong kind of file.
        for bad in ["../evil.zip", "https://example.com/x.zip", "a/b.zip", "..zip", "setup.exe", ""] {
            let f = json!({ "version": "9.1.0", "mac": { "file": bad, "sha256": sha } });
            assert!(release_from_feed(&f, "mac", ".zip").is_err(), "{bad}");
        }
        // The checksum must be a full SHA-256.
        let f = json!({ "version": "9.1.0", "mac": { "file": "x.zip", "sha256": "abc" } });
        assert!(release_from_feed(&f, "mac", ".zip").is_err());
        let f = json!({ "version": "soon", "mac": { "file": "x.zip", "sha256": sha } });
        assert!(release_from_feed(&f, "mac", ".zip").is_err());
    }

    #[test]
    fn checksum_of_a_file() {
        let p = std::env::temp_dir().join(format!("mohan-sha-test-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(&p);
    }
}
