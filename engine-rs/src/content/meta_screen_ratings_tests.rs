//! Kotlin RatingsSettingsTest (desktop).
use super::*;
use crate::testing::test_app;

const STORE: &str = "nuvio_meta_screen_settings";

#[tokio::test]
async fn choices_persist_independently_and_round_trip_through_the_profile_payload() {
    let app = test_app(None);
    let repository = &app.content.meta_screen_settings_repository;
    let storage = &app.content.meta_screen_settings_storage;
    let state = || repository.ui_state.value();
    repository.set_show_overall_ratings(false);
    repository.set_episode_ratings_visibility(EpisodeRatingsVisibility::HideUnwatchedEpisodes);
    let payload = storage.load_payload().unwrap();
    repository.reset_to_defaults();
    assert!(state().show_overall_ratings);
    assert_eq!(EpisodeRatingsVisibility::ShowAll, state().episode_ratings_visibility);
    storage.save_payload(&payload);
    repository.on_profile_changed();
    assert!(!state().show_overall_ratings);
    assert_eq!(EpisodeRatingsVisibility::HideUnwatchedEpisodes, state().episode_ratings_visibility);
    repository.set_show_overall_ratings(true);
    repository.on_profile_changed();
    assert!(state().show_overall_ratings);
    assert_eq!(EpisodeRatingsVisibility::HideUnwatchedEpisodes, state().episode_ratings_visibility);
}

#[tokio::test]
async fn older_and_unknown_payloads_keep_ratings_visible_without_resetting_other_preferences() {
    let app = test_app(None);
    let repository = &app.content.meta_screen_settings_repository;
    let storage = &app.content.meta_screen_settings_storage;
    let state = || repository.ui_state.value();
    storage.save_payload(r#"{"blur_unwatched_episodes":true}"#);
    repository.on_profile_changed();
    assert!(state().show_overall_ratings);
    assert!(state().blur_unwatched_episodes);
    assert_eq!(EpisodeRatingsVisibility::ShowAll, state().episode_ratings_visibility);
    storage.save_payload(r#"{"episode_ratings_visibility":"future","show_overall_ratings":false}"#);
    repository.on_profile_changed();
    assert!(!state().show_overall_ratings);
    assert_eq!(EpisodeRatingsVisibility::ShowAll, state().episode_ratings_visibility);
}

#[tokio::test]
async fn saving_ratings_does_not_change_another_profiles_payload() {
    let app = test_app(None);
    let repository = &app.content.meta_screen_settings_repository;
    let preferences = app.core.storage.store(STORE);
    let other_key = crate::core::storage::profile_key("meta_screen_settings_payload", 99);
    let other = r#"{"show_overall_ratings":true,"episode_ratings_visibility":"SHOW_ALL"}"#;
    preferences.put_string(&other_key, Some(other));
    repository.set_show_overall_ratings(false);
    repository.set_episode_ratings_visibility(EpisodeRatingsVisibility::HideEpisodes);
    repository.on_profile_changed();
    assert!(!repository.ui_state.value().show_overall_ratings);
    assert_eq!(EpisodeRatingsVisibility::HideEpisodes, repository.ui_state.value().episode_ratings_visibility);
    assert_eq!(Some(other.to_string()), preferences.get_string(&other_key));
}
