//! Area `runtime`. See engine-rs/PORTING.md before adding code here.
//! Kotlin: desktop-bridge root (DesktopBridgeRuntime, Main, BridgeParams, BridgeBackgroundValue,
//! StartupMarks) and composeApp `com.nuvio.app` root (Platform, AppNavigationSupport).

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod app_navigation_support;
pub mod bridge_background_value;
pub mod bridge_params;
pub mod bridge_sync_lifecycle;
pub mod desktop_bridge_runtime;
mod feature_publish;
mod kids_publish;
pub mod main;
pub mod platform;
pub mod startup_marks;

pub use app_navigation_support::to_external_player_playback_request;
pub use bridge_background_value::BridgeBackgroundValue;
pub use bridge_params::{int, optional_int, optional_str, put_nullable, str};
pub use desktop_bridge_runtime::{
    BridgePlaybackAdapter, DesktopBridgeRuntime, SessionStatus, StreamRecord, ADDON_MANIFEST_PREFETCH_DELAY_MS,
    HOME_EVENT_INTERVAL_MS,
};
pub use platform::{
    get_platform, is_desktop, is_ios, is_windows, Platform, IS_DESKTOP, IS_IOS, IS_WINDOWS,
    SUPPORTS_POSTER_NAVIGATION_MOTION,
};

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub desktop_bridge_runtime: DesktopBridgeRuntime,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self { desktop_bridge_runtime: DesktopBridgeRuntime::new(core.clone()), core }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// Registers the methods listed in `desktop_bridge_runtime`, the `session` snapshot, and the
/// session/profile/home observers.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    desktop_bridge_runtime::register(app, bridge);
}
