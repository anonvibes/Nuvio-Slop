//! SimklMutationReconciliation.kt.
use crate::tracking::tracking_media::{TrackingMediaKind, TrackingMediaReference};

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_mutation_receipt::*;
use super::simkl_mutation_repository::epoch_ms_to_utc_iso;
use super::simkl_playback_reconciliation::reconcile_watched_playback;
use super::simkl_rewatch_runs::derive_simkl_rewatch_runs;
use super::simkl_scrobble_reconciliation::{apply_scrobble_result, matches_target};
use super::simkl_scrobble_result::*;
use super::simkl_sync_models::*;

pub fn apply_mutation_receipt(
    snapshot: &SimklSyncSnapshot,
    receipt: &SimklMutationReceipt,
    committed_at_epoch_ms: i64,
    preference: SimklAnimeIdPreference,
) -> SimklSyncSnapshot {
    let Some(committed_at) = epoch_ms_to_utc_iso(committed_at_epoch_ms) else { return snapshot.clone() };
    let updated = match &receipt.mutation {
        SimklCommittedMutation::MoveToList(items) => with_list_mutations(snapshot, items, &committed_at),
        SimklCommittedMutation::AddToHistory(items) => with_history_mutations(snapshot, items, committed_at_epoch_ms, preference),
        SimklCommittedMutation::RemoveFromHistory(items, None) => without_history(snapshot, items),
        SimklCommittedMutation::RemoveFromHistory(items, Some(id)) => without_rewatch(snapshot, items, *id, preference),
    };
    reconcile_watched_playback(preference, updated)
}

fn index_of_matching_media(entries: &[SimklLibraryEntry], target: &SimklMedia) -> Option<usize> {
    entries.iter().position(|e| e.media().is_some_and(|m| matches_target(m, target)))
}

