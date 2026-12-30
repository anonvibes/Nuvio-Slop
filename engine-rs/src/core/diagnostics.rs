//! Kotlin `DesktopDiagnostics`: small synchronous breadcrumbs in `<data folder>/logs/nuvio-player.log`.
//! Never pass URLs, headers or user data. `Core::new` sets the folder.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;

const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;
const MAX_DETAIL_LENGTH: usize = 64 * 1024;

static DIRECTORY: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_root_dir(root: &Path) {
    *DIRECTORY.lock() = Some(root.join("logs"));
}

pub fn log_directory() -> Option<PathBuf> {
    DIRECTORY.lock().clone()
}

pub fn log_file() -> Option<PathBuf> {
    log_directory().map(|d| d.join("nuvio-player.log"))
}

fn sanitize(value: &str, max_length: usize) -> String {
    value.chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).take(max_length).collect()
}

pub fn record(event: &str, details: &str) {
    let thread = std::thread::current();
    let details = sanitize(&super::log::redact(details), MAX_DETAIL_LENGTH);
    let mut line = format!(
        "{} | thread={} | {}",
        super::time::now_iso(),
        sanitize(thread.name().unwrap_or(""), 120),
        sanitize(event, 120)
    );
    if !details.is_empty() {
        line.push_str(" | ");
        line.push_str(&details);
    }
    line.push_str(if cfg!(windows) { "\r\n" } else { "\n" });

    // The lock is held over the write so lines do not interleave.
    let directory = DIRECTORY.lock();
    let Some(directory) = directory.as_ref() else { return };
    let _ = write_line(directory, &line);
}

fn write_line(directory: &Path, line: &str) -> std::io::Result<()> {
    fs::create_dir_all(directory)?;
    let file = directory.join("nuvio-player.log");
    if fs::metadata(&file).is_ok_and(|m| m.len() + line.len() as u64 > MAX_LOG_BYTES) {
        fs::rename(&file, directory.join("nuvio-player.previous.log"))?;
    }
    fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(line.as_bytes())
}

pub fn record_failure(event: &str, error: &dyn std::fmt::Display, details: &str) {
    let trace = format!("{error:#}");
    let joined: Vec<&str> = [details, trace.as_str()].into_iter().filter(|s| !s.trim().is_empty()).collect();
    record(event, &joined.join(" | "));
}
