//! Ports of the Kotlin Playback{AudioSync,Parity,Skip}SettingsBridge tests. The case that rejects a
//! new IntroDB key is not ported: verifying it calls the real service.

use std::sync::Arc;

use serde_json::{json, Value};

use super::playback_settings_bridge::{dispatch, snapshot};
use crate::app::App;
use crate::bridge::{BridgeResult, Params};
use crate::player_runtime::AutoSkipSegmentType;
use crate::testing::test_app;

async fn call(app: &Arc<App>, method: &str, params: Value) -> BridgeResult {
    let params = Params(params.as_object().cloned().unwrap_or_default());
    dispatch(app, method, params).await.expect("a playback settings method")
}

async fn set(app: &Arc<App>, key: &str, value: Value) -> BridgeResult {
    call(app, "playbackSettings.set", json!({ "key": key, "value": value })).await
}

#[tokio::test(flavor = "multi_thread")]
async fn audio_sync_settings_round_trip_and_reject_unsupported_values() {
    let app = test_app(None);
    set(&app, "audioSyncEnabled", json!(true)).await.unwrap();
    set(&app, "audioSyncSamplingMode", json!("HIGH")).await.unwrap();
    let audio = snapshot(&app)["audioSync"].clone();
    assert_eq!(audio["enabled"], json!(true));
    assert_eq!(audio["samplingMode"], json!("HIGH"));
    assert!(set(&app, "audioSyncSamplingMode", json!("OFF")).await.is_err());
    assert!(call(&app, "playbackSettings.speechModel", json!({ "action": "other" })).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn parity_settings_round_trip_through_the_repository() {
    let app = test_app(None);
    let repository = &app.player_settings.player_settings_repository;
    repository.ensure_loaded();
    let before = repository.ui_state.value();
    set(&app, "chapterTitleEnabled", json!(!before.chapter_title_enabled)).await.unwrap();
    set(&app, "rememberAudioDelayPerDevice", json!(!before.remember_audio_delay_per_device)).await.unwrap();
    set(&app, "streamAutoPlayFallbackOnFailure", json!(!before.stream_auto_play_fallback_on_failure)).await.unwrap();
    set(&app, "streamAutoPlayFallbackMaxSources", json!(7)).await.unwrap();
    set(&app, "streamAutoPlayFallbackStartupTimeoutSeconds", json!(25)).await.unwrap();
    set(&app, "chaptersEnabled", json!(!before.android_exo_chapters_enabled)).await.unwrap();

    let state = repository.ui_state.value();
    assert_eq!(state.chapter_title_enabled, !before.chapter_title_enabled);
    assert_eq!(state.remember_audio_delay_per_device, !before.remember_audio_delay_per_device);
    assert_eq!(state.stream_auto_play_fallback_on_failure, !before.stream_auto_play_fallback_on_failure);
    assert_eq!(state.stream_auto_play_fallback_max_sources, 7);
    assert_eq!(state.stream_auto_play_fallback_startup_timeout_seconds, 25);
    assert_eq!(state.android_exo_chapters_enabled, !before.android_exo_chapters_enabled);

    let shown = snapshot(&app);
    assert_eq!(shown["chapterTitleEnabled"], json!(!before.chapter_title_enabled));
    assert_eq!(shown["chaptersEnabled"], json!(!before.android_exo_chapters_enabled));
    assert_eq!(shown["streamAutoPlayFallbackMaxSources"], json!(7));
    assert_eq!(shown["streamAutoPlayFallbackStartupTimeoutSeconds"], json!(25));

    assert!(set(&app, "streamAutoPlayFallbackMaxSources", json!(11)).await.is_err());
    assert!(set(&app, "streamAutoPlayFallbackStartupTimeoutSeconds", json!(12)).await.is_err());
    assert!(set(&app, "streamAutoPlayFallbackStartupTimeoutSeconds", json!(50)).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn auto_sync_preferences_round_trip_and_reject_unsupported_tolerance() {
    let app = test_app(None);
    set(&app, "subtitleAutoSyncEnabled", json!(true)).await.unwrap();
    set(&app, "subtitleAutoSyncAggressiveMode", json!(false)).await.unwrap();
    set(&app, "subtitleAutoSyncToleranceMs", json!(300)).await.unwrap();
    assert!(set(&app, "subtitleAutoSyncToleranceMs", json!(250)).await.is_err());
    assert_eq!(
        snapshot(&app)["subtitleAutoSync"],
        json!({ "enabled": true, "aggressiveMode": false, "toleranceMs": 300 })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unchanged_and_cleared_skip_keys_are_not_verified() {
    let app = test_app(None);
    let repository = &app.player_settings.player_settings_repository;
    repository.ensure_loaded();
    repository.set_intro_db_api_key("saved-test-key".to_string());
    let save = |value: &str| json!({ "key": "introDbApiKey", "value": value });
    call(&app, "playbackSettings.saveSkipCredential", save("  saved-test-key  ")).await.unwrap();
    assert_eq!(repository.ui_state.value().intro_db_api_key, "saved-test-key");
    call(&app, "playbackSettings.saveSkipCredential", save("  ")).await.unwrap();
    assert_eq!(repository.ui_state.value().intro_db_api_key, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn toggling_one_automatic_skip_type_keeps_the_others() {
    let app = test_app(None);
    let repository = &app.player_settings.player_settings_repository;
    repository.ensure_loaded();
    let detection = repository.ui_state.value().skip_intro_enabled;
    repository.set_auto_skip_segment_type_enabled(AutoSkipSegmentType::Recap, true);
    call(&app, "playbackSettings.setAutoSkipType", json!({ "type": "INTRO", "enabled": true })).await.unwrap();
    let state = repository.ui_state.value();
    assert!(state.auto_skip_segment_types.contains(&AutoSkipSegmentType::Recap));
    assert!(state.auto_skip_segment_types.contains(&AutoSkipSegmentType::Intro));
    assert_eq!(state.skip_intro_enabled, detection);
}
