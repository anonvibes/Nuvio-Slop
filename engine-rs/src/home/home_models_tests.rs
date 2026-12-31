//! Ports of HomeCatalogDefinitionTest.kt, HomeCatalogEligibilityTest.kt, HomeHeroMetaRepositoryTest.kt and the
//! HomeCatalogParserTest.kt / ReleaseInfoUtilsTest.kt cases not in home_models.rs.

use serde_json::{json, Value};

use super::*;
use crate::content::{AddonExtraProperty, AddonResource};
use crate::home::CatalogTarget;

fn definition() -> HomeCatalogDefinition {
    HomeCatalogDefinition {
        key: "addon:movie:popular".into(),
        default_title: "Popular - Movie".into(),
        catalog_name: "Popular".into(),
        addon_name: "Addon".into(),
        manifest_url: "https://example.com/manifest.json".into(),
        r#type: "movie".into(),
        catalog_id: "popular".into(),
        supports_pagination: true,
        descriptor_signature: "signature".into(),
        server_connection_id: None,
        genre: None,
    }
}

#[test]
fn shows_the_type_suffix_by_default() {
    assert_eq!(definition().title_for(true), "Popular - Movie");
}

#[test]
fn omits_the_type_suffix_when_disabled() {
    assert_eq!(definition().title_for(false), "Popular");
}

fn managed(url: &str, manifest: Option<AddonManifest>) -> ManagedAddon {
    ManagedAddon {
        manifest_url: url.into(),
        manifest,
        user_set_name: None,
        enabled: true,
        is_refreshing: false,
        error_message: None,
    }
}

fn manifest(resource: &str, url: &str, catalogs: Value) -> AddonManifest {
    let mut manifest: AddonManifest = serde_json::from_value(json!({
        "id": "addon", "name": "Addon", "description": "", "version": "1.0.0",
        "resources": [], "types": ["movie"], "catalogs": catalogs, "transportUrl": url,
    }))
    .unwrap();
    manifest.resources = vec![AddonResource { name: resource.into(), types: vec!["movie".into()], id_prefixes: Vec::new() }];
    manifest
}

#[test]
fn addon_refresh_signature_tracks_catalog_identity_not_transient_refresh_state() {
    let url = "https://example.test/manifest.json";
    let pending = ManagedAddon { is_refreshing: true, ..managed(url, None) };
    let failed = ManagedAddon { is_refreshing: false, error_message: Some("Timed out".into()), ..pending.clone() };
    let loaded = ManagedAddon { manifest: Some(manifest("meta", url, json!([]))), is_refreshing: false, ..pending.clone() };

    let signature = |addon: &ManagedAddon| build_addon_catalog_refresh_signature(std::slice::from_ref(addon));
    let pending_signature = signature(&pending);
    let loaded_signature = signature(&loaded);

    assert!(!pending_signature.is_empty());
    // Transient refresh state must not churn the signature.
    assert_eq!(pending_signature, signature(&failed));
    assert_eq!(loaded_signature, signature(&ManagedAddon { user_set_name: Some("Renamed".into()), ..loaded.clone() }));
    // Resolving a manifest and identity changes are tracked.
    assert_ne!(pending_signature, loaded_signature);
    assert_ne!(loaded_signature, signature(&ManagedAddon { enabled: false, ..loaded.clone() }));
    assert_ne!(
        loaded_signature,
        signature(&ManagedAddon { manifest_url: "https://other.example/manifest.json".into(), ..loaded.clone() })
    );
}

fn catalog_addon() -> ManagedAddon {
    let url = "https://example.test/manifest.json";
    let catalogs = json!([{ "type": "movie", "id": "popular", "name": "Popular" }]);
    managed(url, Some(manifest("catalog", url, catalogs)))
}

