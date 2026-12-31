//! Ports of SearchHistoryRepositoryTest.kt, SearchHistoryPreferencesTest.kt and SearchRequestStateTest.kt (the
//! saved Discover catalog cases are in search.rs).

use std::time::Duration;

use serde_json::json;

use super::*;
use crate::content::AddonManifest;
use crate::testing::test_app;

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

#[test]
fn apply_search_history_entry_moves_existing_query_to_front() {
    let updated = apply_search_history_entry(&strings(&["batman", "dune", "silo"]), "dune", 10);
    assert_eq!(updated, strings(&["dune", "batman", "silo"]));
}

#[test]
fn apply_search_history_entry_respects_max_size() {
    let updated = apply_search_history_entry(&strings(&["a", "b", "c"]), "d", 3);
    assert_eq!(updated, strings(&["d", "a", "b"]));
}

#[tokio::test]
async fn existing_history_remains_enabled_when_no_preference_is_saved() {
    let app = test_app(None);
    let repository = &app.home.search_history_repository;
    repository.storage.save_payload("[\"dune\",\"silo\"]");

    repository.on_profile_changed();

    assert!(repository.enabled.value());
    assert_eq!(repository.ui_state.value(), strings(&["dune", "silo"]));
}

#[tokio::test]
async fn disabling_history_survives_reload_and_stops_recording_until_reenabled() {
    let app = test_app(None);
    let repository = &app.home.search_history_repository;
    repository.record_search("dune");
    repository.set_enabled(false);
    assert!(repository.ui_state.value().is_empty());

    repository.on_profile_changed();
    assert!(!repository.enabled.value());
    assert!(repository.ui_state.value().is_empty());
    repository.record_search("silo");

    repository.set_enabled(true);
    repository.on_profile_changed();
    assert!(repository.enabled.value());
    assert_eq!(repository.ui_state.value(), strings(&["dune"]));

    repository.record_search("arrival");
    assert_eq!(repository.ui_state.value(), strings(&["arrival", "dune"]));
}

#[tokio::test]
async fn changing_preference_does_not_read_or_overwrite_another_profile() {
    let app = test_app(None);
    let repository = &app.home.search_history_repository;
    let preferences = app.core.storage.store(SEARCH_HISTORY_STORE);
    let other_profile_key = profile_key("recent_searches_enabled", 99);
    preferences.put_boolean(&other_profile_key, false);

    repository.on_profile_changed();
    assert!(repository.enabled.value());

    repository.set_enabled(false);
    repository.set_enabled(true);

    assert_eq!(preferences.get_boolean(&other_profile_key), Some(false));
}

#[test]
fn matching_request_reuses_completed_state() {
    assert!(can_reuse_request_state(false, "query:addons:settings", Some("query:addons:settings")));
}

#[test]
fn changed_or_forced_request_reloads_state() {
    assert!(!can_reuse_request_state(false, "new-query", Some("old-query")));
    assert!(!can_reuse_request_state(true, "same-query", Some("same-query")));
}

fn addon(url: &str, manifest: Option<AddonManifest>) -> ManagedAddon {
    ManagedAddon {
        manifest_url: url.into(),
        manifest,
        user_set_name: None,
        enabled: true,
        is_refreshing: false,
        error_message: None,
    }
}

fn pending_addon() -> ManagedAddon {
    ManagedAddon { is_refreshing: true, ..addon("https://pending.example/manifest.json", None) }
}

fn failed_addon() -> ManagedAddon {
    ManagedAddon { error_message: Some("Timed out".into()), ..addon("https://pending.example/manifest.json", None) }
}

#[tokio::test]
async fn unresolved_addon_stays_loading_before_surfacing_manifest_failure() {
    let app = test_app(None);
    let repository = &app.home.search_repository;
    repository.search("movie", &[pending_addon()], false);
    repository.refresh_discover(&[pending_addon()], false);

    assert!(repository.ui_state.value().is_loading);
    assert_eq!(repository.ui_state.value().empty_state_reason, None);
    assert!(repository.discover_ui_state.value().is_loading);
    assert_eq!(repository.discover_ui_state.value().empty_state_reason, None);

    repository.search("movie", &[failed_addon()], false);
    repository.refresh_discover(&[failed_addon()], false);

    let search = repository.ui_state.value();
    assert!(!search.is_loading);
    assert_eq!(search.empty_state_reason, Some(SearchEmptyStateReason::RequestFailed));
    assert_eq!(search.error_message.as_deref(), Some("Timed out"));
    let discover = repository.discover_ui_state.value();
    assert!(!discover.is_loading);
    assert_eq!(discover.empty_state_reason, Some(DiscoverEmptyStateReason::RequestFailed));
    assert_eq!(discover.error_message.as_deref(), Some("Timed out"));
}

fn manifest(id: &str, url: &str, resource: &str, catalogs: serde_json::Value) -> AddonManifest {
    serde_json::from_value(json!({
        "id": id, "name": id, "description": "", "version": "1.0.0",
        "resources": [{ "name": resource, "types": ["movie"] }], "types": ["movie"],
        "catalogs": catalogs, "transportUrl": url,
    }))
    .unwrap()
}

#[tokio::test]
async fn pending_addon_settles_to_catalog_capability_empty_states() {
    let app = test_app(None);
    let repository = &app.home.search_repository;
    let url = "https://loaded.example/manifest.json";
    let loaded = addon(url, Some(manifest("loaded", url, "meta", json!([]))));

    repository.search("movie", &[loaded.clone(), pending_addon()], false);
    repository.refresh_discover(&[loaded.clone(), pending_addon()], false);

    assert!(repository.ui_state.value().is_loading);
    assert!(repository.discover_ui_state.value().is_loading);

    repository.search("movie", &[loaded.clone(), failed_addon()], false);
    repository.refresh_discover(&[loaded, failed_addon()], false);

    assert!(!repository.ui_state.value().is_loading);
    assert_eq!(repository.ui_state.value().empty_state_reason, Some(SearchEmptyStateReason::NoSearchCatalogs));
    assert!(!repository.discover_ui_state.value().is_loading);
    assert_eq!(
        repository.discover_ui_state.value().empty_state_reason,
        Some(DiscoverEmptyStateReason::NoDiscoverCatalogs)
    );
}

#[tokio::test]
async fn retrying_a_failed_search_asks_again() {
    let app = test_app(None);
    let repository = &app.home.search_repository;
    let url = "http://127.0.0.1:1/manifest.json";
    let catalogs = json!([{ "type": "movie", "id": "top", "name": "Top", "extra": [{ "name": "search" }] }]);
    let offline = addon(url, Some(manifest("offline", url, "catalog", catalogs)));

    repository.search("movie", std::slice::from_ref(&offline), false);
    tokio::time::timeout(Duration::from_secs(30), async {
        while repository.ui_state.value().is_loading {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(repository.ui_state.value().empty_state_reason, Some(SearchEmptyStateReason::RequestFailed));

    repository.search("movie", &[offline], false);

    assert!(repository.ui_state.value().is_loading);
}
