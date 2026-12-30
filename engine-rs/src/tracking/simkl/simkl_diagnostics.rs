//! SimklWatchDiagnostics.kt. The refresh request/decision/completion log lines had no callers and are not ported.
use super::simkl_projections::{canonical_content_id_with, SimklWatchedProjection};
use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_sync_models::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimklRefreshOrigin {
    Authorization,
    Library,
    ManualSync,
    Mutation,
    PlaybackRemoval,
    Progress,
    Unknown,
    WatchedItems,
    WatchedSeries,
}

fn exact_watched_episode_rows(snapshot: &SimklSyncSnapshot) -> usize {
    snapshot
        .entries
        .iter()
        .flat_map(|e| &e.seasons)
        .flat_map(|s| &s.episodes)
        .filter(|e| e.watched_at.as_deref().is_some_and(|w| !w.trim().is_empty()))
        .count()
}

pub fn log_snapshot(stage: &str, snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) {
    let entries = &snapshot.entries;
    let count = |f: &dyn Fn(&SimklLibraryEntry) -> bool| entries.iter().filter(|e| f(e)).count();
    let completed = Some(SimklListStatus::Completed);
    crate::core::log::line(
        "SimklDiag",
        &format!(
            "snapshot stage={stage} initialized={} entries={} movies={} shows={} anime={} completedMovies={} completedSeries={} \
             aggregateWatchedEntries={} aggregateWatchedEpisodes={} episodeRows={} exactWatchedEpisodeRows={} playbackMovies={} \
             playbackEpisodes={} missingCanonicalIds={} hasWatermark={} hasLastChecked={}",
            snapshot.is_initialized,
            entries.len(),
            count(&|e| e.media_type == SimklMediaType::Movies),
            count(&|e| e.media_type == SimklMediaType::Shows),
            count(&|e| e.media_type == SimklMediaType::Anime),
            count(&|e| e.media_type == SimklMediaType::Movies && e.status == completed),
            count(&|e| e.media_type != SimklMediaType::Movies && e.status == completed),
            count(&|e| e.watched_episodes_count > 0),
            entries.iter().map(|e| i64::from(e.watched_episodes_count)).sum::<i64>(),
            entries.iter().flat_map(|e| &e.seasons).map(|s| s.episodes.len()).sum::<usize>(),
            exact_watched_episode_rows(snapshot),
            snapshot.playback.iter().filter(|s| s.media_type() == SimklMediaType::Movies).count(),
            snapshot.playback.iter().filter(|s| s.media_type() != SimklMediaType::Movies).count(),
            count(&|e| e.media().and_then(|m| canonical_content_id_with(m, preference)).is_none()),
            snapshot.watermark.is_some(),
            snapshot.last_checked_at_epoch_ms.is_some(),
        ),
    );
}

pub fn log_projection(stage: &str, snapshot: &SimklSyncSnapshot, projection: &SimklWatchedProjection) {
    let items = &projection.items;
    crate::core::log::line(
        "SimklDiag",
        &format!(
            "watched projection stage={stage} inputEntries={} inputExactEpisodeRows={} outputItems={} outputMovies={} \
             outputEpisodes={} outputSeriesSummaries={} fullyWatchedSeries={}",
            snapshot.entries.len(),
            exact_watched_episode_rows(snapshot),
            items.len(),
            items.iter().filter(|i| i.r#type == "movie").count(),
            items.iter().filter(|i| i.season.is_some() && i.episode.is_some()).count(),
            items.iter().filter(|i| i.r#type == "series" && i.season.is_none()).count(),
            projection.fully_watched_series_keys.len(),
        ),
    );
}
