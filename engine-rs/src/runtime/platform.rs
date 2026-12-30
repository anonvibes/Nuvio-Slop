//! Port of `Platform.kt` + `Platform.desktop.kt`.

/// Kotlin `interface Platform` / `DesktopPlatform`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Platform {
    /// "Desktop <os name>", trimmed.
    pub name: String,
}

/// Kotlin `getPlatform()`.
pub fn get_platform() -> Platform {
    todo!()
}

/// Kotlin `isIos` (always false on desktop).
pub const IS_IOS: bool = false;
/// Kotlin `isDesktop` (always true here).
pub const IS_DESKTOP: bool = true;
/// Kotlin `isWindows`.
pub const IS_WINDOWS: bool = cfg!(windows);
/// Kotlin `supportsPosterNavigationMotion` (false on desktop).
pub const SUPPORTS_POSTER_NAVIGATION_MOTION: bool = false;

/// Function forms, for call sites ported from `isDesktop` / `isWindows` reads.
pub fn is_desktop() -> bool {
    IS_DESKTOP
}
pub fn is_windows() -> bool {
    IS_WINDOWS
}
pub fn is_ios() -> bool {
    IS_IOS
}
