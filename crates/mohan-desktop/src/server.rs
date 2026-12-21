//! The installed app runs its own MOHAN server. The installer puts the server program (`mohan-server`) next to
//! the app; the app starts it, keeps it running, and the server stops by itself when the app closes (it is
//! started with MOHAN_STOP_WITH_PARENT=1 and watches the pipe this app holds open).
//!
//! A developer build has no `mohan-server` beside it, so nothing here runs: start `mohan-api` yourself.
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const PORT: u16 = 4310;
static CHILD: Mutex<Option<Child>> = Mutex::new(None);

fn sidecar() -> Option<PathBuf> {
    if std::env::var_os("MOHAN_API_URL").is_some() {
        return None; // pointed at a server somewhere else
    }
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join(format!("mohan-server{}", std::env::consts::EXE_SUFFIX));
    p.is_file().then_some(p)
}

/// True when this copy of the app looks after its own server (the installed app).
pub fn managed() -> bool {
    static M: OnceLock<bool> = OnceLock::new();
    *M.get_or_init(|| sidecar().is_some())
}

pub fn log_path() -> PathBuf {
    crate::platform::data_dir().join("logs").join("server.log")
}

fn port_open() -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], PORT).into(), Duration::from_millis(400)).is_ok()
}

fn spawn(path: &Path) -> std::io::Result<Child> {
    let data = crate::platform::data_dir();
    let log_file = log_path();
    if let Some(dir) = log_file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Keep the log small: past 2 MB the old one is set aside and a new one started.
    if std::fs::metadata(&log_file).map(|m| m.len() > 2 * 1024 * 1024).unwrap_or(false) {
        let _ = std::fs::rename(&log_file, log_file.with_file_name("server.old.log"));
    }
    let log = std::fs::OpenOptions::new().create(true).append(true).open(&log_file)?;
    let mut cmd = Command::new(path);
    cmd.current_dir(&data)
        .env("MOHAN_PG_DIR", data.join("postgres"))
        .env("MOHAN_STOP_WITH_PARENT", "1")
        .stdin(Stdio::piped()) // held open for as long as this app runs
        .stdout(log.try_clone()?)
        .stderr(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console window for the server or its database
    }
    cmd.spawn()
}

/// Start the server if this is the installed app, and start it again if it ever stops.
/// If something already answers on the port (another MOHAN window, a developer's server) that one is used.
pub fn start() {
    let Some(path) = sidecar() else { return };
    let _ = std::thread::Builder::new().name("mohan-server".into()).spawn(move || {
        let mut started: Option<Instant> = None;
        let mut quick_exits = 0u32;
        loop {
            let alive = CHILD.lock().map(|mut c| c.as_mut().is_some_and(|ch| matches!(ch.try_wait(), Ok(None)))).unwrap_or(false);
            if !alive && !port_open() {
                // A server that stops within 90 s of starting is failing; wait longer each time before retrying.
                if let Some(t) = started {
                    quick_exits = if t.elapsed() < Duration::from_secs(90) { quick_exits + 1 } else { 0 };
                    std::thread::sleep(Duration::from_secs((3u64 << quick_exits.min(4)).min(60)));
                }
                match spawn(&path) {
                    Ok(ch) => {
                        if let Ok(mut c) = CHILD.lock() {
                            *c = Some(ch);
                        }
                    }
                    Err(e) => eprintln!("[mohan] could not start the server ({}): {e}", path.display()),
                }
                started = Some(Instant::now());
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

/// Why the server last failed to start, from its log (for the opening screen).
pub fn last_error() -> Option<String> {
    let text = std::fs::read_to_string(log_path()).ok()?;
    let from = text.len().saturating_sub(6000);
    let from = (from..=text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(text.len());
    let tail = &text[from..];
    let after_start = tail.rsplit("[mohan-api] starting database").next()?;
    let line = after_start.lines().rev().find(|l| l.contains("[mohan-api] failed:"))?;
    Some(line.split("failed:").nth(1)?.trim().to_string())
}
