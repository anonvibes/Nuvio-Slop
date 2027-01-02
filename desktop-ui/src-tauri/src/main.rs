#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_icon;
mod artwork;
mod crash_notice;
mod supervisor;
mod tray;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};
use supervisor::{BridgeManager, StatusEvent};
use tauri::{Manager, WindowEvent};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct BridgeRequest {
    id: String,
    method: String,
    params: Map<String, Value>,
    epoch: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BridgeResponse {
    id: String,
    epoch: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<BridgeError>,
}

#[derive(Debug, Serialize)]
struct BridgeError {
    code: String,
    message: String,
}

// The contract is the only list of methods. An unreadable one refuses everything.
fn allowed_methods() -> &'static HashSet<String> {
    static METHODS: OnceLock<HashSet<String>> = OnceLock::new();
    METHODS.get_or_init(|| {
        serde_json::from_str::<Value>(include_str!(
            "../../../contract/schema.json"
        ))
        .ok()
        .and_then(|mut schema| {
            schema
                .pointer_mut("/$defs/Request/properties/method/enum")
                .map(Value::take)
        })
        .and_then(|methods| serde_json::from_value(methods).ok())
        .unwrap_or_default()
    })
}

const MAX_SAFE_EPOCH: u64 = 9_007_199_254_740_991;

fn request_is_well_formed(request: &BridgeRequest) -> bool {
    !request.id.is_empty()
        && request.id.len() <= 128
        && request.epoch.map_or(true, |epoch| epoch <= MAX_SAFE_EPOCH)
}

fn request_is_allowed(request: &BridgeRequest) -> bool {
    request_is_well_formed(request) && allowed_methods().contains(request.method.as_str())
}

fn request_epoch(request: &BridgeRequest) -> u64 {
    request
        .epoch
        .filter(|epoch| *epoch <= MAX_SAFE_EPOCH)
        .unwrap_or_default()
}

