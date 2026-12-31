//! Port of `Platform.kt` + `Platform.desktop.kt`.

/// Kotlin `interface Platform` / `DesktopPlatform`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Platform {
    /// "Desktop <os name>", trimmed.
    pub name: String,
}

/// Java's `System.getProperty("os.name")` for the systems this app is built for.
fn os_name() -> &'static str {
    if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "Mac OS X"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else {
        ""
    }
}

/// Kotlin `getPlatform()`.
pub fn get_platform() -> Platform {
    Platform { name: format!("Desktop {}", os_name()).trim().to_string() }
}
