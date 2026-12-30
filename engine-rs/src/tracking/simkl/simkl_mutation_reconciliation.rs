//! SimklMutationReconciliation.kt.
use crate::tracking::tracking_media::{TrackingMediaKind, TrackingMediaReference};

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_mutation_receipt::*;
use super::simkl_mutation_repository::epoch_ms_to_utc_iso;
use super::simkl_playback_reconciliation::reconcile_watched_playback;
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
        SimklCommittedMutation::RemoveFromHistory(items) => without_history(snapshot, items),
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
                    without_watched_episode(entry, episode.season, episode.number);
                }
            }
            _ => updated.retain(|e| !matches(e)),
        }
    }
    SimklSyncSnapshot { entries: updated, ..snapshot.clone() }
}

fn without_watched_episode(entry: &mut SimklLibraryEntry, season: Option<i32>, number: i32) {
    let target_season = Some(season.unwrap_or(1));
    for candidate in &mut entry.seasons {
        let season_number = candidate.number;
        for episode in &mut candidate.episodes {
            let canonical = season_number == target_season && episode.number == Some(number);
            let tvdb = episode.tvdb.as_ref().is_some_and(|t| t.season == target_season && t.episode == Some(number));
            if canonical || tvdb {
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
