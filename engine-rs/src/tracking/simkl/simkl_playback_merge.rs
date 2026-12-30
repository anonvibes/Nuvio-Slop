//! SimklPlaybackMerge.kt: a fetched playback list, keeping the rows the app recorded itself when
//! they are newer (Simkl publishes a stop a moment late). The account stays authoritative otherwise.
use std::collections::{HashMap, HashSet};

use super::simkl_projections::parse_simkl_utc_epoch_ms;
use super::simkl_sync_models::{id_value, simkl_id_value, SimklPlaybackSession};

pub fn merge_fetched_playback(fetched: Vec<SimklPlaybackSession>, held: &[SimklPlaybackSession]) -> Vec<SimklPlaybackSession> {
    if held.is_empty() {
        return fetched;
    }
    let by_key: HashMap<String, &SimklPlaybackSession> =
        fetched.iter().filter_map(|s| playback_key(s).map(|k| (k, s))).collect();
    let kept: Vec<SimklPlaybackSession> = held
        .iter()
        .filter(|local| {
            playback_key(local)
                .and_then(|key| by_key.get(&key))
                .is_some_and(|incoming| played_at(local) > played_at(incoming))
        })
        .cloned()
        .collect();
    if kept.is_empty() {
        return fetched;
    }
    let kept_keys: HashSet<String> = kept.iter().filter_map(playback_key).collect();
    let mut merged: Vec<_> =
        fetched.into_iter().filter(|s| !playback_key(s).is_some_and(|k| kept_keys.contains(&k))).collect();
    merged.extend(kept);
    merged
}

/// The show or movie, plus the episode when there is one.
fn playback_key(session: &SimklPlaybackSession) -> Option<String> {
    let media = session.media()?;
    let content_id = simkl_id_value(&media.ids)
        .or_else(|| id_value(&media.ids, "imdb"))
        .or_else(|| id_value(&media.ids, "tvdb"))
        .or_else(|| media.title.clone())?;
    let episode = session.episode.as_ref();
    let season = episode.and_then(|e| e.tvdb_season.or(e.season)).unwrap_or(-1);
    let number = episode.and_then(|e| e.tvdb_number.or(e.number)).unwrap_or(-1);
    Some(format!("{content_id}|{season}|{number}"))
}

fn played_at(session: &SimklPlaybackSession) -> i64 {
    parse_simkl_utc_epoch_ms(session.paused_at.as_deref().or(session.watched_at.as_deref())).unwrap_or(0)
}
