//! Skip intro / recap / outro of the headless player runtime (PlayerScreenRuntimeEffects.kt: the skip
//! interval lookup, `recomputeChapterSkipIntervalsIfNeeded`, the active-interval LaunchedEffect with auto
//! skip and its notification; PlayerScreenRuntimeUi.kt: the skip prompt fields; the `skipInterval` control).

use std::collections::HashSet;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::core::network::status::NetworkCondition;
use crate::player_runtime::{
    auto_skip_key, auto_skip_keys_completed_by, from_chapters, internal_skip_action, intervals_at_seek_positions,
    merge_skip_intervals, resolve_skip_interval_lookup, segment_category, should_auto_skip, AutoSkipSegmentType,
    PlayerChapter, SkipInterval, SkipIntervalLookup,
};

use super::session::PlaybackSession;

const SKIP_INTERVAL_RESOLVE_TIMEOUT_MS: u64 = 4_000;

/// Per-playback skip state (the Kotlin runtime's `skipIntervals`, `activeSkipInterval`,
/// `skipIntervalDismissed`, `autoSkippedIntervalKeys`, `autoSkippedIntervals`).
#[derive(Default)]
pub(crate) struct SkipState {
    api_intervals: Vec<SkipInterval>,
    chapters: Vec<PlayerChapter>,
    chapter_duration_ms: i64,
    chapter_intervals: Vec<SkipInterval>,
    intervals: Vec<SkipInterval>,
    active: Option<SkipInterval>,
    dismissed: bool,
    auto_skipped_keys: HashSet<String>,
    auto_skipped: Vec<SkipInterval>,
    /// The item the intervals belong to; a source switch of the same item keeps them.
    item_key: Option<(String, Option<i32>, Option<i32>)>,
    looked_up: bool,
    /// Counts the lookups started: a restarted one replaces the one before it.
    lookup_seq: u64,
    /// The last seek the user made, so what it jumped into is not skipped for them.
    last_manual_seek: Option<(i64, i64)>,
    /// Where the last button or key seek aimed, and when.
    pending_seek: Option<(i64, Instant)>,
}

/// Button or key seeks this close together add up.
const PENDING_SEEK_WINDOW: Duration = Duration::from_millis(1_500);

