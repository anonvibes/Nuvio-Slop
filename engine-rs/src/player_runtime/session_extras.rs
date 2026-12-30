//! Chapters of the headless player runtime (PlayerScreenRuntimeChapters.kt: `loadChaptersIfNeeded`,
//! `selectChapter`) and the dispatch of the remaining `handlePlayerControlsAction` events.
//!
//! Not ported yet (each event is logged and ignored, so playback carries on): sources and episodes panels,
//! intro submission, next-episode auto play, still watching, sleep timer,
//! stream info live polling, picture-in-picture, parental guide and recap.

use std::sync::Arc;

use serde_json::json;

use crate::player_runtime::{normalize_chapters, PlayerChapter};

use super::session::PlaybackSession;

/// PlayerScreenRuntimeChapters.kt CHAPTER_RETRIES
const CHAPTER_RETRIES: u32 = 8;

/// Control events the Kotlin runtime handles that this port does not act on yet.
const NOT_PORTED_SESSION_EVENTS: &[&str] = &[
    "streamInfo",
    "streamInfoAlive",
    "streamInfoClosed",
    "reloadSources",
    "selectSource",
    "selectEpisode",
    "openEpisodeStreams",
    "selectEpisodeStream",
    "backToEpisodes",
    "reloadEpisodeStreams",
    "submitIntroSegment",
    "submitIntroStart",
    "submitIntroEnd",
    "submitIntroCommit",
    "enableP2pForPlayerControls",
    "cancelP2pForPlayerControls",
    "parentalGuideComplete",
    "recap",
    "pictureInPicture",
    "pip",
    "sources",
    "episodes",
    "submitIntro",
];

impl PlaybackSession {
    /// Returns true when `kind` was handled here (or deliberately ignored).
    pub(super) fn handle_session_control(self: &Arc<Self>, kind: &str, value: f64) -> bool {
        match kind {
            "selectChapter" => self.select_chapter(value as i32),
            "skipInterval" => self.skip_active_interval(),
            _ if self.handle_sources_control(kind, value) => {}
            _ if self.handle_addon_subtitle_control(kind, value) => {}
            _ if NOT_PORTED_SESSION_EVENTS.contains(&kind) => {
                crate::core::log::line("PlayerRuntime", &format!("control '{kind}' is not ported yet; ignored"));
            }
            _ => return false,
        }
        true
    }

    /// Work started once the native player exists.
    pub(super) fn on_session_attached(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move { load_chapters(weak).await });
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move { fill_subtitle_panel(weak).await });
        self.start_skip_interval_lookup();
        self.start_next_episode_lookup();
        self.start_addon_subtitle_fetch();
    }

    /// `selectChapter`
    fn select_chapter(self: &Arc<Self>, index: i32) {
        if index < 0 {
            return;
        }
        let start_ms = self
            .control_array("chapters")
            .and_then(|chapters| chapters.get(index as usize).and_then(|c| c.get("startMs")).and_then(|v| v.as_i64()));
        let Some(start_ms) = start_ms else { return };
        if let Some(player) = self.player() {
            player.seek_to(start_ms);
        }
        self.schedule_progress_sync_after_seek_now();
    }
}

/// Fills the subtitle panel once the file lists its tracks (the Kotlin runtime rebuilt it on every
/// recomposition; here it is rebuilt when the tracks first appear and after each choice).
async fn fill_subtitle_panel(session: std::sync::Weak<PlaybackSession>) {
    let mut last_count = usize::MAX;
    for _ in 0..20 {
        let Some(me) = session.upgrade() else { return };
        let Some(player) = me.player() else { return };
        drop(me);
        let count = match tokio::task::spawn_blocking(move || player.subtitle_tracks().len()).await {
            Ok(count) => count,
            Err(_) => return,
        };
        if count != last_count {
            last_count = count;
            let Some(me) = session.upgrade() else { return };
            // refresh_subtitle_panel reads player properties; keep it off the async threads.
            let _ = tokio::task::spawn_blocking(move || me.refresh_subtitle_panel()).await;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

/// `loadChaptersIfNeeded`: retries for a few seconds, as files list chapters only after they open.
async fn load_chapters(session: std::sync::Weak<PlaybackSession>) {
    let mut attempts = 0;
    let loaded = loop {
        let Some(me) = session.upgrade() else { return };
        let Some(player) = me.player() else { return };
        drop(me);
        let raw = match tokio::task::spawn_blocking(move || player.chapters()).await {
            Ok(raw) => raw,
            Err(_) => return,
        };
        let chapters: Vec<PlayerChapter> = raw.into_iter().map(|c| PlayerChapter { start_ms: c.start_ms, title: c.title }).collect();
        let normalized = normalize_chapters(&chapters);
        if !normalized.is_empty() || attempts >= CHAPTER_RETRIES {
            break normalized;
        }
        attempts += 1;
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    };
    let Some(me) = session.upgrade() else { return };
    let Some(app) = me.app() else { return };
    let settings = app.player_settings.player_settings_repository.ui_state.value();
    // Chapters also feed the skip intervals (ChapterSkipIntervals, session_skip.rs).
    me.set_skip_chapters(&loaded);
    let shown: Vec<serde_json::Value> = if settings.android_exo_chapters_enabled {
        loaded.iter().map(|c| json!({ "startMs": c.start_ms, "title": c.title })).collect()
    } else {
        Vec::new()
    };
    me.set_control_scalar("chapterTitleEnabled", json!(settings.chapter_title_enabled));
    me.set_control_array("chapters", json!(shown));
    me.push_controls_now();
}
