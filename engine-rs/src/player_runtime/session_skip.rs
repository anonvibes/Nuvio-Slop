//! Skip intro / recap / outro of the headless player runtime (PlayerScreenRuntimeEffects.kt: the skip
//! interval lookup, `recomputeChapterSkipIntervalsIfNeeded`, the active-interval LaunchedEffect with auto
//! skip; PlayerScreenRuntimeUi.kt: the skip prompt fields; the `skipInterval` control).
//!
//! Not ported yet: the auto-skip notification text, the lookup timeout and offline check, intro
//! submission, party publishing after a skip.

use std::collections::HashSet;
use std::sync::{Arc, Weak};

use serde_json::json;

use crate::player_runtime::{
    auto_skip_key, auto_skip_keys_completed_by, from_chapters, internal_skip_action, merge_skip_intervals,
    resolve_skip_interval_lookup, segment_category, should_auto_skip, PlayerChapter, SkipInterval, SkipIntervalLookup,
};

use super::session::PlaybackSession;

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
}

/// Kotlin `(contentType ?: parentMetaType).equals("movie", ignoreCase = true)`.
fn is_movie(args: &super::session::PlaybackArgs) -> bool {
    let content_type = if args.content_type.is_empty() { &args.parent_meta_type } else { &args.content_type };
    content_type.eq_ignore_ascii_case("movie")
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
        skip.intervals = merge_skip_intervals(&skip.api_intervals, &skip.chapter_intervals, is_movie(&self.args));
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
        let mut auto_seek: Option<i64> = None;
        {
            let mut skip = self.skip.lock();
            let skip = &mut *skip;
            self.recompute_skip_intervals(skip, snapshot.duration_ms);
            if skip.intervals.is_empty() {
                skip.active = None;
            } else {
                let initial_position_ms = if self.args.initial_position_ms > 0 {
                    self.args.initial_position_ms
                } else if let (Some(fraction), true) = (self.args.initial_progress_fraction, snapshot.duration_ms > 0) {
                    (snapshot.duration_ms as f64 * fraction.clamp(0.0, 1.0) as f64) as i64
                } else {
                    0
                };
                let completed = auto_skip_keys_completed_by(&skip.intervals, initial_position_ms);
                skip.auto_skipped_keys.extend(completed);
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
                            skip.auto_skipped_keys.insert(key);
                            skip.auto_skipped.push(current);
                            skip.dismissed = true;
                            auto_seek = Some(target);
                        }
                    }
                }
            }
        }
        if let Some(target) = auto_seek {
            if let Some(player) = self.player() {
                player.seek_to(target);
            }
            self.schedule_progress_sync_after_seek_now();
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
        let target = {
            let mut skip = self.skip.lock();
            let Some(active) = skip.active.clone() else { return };
            let Some(action) = internal_skip_action(&active, &skip.intervals, snapshot.duration_ms) else { return };
            skip.dismissed = true;
            if snapshot.duration_ms > 0 {
                action.target_ms.min(snapshot.duration_ms - 1)
            } else {
                action.target_ms
            }
        };
        if let Some(player) = self.player() {
            player.seek_to(target);
        }
        self.schedule_progress_sync_after_seek_now();
        self.apply_skip_prompt_fields(snapshot.duration_ms);
        self.push_controls_now();
    }

    /// Starts the skip interval lookup (IntroDB / AniSkip / Anime-Skip through SkipIntroRepository).
    pub(super) fn start_skip_interval_lookup(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move { load_skip_intervals(weak).await });
    }
}

async fn load_skip_intervals(session: Weak<PlaybackSession>) {
    let Some(me) = session.upgrade() else { return };
    let Some(app) = me.app() else { return };
    let args = me.args.clone();
    drop(me);
    let repo = &app.player_runtime.skip_intro_repository;
    let intervals = if is_movie(&args) {
        repo.get_movie_skip_intervals(Some(args.parent_meta_id.as_str()), Some(args.video_id.as_str()), true).await
    } else {
        let imdb_from_content = Some(args.parent_meta_id.as_str()).filter(|id| id.starts_with("tt"));
        match resolve_skip_interval_lookup(Some(args.video_id.as_str()), args.season_number, args.episode_number) {
            None => return,
            Some(SkipIntervalLookup::Imdb { imdb_id, season, episode }) => {
                repo.get_skip_intervals(Some(imdb_id.as_str()), season, episode, true).await
            }
            Some(SkipIntervalLookup::Mal { mal_id, episode }) => {
                repo.get_skip_intervals_for_mal(
                    &mal_id,
                    episode,
                    true,
                    imdb_from_content,
                    args.season_number,
                    Some(args.episode_number.unwrap_or(episode)),
                )
                .await
            }
            Some(SkipIntervalLookup::Kitsu { kitsu_id, episode }) => {
                repo.get_skip_intervals_for_kitsu(
                    &kitsu_id,
                    episode,
                    true,
                    imdb_from_content,
                    args.season_number,
                    Some(args.episode_number.unwrap_or(episode)),
                )
                .await
            }
        }
    };
    let Some(me) = session.upgrade() else { return };
    me.skip.lock().api_intervals = intervals;
}
