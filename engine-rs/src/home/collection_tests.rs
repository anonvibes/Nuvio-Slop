//! Ports of CollectionCatalogResolverTest.kt, CollectionEditorRepositoryTest.kt, CollectionSourceSerializationTest.kt
//! and the upsert case of CollectionRepositoryTest.kt.

use serde_json::{json, Value};

use super::*;
use crate::content::AddonManifest;
use crate::testing::test_app;

fn addon(id: &str, url: &str, catalogs: Value, enabled: bool) -> ManagedAddon {
    let manifest: AddonManifest = serde_json::from_value(json!({
        "id": id, "name": id, "description": "", "version": "1.0.0",
        "resources": [], "types": ["movie"], "catalogs": catalogs, "transportUrl": url,
    }))
    .unwrap();
    ManagedAddon {
        manifest_url: url.into(),
        manifest: Some(manifest),
        user_set_name: None,
        enabled,
        is_refreshing: false,
        error_message: None,
    }
}

fn popular() -> Value {
    json!([{ "type": "movie", "id": "tmdb.top", "name": "Popular" }])
}

fn source(addon_id: &str, catalog_id: &str) -> CollectionCatalogSource {
    CollectionCatalogSource { addon_id: addon_id.into(), r#type: "movie".into(), catalog_id: catalog_id.into(), genre: None }
}

#[test]
fn listed_catalog_resolves_to_its_manifest_entry() {
    let addons = [addon("aio-metadata", "https://aio/manifest.json", popular(), true)];
    let listed = addons[0].manifest.as_ref().unwrap().catalogs[0].clone();

    let resolved = find_collection_catalog(&addons, &source("aio-metadata", "tmdb.top"));

    assert_eq!(resolved.map(|r| r.catalog), Some(listed));
}

#[test]
fn unlisted_catalog_falls_back_to_the_declared_addon() {
    let addons = [
        addon("other", "https://other/manifest.json", json!([]), true),
        addon("aio-metadata", "https://aio/manifest.json", popular(), true),
    ];

    let resolved = find_collection_catalog(&addons, &source("aio-metadata", "streaming.nfx")).unwrap();

    assert_eq!(resolved.addon.manifest_url, "https://aio/manifest.json");
    assert_eq!(resolved.catalog.id, "streaming.nfx");
    assert_eq!(resolved.catalog.type_, "movie");
    assert_eq!(resolved.catalog.name, "Netflix");
}

#[test]
fn unnamed_catalog_ids_become_readable_names() {
    for (id, name) in [
        ("streaming.nfx", "Netflix"),
        ("streaming.dnp", "Disney+"),
        ("streaming.xyz", "Streaming Xyz"),
        ("tmdb.discover.movie.action_movies.28", "Action Movies"),
        ("tmdb.discover.tv.action_adventure_shows.10759", "Action Adventure Shows"),
        ("flixpatrol.netflix.world.movie", "FlixPatrol Netflix World"),
        ("tmdb.top", "Top"),
        ("tmdb.movie", "Tmdb"),
        ("28", "28"),
        // AIOMetadata custom discover catalogs end in a random code that must not become part of the title.
        ("tmdb.discover.movie.dreamworks.mp42jyh6", "Dreamworks"),
        ("tmdb.discover.tv.warner_bros.k3x9q2", "Warner Bros"),
        ("tmdb.discover.movie.best_movies_of_80s.mlyccp2c", "Best Movies Of 80s"),
        ("tmdb.discover.tv.best_tv_shows_of_the_80s.mp44ukea", "Best TV Shows Of The 80s"),
        ("tmdb.discover.movie.classics.abcdefg1", "Classics"),
        ("imdb.top250", "Top250"),
        ("tmdb.4k_movies", "4k Movies"),
    ] {
        assert_eq!(readable_catalog_name(id), name, "{id}");
    }
}

#[test]
fn missing_or_disabled_addon_still_resolves_to_nothing() {
    let addons = [addon("aio-metadata", "https://aio/manifest.json", json!([]), false)];

    assert!(find_collection_catalog(&addons, &source("aio-metadata", "streaming.nfx")).is_none());
    assert!(find_collection_catalog(&addons, &source("cinemeta", "top")).is_none());
}

#[tokio::test]
async fn saving_a_collection_keeps_the_folder_still_open_in_the_editor() {
    let app = test_app(None);
    let editor = &app.home.collection_editor_repository;
    editor.initialize(None);
    editor.set_title("Editor save test");
    editor.add_folder("Open folder");
    let id = editor.ui_state.value().collection_id;

    editor.save();

    let titles: Vec<String> = app
        .home
        .collection_repository
        .get_collection(&id)
        .map(|c| c.folders.into_iter().map(|f| f.title).collect())
        .unwrap_or_default();
    assert_eq!(titles, ["Open folder"]);
}

#[tokio::test]
async fn unreadable_personal_lists_start_empty_and_are_kept() {
    use crate::content::addon_platform::AddonStorage;
    let app = test_app(None);
    let profile = app.account.profile_repository.active_profile_id();
    let records = [
        ("nuvio_collections", "collections"),
        ("nuvio_library", "library"),
        ("nuvio_watch_progress", "watch_progress"),
        ("nuvio_downloads", "downloads"),
        ("nuvio_addons", "installed_addon_urls"),
        ("nuvio_addons", "addon_enabled_states"),
    ];
    for (store, name) in records {
        app.core.storage.store(store).put_string(&profile_key(name, profile), Some("{damaged"));
    }
    app.home.collection_repository.on_profile_changed();
    app.home.collection_repository.initialize();
    app.library.library_repository.clear_local_state();
    app.library.library_repository.ensure_loaded();
    app.watch.watch_progress_repository.clear_local_state();
    app.watch.watch_progress_repository.ensure_loaded();
    app.library.downloads_repository.on_profile_changed();
    assert!(app.home.collection_repository.collections.value().is_empty());
    assert!(AddonStorage::load_installed_addon_urls(&app.core, profile).is_empty());
    assert!(AddonStorage::load_addon_enabled_states(&app.core, profile).is_empty());

    let kept = |store: &str, name: &str| {
        app.core.storage.store(store).get_string(&format!("unreadable_{}", profile_key(name, profile)))
    };
    for (store, name) in records {
        assert_eq!(kept(store, name).as_deref(), Some("{damaged"), "{name}");
    }
    app.content.addon_repository.clear_local_data_for_deleted_profile(profile);
    assert_eq!(kept("nuvio_addons", "installed_addon_urls"), None);
    app.core.storage.clear_profile_data(profile);
    for (store, name) in records {
        assert_eq!(kept(store, name), None, "{name}");
    }
}

fn collections(value: Value) -> Vec<Collection> {
    serde_json::from_value(value).unwrap()
}

#[tokio::test]
async fn upsert_replaces_duplicate_collection_without_changing_its_position() {
    let app = test_app(None);
    let repository = &app.home.collection_repository;
    repository.initialize();
    repository.collections.set(collections(json!([
        { "id": "duplicate", "title": "Old value" },
        { "id": "other", "title": "Other" },
        { "id": "duplicate", "title": "Stale duplicate" },
    ])));

    repository.add_collection(collections(json!([{ "id": "duplicate", "title": "Replacement" }])).remove(0));

    let result = repository.collections.value();
    assert_eq!(result.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["duplicate", "other"]);
    assert_eq!(result[0].title, "Replacement");
}

fn one_folder(sources: Value) -> Vec<Collection> {
    collections(json!([{
        "id": "collection-1", "title": "Favorites",
        "folders": [{ "id": "folder-1", "title": "Lists", "sources": sources }],
    }]))
}

fn only_source(collections: &[Collection]) -> CollectionSource {
    assert_eq!((collections.len(), collections[0].folders.len()), (1, 1));
    let mut sources = collections[0].folders[0].resolved_sources();
    assert_eq!(sources.len(), 1);
    sources.remove(0)
}

fn trakt_source(sort_by: &str, sort_how: &str) -> Value {
    json!([{
        "provider": "trakt", "title": "Criterion Movies", "traktListId": 123456,
        "mediaType": "MOVIE", "sortBy": sort_by, "sortHow": sort_how,
    }])
}

#[test]
fn trakt_source_round_trips_with_public_list_shape() {
    let collection = one_folder(trakt_source("added", "desc"));

    let encoded = serde_json::to_string(&collection).unwrap();
    assert!(encoded.contains(r#""provider":"trakt""#));
    assert!(encoded.contains(r#""traktListId":123456"#));
    assert!(encoded.contains(r#""sortHow":"desc""#));

    let decoded: Vec<Collection> = serde_json::from_str(&encoded).unwrap();
    let source = only_source(&decoded);
    assert!(source.is_unsupported());
    assert_eq!(source.trakt_list_id, Some(123456));
    assert_eq!(source.media_type.as_deref(), Some("MOVIE"));
    assert_eq!(source.sort_by.as_deref(), Some("added"));
    assert_eq!(source.sort_how.as_deref(), Some("desc"));
}

#[test]
fn tmdb_exclusion_filters_round_trip_and_build_discover_query() {
    let filters = TmdbCollectionFilters {
        without_genres: Some("16".into()),
        without_keywords: Some("9715|818".into()),
        without_companies: Some("420".into()),
        without_watch_providers: Some("8|337".into()),
        ..Default::default()
    };
    let mut collection = one_folder(json!([{
        "provider": "tmdb", "tmdbSourceType": "DISCOVER", "title": "Without Animation", "mediaType": "MOVIE",
    }]));
    collection[0].folders[0].sources[0].filters = Some(filters.clone());

    let encoded = serde_json::to_string(&collection).unwrap();
    let decoded: Vec<Collection> = serde_json::from_str(&encoded).unwrap();
    let decoded_source = only_source(&decoded);
    assert_eq!(decoded_source.filters.as_ref(), Some(&filters));

    let query = build_discover_query(
        &decoded_source,
        TmdbCollectionSourceType::Discover,
        TmdbCollectionMediaType::Movie,
        "en-US",
        1,
        &decoded_source.filters.clone().unwrap_or_default(),
    );
    let value = |name: &str| query.iter().rev().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    assert_eq!(value("without_genres"), Some("16"));
    assert_eq!(value("without_keywords"), Some("9715|818"));
    assert_eq!(value("without_companies"), Some("420"));
    assert_eq!(value("without_watch_providers"), Some("8|337"));
    assert_eq!(value("watch_region"), Some("US"));
    assert_eq!(value("with_watch_monetization_types"), None);
}

#[test]
fn removed_provider_sources_do_not_block_an_import() {
    let collection = one_folder(json!([{ "provider": "trakt", "title": "Missing List" }]));
    assert_eq!(validate_import_model(&collection), None);
}

#[test]
fn import_model_rejects_duplicate_folder_ids_within_collection() {
    let duplicated = collections(json!([{
        "id": "collection-1", "title": "Favorites",
        "folders": [{ "id": "folder-1", "title": "One" }, { "id": "folder-1", "title": "Two" }],
    }]));
    assert_eq!(
        validate_import_model(&duplicated).as_deref(),
        Some("Folder id 'folder-1' is used more than once in 'Favorites'.")
    );
}

#[test]
fn legacy_addon_catalog_sources_remain_compatible() {
    let decoded = collections(json!([{
        "id": "collection-1", "title": "Favorites",
        "folders": [{
            "id": "folder-1", "title": "Movies",
            "catalogSources": [{ "addonId": "addon-1", "type": "movie", "catalogId": "top", "genre": "Action" }],
        }],
    }]));

    let addon_source = only_source(&decoded).addon_catalog_source().unwrap();

    assert_eq!(addon_source.addon_id, "addon-1");
    assert_eq!(addon_source.r#type, "movie");
    assert_eq!(addon_source.catalog_id, "top");
    assert_eq!(addon_source.genre.as_deref(), Some("Action"));
}

#[test]
fn source_key_preservation_keeps_unknown_trakt_fields() {
    let mut raw = json!([{
        "id": "collection-1", "title": "Favorites",
        "folders": [{ "id": "folder-1", "title": "Lists", "sources": trakt_source("rank", "asc") }],
    }]);
    raw[0]["folders"][0]["sources"][0]["customField"] = json!("keep-me");

    let merged = CollectionJsonPreserver::merge(Some(&raw), &one_folder(trakt_source("rank", "asc"))).to_string();

    assert!(merged.contains(r#""customField":"keep-me""#));
    assert!(merged.contains(r#""traktListId":123456"#));
}

#[test]
fn mobile_gif_toggle_does_not_enter_collection_json_or_overwrite_tv_gif_toggle() {
    let raw = json!([{
        "id": "collection-1", "title": "Favorites",
        "folders": [{
            "id": "folder-1", "title": "Movies",
            "coverImageUrl": "https://example.com/poster.jpg",
            "focusGifUrl": "https://example.com/focus.gif",
            "focusGifEnabled": true,
        }],
    }]);
    let mut mobile_disabled = collections(raw.clone());
    mobile_disabled[0].folders[0].mobile_focus_gif_enabled = false;

    let merged = CollectionJsonPreserver::merge(Some(&raw), &mobile_disabled);

    let folder = &merged[0]["folders"][0];
    assert_eq!(folder["focusGifEnabled"], json!(true));
    assert!(folder.get("mobileFocusGifEnabled").is_none());
}

#[test]
fn mobile_gif_toggle_defaults_independent_of_tv_gif_toggle() {
    let decoded = one_folder(json!([]));
    assert!(decoded[0].folders[0].mobile_focus_gif_enabled);

    let decoded = collections(json!([{
        "id": "collection-1", "title": "Favorites",
        "folders": [{
            "id": "folder-1", "title": "Movies",
            "focusGifUrl": "https://example.com/focus.gif", "focusGifEnabled": false,
        }],
    }]));
    let folder = &decoded[0].folders[0];
    assert!(!folder.focus_gif_enabled);
    assert!(folder.mobile_focus_gif_enabled);
}