#[test]
fn catalog_cache_keys_ignore_the_addon_display_name_and_refresh_state() {
    let local = catalog_addon();
    let server = ManagedAddon {
        user_set_name: Some("My addon".into()),
        error_message: Some("Timed out".into()),
        ..local.clone()
    };

    let local_keys: Vec<String> =
        build_home_catalog_definitions(&[local]).iter().map(HomeCatalogDefinition::cache_key).collect();
    let server_definitions = build_home_catalog_definitions(&[server]);

    assert_eq!(local_keys, server_definitions.iter().map(HomeCatalogDefinition::cache_key).collect::<Vec<_>>());
    assert_eq!(server_definitions.len(), 1);
    assert_eq!(server_definitions[0].addon_name, "My addon");
}

#[test]
fn catalog_cache_keys_change_when_the_manifest_changes() {
    let addon = catalog_addon();
    let mut updated = addon.clone();
    updated.manifest.as_mut().unwrap().version = "2.0.0".into();

    let before = build_home_catalog_definitions(&[addon]);
    let after = build_home_catalog_definitions(&[updated]);
    assert_eq!((before.len(), after.len()), (1, 1));
    assert_ne!(before[0].cache_key(), after[0].cache_key());
}

// HomeCatalogEligibilityTest

fn catalog(extra: Vec<AddonExtraProperty>, extra_required: &[&str], show_in_home: Option<bool>) -> AddonCatalog {
    AddonCatalog {
        type_: "movie".into(),
        id: "catalog".into(),
        name: "Catalog".into(),
        extra,
        extra_required: extra_required.iter().map(|s| s.to_string()).collect(),
        show_in_home,
    }
}

fn extra(name: &str, is_required: bool, default_value: Option<&str>) -> AddonExtraProperty {
    AddonExtraProperty {
        name: name.into(),
        is_required,
        options: Vec::new(),
        options_limit: None,
        default_value: default_value.map(Into::into),
    }
}

fn required_genre(default_value: Option<&str>) -> AddonExtraProperty {
    AddonExtraProperty { options: vec!["Action".into()], ..extra("genre", true, default_value) }
}

#[test]
fn catalog_without_required_extras_is_shown() {
    assert!(should_show_on_home(&catalog(vec![extra("skip", false, None)], &[], None)));
}

#[test]
fn required_genre_without_default_is_hidden() {
    assert!(!should_show_on_home(&catalog(vec![required_genre(None)], &[], None)));
}

#[test]
fn short_form_required_extra_is_hidden() {
    assert!(!should_show_on_home(&catalog(vec![], &["genre"], None)));
    assert!(!should_show_on_home(&catalog(vec![], &["calendarVideosIds"], None)));
}

#[test]
fn explicit_show_in_home_is_honored() {
    assert!(should_show_on_home(&catalog(vec![required_genre(None)], &[], Some(true))));
    assert!(!should_show_on_home(&catalog(vec![], &[], Some(false))));
    assert!(!should_show_on_home(&catalog(vec![required_genre(Some("Action"))], &[], Some(false))));
}

#[test]
fn search_only_catalogs_stay_hidden_even_with_show_in_home() {
    let search = extra("search", true, None);
    assert!(!should_show_on_home(&catalog(vec![search], &[], Some(true))));
    assert!(!should_show_on_home(&catalog(vec![], &[" Search "], Some(true))));
}

#[test]
fn required_genre_with_default_is_shown_and_requested_with_that_genre() {
    let with_default = catalog(vec![required_genre(Some(" Action "))], &[], None);
    assert!(should_show_on_home(&with_default));
    assert_eq!(with_default.required_genre_default().as_deref(), Some("Action"));

    let explicitly_shown = catalog(vec![required_genre(Some("Action"))], &[], Some(true));
    assert_eq!(explicitly_shown.required_genre_default().as_deref(), Some("Action"));
}

#[test]
fn short_form_required_genre_uses_the_default_of_the_genre_extra() {
    let genre = AddonExtraProperty { options: vec!["Drama".into()], ..extra("Genre", false, Some("Drama")) };
    let mixed = catalog(vec![genre], &[" genre "], None);
    assert!(should_show_on_home(&mixed));
    assert_eq!(mixed.required_genre_default().as_deref(), Some("Drama"));
}

