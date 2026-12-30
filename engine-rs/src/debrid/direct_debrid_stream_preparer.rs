//! Port of DirectDebridStreamPreparer.kt.
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::sync::Arc;

use parking_lot::Mutex;

use super::DirectDebridPlayableResult;
use crate::core::Core;
use crate::player_settings::PlayerSettingsUiState;
use crate::streams::{AddonStreamGroup, StreamAutoPlayMode, StreamAutoPlaySelector, StreamItem};

const MAX_BACKGROUND_PREPARES_PER_MINUTE: usize = 6;
const MAX_BACKGROUND_PREPARES_PER_HOUR: usize = 30;
const MINUTE_WINDOW_MS: i64 = 60 * 1000;
const HOUR_WINDOW_MS: i64 = 60 * 60 * 1000;

#[derive(Default)]
struct Budget {
    minute_starts: VecDeque<i64>,
    hour_starts: VecDeque<i64>,
}

impl Budget {
    fn consume(&mut self, now: i64) -> bool {
        remove_older_than(&mut self.minute_starts, now - MINUTE_WINDOW_MS);
        remove_older_than(&mut self.hour_starts, now - HOUR_WINDOW_MS);
        if self.minute_starts.len() >= MAX_BACKGROUND_PREPARES_PER_MINUTE || self.hour_starts.len() >= MAX_BACKGROUND_PREPARES_PER_HOUR {
            return false;
        }
        self.minute_starts.push_back(now);
        self.hour_starts.push_back(now);
        true
    }
}

fn remove_older_than(queue: &mut VecDeque<i64>, cutoff: i64) {
    while queue.front().is_some_and(|v| *v < cutoff) {
        queue.pop_front();
    }
}

/// Kotlin `object DirectDebridStreamPreparer`.
pub struct DirectDebridStreamPreparer { core: Arc<Core>, budget: Mutex<Budget> }
impl DirectDebridStreamPreparer {
    pub fn new(core: Arc<Core>) -> Self { Self { core, budget: Mutex::new(Budget::default()) } }

    pub async fn prepare(
        &self,
        streams: Vec<StreamItem>,
        season: Option<i32>,
        episode: Option<i32>,
        player_settings: &PlayerSettingsUiState,
        installed_addon_names: &HashSet<String>,
        on_prepared: impl Fn(StreamItem, StreamItem) + Send + Sync,
    ) {
        let app = self.core.app();
        let settings = app.debrid.debrid_settings_repository.snapshot();
        let limit = settings.instant_playback_preparation_limit;
        if !settings.can_resolve_playable_links() || limit <= 0 {
            return;
        }
        let resolver = &app.debrid.direct_debrid_playback_resolver;
        let resolvable: Vec<StreamItem> = streams.into_iter().filter(|s| resolver.should_resolve_to_playable_stream(s)).collect();
        for stream in Self::prioritize_candidates(&resolvable, limit, player_settings, installed_addon_names) {
            if let Some(cached) = resolver.cached_playable_stream(&stream, season, episode).await {
                on_prepared(stream, cached);
                continue;
            }
            if !self.budget.lock().consume(crate::core::time::now_millis()) {
                crate::core::log::line("DirectDebridPreparer", "Skipping instant playback preparation; local debrid budget reached");
                return;
            }
            if let DirectDebridPlayableResult::Success(prepared) =
                resolver.resolve_to_playable_stream(&stream, season, episode, false).await
            {
                if prepared.playable_direct_url().is_some() {
                    on_prepared(stream, prepared);
                }
            }
        }
    }

