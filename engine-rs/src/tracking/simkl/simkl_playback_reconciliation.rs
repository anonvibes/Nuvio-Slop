//! SimklPlaybackReconciliation.kt.
use std::collections::HashSet;

use crate::tracking::tracking_media::{parse_tracking_external_ids, TrackingExternalIds};
use crate::watch::{WatchProgressEntry, WatchedItem};

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_projections::*;
use super::simkl_sync_models::*;

pub fn reconcile_watched_playback(preference: SimklAnimeIdPreference, mut snapshot: SimklSyncSnapshot) -> SimklSyncSnapshot {
    if snapshot.playback.is_empty() {
        return snapshot;
    }
    let watched = to_simkl_watched_projection(&snapshot, preference).items;
    let entries = &snapshot.entries;
    snapshot.playback.retain(|session| {
        !to_watch_progress_entry(session, entries, preference).is_some_and(|progress| {
            entries.iter().any(|e| hides_playback(e, &progress, preference))
                || watched.iter().any(|w| supersedes(w, &progress))
        })
    });
    snapshot
}

pub struct SimklHiddenContentIndex {
    /// What the index was built from, to know when it is stale.
    source: Vec<SimklLibraryEntry>,
    preference: SimklAnimeIdPreference,
    pub canonical_content_ids: HashSet<String>,
    canonical_identity_keys: HashSet<String>,
    external_identity_keys: HashSet<String>,
}

