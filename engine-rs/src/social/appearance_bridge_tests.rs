//! Ports of HomePreferencesBridgeTest.kt and PosterResolutionBridgeTest.kt.

use serde_json::{json, Value};

use super::*;
use crate::content::{AddonManifest, AddonsUiState, ManagedAddon};
use crate::testing::test_app;

fn addon(id: &str, catalogs: Value) -> ManagedAddon {
    let url = format!("https://{id}.test/manifest.json");
    let manifest: AddonManifest = serde_json::from_value(json!({
        "id": id, "name": id, "description": "", "version": "1", "resources": [],
        "types": ["movie", "series"], "catalogs": catalogs, "transportUrl": url,
    }))
    .unwrap();
    ManagedAddon {
        manifest_url: url,
        manifest: Some(manifest),
        user_set_name: None,
        enabled: true,
        is_refreshing: false,
        error_message: None,
    }
}

fn catalog(kind: &str, id: &str, name: &str) -> Value {
    json!({ "type": kind, "id": id, "name": name })
}

fn search_catalog() -> Value {
    json!({ "type": "movie", "id": "search", "name": "Search", "extra": [{ "name": "search", "isRequired": true }] })
}

async fn synchronize(app: &Arc<App>, addons: Vec<ManagedAddon>) {
    app.content.addon_repository.ui_state.set(AddonsUiState { addons, ..Default::default() });
    synchronize_home_catalogs(app).await;
}

fn item_count(app: &Arc<App>) -> usize {
    home_preferences_snapshot(app)["items"].as_array().unwrap().len()
}

#[tokio::test]
async fn unchanged_installed_addons_repopulate_settings_after_a_profile_reset() {
    let app = test_app(None);
    let home = &app.home.home_catalog_settings_repository;
    let installed = addon(
        "test-addon",
        json!([catalog("movie", "popular", "Popular"), catalog("series", "popular", "Popular"), search_catalog()]),
    );

    home.on_profile_changed();
    synchronize(&app, vec![installed.clone()]).await;
    assert_eq!(item_count(&app), 2);
    // Selecting a profile can reset Home without any addon state emission.
    home.on_profile_changed();
    assert_eq!(home.ui_state.value().items.len(), 0);
    synchronize(&app, vec![installed]).await;
    assert_eq!(item_count(&app), 2);
    assert_eq!(home.ui_state.value().items.iter().filter(|i| i.hero_source_enabled).count(), 2);
}

#[tokio::test]
async fn changing_addons_selects_the_first_hero_catalog_when_none_is_selected() {
    let app = test_app(None);
    let home = &app.home.home_catalog_settings_repository;
    let first = addon(
        "first-addon",
        json!([catalog("movie", "trending", "Trending"), catalog("series", "trending", "Trending")]),
    );
    let selected = || home.ui_state.value().items.into_iter().filter(|i| i.hero_source_enabled).collect::<Vec<_>>();

    home.on_profile_changed();
    // Hero sources come from a second add-on; the first add-on's catalogs are switched off.
    let second = addon("second-addon", json!([catalog("movie", "new", "New")]));
    synchronize(&app, vec![first.clone(), second]).await;
    for item in home.ui_state.value().items {
        home.set_hero_source_enabled(&item.key, item.key.starts_with("second-addon"));
    }
    assert_eq!(selected().len(), 1);

    // Removing that add-on leaves 0 selected, so the first remaining catalog is picked.
    synchronize(&app, vec![first]).await;
    let items = home.ui_state.value().items;
    let first_key = items.iter().min_by_key(|i| i.order).map(|i| i.key.clone()).unwrap();
    assert_eq!(
        selected().into_iter().map(|i| i.key).collect::<Vec<_>>(),
        [first_key],
        "only the first catalog in Home order is selected"
    );

    // An add-on set with no Home catalogs has nothing to select.
    home.on_profile_changed();
    synchronize(&app, vec![addon("search-only", json!([search_catalog()]))]).await;
    assert_eq!(selected().len(), 0);
}

#[test]
fn namespaced_ids_fill_the_upstream_poster_tokens() {
    assert_eq!(
        resolve_poster_pattern("https://posters.test/{imdb_id}/{shape}", "tt123", "movie", "poster", None).as_deref(),
        Some("https://posters.test/tt123/poster")
    );
    assert_eq!(
        resolve_poster_pattern("https://posters.test/{tmdb_id}", "tmdb:456", "series", "poster", None).as_deref(),
        Some("https://posters.test/456")
    );
}

#[test]
fn explicit_imdb_id_is_available_for_library_items() {
    assert_eq!(
        resolve_poster_pattern("https://posters.test/{imdb_id}", "custom:456", "movie", "poster", Some("tt123")).as_deref(),
        Some("https://posters.test/tt123")
    );
}

#[test]
fn portrait_only_patterns_do_not_override_landscape_artwork() {
    assert_eq!(resolve_poster_pattern("https://posters.test/{imdb_id}", "tt123", "movie", "landscape", None), None);
}