    pub fn prioritize_candidates(
        streams: &[StreamItem],
        limit: i32,
        player_settings: &PlayerSettingsUiState,
        installed_addon_names: &HashSet<String>,
    ) -> Vec<StreamItem> {
        if limit <= 0 {
            return Vec::new();
        }
        let candidates = distinct_by_key(
            streams
                .iter()
                .filter(|s| {
                    s.playable_direct_url().is_none()
                        && s.is_addon_debrid_candidate()
                        && (s.is_direct_debrid_stream() || s.is_cached_debrid_torrent_stream())
                })
                .cloned(),
        );
        if candidates.is_empty() {
            return Vec::new();
        }
        let names: BTreeSet<String> = installed_addon_names.iter().cloned().collect();
        let selection = StreamAutoPlaySelector::select_auto_play_stream(
            streams,
            player_settings.stream_auto_play_mode,
            &player_settings.stream_auto_play_regex,
            player_settings.stream_auto_play_source,
            &names,
            &player_settings.stream_auto_play_selected_addons,
            &player_settings.stream_auto_play_selected_plugins,
            None,
            false,
            false,
            true,
            None,
            None,
        );
        let mut ordered: Vec<StreamItem> = selection
            .and_then(|selected| {
                let key = preparation_key(&selected);
                candidates.iter().find(|c| preparation_key(c) == key).cloned()
            })
            .into_iter()
            .collect();
        if player_settings.stream_auto_play_mode == StreamAutoPlayMode::REGEX_MATCH {
            if let Ok(regex) = regex::RegexBuilder::new(player_settings.stream_auto_play_regex.trim()).case_insensitive(true).build() {
                ordered.extend(candidates.iter().filter(|c| regex.is_match(&searchable_text(c))).cloned());
            }
        }
        ordered.extend(candidates);
        let mut out = distinct_by_key(ordered);
        out.truncate(limit as usize);
        out
    }

    pub fn replace_prepared_stream(
        &self,
        groups: &[AddonStreamGroup],
        original: &StreamItem,
        prepared: &StreamItem,
        eligible_group_ids: Option<&HashSet<String>>,
    ) -> Vec<AddonStreamGroup> {
        let key = preparation_key(original);
        groups
            .iter()
            .map(|group| {
                let mut group = group.clone();
                if eligible_group_ids.is_none_or(|ids| ids.contains(&group.addon_id)) {
                    for stream in &mut group.streams {
                        if preparation_key(stream) == key {
                            let mut replacement = prepared.clone();
                            replacement.addon_name = stream.addon_name.clone();
                            replacement.addon_id = stream.addon_id.clone();
                            replacement.source_name = stream.source_name.clone();
                            *stream = replacement;
                        }
                    }
                }
                group
            })
            .collect()
    }
}

fn distinct_by_key(streams: impl IntoIterator<Item = StreamItem>) -> Vec<StreamItem> {
    let mut seen = HashSet::new();
    streams.into_iter().filter(|s| seen.insert(preparation_key(s))).collect()
}

fn lower(value: Option<&str>) -> String {
    value.unwrap_or("").to_lowercase()
}

fn preparation_key(stream: &StreamItem) -> String {
    if let Some(r) = &stream.client_resolve {
        return [
            lower(r.service.as_deref()),
            lower(r.info_hash.as_deref()),
            r.file_idx.map(|i| i.to_string()).unwrap_or_default(),
            lower(r.filename.as_deref()),
            lower(r.torrent_name.as_deref()),
            lower(r.magnet_uri.as_deref()),
        ]
        .join("|");
    }
    [
        stream.addon_id.to_lowercase(),
        lower(stream.info_hash.as_deref()),
        stream.file_idx.map(|i| i.to_string()).unwrap_or_default(),
        lower(stream.behavior_hints.filename.as_deref()),
        lower(stream.playable_direct_url().as_deref()),
        lower(stream.name.as_deref()),
        lower(stream.title.as_deref()),
    ]
    .join("|")
}

fn searchable_text(stream: &StreamItem) -> String {
    format!(
        "{} {} {} {} {}",
        stream.addon_name,
        stream.name.as_deref().unwrap_or(""),
        stream.title.as_deref().unwrap_or(""),
        stream.description.as_deref().unwrap_or(""),
        stream.playable_direct_url().unwrap_or_default(),
    )
}
