//! Notes on this computer only that a run ended badly, so the next launch can say so. Nothing is sent.
//! A "running" file exists while the app runs; a "crashed" file is left when the engine stops by itself.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager};

const RUNNING: &str = "running";
const CRASHED: &str = "engine-crashed";

#[derive(Default)]
pub struct CrashNotice {
    pending: AtomicBool,
}

fn data_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok()
}

/// Reads and clears what the last run left behind, then marks this one as running.
fn begin_in(dir: &Path) -> bool {
    let crashed = dir.join(CRASHED);
    let running = dir.join(RUNNING);
    let unexpected = crashed.exists() || running.exists();
    let _ = std::fs::remove_file(crashed);
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(running, b"");
    unexpected
}

pub fn begin(app: &AppHandle) {
    if let Some(dir) = data_dir(app) {
        app.state::<CrashNotice>().pending.store(begin_in(&dir), Ordering::Release);
    }
}

pub fn end_cleanly(app: &AppHandle) {
    if let Some(dir) = data_dir(app) {
        let _ = std::fs::remove_file(dir.join(RUNNING));
    }
}

pub fn record_engine_exit(app: &AppHandle) {
    if let Some(dir) = data_dir(app) {
        let _ = std::fs::write(dir.join(CRASHED), b"");
    }
}

/// Windows shutting down or signing out ends the app without the usual exit: that is not a crash.
#[cfg(windows)]
pub fn watch_session_end(window: &tauri::WebviewWindow) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_ENDSESSION;

    unsafe extern "system" fn on_message(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        data: usize,
    ) -> LRESULT {
        if message == WM_ENDSESSION && wparam != 0 {
            // `data` is the leaked AppHandle below, alive as long as the process.
            end_cleanly(unsafe { &*(data as *const AppHandle) });
        }
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    if let Ok(hwnd) = window.hwnd() {
        let app: &'static AppHandle = Box::leak(Box::new(window.app_handle().clone()));
        unsafe { SetWindowSubclass(hwnd.0 as HWND, Some(on_message), 1, app as *const AppHandle as usize) };
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    log_folder: String,
}

/// The notice for the last run, once.
#[tauri::command]
pub fn take_crash_notice(app: AppHandle) -> Option<Notice> {
    if !app.state::<CrashNotice>().pending.swap(false, Ordering::AcqRel) {
        return None;
    }
    let folder = data_dir(&app)?.join("logs");
    Some(Notice { log_folder: folder.display().to_string() })
}

#[tauri::command]
pub fn open_log_folder(app: AppHandle) -> Result<(), String> {
    let folder = data_dir(&app).ok_or("The log folder was not found.")?.join("logs");
    std::process::Command::new("explorer.exe")
        .arg(folder)
        .spawn()
        .map(|_| ())
        .map_err(|_| "The log folder could not be opened.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_follows_only_a_run_that_ended_badly() {
        let dir = std::env::temp_dir().join(format!("nuvio-crash-notice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!begin_in(&dir), "first launch");
        assert!(begin_in(&dir), "the marker was left behind");
        std::fs::remove_file(dir.join(RUNNING)).unwrap();
        assert!(!begin_in(&dir), "closed cleanly");
        std::fs::remove_file(dir.join(RUNNING)).unwrap();
        std::fs::write(dir.join(CRASHED), b"").unwrap();
        assert!(begin_in(&dir), "the engine stopped by itself");
        std::fs::remove_file(dir.join(RUNNING)).unwrap();
        assert!(!begin_in(&dir), "said only once");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
