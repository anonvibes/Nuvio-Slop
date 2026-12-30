//! Kotlin features/updater/AppUpdaterPlatform. In-app updates are off on purpose: keep them off.

pub struct AppUpdaterPlatform;

impl AppUpdaterPlatform {
    pub fn is_supported() -> bool { false }
}
