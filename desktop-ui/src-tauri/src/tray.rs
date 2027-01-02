//! Closing the window to the system tray. The setting lives in the shell, not the engine, so closing
//! the window behaves the same when the engine has stopped.

use crate::supervisor::BridgeManager;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};

const TRAY_ID: &str = "nuvio";
const SETTING_FILE: &str = "close-to-tray";

#[derive(Default)]
pub struct TrayState {
    enabled: AtomicBool,
    quitting: AtomicBool,
}

impl TrayState {
    /// Whether closing the window should hide it: only with an icon to bring it back.
    pub fn hides(&self, app: &AppHandle) -> bool {
        self.enabled.load(Ordering::Acquire)
            && !self.quitting.load(Ordering::Acquire)
            && app.tray_by_id(TRAY_ID).is_some()
    }
}

fn setting_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|dir| dir.join(SETTING_FILE))
}

fn save(app: &AppHandle, enabled: bool) -> std::io::Result<()> {
    let path = setting_path(app).ok_or(std::io::ErrorKind::NotFound)?;
    if !enabled {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, b"on")
}

/// Adds or removes the icon. Returns whether the switch is on afterwards.
fn apply(app: &AppHandle, enabled: bool) -> bool {
    let on = enabled && (app.tray_by_id(TRAY_ID).is_some() || build_icon(app).is_ok());
    if !on {
        let _ = app.remove_tray_by_id(TRAY_ID);
    }
    app.state::<TrayState>().enabled.store(on, Ordering::Release);
    on
}

pub fn restore(app: &AppHandle) {
    if setting_path(app).is_some_and(|path| path.exists()) && !apply(app, true) {
        let _ = save(app, false);
    }
}

fn build_icon(app: &AppHandle) -> tauri::Result<()> {
    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or_else(|| tauri::Error::AssetNotFound("window icon".into()))?;
    let open = MenuItem::with_id(app, "open", "Open Nuvio", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Nuvio", true, None::<&str>)?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("Nuvio")
        .menu(&Menu::with_items(app, &[&open, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_window(app),
            "quit" => quit_app(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

pub fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Stops anything playing, then hides the window.
pub fn hide_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    // Trailers play in the page itself.
    let _ = window.eval("document.querySelectorAll('video,audio').forEach(media => media.pause())");
    let bridge = app.try_state::<Arc<BridgeManager>>().map(|state| state.inner().clone());
    tauri::async_runtime::spawn(async move {
        if let Some(bridge) = bridge {
            // With the engine gone there is nothing to pause; hide all the same.
            let _ = bridge.pause_playback().await;
        }
        let _ = window.hide();
    });
}

fn quit_app(app: &AppHandle) {
    app.state::<TrayState>().quitting.store(true, Ordering::Release);
    let app = app.clone();
    let bridge = app.try_state::<Arc<BridgeManager>>().map(|state| state.inner().clone());
    tauri::async_runtime::spawn(async move {
        if let Some(bridge) = bridge {
            bridge.mark_shutting_down();
            bridge.shutdown().await;
        }
        app.exit(0);
    });
}

#[tauri::command]
pub fn close_to_tray_get(state: tauri::State<'_, TrayState>) -> bool {
    state.enabled.load(Ordering::Acquire)
}

/// Answers with the state really reached: off when Windows refuses the icon.
#[tauri::command]
pub fn close_to_tray_set(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let on = apply(&app, enabled);
    save(&app, on).map_err(|_| "This setting could not be saved.".to_string())?;
    Ok(on)
}