impl SimklHiddenContentIndex {
    pub fn build(snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> Self {
        let mut canonical = HashSet::new();
        let mut external = HashSet::new();
        for entry in &snapshot.entries {
            if !hides_continue_watching(entry.status) {
                continue;
            }
            let Some(media) = entry.media() else { continue };
            canonical.extend(canonical_content_id_with(media, preference));
            external.extend(identity_keys(&to_tracking_external_ids(media)));
        }
        Self {
            source: snapshot.entries.clone(),
            preference,
            canonical_identity_keys: canonical.iter().map(|c| fold_ignore_case(c)).collect(),
            canonical_content_ids: canonical,
            external_identity_keys: external,
        }
    }

    pub fn is_current(&self, snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> bool {
        self.preference == preference && self.source == snapshot.entries
    }

    pub fn contains(&self, content_id: &str) -> bool {
        self.canonical_identity_keys.contains(&fold_ignore_case(content_id))
            || identity_keys(&parse_tracking_external_ids(Some(content_id)))
                .iter()
                .any(|k| self.external_identity_keys.contains(k))
    }
}

fn identity_keys(ids: &TrackingExternalIds) -> Vec<String> {
    let text = |prefix: &str, v: &Option<String>| {
        v.as_ref().filter(|s| !s.trim().is_empty()).map(|s| format!("{prefix}:{}", fold_ignore_case(s)))
    };
    let number = |prefix: &str, v: Option<i64>| v.map(|v| format!("{prefix}:{v}"));
    [
        number("simkl", ids.simkl),
        text("imdb", &ids.imdb),
        number("tmdb", ids.tmdb),
        text("tvdb", &ids.tvdb),
        number("mal", ids.mal),
        number("anidb", ids.anidb),
        number("anilist", ids.anilist),
        number("kitsu", ids.kitsu),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub fn hides_continue_watching(status: Option<SimklListStatus>) -> bool {
    matches!(status, Some(SimklListStatus::OnHold) | Some(SimklListStatus::Dropped))
}

fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn supersedes(item: &WatchedItem, progress: &WatchProgressEntry) -> bool {
    if !eq_ignore_case(&item.r#type, &progress.content_type)
        || item.season != progress.season_number
        || item.episode != progress.episode_number
    {
        return false;
    }
    let same_provider_item = item.tracking_provider_item_id.as_deref().filter(|s| !s.trim().is_empty()).is_some_and(|a| {
        progress.tracking_provider_item_id.as_deref().is_some_and(|b| eq_ignore_case(a, b))
    });
    (same_provider_item || eq_ignore_case(&item.id, &progress.parent_meta_id))
        && item.marked_at_epoch_ms >= progress.last_updated_epoch_ms
}

fn hides_playback(entry: &SimklLibraryEntry, progress: &WatchProgressEntry, preference: SimklAnimeIdPreference) -> bool {
    let provider_item = entry.media().and_then(simkl_tracking_provider_item_id);
    let same_provider_item = provider_item.as_deref().is_some_and(|a| {
        progress.tracking_provider_item_id.as_deref().is_some_and(|b| eq_ignore_case(a, b))
    });
    if !same_provider_item && !matches_content_id(entry, &progress.parent_meta_id, preference) {
        return false;
    }
    if hides_continue_watching(entry.status) {
        true
    } else if entry.status == Some(SimklListStatus::Completed) {
        parse_simkl_utc_epoch_ms(entry.last_watched_at.as_deref()).is_some_and(|at| at >= progress.last_updated_epoch_ms)
    } else {
        false
    }
}

/// SimklPlaybackReconciliationTest.kt.
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Map};

    const BEFORE: &str = "2024-04-30T22:13:00Z";
    const AFTER: &str = "2024-04-30T22:14:00Z";

    fn media(id: i64, imdb: Option<&str>, tvdb: Option<&str>) -> SimklMedia {
        let mut ids = Map::new();
        ids.insert("simkl".into(), json!(id));
        if let Some(imdb) = imdb {
            ids.insert("imdb".into(), json!(imdb));
        }
        if let Some(tvdb) = tvdb {
            ids.insert("tvdb".into(), json!(tvdb));
        }
        SimklMedia { title: Some(format!("Title {id}")), runtime: Some(50), ids, ..Default::default() }
    }

    fn show() -> SimklMedia {
        media(39687, Some("tt4574334"), None)
    }

    fn watched_episode_entry(media: SimklMedia, season: i32, episode: i32, watched_at: &str) -> SimklLibraryEntry {
        SimklLibraryEntry {
            media_type: SimklMediaType::Shows,
            status: Some(SimklListStatus::Watching),
            show: Some(media),
            seasons: vec![SimklSeason {
                number: Some(season),
                episodes: vec![SimklEpisode {
                    number: Some(episode),
                    watched_at: Some(watched_at.to_string()),
                    ..Default::default()
                }],
            }],
            ..Default::default()
        }
    }

    fn episode_playback(playback_media: SimklMedia, season: i32, episode: i32, paused_at: &str) -> SimklPlaybackSession {
        SimklPlaybackSession {
            id: Some(12345),
            progress: 62.5,
            paused_at: Some(paused_at.to_string()),
            r#type: Some("episode".to_string()),
            episode: Some(SimklPlaybackEpisode { season: Some(season), number: Some(episode), ..Default::default() }),
            show: Some(playback_media),
            ..Default::default()
        }
    }

    fn snapshot(entries: Vec<SimklLibraryEntry>, playback: Vec<SimklPlaybackSession>) -> SimklSyncSnapshot {
        SimklSyncSnapshot { entries, playback, ..Default::default() }
    }

    fn reconcile(snapshot: &SimklSyncSnapshot) -> SimklSyncSnapshot {
        reconcile_watched_playback(SimklAnimeIdPreference::Imdb, snapshot.clone())
    }

    fn episode_snapshot(watched_at: &str, paused_at: &str) -> SimklSyncSnapshot {
        snapshot(
            vec![watched_episode_entry(show(), 1, 5, watched_at)],
            vec![episode_playback(show(), 1, 5, paused_at)],
        )
    }

    #[test]
    fn newer_watched_episode_discards_stale_playback() {
        assert!(reconcile(&episode_snapshot(AFTER, BEFORE)).playback.is_empty());
    }

    #[test]
    fn equal_watched_timestamp_discards_playback() {
        assert!(reconcile(&episode_snapshot(BEFORE, BEFORE)).playback.is_empty());
    }

    #[test]
    fn newer_playback_remains_as_a_rewatch() {
        let snapshot = episode_snapshot(BEFORE, AFTER);

        assert_eq!(snapshot.playback, reconcile(&snapshot).playback);
    }

    #[test]
    fn watched_episode_does_not_discard_another_episode() {
        let snapshot = snapshot(
            vec![watched_episode_entry(show(), 1, 5, AFTER)],
            vec![episode_playback(show(), 1, 4, BEFORE)],
        );

        assert_eq!(snapshot.playback, reconcile(&snapshot).playback);
    }

    #[test]
    fn provider_identity_reconciles_different_canonical_ids() {
        let snapshot = snapshot(
            vec![watched_episode_entry(show(), 1, 5, AFTER)],
            vec![episode_playback(media(39687, None, Some("305288")), 1, 5, BEFORE)],
        );
        let progress = to_watch_progress_entry(&snapshot.playback[0], &[], SimklAnimeIdPreference::Imdb);

        assert_eq!(progress.map(|entry| entry.parent_meta_id), Some("tvdb:305288".to_string()));
        assert!(reconcile(&snapshot).playback.is_empty());
    }

    #[test]
    fn mapped_anime_coordinates_reconcile_the_same_episode() {
        let anime_media = media(439744, Some("tt2560140"), None);
        let snapshot = snapshot(
            vec![SimklLibraryEntry {
                media_type: SimklMediaType::Anime,
                status: Some(SimklListStatus::Watching),
                show: Some(anime_media.clone()),
                seasons: vec![SimklSeason {
                    number: Some(1),
                    episodes: vec![SimklEpisode {
                        number: Some(4),
                        watched_at: Some(AFTER.to_string()),
                        tvdb: Some(SimklEpisodeMapping { season: Some(2), episode: Some(4) }),
                    }],
                }],
                ..Default::default()
            }],
            vec![SimklPlaybackSession {
                id: Some(12345),
                progress: 62.5,
                paused_at: Some(BEFORE.to_string()),
                r#type: Some("episode".to_string()),
                episode: Some(SimklPlaybackEpisode {
                    season: Some(1),
                    number: Some(4),
                    tvdb_season: Some(2),
                    tvdb_number: Some(4),
                    ..Default::default()
                }),
                anime: Some(anime_media),
                ..Default::default()
            }],
        );

        assert!(reconcile(&snapshot).playback.is_empty());
    }

    fn movie_snapshot(watched_at: &str, paused_at: &str) -> SimklSyncSnapshot {
        let movie = media(53536, Some("tt0181852"), None);
        snapshot(
            vec![SimklLibraryEntry {
                media_type: SimklMediaType::Movies,
                status: Some(SimklListStatus::Completed),
                last_watched_at: Some(watched_at.to_string()),
                movie: Some(movie.clone()),
                ..Default::default()
            }],
            vec![SimklPlaybackSession {
                id: Some(12345),
                progress: 62.5,
                paused_at: Some(paused_at.to_string()),
                r#type: Some("movie".to_string()),
                movie: Some(movie),
                ..Default::default()
            }],
        )
    }

    #[test]
    fn newer_watched_movie_discards_stale_playback() {
        assert!(reconcile(&movie_snapshot(AFTER, BEFORE)).playback.is_empty());
    }

    #[test]
    fn newer_movie_playback_remains_as_a_rewatch() {
        let snapshot = movie_snapshot(BEFORE, AFTER);

        assert_eq!(snapshot.playback, reconcile(&snapshot).playback);
    }

    fn completed_series_snapshot(watched_at: &str, paused_at: &str) -> SimklSyncSnapshot {
        snapshot(
            vec![SimklLibraryEntry {
                media_type: SimklMediaType::Shows,
                status: Some(SimklListStatus::Completed),
                last_watched_at: Some(watched_at.to_string()),
                show: Some(show()),
                ..Default::default()
            }],
            vec![episode_playback(show(), 1, 5, paused_at)],
        )
    }

    #[test]
    fn newer_completed_series_summary_discards_stale_episode_playback() {
        assert!(reconcile(&completed_series_snapshot(AFTER, BEFORE)).playback.is_empty());
    }

    #[test]
    fn newer_episode_playback_remains_after_completed_series_summary() {
        let snapshot = completed_series_snapshot(BEFORE, AFTER);

        assert_eq!(snapshot.playback, reconcile(&snapshot).playback);
    }

    fn hidden_series_snapshot(
        status: SimklListStatus,
        entry_media: SimklMedia,
        playback_media: SimklMedia,
    ) -> SimklSyncSnapshot {
        snapshot(
            vec![SimklLibraryEntry {
                media_type: SimklMediaType::Shows,
                status: Some(status),
                show: Some(entry_media),
                ..Default::default()
            }],
            vec![episode_playback(playback_media, 1, 5, AFTER)],
        )
    }

    fn assert_hidden_series_discards(status: SimklListStatus) {
        let snapshot = hidden_series_snapshot(status, show(), media(39687, None, Some("305288")));
        let index = SimklHiddenContentIndex::build(&snapshot, SimklAnimeIdPreference::Imdb);

        assert!(reconcile(&snapshot).playback.is_empty());
        assert!(index.contains("tt4574334"));
        assert_eq!(index.canonical_content_ids, HashSet::from(["tt4574334".to_string()]));
    }

    #[test]
    fn dropped_series_discards_playback_using_provider_identity() {
        assert_hidden_series_discards(SimklListStatus::Dropped);
    }

    #[test]
    fn on_hold_series_discards_playback_using_provider_identity() {
        assert_hidden_series_discards(SimklListStatus::OnHold);
    }

    #[test]
    fn different_dropped_series_does_not_discard_playback() {
        let snapshot =
            hidden_series_snapshot(SimklListStatus::Dropped, media(11111, Some("tt1111111"), None), show());
        let index = SimklHiddenContentIndex::build(&snapshot, SimklAnimeIdPreference::Imdb);

        assert_eq!(snapshot.playback, reconcile(&snapshot).playback);
        assert!(!index.contains("tt4574334"));
        assert_eq!(index.canonical_content_ids, HashSet::from(["tt1111111".to_string()]));
    }

    #[test]
    fn snapshot_without_a_conflict_is_returned_unchanged() {
        let snapshot = snapshot(Vec::new(), vec![episode_playback(show(), 1, 5, BEFORE)]);

        assert_eq!(snapshot, reconcile(&snapshot));
    }
}

/// SimklHiddenContentIndexTest.kt, without the case that counts how often the list is read.
#[cfg(test)]
mod hidden_index_tests {
    use super::*;
    use serde_json::{json, Value};

    fn preference() -> SimklAnimeIdPreference {
        SimklAnimeIdPreference::from_storage(None)
    }

    fn media(ids: Value) -> SimklMedia {
        SimklMedia { ids: ids.as_object().cloned().expect("ids"), ..Default::default() }
    }

    fn entry(status: Option<SimklListStatus>, ids: Value) -> SimklLibraryEntry {
        SimklLibraryEntry { status, show: Some(media(ids)), ..Default::default() }
    }

    fn snapshot(entries: Vec<SimklLibraryEntry>) -> SimklSyncSnapshot {
        SimklSyncSnapshot { entries, ..Default::default() }
    }

    fn index(snapshot: &SimklSyncSnapshot) -> SimklHiddenContentIndex {
        SimklHiddenContentIndex::build(snapshot, preference())
    }

    fn scanned(snapshot: &SimklSyncSnapshot, content_id: &str) -> bool {
        snapshot
            .entries
            .iter()
            .any(|e| hides_continue_watching(e.status) && matches_content_id(e, content_id, preference()))
    }

    #[test]
    fn hidden_index_preserves_scan_matching_for_every_status_and_external_id_alias() {
        let ids = json!({
            "imdb": "tt1234567", "tmdb": "00123", "tvdb": "00SeriesI", "simkl_id": "00456",
            "mal": "00789", "anidb": "00101", "anilist": "00202", "kitsu": "00303"
        });
        let matching = [
            "tt1234567", "TT1234567", " tt1234567:1:2 ", "IMDB:TT1234567:1:2",
            "tmdb:123", "TMDB:000123:1:2", "tmdb:+123",
            "tvdb:00SeriesI", "TVDB:00seriesı:1:2", "tvdb:00seriesİ",
            "simkl:456", "SIMKL:000456:1:2", "simkl:+456",
            "mal:789", "MAL:000789:3", "anidb:101", "ANIDB:00101:3",
            "anilist:202", "ANILIST:00202:3", "kitsu:303", "KITSU:00303:3",
        ];
        let unmatched = [
            "", "123", "456", "trakt:456", "tt7654321", "imdb:1234567",
            "tmdb:456", "tvdb:SeriesI", "mal:303", "kitsu:789", "simkl:invalid",
        ];
        let mut statuses: Vec<Option<SimklListStatus>> = SimklListStatus::ENTRIES.into_iter().map(Some).collect();
        statuses.push(None);
        for status in statuses {
            let mut anime = entry(status, ids.clone());
            anime.media_type = SimklMediaType::Anime;
            let library = snapshot(vec![
                anime,
                SimklLibraryEntry { status: Some(SimklListStatus::Dropped), ..Default::default() },
            ]);
            let built = index(&library);
            let hidden = matches!(status, Some(SimklListStatus::OnHold) | Some(SimklListStatus::Dropped));
            for id in matching.iter().chain(unmatched.iter()) {
                assert_eq!(built.contains(id), scanned(&library, id), "{status:?}: {id}");
            }
            for id in matching {
                assert_eq!(built.contains(id), hidden, "{status:?}: {id}");
            }
            for id in unmatched {
                assert!(!built.contains(id), "{status:?}: {id}");
            }
        }
    }

    #[test]
    fn canonical_ids_retain_exact_matching_when_their_external_value_cannot_be_parsed() {
        let library = snapshot(vec![
            entry(Some(SimklListStatus::Dropped), json!({ "tmdb": "invalid-id" })),
            entry(Some(SimklListStatus::OnHold), json!({ "imdb": "tt7654321:custom" })),
        ]);
        let built = index(&library);
        for id in [
            "tmdb:invalid-id", "TMDB:INVALID-ID", "tmdb:invalid-id:1:2", " tmdb:invalid-id ",
            "tt7654321:custom", "TT7654321:CUSTOM", "imdb:tt7654321:custom", "tt7654321",
        ] {
            assert_eq!(built.contains(id), scanned(&library, id), "{id}");
        }
        assert!(built.contains("TMDB:INVALID-ID"));
        assert!(!built.contains("imdb:tt7654321:custom"));
    }

    #[test]
    fn new_snapshots_replace_hidden_status_and_profile_identities() {
        let hidden = |id: &str| entry(Some(SimklListStatus::Dropped), json!({ "imdb": id }));
        let dropped = snapshot(vec![hidden("tt1234567")]);
        let built = index(&dropped);
        assert!(built.contains("tt1234567"));
        assert!(built.is_current(&dropped, preference()));

        let mut watching = dropped.clone();
        watching.entries[0].status = Some(SimklListStatus::Watching);
        assert!(!built.is_current(&watching, preference()));
        assert!(!index(&watching).contains("tt1234567"));
        assert!(index(&watching).canonical_content_ids.is_empty());

        let mut on_hold = watching.clone();
        on_hold.entries[0].status = Some(SimklListStatus::OnHold);
        assert!(index(&on_hold).contains("tt1234567"));

        let other_profile = snapshot(vec![hidden("tt7654321")]);
        assert!(!index(&other_profile).contains("tt1234567"));
        assert!(index(&other_profile).contains("tt7654321"));
        assert!(!index(&SimklSyncSnapshot::default()).contains("tt7654321"));
    }
}
