//! Port of AudioSyncPlatform.kt + AudioSyncPlatform.desktop.kt + AudioSyncCompat.kt.

/// Store name from AudioSyncPlatform.desktop.kt.
pub const AUDIO_SYNC_SETTINGS_STORE: &str = "audio_sync_settings";

/// Kotlin top-level `ensureAudioSyncInitialized()`: loads the settings from the store and initializes
/// the speech model once. Free function form; calls `core.app().audiosync.ensure_audio_sync_initialized()`.
pub fn ensure_audio_sync_initialized() {
    todo!()
}

/// "english"/"en" -> "eng".
pub fn audio_sync_iso3_language(_value: &str, _code: &str) -> Option<String> {
    todo!()
}

pub fn start_audio_sync_thread(_name: &str, _body: impl FnOnce() + Send + 'static) {
    todo!()
}

pub fn audio_sync_nano_time() -> i64 {
    todo!()
}

/// Kotlin `Double.toFixed(digits)`.
pub fn to_fixed(_value: f64, _digits: i32) -> String {
    todo!()
}

/// Kotlin `LongArray.binarySearchCompat(key)`.
pub fn binary_search_compat(_values: &[i64], _key: i64) -> i32 {
    todo!()
}
