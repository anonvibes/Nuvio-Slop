//! Kotlin MetadataSettingsBridgeTest.
use serde_json::json;

use super::*;
use crate::testing::test_app;

#[tokio::test]
async fn hero_trailer_autoplay_defaults_on_and_stays_independent_of_the_legacy_flag() {
    let app = test_app(None);
    let repository = &app.content.meta_screen_settings_repository;
    repository.ensure_loaded();
    let legacy = repository.ui_state.value().hero_trailer_playback;
    repository.reset_to_defaults();
    let current = snapshot(&app);
    assert_eq!(json!(true), current["heroTrailerPlaybackSupported"]);
    assert_eq!(json!(true), current["heroTrailerPlayback"]);
    let params = json!({"key": "heroTrailerPlayback", "value": false});
    let off = set(&app, &Params(params.as_object().unwrap().clone())).unwrap();
    assert_eq!(json!(false), off["heroTrailerPlayback"]);
    assert!(!repository.ui_state.value().desktop_hero_trailer_autoplay);
    assert_eq!(legacy, repository.ui_state.value().hero_trailer_playback);
}
