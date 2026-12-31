//! WatchedModelsTest, WatchProgressSourceProjectionTest and ContinueWatchingMarkWatchedTest.

use nuvio_engine::library::CLOUD_LIBRARY_CONTENT_TYPE;
use nuvio_engine::tracking::{TrackingProviderId, WatchProgressSource};
use nuvio_engine::watch::release_date::parse_zoned_iso_date_time_to_epoch_ms;
use nuvio_engine::watch::watched_models::normalize_watched_marked_at_epoch_ms;
use nuvio_engine::watch::{project_watch_progress_source_entries, ContinueWatchingItem, WatchProgressEntry};
use serde_json::json;

#[test]
fn a_compact_watched_timestamp_becomes_epoch_milliseconds() {
    let expected = parse_zoned_iso_date_time_to_epoch_ms("2026-04-25T10:02:00Z").expect("date");
    assert_eq!(normalize_watched_marked_at_epoch_ms(20260425100200), expected);
}

#[test]
fn an_epoch_watched_timestamp_is_unchanged() {
    assert_eq!(normalize_watched_marked_at_epoch_ms(1_778_060_222_000), 1_778_060_222_000);
}

#[test]
fn remote_watched_sources_carry_their_provider() {
    assert_eq!(WatchProgressSource::Simkl.provider_id(), Some(TrackingProviderId::Simkl));
    assert_eq!(WatchProgressSource::NuvioSync.provider_id(), None);
}

fn entry(parent: &str, updated: i64) -> WatchProgressEntry {
    serde_json::from_value(json!({
        "contentType": "series", "parentMetaId": parent, "parentMetaType": "series",
        "videoId": format!("{parent}:1:1"), "title": parent, "seasonNumber": 1, "episodeNumber": 1,
        "lastPositionMs": 10, "durationMs": 100, "lastUpdatedEpochMs": updated,
    }))
    .expect("entry")
}

#[test]
fn a_remote_source_excludes_every_nuvio_entry() {
    let nuvio = vec![entry("shared", 200), entry("nuvio-only", 300)];
    let provider = vec![entry("shared", 100)];
    for source in [WatchProgressSource::Mdblist, WatchProgressSource::Simkl] {
        assert_eq!(project_watch_progress_source_entries(&source, &nuvio, &provider), provider);
    }
}

#[test]
fn the_nuvio_source_excludes_every_provider_entry() {
    let nuvio = vec![entry("nuvio", 1)];
    let provider = vec![entry("provider", 1)];
    assert_eq!(project_watch_progress_source_entries(&WatchProgressSource::NuvioSync, &nuvio, &provider), nuvio);
}

fn item() -> ContinueWatchingItem {
    ContinueWatchingItem {
        parent_meta_id: "tt1".to_string(),
        parent_meta_type: "series".to_string(),
        video_id: "tt1:1:2".to_string(),
        title: "Show".to_string(),
        background: Some("background".to_string()),
        poster: Some("poster".to_string()),
        season_number: Some(1),
        episode_number: Some(2),
        episode_title: Some("Pilot".to_string()),
        episode_thumbnail: Some("thumb".to_string()),
        ..Default::default()
    }
}

fn movie() -> ContinueWatchingItem {
    ContinueWatchingItem {
        parent_meta_type: "movie".to_string(),
        season_number: None,
        episode_number: None,
        ..item()
    }
}

#[test]
fn in_progress_items_and_aired_next_up_can_be_marked_watched() {
    assert!(item().can_mark_watched());
    assert!(movie().can_mark_watched());
    let aired = ContinueWatchingItem { is_next_up: true, released: Some("2020-01-01".to_string()), ..item() };
    assert!(aired.can_mark_watched());
}

#[test]
fn upcoming_next_up_and_cloud_items_cannot_be_marked_watched() {
    let upcoming = ContinueWatchingItem { is_next_up: true, released: Some("2999-01-01".to_string()), ..item() };
    assert!(!upcoming.can_mark_watched());
    let cloud = ContinueWatchingItem { parent_meta_type: CLOUD_LIBRARY_CONTENT_TYPE.to_string(), ..item() };
    assert!(!cloud.can_mark_watched());
}

#[test]
fn an_episode_becomes_a_watched_item_for_that_episode() {
    let watched = item().to_watched_item(5);
    assert_eq!(watched.id, "tt1");
    assert_eq!(watched.r#type, "series");
    assert_eq!(watched.name, "Pilot");
    assert_eq!(watched.poster.as_deref(), Some("thumb"));
    assert_eq!(watched.season, Some(1));
    assert_eq!(watched.episode, Some(2));
    assert_eq!(watched.video_id.as_deref(), Some("tt1:1:2"));
    assert_eq!(watched.marked_at_epoch_ms, 5);
}

#[test]
fn a_movie_keeps_its_title_without_episode_numbers() {
    let watched = ContinueWatchingItem { episode_title: None, episode_thumbnail: None, ..movie() }.to_watched_item(0);
    assert_eq!(watched.name, "Show");
    assert_eq!(watched.poster.as_deref(), Some("background"));
    assert_eq!(watched.season, None);
    assert_eq!(watched.episode, None);
}
