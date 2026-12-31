//! AddonManifestCacheTest.kt. In this module because the pending add-on step is private to the repository.

use std::sync::Arc;

use super::ManagedAddon;
use crate::app::App;
use crate::content::{AddonManifestParser, ADDON_MANIFEST_CACHE_TTL_MS};

const URL: &str = "https://cache.example/manifest.json";
const PAYLOAD: &str = r#"{"id":"cache","name":"Cache","version":"1.0.0","types":["movie"],
 "catalogs":[{"type":"movie","id":"top","name":"Top"}]}"#;

fn app() -> Arc<App> {
    let app = crate::testing::test_app(None);
    app.content.addon_manifest_cache.clear();
    app
}

fn pending(app: &App, existing: Option<&ManagedAddon>) -> ManagedAddon {
    app.content.addon_repository.pending_addon(existing, URL, None, Some(true))
}

fn bare(is_refreshing: bool) -> ManagedAddon {
    ManagedAddon {
        manifest_url: URL.to_string(),
        manifest: None,
        user_set_name: None,
        enabled: true,
        is_refreshing,
        error_message: None,
    }
}

#[tokio::test]
async fn records_and_reads_back_a_parsed_manifest() {
    let app = app();
    let cache = &app.content.addon_manifest_cache;
    assert!(cache.manifest(URL).is_none());
    cache.record(URL, PAYLOAD, 1_000);
    let manifest = cache.manifest(URL).expect("manifest");
    assert_eq!(manifest.id, "cache");
    assert_eq!(manifest.catalogs.len(), 1);
    assert_eq!(manifest.catalogs[0].id, "top");
}

#[tokio::test]
async fn freshness_uses_the_manifest_ttl_boundary() {
    let app = app();
    let cache = &app.content.addon_manifest_cache;
    assert!(cache.is_stale(URL, 1_000));
    cache.record(URL, PAYLOAD, 1_000);
    assert!(!cache.is_stale(URL, 1_000));
    assert!(!cache.is_stale(URL, 1_000 + ADDON_MANIFEST_CACHE_TTL_MS - 1));
    assert!(cache.is_stale(URL, 1_000 + ADDON_MANIFEST_CACHE_TTL_MS));
}

#[tokio::test]
async fn a_refetch_replaces_the_cached_payload() {
    let app = app();
    let cache = &app.content.addon_manifest_cache;
    cache.record(URL, PAYLOAD, 1_000);
    cache.record(URL, r#"{"id":"cache","name":"Cache v2","version":"2.0.0","types":["movie"]}"#, 2_000);
    assert_eq!(cache.manifest(URL).map(|m| m.name), Some("Cache v2".to_string()));
    assert!(!cache.is_stale(URL, 2_000));
}

#[tokio::test]
async fn a_malformed_payload_is_not_cached() {
    let app = app();
    let cache = &app.content.addon_manifest_cache;
    cache.record(URL, "{not json", 1_000);
    assert!(cache.manifest(URL).is_none());
}

#[tokio::test]
async fn a_blank_payload_is_ignored() {
    let app = app();
    let cache = &app.content.addon_manifest_cache;
    cache.record(URL, "   ", 1_000);
    assert!(cache.manifest(URL).is_none());
    assert!(cache.is_stale(URL, 1_000));
}

#[tokio::test]
async fn a_cached_manifest_seeds_a_rebuilt_pending_addon() {
    let app = app();
    app.content.addon_manifest_cache.record(URL, PAYLOAD, 1_000);
    let addon = pending(&app, None);
    assert_eq!(addon.manifest.as_ref().map(|m| m.id.as_str()), Some("cache"));
    assert!(!addon.is_refreshing);
    assert_eq!(addon.manifest_url, URL);
    assert!(addon.enabled);
}

#[tokio::test]
async fn an_uncached_addon_still_starts_as_a_pending_fetch() {
    let app = app();
    let addon = pending(&app, None);
    assert!(addon.manifest.is_none());
    assert!(addon.is_refreshing);
    assert!(addon.needs_initial_manifest_fetch(), "a seeded pending flag must not prevent the first request");
}

#[tokio::test]
async fn reloaded_pending_addons_without_a_job_remain_eligible_for_fetching() {
    let app = app();
    let reloaded = pending(&app, Some(&bare(true)));
    assert!(reloaded.is_refreshing);
    assert!(reloaded.needs_initial_manifest_fetch());
    assert!(!ManagedAddon { enabled: false, ..reloaded }.needs_initial_manifest_fetch());
}

#[tokio::test]
async fn an_existing_resolved_manifest_is_kept_and_marked_settled() {
    let app = app();
    let manifest = AddonManifestParser::parse(
        URL,
        r#"{"id":"existing","name":"Existing","version":"1.0.0","types":["movie"]}"#,
    )
    .expect("manifest");
    let existing = ManagedAddon { manifest: Some(manifest), ..bare(true) };
    let addon = pending(&app, Some(&existing));
    assert_eq!(addon.manifest.as_ref().map(|m| m.id.as_str()), Some("existing"));
    assert!(!addon.is_refreshing);
    assert!(!addon.needs_initial_manifest_fetch());
}