#[tauri::command]
async fn bridge_request(
    window: tauri::WebviewWindow,
    mut request: BridgeRequest,
    state: tauri::State<'_, Arc<BridgeManager>>,
) -> Result<BridgeResponse, String> {
    if !request_is_allowed(&request) {
        let well_formed = request_is_well_formed(&request);
        let response_epoch = request_epoch(&request);
        return Ok(BridgeResponse {
            id: request.id,
            epoch: response_epoch,
            result: None,
            error: Some(BridgeError {
                code: if well_formed {
                    "METHOD_NOT_ALLOWED"
                } else {
                    "INVALID_REQUEST"
                }
                .into(),
                message: if well_formed {
                    "The requested bridge method is not available."
                } else {
                    "The bridge request is invalid."
                }
                .into(),
            }),
        });
    }

    // The native player creates its video and controls surfaces as child HWNDs.
    // Give the engine's playback bridge the owning Tauri window so it can embed
    // those surfaces in the app instead of opening a second player window.
    if matches!(
        request.method.as_str(),
        "playback.start" | "cloud.play" | "downloads.play"
    ) {
        let hwnd = window.hwnd().map_err(|error| error.to_string())?;
        request.params.insert(
            "tauriHostWindow".into(),
            serde_json::json!(hwnd.0 as usize as u64),
        );
        request.params.insert(
            "tauriHostFullscreen".into(),
            Value::Bool(window.is_fullscreen().map_err(|error| error.to_string())?),
        );
    }

    match state.request(&request).await {
        Ok((epoch, result)) => Ok(BridgeResponse {
            id: request.id,
            epoch,
            result: Some(result),
            error: None,
        }),
        Err(error) => Ok(BridgeResponse {
            id: request.id,
            epoch: error.epoch.unwrap_or(request.epoch.unwrap_or_default()),
            result: None,
            error: Some(BridgeError {
                code: error.code,
                message: error.message,
            }),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{allowed_methods, request_is_allowed, BridgeRequest};
    use serde_json::json;

    #[test]
    fn bridge_method_allowlist_matches_the_v1_contract() {
        for method in [
            "session.snapshot",
            "playback.start",
            "app.visibility",
            "app.shutdown",
        ] {
            assert!(allowed_methods().contains(method));
        }
        for method in ["system.exec", "bridge.token", "session.deleteEverything"] {
            assert!(!allowed_methods().contains(method));
        }
    }

    #[test]
    fn request_schema_rejects_invalid_identifier_types_and_unknown_methods() {
        let valid = json!({"id":"request-1","method":"session.snapshot","params":{}});
        assert!(request_is_allowed(
            &serde_json::from_value::<BridgeRequest>(valid).unwrap()
        ));
        let non_string_id = json!({"id":7,"method":"session.snapshot","params":{}});
        assert!(serde_json::from_value::<BridgeRequest>(non_string_id).is_err());
        let unknown_method = json!({"id":"request-1","method":"system.exec","params":{}});
        let parsed = serde_json::from_value::<BridgeRequest>(unknown_method).unwrap();
        assert!(!request_is_allowed(&parsed));
        let unknown_field =
            json!({"id":"request-1","method":"session.snapshot","params":{},"token":"secret"});
        assert!(serde_json::from_value::<BridgeRequest>(unknown_field).is_err());
    }
}

#[tauri::command]
async fn bridge_status(
    state: tauri::State<'_, Arc<BridgeManager>>,
) -> Result<StatusEvent, String> {
    let (status, message) = state.status().await;
    Ok(StatusEvent { status, message })
}

#[tauri::command]
fn bridge_report_diagnostic(state: tauri::State<'_, Arc<BridgeManager>>, message: String) {
    let bounded: String = message.chars().take(2_000).collect();
    state.report_ui_diagnostic(&bounded);
}

#[tauri::command]
async fn bridge_restart(state: tauri::State<'_, Arc<BridgeManager>>) -> Result<(), String> {
    match state.restart().await {
        Ok(()) => Ok(()),
        Err(error) => {
            state.mark_start_failure(&error).await;
            Err(error)
        }
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_window(app);
        }))
        // Remember the window's size, position and maximized state between launches, like the
        // Kotlin app's DesktopWindowModeStorage. Fullscreen stays with the app's own fullscreen
        // control, and visibility with the startup code below.
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::SIZE
                        | tauri_plugin_window_state::StateFlags::POSITION
                        | tauri_plugin_window_state::StateFlags::MAXIMIZED,
                )
                .build(),
        )
        .manage(tray::TrayState::default())
        .manage(crash_notice::CrashNotice::default())
        .setup(|app| {
            crash_notice::begin(app.handle());
            tray::restore(app.handle());
            // The main window starts hidden so the saved geometry is applied before it appears.
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                #[cfg(windows)]
                crash_notice::watch_session_end(&window);
            }
            let bridge = Arc::new(BridgeManager::new(app.handle().clone())?);
            app.manage(bridge.clone());
            let startup = bridge.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = startup.start().await {
                    startup.mark_start_failure(&error.to_string()).await;
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::Resized(_)) {
                if let Some(bridge) = window.app_handle().try_state::<Arc<BridgeManager>>() {
                    let bridge = bridge.inner().clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = bridge.sync_host_fullscreen().await;
                    });
                }
            }
            if let WindowEvent::Focused(visible) = event {
                let visible = *visible;
                if let Some(bridge) = window.app_handle().try_state::<Arc<BridgeManager>>() {
                    let bridge = bridge.inner().clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = bridge.set_visibility(visible).await;
                    });
                }
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if app.state::<tray::TrayState>().hides(app) {
                    api.prevent_close();
                    tray::hide_window(app);
                    return;
                }
                if let Some(bridge) = window.app_handle().try_state::<Arc<BridgeManager>>() {
                    let bridge = bridge.inner().clone();
                    if bridge.mark_shutting_down() {
                        api.prevent_close();
                        let window = window.clone();
                        tauri::async_runtime::spawn(async move {
                            bridge.shutdown().await;
                            let _ = window.close();
                        });
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            bridge_request,
            bridge_status,
            bridge_restart,
            bridge_report_diagnostic,
            artwork::artwork_image_data_url,
            app_icon::set_app_icon,
            tray::close_to_tray_get,
            tray::close_to_tray_set,
            crash_notice::take_crash_notice,
            crash_notice::open_log_folder
        ])
        .build(tauri::generate_context!())
        .expect("failed to build Nuvio desktop shell")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(bridge) = app.try_state::<Arc<BridgeManager>>() {
                    let bridge = bridge.inner().clone();
                    // Last chance to stop the engine: the process ends when this returns.
                    tauri::async_runtime::block_on(bridge.shutdown());
                }
                crash_notice::end_cleanly(app);
            }
        });
}