fn playback_time(position_ms: i64) -> String {
    let total = (position_ms / 1000).max(0);
    let (hours, minutes, seconds) = (total / 3600, (total / 60) % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// `autoSkipNotificationMessage`
fn auto_skip_message(interval: &SkipInterval, seek_position_ms: i64) -> Option<String> {
    let what = match AutoSkipSegmentType::from_skip_interval_type(&interval.r#type)? {
        AutoSkipSegmentType::Intro => "Intro",
        AutoSkipSegmentType::Recap => "Recap",
        AutoSkipSegmentType::Outro => "Outro",
        AutoSkipSegmentType::MovieCredits => "Credits",
    };
    Some(format!("{what} skipped to {}", playback_time(seek_position_ms)))
}

/// PlayerScreenRuntimeUi.kt `skipPromptLabel`.
fn skip_prompt_label(r#type: &str) -> &'static str {
    match r#type.to_lowercase().as_str() {
        "intro" | "op" | "mixed-op" => "Skip Intro",
        "movie-credits" => "Skip Credits",
        "outro" | "ed" | "mixed-ed" | "credits" => "Skip Outro",
        "recap" => "Skip Recap",
        _ => "Skip",
    }
}

impl PlaybackSession {
    fn is_movie(&self) -> bool {
        self.content_type().eq_ignore_ascii_case("movie")
    }

    /// A new source drops its chapters; a new item drops everything.
    pub(super) fn reset_skip_state(&self) {
        let active = self.active();
        let key = (active.video_id, active.season, active.episode);
        {
            let mut skip = self.skip.lock();
            if skip.item_key.as_ref() != Some(&key) {
                *skip = SkipState { item_key: Some(key), ..Default::default() };
            } else {
                skip.chapters.clear();
                skip.chapter_intervals.clear();
                skip.chapter_duration_ms = 0;
            }
        }
        self.apply_skip_prompt_fields(0);
    }

    /// The seek of a finished timeline scrub.
    pub(super) fn note_manual_skip_seek(&self, to_ms: i64) {
        let from_ms = self.snapshot().position_ms;
        self.skip.lock().last_manual_seek = Some((from_ms, to_ms));
    }

    /// Where a button or key seek starts from and aims at. The player has not reported the last one yet
    /// when presses follow quickly, so they count from its target. Records nothing.
    pub(super) fn manual_relative_seek_request(&self, offset_ms: i64) -> (i64, i64) {
        let snapshot = self.snapshot();
        let from_ms = self
            .skip
            .lock()
            .pending_seek
            .filter(|(_, at)| at.elapsed() < PENDING_SEEK_WINDOW)
            .map_or(snapshot.position_ms, |(target_ms, _)| target_ms);
        let mut target_ms = from_ms.saturating_add(offset_ms).max(0);
        if snapshot.duration_ms > 0 {
            target_ms = target_ms.min(snapshot.duration_ms);
        }
        (from_ms, target_ms)
    }

    /// `rememberManualSeek`: a button or key seek that is going ahead.
    pub(super) fn record_manual_relative_seek(&self, from_ms: i64, target_ms: i64) {
        let mut skip = self.skip.lock();
        skip.last_manual_seek = Some((from_ms, target_ms));
        skip.pending_seek = Some((target_ms, Instant::now()));
    }

    #[cfg(test)]
    pub(super) fn manual_seek_record(&self) -> (Option<(i64, i64)>, Option<i64>) {
        let skip = self.skip.lock();
        (skip.last_manual_seek, skip.pending_seek.map(|(target_ms, _)| target_ms))
    }

    /// Called by the chapter loader with the normalized chapter list.
    pub(super) fn set_skip_chapters(&self, chapters: &[PlayerChapter]) {
        let mut skip = self.skip.lock();
        skip.chapters = chapters.to_vec();
        skip.chapter_duration_ms = 0;
    }

    /// `recomputeChapterSkipIntervalsIfNeeded` + the merge of API and chapter intervals.
    fn recompute_skip_intervals(&self, skip: &mut SkipState, duration_ms: i64) {
        if duration_ms > 0 && skip.chapter_duration_ms != duration_ms && !skip.chapters.is_empty() {
            skip.chapter_intervals = from_chapters(&skip.chapters, duration_ms);
            skip.chapter_duration_ms = duration_ms;
        }
        skip.intervals = merge_skip_intervals(&skip.api_intervals, &skip.chapter_intervals, self.is_movie());
    }

    /// The active-interval LaunchedEffect, run on every snapshot.
    /// The merged skip intervals (the Kotlin runtime's `skipIntervals`), for the next-episode threshold.
    pub(super) fn current_skip_intervals(&self) -> Vec<SkipInterval> {
        self.skip.lock().intervals.clone()
    }

    pub(super) fn tick_skip_intervals(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let snapshot = self.snapshot();
        let mut auto_seek: Option<(i64, Option<String>)> = None;
        let active_source = self.active();
        let may_auto_skip = self.initial_seek_applied() && self.initial_load_completed() && !self.is_party_control_locked();
        {
            let mut skip = self.skip.lock();
            let skip = &mut *skip;
            self.recompute_skip_intervals(skip, snapshot.duration_ms);
            if skip.intervals.is_empty() {
                skip.active = None;
            } else {
                let initial_position_ms = if active_source.initial_position_ms > 0 {
                    active_source.initial_position_ms
                } else if let (Some(fraction), true) = (active_source.initial_progress_fraction, snapshot.duration_ms > 0) {
                    (snapshot.duration_ms as f64 * fraction.clamp(0.0, 1.0) as f64) as i64
                } else {
                    0
                };
                let completed = auto_skip_keys_completed_by(&skip.intervals, initial_position_ms);
                skip.auto_skipped_keys.extend(completed);
                if let Some((from_ms, to_ms)) = skip.last_manual_seek {
                    for interval in intervals_at_seek_positions(&skip.intervals, from_ms, to_ms) {
                        if !skip.auto_skipped.contains(&interval) {
                            skip.auto_skipped.push(interval);
                        }
                    }
                }
                let position_sec = snapshot.position_ms as f64 / 1000.0;
                let current = skip
                    .intervals
                    .iter()
                    .find(|i| {
                        position_sec >= i.start_time
                            && position_sec < i.end_time
                            && internal_skip_action(i, &skip.intervals, snapshot.duration_ms).is_some()
                    })
                    .cloned();
                if current != skip.active {
                    if let Some(current) = current.clone() {
                        let keep_dismissed = skip
                            .active
                            .as_ref()
                            .map(|a| segment_category(&a.r#type) == segment_category(&current.r#type))
                            .unwrap_or(false);
                        skip.active = Some(current);
                        if !keep_dismissed {
                            skip.dismissed = false;
                        }
                    } else if let Some(active) = skip.active.clone() {
                        let active_category = segment_category(&active.r#type);
                        let nearby = skip
                            .intervals
                            .iter()
                            .find(|i| {
                                segment_category(&i.r#type) == active_category
                                    && position_sec < i.start_time
                                    && i.start_time - position_sec <= 2.0
                            })
                            .cloned();
                        if nearby.is_some() {
                            skip.active = nearby;
                        } else {
                            skip.active = None;
                            skip.dismissed = false;
                        }
                    }
                }
                if let Some(current) = current {
                    let key = auto_skip_key(&current);
                    let scrubbing = self.is_scrubbing_timeline();
                    if settings.skip_intro_enabled
                        && snapshot.is_playing
                        && !snapshot.is_loading
                        && !scrubbing
                        && may_auto_skip
                        && should_auto_skip(&current, &settings.auto_skip_segment_types)
                        && !skip.auto_skipped.contains(&current)
                        && !skip.auto_skipped_keys.contains(&key)
                    {
                        if let Some(action) = internal_skip_action(&current, &skip.intervals, snapshot.duration_ms) {
                            let target = if snapshot.duration_ms > 0 {
                                action.target_ms.min(snapshot.duration_ms - 1)
                            } else {
                                action.target_ms
                            };
                            auto_seek = Some((target, auto_skip_message(&current, target)));
                            skip.auto_skipped_keys.insert(key);
                            skip.auto_skipped.push(current);
                            skip.dismissed = true;
                        }
                    }
                }
            }
        }
        if let Some((target, message)) = auto_seek {
            if !self.party_seek(target) {
                if let Some(player) = self.player() {
                    player.seek_to(target);
                }
            }
            self.schedule_progress_sync_after_seek_now();
            if let Some(message) = message {
                self.notify(&message);
            }
        }
        self.apply_skip_prompt_fields(snapshot.duration_ms);
    }

    /// The skip prompt fields of PlayerControlsState.
    fn apply_skip_prompt_fields(&self, duration_ms: i64) {
        let (active, action, dismissed) = {
            let skip = self.skip.lock();
            let action = skip.active.as_ref().and_then(|a| internal_skip_action(a, &skip.intervals, duration_ms));
            (skip.active.clone(), action, skip.dismissed)
        };
        let label = if action.as_ref().map(|a| a.skips_to_post_credits).unwrap_or(false) {
            "Skip to Post-Credits"
        } else {
            active.as_ref().map(|a| skip_prompt_label(&a.r#type)).unwrap_or("Skip")
        };
        let start_ms = active.as_ref().map(|a| ((a.start_time * 1000.0) as i64).max(0)).unwrap_or(0);
        let end_ms = action.as_ref().map(|a| a.target_ms.max(0)).unwrap_or(0);
        self.set_control_scalar("skipPromptVisible", json!(active.is_some()));
        self.set_control_scalar("skipPromptLabel", json!(label));
        self.set_control_scalar("skipPromptStartMs", json!(start_ms));
        self.set_control_scalar("skipPromptEndMs", json!(end_ms));
        self.set_control_scalar("skipPromptDismissed", json!(dismissed));
    }

    /// The `skipInterval` control: seek past the active interval and hide the prompt.
    pub(super) fn skip_active_interval(self: &Arc<Self>) {
        let snapshot = self.snapshot();
        let requested = {
            let skip = self.skip.lock();
            let Some(active) = skip.active.clone() else { return };
            let Some(action) = internal_skip_action(&active, &skip.intervals, snapshot.duration_ms) else { return };
            if snapshot.duration_ms > 0 {
                action.target_ms.min(snapshot.duration_ms - 1)
            } else {
                action.target_ms
            }
        };
        // A refused skip leaves the prompt up.
        let Some(target) = self.party_seek_target(requested) else { return };
        self.skip.lock().dismissed = true;
        if !self.party_seek_to(target) {
            if let Some(player) = self.player() {
                player.seek_to(target);
            }
        }
        self.schedule_progress_sync_after_seek_now();
        self.apply_skip_prompt_fields(snapshot.duration_ms);
        self.push_controls_now();
    }

    /// Starts the skip interval lookup (IntroDB / AniSkip / Anime-Skip through SkipIntroRepository).
    pub(super) fn start_skip_interval_lookup(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        if !app.player_settings.player_settings_repository.ui_state.value().skip_intro_enabled {
            return;
        }
        let seq = {
            let mut skip = self.skip.lock();
            if skip.looked_up {
                return;
            }
            skip.lookup_seq += 1;
            skip.lookup_seq
        };
        let generation = self.generation();
        let weak = Arc::downgrade(self);
        self.spawn_item_task(async move { load_skip_intervals(weak, generation, seq).await });
    }

    /// The network changed: Kotlin restarts the lookup then. What was already found is kept.
    pub(super) fn retry_skip_interval_lookup(self: &Arc<Self>) {
        {
            let mut skip = self.skip.lock();
            if !skip.api_intervals.is_empty() {
                return;
            }
            skip.looked_up = false;
        }
        self.start_skip_interval_lookup();
    }
}

async fn load_skip_intervals(session: Weak<PlaybackSession>, generation: u64, seq: u64) {
    let Some(me) = session.upgrade() else { return };
    let Some(app) = me.app() else { return };
    let active = me.active();
    let parent_meta_id = me.args.parent_meta_id.clone();
    let parent_meta_type = me.args.parent_meta_type.clone();
    let movie = me.is_movie();
    drop(me);
    let repo = &app.player_runtime.skip_intro_repository;
    let intervals = if movie {
        repo.get_movie_skip_intervals(Some(parent_meta_id.as_str()), Some(active.video_id.as_str()), true).await
    } else {
        let lookup = resolve_skip_interval_lookup(Some(active.video_id.as_str()), active.season, active.episode);
        let Some(lookup) = lookup else { return };
        // Kotlin `isNetworkOffline`: only no internet at all stops it.
        if app.core.network_status.ui_state.value().condition == NetworkCondition::NoInternet {
            return;
        }
        let imdb_from_content = Some(parent_meta_id.clone()).filter(|id| id.starts_with("tt")).or_else(|| {
            app.content
                .meta_details_repository
                .peek(&parent_meta_type, &parent_meta_id)
                .and_then(|meta| meta.imdb_id)
                .filter(|id| id.starts_with("tt"))
        });
        let resolve = async {
            match lookup {
                SkipIntervalLookup::Imdb { imdb_id, season, episode } => {
                    repo.get_skip_intervals(Some(imdb_id.as_str()), season, episode, true).await
                }
                SkipIntervalLookup::Mal { mal_id, episode } => {
                    repo.get_skip_intervals_for_mal(
                        &mal_id,
                        episode,
                        true,
                        imdb_from_content.as_deref(),
                        active.season,
                        Some(active.episode.unwrap_or(episode)),
                    )
                    .await
                }
                SkipIntervalLookup::Kitsu { kitsu_id, episode } => {
                    repo.get_skip_intervals_for_kitsu(
                        &kitsu_id,
                        episode,
                        true,
                        imdb_from_content.as_deref(),
                        active.season,
                        Some(active.episode.unwrap_or(episode)),
                    )
                    .await
                }
            }
        };
        match tokio::time::timeout(Duration::from_millis(SKIP_INTERVAL_RESOLVE_TIMEOUT_MS), resolve).await {
            Ok(intervals) => intervals,
            Err(_) => return,
        }
    };
    let Some(me) = session.upgrade() else { return };
    if me.generation() != generation {
        return;
    }
    {
        let mut skip = me.skip.lock();
        if skip.lookup_seq != seq {
            return;
        }
        skip.looked_up = true;
        skip.api_intervals = intervals;
    }
    let intervals = me.current_skip_intervals();
    me.on_next_episode_threshold_changed(&intervals);
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    use crate::core::network::status::NetworkStatusUiState;
    use crate::player_runtime::session::PlaybackArgs;

    async fn settle() {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn the_network_returning_looks_again_only_while_nothing_was_found() {
        let app = crate::testing::test_app(None);
        // A series without an episode id: the lookup ends before any request is made.
        let args = PlaybackArgs { parent_meta_type: "series".to_string(), ..Default::default() };
        let session = PlaybackSession::new(&app, args);
        // The app's own startup check reports once; let it finish before pretending things change.
        settle().await;
        session.start_network_watch();
        let set = |condition| app.core.network_status.ui_state.set(NetworkStatusUiState { condition });
        session.skip.lock().looked_up = true;

        set(NetworkCondition::NoInternet);
        settle().await;
        assert_eq!(session.skip.lock().lookup_seq, 0);

        set(NetworkCondition::Online);
        settle().await;
        assert_eq!(session.skip.lock().lookup_seq, 1);

        session.skip.lock().api_intervals =
            vec![SkipInterval { start_time: 0.0, end_time: 90.0, r#type: "intro".into(), provider: "test".into() }];
        set(NetworkCondition::NoInternet);
        settle().await;
        set(NetworkCondition::Online);
        settle().await;
        assert_eq!(session.skip.lock().lookup_seq, 1);
    }
}