fn trimmed_poster(reference: &TrackingMediaReference) -> Option<String> {
    reference.poster_url.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn with_list_mutations(snapshot: &SimklSyncSnapshot, mutations: &[SimklResolvedListMutation], committed_at: &str) -> SimklSyncSnapshot {
    if mutations.is_empty() {
        return snapshot.clone();
    }
    let mut updated = snapshot.entries.clone();
    for mutation in mutations {
        let media = merge_missing(&mutation.response_media, Some(&to_simkl_media(&mutation.request)));
        let index = index_of_matching_media(&updated, &media);
        let existing = index.map(|i| updated[i].clone());
        let media_type = existing
            .as_ref()
            .map(|e| e.media_type)
            .or(mutation.resolved_media_type)
            .unwrap_or_else(|| to_simkl_media_type(mutation.request.kind));
        let merged = merge_missing(&media, existing.as_ref().and_then(|e| e.media()));
        let base = existing.clone().unwrap_or_default();
        let entry = SimklLibraryEntry {
            media_type,
            anime_type: mutation.anime_type.clone().or(base.anime_type.clone()),
            local_poster_url: base.local_poster_url.clone().or_else(|| trimmed_poster(&mutation.request)),
            added_to_watchlist_at: base.added_to_watchlist_at.clone().or_else(|| Some(committed_at.to_string())),
            status: Some(mutation.status),
            show: (media_type != SimklMediaType::Movies).then(|| merged.clone()),
            movie: (media_type == SimklMediaType::Movies).then_some(merged),
            ..base
        };
        match index {
            Some(index) => updated[index] = entry,
            None => updated.push(entry),
        }
    }
    SimklSyncSnapshot { entries: updated, ..snapshot.clone() }
}

fn with_history_mutations(
    snapshot: &SimklSyncSnapshot,
    mutations: &[SimklResolvedHistoryMutation],
    committed_at_epoch_ms: i64,
    preference: SimklAnimeIdPreference,
) -> SimklSyncSnapshot {
    let mut updated = snapshot.clone();
    for mutation in mutations {
        let request = &mutation.request;
        let media_type = mutation.media_type.unwrap_or_else(|| to_simkl_media_type(request.media.kind));
        let result = SimklScrobbleResult {
            outcome: SimklScrobbleOutcome::Scrobble,
            playback_id: None,
            progress: 100.0,
            media_type,
            media: to_simkl_media(&request.media),
            episode: request.media.episode.as_ref().map(|e| SimklPlaybackEpisode {
                season: e.season,
                number: Some(e.number),
                title: e.title.clone(),
                ..Default::default()
            }),
            watched_at: request.watched_at_epoch_ms.and_then(epoch_ms_to_utc_iso),
            rewatch_id: None,
            rewatch_status: None,
        };
        updated = apply_scrobble_result(&updated, &result, committed_at_epoch_ms, preference);
        with_resolved_history_status(&mut updated, mutation);
    }
    updated
}

fn with_resolved_history_status(snapshot: &mut SimklSyncSnapshot, mutation: &SimklResolvedHistoryMutation) {
    let target = to_simkl_media(&mutation.request.media);
    let Some(index) = index_of_matching_media(&snapshot.entries, &target) else { return };
    let existing = snapshot.entries[index].clone();
    let media_type = mutation.media_type.unwrap_or(existing.media_type);
    let media = existing.media().cloned().unwrap_or(target);
    snapshot.entries[index] = SimklLibraryEntry {
        media_type,
        status: mutation.status.or(existing.status),
        anime_type: mutation.anime_type.clone().or(existing.anime_type.clone()),
        local_poster_url: existing.local_poster_url.clone().or_else(|| trimmed_poster(&mutation.request.media)),
        show: (media_type != SimklMediaType::Movies).then(|| media.clone()),
        movie: (media_type == SimklMediaType::Movies).then_some(media),
        ..existing
    };
}

fn without_history(snapshot: &SimklSyncSnapshot, mutations: &[TrackingMediaReference]) -> SimklSyncSnapshot {
    if mutations.is_empty() {
        return snapshot.clone();
    }
    let mut updated = snapshot.entries.clone();
    for mutation in mutations {
        let target = to_simkl_media(mutation);
        let matches = |e: &SimklLibraryEntry| e.media().is_some_and(|m| matches_target(m, &target));
        match &mutation.episode {
            Some(episode) if mutation.kind != TrackingMediaKind::Movie => {
                for entry in updated.iter_mut().filter(|e| matches(e)) {
                    without_watched_episode(entry, episode.season, episode.number, false);
                }
            }
            _ => updated.retain(|e| !matches(e)),
        }
    }
    SimklSyncSnapshot { entries: updated, ..snapshot.clone() }
}

/// Drops the episodes from the named rewatch session. The library entries are left alone: the
/// original watch is what keeps the watched check while the run is open.
fn without_rewatch(
    snapshot: &SimklSyncSnapshot,
    mutations: &[TrackingMediaReference],
    rewatch_id: i64,
    preference: SimklAnimeIdPreference,
) -> SimklSyncSnapshot {
    if mutations.is_empty() {
        return snapshot.clone();
    }
    let mut sessions = snapshot.rewatch_sessions.clone();
    for mutation in mutations {
        let target = to_simkl_media(mutation);
        let Some(episode) = &mutation.episode else { continue };
        for entry in sessions.iter_mut().filter(|e| {
            e.rewatch_id == Some(rewatch_id) && e.media().is_some_and(|m| matches_target(m, &target))
        }) {
            without_watched_episode(entry, episode.season, episode.number, true);
        }
    }
    SimklSyncSnapshot {
        rewatch_runs: derive_simkl_rewatch_runs(&sessions, !snapshot.rewatch_runs.is_empty(), preference),
        rewatch_sessions: sessions,
        ..snapshot.clone()
    }
}

/// `drop`: remove the episode from the list instead of only clearing its date (a rewatch session
/// dates an undated episode by its row, which would draw it as rewatched again).
fn without_watched_episode(entry: &mut SimklLibraryEntry, season: Option<i32>, number: i32, drop: bool) {
    let target_season = Some(season.unwrap_or(1));
    for candidate in &mut entry.seasons {
        // A flat anime session lists its episodes without a season, or as season 1.
        let season_number = candidate.number;
        let matches = |episode: &SimklEpisode| {
            let canonical = episode.number == Some(number)
                && (season_number == target_season || (season.is_none() && season_number.is_none()));
            let tvdb = episode.tvdb.as_ref().is_some_and(|t| {
                (t.season == target_season || (season.is_none() && t.season.is_none())) && t.episode == Some(number)
            });
            canonical || tvdb
        };
        if drop {
            candidate.episodes.retain(|e| !matches(e));
        } else {
            for episode in candidate.episodes.iter_mut().filter(|e| matches(e)) {
                episode.watched_at = None;
            }
        }
    }
    let watched: Vec<&String> =
        entry.seasons.iter().flat_map(|s| &s.episodes).filter_map(|e| e.watched_at.as_ref()).collect();
    let (last, count) = (watched.iter().max().map(|s| s.to_string()), watched.len() as i32);
    entry.last_watched_at = last;
    entry.watched_episodes_count = count;
}

/// Kotlin `SimklMutationReconciliationTest` and `SimklScrobbleReconciliationTest`.
#[cfg(test)]
mod reconciliation_tests {
    use super::*;
    use crate::tracking::tracking_media::{TrackingEpisode, TrackingExternalIds};
    use crate::tracking::tracking_writes::{TrackingHistoryItem, TrackingListStatus};
    use super::super::simkl_api_client::SimklApiResponse;
    use super::super::simkl_projections::{simkl_poster_url, to_simkl_library_projection, to_simkl_watched_projection};
    use serde_json::{json, Value};

    const PREF: SimklAnimeIdPreference = SimklAnimeIdPreference::Imdb;
    const POSTER: &str = "https://catalog.invalid/poster.webp";
    const COMMIT: i64 = 1_700_000_000_000;
    const LATER: i64 = 1_700_000_100_000;
    const COMMIT_ISO: &str = "2023-11-14T22:13:20Z";

    fn media(title: &str, ids: Value) -> SimklMedia {
        SimklMedia { title: Some(title.into()), year: Some(2010), ids: ids.as_object().cloned().unwrap_or_default(), ..Default::default() }
    }
    fn inception() -> SimklMedia { media("Inception", json!({"simkl": 472214, "imdb": "tt1375666"})) }
    fn walking_dead() -> SimklMedia { media("The Walking Dead", json!({"simkl": 2090, "imdb": "tt1520211"})) }
    fn anime(simkl: i64, mal: i64) -> SimklMedia {
        SimklMedia { year: Some(2013), ..media("Attack on Titan", json!({"simkl": simkl, "imdb": "tt2560140", "mal": mal})) }
    }

    fn movie_ref() -> TrackingMediaReference {
        serde_json::from_value(json!({"kind": TrackingMediaKind::Movie, "title": "Inception", "year": 2010,
            "ids": {"simkl": 472214, "imdb": "tt1375666"}}))
        .expect("movie")
    }
    fn show_ref(episode: Option<(Option<i32>, i32)>) -> TrackingMediaReference {
        TrackingMediaReference {
            kind: TrackingMediaKind::Show,
            title: Some("The Walking Dead".into()),
            ids: TrackingExternalIds { simkl: Some(2090), imdb: Some("tt1520211".into()), tvdb: Some("153021".into()), ..Default::default() },
            episode: episode.map(|(season, number)| TrackingEpisode {
                season, number, title: None, tmdb_id: None, tvdb_id: None, uses_tvdb_season_mapping: false,
            }),
            ..movie_ref()
        }
    }
    fn anime_ref(number: i32) -> TrackingMediaReference {
        TrackingMediaReference {
            kind: TrackingMediaKind::Anime,
            title: Some("Attack on Titan".into()),
            year: Some(2013),
            ids: TrackingExternalIds { simkl: Some(39687), mal: Some(16498), anidb: Some(9541), ..Default::default() },
            ..show_ref(Some((None, number)))
        }
    }

    fn response(body: Value) -> SimklApiResponse {
        SimklApiResponse { status: 201, body: body.to_string(), is_soft_success: false }
    }
    fn movie_added(to: &str) -> Value {
        json!({"added": {"movies": [{"to": to, "ids": {"simkl": 472214, "imdb": "tt1375666"}, "type": "movie"}], "shows": []},
            "not_found": {"movies": [], "shows": []}})
    }
    fn history_status(id: Value, kind: &str, answer: Value, episodes: i32, movies: i32) -> SimklApiResponse {
        response(json!({
            "added": {"movies": movies, "shows": 1 - movies, "episodes": episodes,
                "statuses": [{"request": {"ids": id, "type": kind}, "response": answer}]},
            "not_found": {"movies": [], "shows": [], "episodes": []},
        }))
    }
    fn history_item(media: TrackingMediaReference, at: Option<i64>) -> TrackingHistoryItem {
        TrackingHistoryItem::new(media, at)
    }
    fn movie_history_receipt(poster: &str) -> SimklMutationReceipt {
        let request = TrackingMediaReference { poster_url: Some(poster.into()), ..movie_ref() };
        to_history_mutation_receipt(
            &history_status(json!({"simkl": 472214, "imdb": "tt1375666"}), "movie",
                json!({"status": "completed", "simkl_type": "movie"}), 0, 1),
            &[history_item(request, None)],
        )
    }
    fn synced() -> SimklSyncSnapshot {
        SimklSyncSnapshot { is_initialized: true, watermark: Some("v1".into()), ..Default::default() }
    }
    fn apply(snapshot: &SimklSyncSnapshot, receipt: &SimklMutationReceipt, at: i64) -> SimklSyncSnapshot {
        apply_mutation_receipt(snapshot, receipt, at, PREF)
    }

    #[test]
    fn a_list_response_commits_the_servers_status_without_moving_the_watermark() {
        let receipt = to_list_mutation_receipt(&response(movie_added("completed")), &[movie_ref()]);
        let updated = apply(&synced(), &receipt, COMMIT);
        assert_eq!(updated.watermark.as_deref(), Some("v1"));
        assert_eq!(updated.entries.len(), 1);
        assert_eq!(updated.entries[0].status, Some(SimklListStatus::Completed));
        assert_eq!(updated.entries[0].media().and_then(|m| simkl_id_value(&m.ids)).as_deref(), Some("472214"));
        assert!(!receipt.requires_reconciliation);
        assert_eq!(receipt.result.resolved_list_statuses(), vec![TrackingListStatus::Completed]);
    }

    #[test]
    fn a_list_response_keeps_the_catalog_poster_and_commits_only_added_items() {
        let request = TrackingMediaReference { poster_url: Some(POSTER.into()), ..movie_ref() };
        let receipt = to_list_mutation_receipt(&response(movie_added("plantowatch")), &[request]);
        let updated = apply(&SimklSyncSnapshot::default(), &receipt, COMMIT);
        assert_eq!(updated.entries[0].local_poster_url.as_deref(), Some(POSTER));
        assert_eq!(to_simkl_library_projection(&updated, PREF).items[0].poster.as_deref(), Some(POSTER));

        let missing = TrackingMediaReference {
            title: Some("Missing".into()),
            ids: TrackingExternalIds { imdb: Some("tt0000000".into()), ..Default::default() },
            ..movie_ref()
        };
        let mut body = movie_added("plantowatch");
        body["not_found"]["movies"] = json!([{"title": "Missing", "ids": {"imdb": "tt0000000"}}]);
        let receipt = to_list_mutation_receipt(&response(body), &[movie_ref(), missing]);
        let updated = apply(&SimklSyncSnapshot::default(), &receipt, COMMIT);
        assert_eq!(updated.entries.len(), 1);
        assert_eq!(updated.entries[0].status, Some(SimklListStatus::PlanToWatch));
        assert_eq!(receipt.result.not_found_count, 1);
        assert!(!receipt.result.is_complete());
    }

    #[test]
    fn a_newly_watched_movie_has_a_poster_and_existing_artwork_survives() {
        let snapshot = SimklSyncSnapshot { last_checked_at_epoch_ms: Some(COMMIT), ..synced() };
        let receipt = movie_history_receipt(POSTER);
        let updated = apply(&snapshot, &receipt, LATER);
        let projection = to_simkl_library_projection(&updated, PREF);
        assert_eq!(projection.items[0].id, "tt1375666");
        assert_eq!(projection.items[0].list_keys.iter().map(String::as_str).collect::<Vec<_>>(), ["simkl:status:completed"]);
        assert_eq!(projection.items[0].poster.as_deref(), Some(POSTER));
        assert_eq!(updated.entries[0].media().and_then(|m| m.poster.clone()), None);
        assert_eq!(updated.watermark.as_deref(), Some("v1"));
        assert_eq!(updated.last_checked_at_epoch_ms, Some(COMMIT));
        assert!(!receipt.requires_reconciliation);

        let existing = "https://catalog.invalid/existing.webp";
        for simkl_poster in [None, Some("movie-poster")] {
            let snapshot = SimklSyncSnapshot {
                entries: vec![SimklLibraryEntry {
                    media_type: SimklMediaType::Movies,
                    status: Some(SimklListStatus::PlanToWatch),
                    local_poster_url: Some(existing.into()),
                    movie: Some(SimklMedia { poster: simkl_poster.map(str::to_string), ..inception() }),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let updated = apply(&snapshot, &movie_history_receipt("https://catalog.invalid/new.webp"), LATER);
            assert_eq!(updated.entries[0].local_poster_url.as_deref(), Some(existing));
            let expected = simkl_poster_url(simkl_poster).unwrap_or_else(|| existing.to_string());
            assert_eq!(to_simkl_library_projection(&updated, PREF).items[0].poster.as_deref(), Some(expected.as_str()));
        }
    }

    #[test]
    fn a_history_response_records_the_episode_and_anime_class_locally() {
        let receipt = to_history_mutation_receipt(
            &history_status(json!({"simkl": 39687, "mal": 16498}), "show",
                json!({"status": "watching", "simkl_type": "anime", "anime_type": "tv"}), 1, 0),
            &[history_item(anime_ref(3), Some(COMMIT))],
        );
        let updated = apply(&synced(), &receipt, LATER);
        let entry = &updated.entries[0];
        assert_eq!(updated.watermark.as_deref(), Some("v1"));
        assert_eq!(entry.media_type, SimklMediaType::Anime);
        assert_eq!(entry.status, Some(SimklListStatus::Watching));
        assert_eq!(entry.anime_type.as_deref(), Some("tv"));
        assert_eq!(entry.seasons[0].episodes[0].watched_at.as_deref(), Some(COMMIT_ISO));
        // The refresh keeps the optimistic Continue Watching row current after an anime episode.
        assert!(receipt.requires_reconciliation);
    }

    #[test]
    fn whole_show_adds_and_episode_removals_still_reconcile() {
        let receipt = to_history_mutation_receipt(
            &history_status(json!({"simkl": 2090}), "show", json!({"status": "watching", "simkl_type": "tv"}), 6, 0),
            &[history_item(show_ref(None), None)],
        );
        assert!(receipt.requires_reconciliation);

        let receipt = to_history_removal_receipt(
            &response(json!({"deleted": {"movies": 0, "shows": 0, "episodes": 1}, "not_found": {"movies": [], "shows": []}})),
            &[show_ref(Some((Some(1), 2)))], None);
        let snapshot = SimklSyncSnapshot {
            entries: vec![SimklLibraryEntry {
                media_type: SimklMediaType::Shows,
                status: Some(SimklListStatus::Watching),
                last_watched_at: Some(COMMIT_ISO.into()),
                watched_episodes_count: 1,
                show: Some(walking_dead()),
                seasons: vec![SimklSeason {
                    number: Some(1),
                    episodes: vec![SimklEpisode { number: Some(2), watched_at: Some(COMMIT_ISO.into()), ..Default::default() }],
                }],
                ..Default::default()
            }],
            ..synced()
        };
        let updated = apply(&snapshot, &receipt, LATER);
        assert_eq!(updated.watermark.as_deref(), Some("v1"));
        assert_eq!(updated.entries[0].seasons[0].episodes[0].watched_at, None);
        assert_eq!(updated.entries[0].watched_episodes_count, 0);
        assert_eq!(updated.entries[0].last_watched_at, None);
        assert!(receipt.requires_reconciliation);
    }

    #[test]
    fn a_whole_title_removal_deletes_the_local_entry() {
        let receipt = to_history_removal_receipt(
            &response(json!({"deleted": {"movies": 1, "shows": 0, "episodes": 0}, "not_found": {"movies": [], "shows": []}})),
            &[movie_ref()], None);
        let snapshot = SimklSyncSnapshot {
            entries: vec![SimklLibraryEntry {
                media_type: SimklMediaType::Movies,
                status: Some(SimklListStatus::Completed),
                movie: Some(inception()),
                ..Default::default()
            }],
            ..synced()
        };
        let updated = apply(&snapshot, &receipt, COMMIT);
        assert!(updated.entries.is_empty());
        assert_eq!(updated.watermark.as_deref(), Some("v1"));
        assert!(!receipt.requires_reconciliation);
    }

    fn playback(id: i64, progress: f64) -> SimklPlaybackSession {
        SimklPlaybackSession {
            id: Some(id),
            progress,
            paused_at: Some("2023-11-14T21:00:00Z".into()),
            r#type: Some("episode".into()),
            episode: Some(SimklPlaybackEpisode { season: Some(1), number: Some(2), ..Default::default() }),
            show: Some(walking_dead()),
            ..Default::default()
        }
    }
    fn scrobble(outcome: SimklScrobbleOutcome, id: i64, progress: f64, media_type: SimklMediaType, media: SimklMedia,
        episode: Option<SimklPlaybackEpisode>) -> SimklScrobbleResult {
        SimklScrobbleResult { outcome, playback_id: Some(id), progress, media_type, media, episode, watched_at: None,
            rewatch_id: None, rewatch_status: None }
    }
    fn episode_two() -> Option<SimklPlaybackEpisode> {
        Some(SimklPlaybackEpisode { season: Some(1), number: Some(2), ..Default::default() })
    }

    #[test]
    fn a_pause_replaces_local_playback_and_a_completed_stop_records_the_episode() {
        let watching = SimklLibraryEntry {
            media_type: SimklMediaType::Shows,
            status: Some(SimklListStatus::Watching),
            show: Some(walking_dead()),
            ..Default::default()
        };
        let snapshot = SimklSyncSnapshot { entries: vec![watching.clone()], playback: vec![playback(4, 20.0)], ..synced() };
        let result = scrobble(SimklScrobbleOutcome::Pause, 8, 45.0, SimklMediaType::Shows, walking_dead(), episode_two());
        let updated = apply_scrobble_result(&snapshot, &result, COMMIT, PREF);
        assert_eq!(updated.watermark.as_deref(), Some("v1"));
        assert_eq!(updated.playback.len(), 1);
        assert_eq!(updated.playback[0].id, Some(8));
        assert_eq!(updated.playback[0].progress, 45.0);
        assert_eq!(updated.playback[0].paused_at.as_deref(), Some(COMMIT_ISO));
        assert!(to_simkl_watched_projection(&updated, PREF).items.is_empty());

        let entry = SimklLibraryEntry {
            seasons: vec![SimklSeason { number: Some(1), episodes: vec![SimklEpisode { number: Some(2), ..Default::default() }] }],
            ..watching
        };
        let snapshot = SimklSyncSnapshot { entries: vec![entry], playback: vec![playback(8, 70.0)], ..synced() };
        let result = scrobble(SimklScrobbleOutcome::Scrobble, 9, 90.0, SimklMediaType::Shows, walking_dead(), episode_two());
        let updated = apply_scrobble_result(&snapshot, &result, COMMIT, PREF);
        assert_eq!(updated.watermark.as_deref(), Some("v1"));
        assert!(updated.playback.is_empty());
        assert_eq!(updated.entries[0].watched_episodes_count, 1);
        let watched = to_simkl_watched_projection(&updated, PREF).items;
        assert_eq!(watched.len(), 1);
        assert_eq!((watched[0].season, watched[0].episode), (Some(1), Some(2)));
        assert_eq!(watched[0].marked_at_epoch_ms, COMMIT);
    }

    #[test]
    fn an_anime_stop_updates_only_the_matching_title_when_siblings_share_imdb() {
        let entry = |media: SimklMedia, tvdb_season: Option<i32>| SimklLibraryEntry {
            media_type: SimklMediaType::Anime,
            status: Some(SimklListStatus::Watching),
            show: Some(media),
            seasons: vec![SimklSeason {
                number: Some(1),
                episodes: vec![SimklEpisode {
                    number: Some(3),
                    tvdb: tvdb_season.map(|s| SimklEpisodeMapping { season: Some(s), episode: Some(3) }),
                    ..Default::default()
                }],
            }],
            ..Default::default()
        };
        let snapshot = SimklSyncSnapshot {
            entries: vec![entry(anime(100, 16498), None), entry(anime(101, 25777), Some(2))],
            ..Default::default()
        };
        let episode = SimklPlaybackEpisode {
            season: Some(1), number: Some(3), tvdb_season: Some(2), tvdb_number: Some(3), ..Default::default()
        };
        let result = scrobble(SimklScrobbleOutcome::Scrobble, 12, 95.0, SimklMediaType::Anime, anime(101, 25777), Some(episode));
        let updated = apply_scrobble_result(&snapshot, &result, COMMIT, PREF);
        let by_id = |id: &str| {
            updated.entries.iter().find(|e| e.media().and_then(|m| simkl_id_value(&m.ids)).as_deref() == Some(id)).expect("entry")
        };
        assert_eq!(by_id("100").seasons[0].episodes[0].watched_at, None);
        assert_eq!(by_id("101").seasons[0].episodes[0].watched_at.as_deref(), Some(COMMIT_ISO));
        let watched = to_simkl_watched_projection(&updated, PREF).items;
        assert_eq!(watched.len(), 1);
        assert_eq!((watched[0].season, watched[0].episode), (Some(2), Some(3)));
    }

    #[test]
    fn a_completed_movie_stop_creates_watched_state() {
        let mut result = scrobble(SimklScrobbleOutcome::Scrobble, 15, 95.0, SimklMediaType::Movies, inception(), None);
        result.watched_at = Some("2023-11-14T21:00:00Z".into());
        let updated = apply_scrobble_result(&SimklSyncSnapshot::default(), &result, COMMIT, PREF);
        assert_eq!(updated.entries[0].status, Some(SimklListStatus::Completed));
        assert_eq!(updated.entries[0].last_watched_at.as_deref(), Some("2023-11-14T21:00:00Z"));
        assert_eq!(to_simkl_watched_projection(&updated, PREF).items[0].id, "tt1375666");
    }
}
