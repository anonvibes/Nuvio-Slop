//! Kotlin `core/build`: desktop `AppFeaturePolicy` and `AppVersionPolicy`.

use super::config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrailerPlaybackMode {
    InApp,
    External,
}

pub struct AppFeaturePolicy;

impl AppFeaturePolicy {
    pub const PLUGINS_ENABLED: bool = true;
    pub const DOWNLOADS_ENABLED: bool = true;
    pub const NOTIFICATIONS_ENABLED: bool = false;
    pub const SUPPORTERS_CONTRIBUTORS_PAGE_ENABLED: bool = true;
    pub const DONATION_ACTIONS_ENABLED: bool = true;
    pub const DONATION_PROGRESS_ENABLED: bool = false;
    pub const ACCOUNT_DELETION_ENABLED: bool = false;
    pub const PERSONAL_MEDIA_ADDON_COPY_ENABLED: bool = false;
    /// Kotlin has it on; torrent playback was removed from this engine on purpose.
    pub const P2P_ENABLED: bool = false;
    /// Built-in Usenet sources need the Usenet engine, which runs only on Android.
    pub const USENET_ENABLED: bool = false;
    pub const EXTERNAL_PLAYER_SUPPORTED: bool = true;
    pub const TRAILER_PLAYBACK_MODE: TrailerPlaybackMode = TrailerPlaybackMode::InApp;
    pub const HERO_TRAILER_PLAYBACK_SUPPORTED: bool = true;
    pub const IN_APP_UPDATER_ENABLED: bool = true;
    pub const IMDB_RATING_LOGO_ENABLED: bool = true;
    pub const MEDIA_PLAYBACK_FOREGROUND_SERVICE_ENABLED: bool = false;
    pub const DOWNLOAD_FOREGROUND_SERVICE_ENABLED: bool = false;
    pub const CUSTOM_SERVER_CONNECTIONS_ENABLED: bool = true;
}

/// build.rs: NUVIO_DESKTOP_VERSION_NAME / _CODE from the environment, else local.properties, else
/// composeApp/Configuration/DesktopVersion.properties, as the Gradle build does. Gradle's last fallbacks follow.
const DESKTOP_VERSION_NAME: &str = "0.1.0";
const DESKTOP_VERSION_CODE: &str = "1";

pub struct AppVersionPolicy;

impl AppVersionPolicy {
    pub fn display_version_name() -> &'static str {
        option_env!("NUVIO_CFG_NUVIO_DESKTOP_VERSION_NAME").map(str::trim).filter(|v| !v.is_empty()).unwrap_or(DESKTOP_VERSION_NAME)
    }

    pub fn display_version_code() -> i32 {
        option_env!("NUVIO_CFG_NUVIO_DESKTOP_VERSION_CODE")
            .and_then(|v| v.trim().parse().ok())
            .or_else(|| DESKTOP_VERSION_CODE.parse().ok())
            .unwrap_or(1)
    }

    /// The upstream version this build is based on, when it differs from the shown one.
    pub fn based_on_version_name() -> Option<&'static str> {
        Some(config::VERSION_NAME).filter(|v| *v != Self::display_version_name())
    }
}
