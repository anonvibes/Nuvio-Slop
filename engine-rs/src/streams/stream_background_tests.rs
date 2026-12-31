//! Kotlin StreamBackgroundSettingsTest (desktop).
use super::*;
use crate::testing::test_app;

#[tokio::test]
async fn existing_profiles_use_the_app_background_by_default() {
    let app = test_app(None);
    let repository = &app.streams.stream_badge_settings_repository;
    repository.ensure_loaded();
    assert_eq!(StreamBackgroundMode::Normal, repository.ui_state.value().background_mode);
}

#[tokio::test]
async fn cinematic_background_survives_reload_and_settings_sync() {
    let app = test_app(None);
    let repository = &app.streams.stream_badge_settings_repository;
    repository.set_background_mode(StreamBackgroundMode::Cinematic);
    repository.clear_local_state();
    repository.ensure_loaded();
    assert_eq!(StreamBackgroundMode::Cinematic, repository.ui_state.value().background_mode);
    let payload = repository.export_to_sync_payload();
    assert_eq!(
        Some("cinematic".to_string()),
        crate::account::sync::decode_sync_string(&payload, "stream_background_mode")
    );
    repository.set_background_mode(StreamBackgroundMode::Normal);
    repository.replace_from_sync_payload(&payload);
    repository.on_profile_changed();
    assert_eq!(StreamBackgroundMode::Cinematic, repository.ui_state.value().background_mode);
}

#[tokio::test]
async fn older_settings_restore_the_default_without_changing_other_profiles() {
    let app = test_app(None);
    let repository = &app.streams.stream_badge_settings_repository;
    let preferences = app.core.storage.store(STORE);
    let other_key = crate::core::storage::profile_key("stream_background_mode", 99);
    preferences.put_string(&other_key, Some("normal"));
    repository.set_background_mode(StreamBackgroundMode::Cinematic);
    repository.replace_from_sync_payload(&Map::new());
    repository.on_profile_changed();
    assert_eq!(StreamBackgroundMode::Normal, repository.ui_state.value().background_mode);
    assert!(repository.load_string(BACKGROUND_KEY).is_none());
    assert_eq!(Some("normal".to_string()), preferences.get_string(&other_key));
}

#[tokio::test]
async fn removed_and_unknown_background_modes_fall_back_to_normal() {
    let app = test_app(None);
    let repository = &app.streams.stream_badge_settings_repository;
    for mode in ["dominantcolor", "unknown"] {
        repository.save_string(BACKGROUND_KEY, mode);
        repository.on_profile_changed();
        assert_eq!(StreamBackgroundMode::Normal, repository.ui_state.value().background_mode);
    }
}