#[test]
fn defaults_of_other_extras_do_not_make_a_catalog_requestable() {
    assert!(!should_show_on_home(&catalog(vec![extra("year", true, Some("2025"))], &[], None)));

    let optional_genre = catalog(vec![extra("genre", false, Some("Action"))], &[], None);
    assert!(should_show_on_home(&optional_genre));
    assert_eq!(optional_genre.required_genre_default(), None);
}

#[test]
fn a_request_with_a_genre_satisfies_only_a_required_genre() {
    assert!(catalog(vec![required_genre(None)], &[], None).can_be_requested_with(Some("Action")));
    assert!(!catalog(vec![required_genre(None)], &[], None).can_be_requested_with(None));
    assert!(!catalog(vec![], &["genre", "year"], None).can_be_requested_with(Some("Action")));
    assert!(!catalog(vec![required_genre(None)], &[], None).can_be_requested_with(Some("   ")));
    assert!(catalog(vec![], &[], None).can_be_requested_with(None));
}

#[test]
fn a_genre_default_does_not_cover_another_required_extra() {
    let genre_and_year = catalog(vec![extra("genre", false, Some("Action"))], &["genre", "year"], None);
    assert!(!should_show_on_home(&genre_and_year));
}

#[test]
fn the_required_genre_entrys_default_wins_over_an_optional_one() {
    let duplicated =
        catalog(vec![extra("genre", false, Some("Drama")), extra("genre", true, Some("Action"))], &[], None);
    assert_eq!(duplicated.required_genre_default().as_deref(), Some("Action"));
}

// HomeHeroMetaRepositoryTest

fn hero_preview() -> MetaPreview {
    serde_json::from_value(json!({
        "id": "tt1", "type": "series", "name": "Show", "imdbRating": "7.1",
        "genres": ["Drama"], "runtime": "52 min", "status": "Continuing",
    }))
    .unwrap()
}

fn details(value: Value) -> HomeHeroMeta {
    let mut full = json!({ "id": "tt1", "type": "series", "name": "Show" });
    full.as_object_mut().unwrap().extend(value.as_object().unwrap().clone());
    HomeHeroMeta { details: Some(serde_json::from_value(full).unwrap()), ratings: Vec::new() }
}

#[test]
fn full_meta_fills_hero_fields_over_catalog_values() {
    let merged = with_hero_meta(
        &hero_preview(),
        &details(json!({
            "imdbRating": "8.4", "genres": ["Crime"], "runtime": "58 min",
            "status": "Ended", "ageRating": "TV-MA", "language": "en",
        })),
    );
    assert_eq!(merged.imdb_rating.as_deref(), Some("8.4"));
    assert_eq!(merged.genres, ["Crime"]);
    assert_eq!(merged.runtime.as_deref(), Some("58 min"));
    assert_eq!(merged.status.as_deref(), Some("Ended"));
    assert_eq!(merged.age_rating.as_deref(), Some("TV-MA"));
    assert_eq!(merged.language.as_deref(), Some("en"));
}

#[test]
fn catalog_values_stay_when_full_meta_has_gaps() {
    let merged = with_hero_meta(&hero_preview(), &details(json!({ "imdbRating": " ", "runtime": "" })));
    assert_eq!(merged.imdb_rating.as_deref(), Some("7.1"));
    assert_eq!(merged.genres, ["Drama"]);
    assert_eq!(merged.runtime.as_deref(), Some("52 min"));
    assert_eq!(merged.status.as_deref(), Some("Continuing"));
    assert_eq!(merged.age_rating, None);
}

