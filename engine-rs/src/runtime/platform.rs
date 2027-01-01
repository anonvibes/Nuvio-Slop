//! Port of `Platform.kt` + `Platform.desktop.kt`.

/// Kotlin `getPlatform().name`: "Desktop <os name>".
pub fn get_platform() -> String {
    "Desktop Windows".to_string()
}
