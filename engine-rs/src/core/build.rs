//! Kotlin `core/build`: desktop `AppVersionPolicy`.

use super::config;

/// build.rs: NUVIO_DESKTOP_VERSION_NAME / _CODE from the environment, else local.properties, else
/// version/DesktopVersion.properties. The last fallbacks follow.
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