#[test]
fn ratings_attach_without_full_meta() {
    let ratings = vec![MetaExternalRating { source: "imdb".into(), value: 8.4, is_certified: false }];
    let merged = with_hero_meta(&hero_preview(), &HomeHeroMeta { details: None, ratings: ratings.clone() });
    assert_eq!(merged.external_ratings, ratings);
    assert_eq!(merged.imdb_rating.as_deref(), Some("7.1"));
    assert_eq!(merged.runtime.as_deref(), Some("52 min"));
}

// HomeCatalogParserTest

fn parsed(metas: Value) -> Vec<MetaPreview> {
    HomeCatalogParser::parse_catalog_response(&json!({ "metas": metas }).to_string(), None).unwrap().items
}

#[test]
fn parse_catalog_response_reads_addon_landscape_poster() {
    let items = parsed(json!([
        { "id": "tt1", "type": "movie", "name": "One", "background": "https://img/background.jpg",
          "landscapePoster": "https://img/landscape-1.jpg" },
        { "id": "tt2", "type": "movie", "name": "Two", "landscapePoster": "https://img/landscape-2.jpg" },
    ]));
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].landscape_poster.as_deref(), Some("https://img/landscape-1.jpg"));
    assert_eq!(items[0].banner.as_deref(), Some("https://img/background.jpg"));
    assert_eq!(items[1].landscape_poster.as_deref(), Some("https://img/landscape-2.jpg"));
    assert_eq!(items[1].banner.as_deref(), Some("https://img/landscape-2.jpg"));
}

#[test]
fn parse_catalog_response_reads_runtime_and_status() {
    let items = parsed(json!([
        { "id": "tt1", "type": "series", "name": "One", "runtime": "52 min", "status": " Continuing " },
        { "id": "tt2", "type": "movie", "name": "Two", "runtime": 109, "status": "" },
    ]));
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].runtime.as_deref(), Some("52 min"));
    assert_eq!(items[0].status.as_deref(), Some("Continuing"));
    assert_eq!(items[1].runtime.as_deref(), Some("109"));
    assert_eq!(items[1].status, None);
}

#[test]
fn parse_catalog_response_ignores_non_text_values() {
    let items = parsed(json!([
        { "id": "tt1", "type": "movie", "name": "One", "runtime": { "minutes": 90 }, "status": ["Released"] },
    ]));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].runtime, None);
    assert_eq!(items[0].status, None);
}

// ReleaseInfoUtilsTest

#[test]
fn catalog_section_filters_unreleased_items() {
    let now = parse_release_epoch_ms("2026-05-06T12:00:00Z").unwrap();
    let preview = |id: &str, released: &str| -> MetaPreview {
        serde_json::from_value(json!({
            "id": id, "type": "movie", "name": id, "rawReleaseDate": released, "releaseInfo": "2026",
        }))
        .unwrap()
    };
    let section = HomeCatalogSection {
        key: "addon:movie:popular".into(),
        title: "Popular".into(),
        subtitle: "Addon".into(),
        addon_name: "Addon".into(),
        target: CatalogTarget::Addon {
            manifest_url: "https://example.com/manifest.json".into(),
            content_type: "movie".into(),
            catalog_id: "popular".into(),
            genre: None,
            supports_pagination: false,
        },
        items: vec![preview("released", "2026-05-01"), preview("future", "2026-07-01")],
        available_item_count: 2,
        has_more: false,
    };

    let result = filter_released_section(&section, "2026-05-06", now);

    assert_eq!(result.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["released"]);
    assert_eq!(result.available_item_count, 2);
}

// HomeScreenTest

#[test]
fn home_remains_loading_while_initial_addon_manifests_are_pending() {
    assert!(should_show_initial_home_loading(false, true, false));
}

#[test]
fn home_does_not_show_loading_over_rows_or_a_terminal_empty_state() {
    assert!(!should_show_initial_home_loading(true, true, true));
    assert!(!should_show_initial_home_loading(false, false, false));
}

#[test]
fn home_collapses_hero_space_for_terminal_empty_content() {
    assert!(!should_show_home_hero_slot(true, false, false, false));
    assert!(should_show_home_hero_slot(true, false, true, false));
}
