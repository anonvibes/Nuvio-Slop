//! Chapters of the headless player runtime (PlayerScreenRuntimeChapters.kt: `loadChaptersIfNeeded`,
//! `selectChapter`) and the dispatch of the remaining `handlePlayerControlsEvent` events.

use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::json;

use crate::player_runtime::normalize_chapters;

use super::session::PlaybackSession;

/// PlayerScreenRuntimeChapters.kt CHAPTER_RETRIES
const CHAPTER_RETRIES: u32 = 8;

impl PlaybackSession {
    /// Returns true when `kind` was handled here (or deliberately ignored).
    /// The player's brightness slider; the video already shows the level.
    fn change_brightness(self: &Arc<Self>, value: f64) {
        let level = (value.round() as i32).clamp(-50, 50);
        // Kept for a player rebuilt during this playback.
        self.set_control_scalar("brightness", serde_json::json!(level));
        let Some(app) = self.app() else { return };
        let repository = &app.player_settings.player_settings_repository;
        if repository.ui_state.value().remember_brightness {
            repository.set_playback_brightness(level);
        }
    }

    pub(super) fn handle_session_control(self: &Arc<Self>, kind: &str, value: f64) -> bool {
        match kind {
            "cursorActivity" | "keepChromeVisible" => self.set_controls_visible(true),
            "hideChrome" => self.set_controls_visible(false),
            "setPlaybackState" | "setPlaybackStateQuiet" => {
                self.apply_native_playback_state(value >= 0.5);
                if kind == "setPlaybackState" {
                    self.set_controls_visible(true);
                }
                self.push_controls();
            }
            "brightnessChange" => self.change_brightness(value),
            "selectChapter" => self.select_chapter(value as i32),
            "skipInterval" => self.skip_active_interval(),
            _ => {
                return self.handle_sources_control(kind, value)
                    || self.handle_episodes_control(kind, value)
                    || self.handle_info_control(kind, value)
                    || self.handle_party_control(kind, value);
            }
        }
        true
    }

    /// Reads the chapters of the active source once the player has opened it.
    pub(super) fn start_chapter_lookup(self: &Arc<Self>) {
        self.set_control_array("chapters", json!([]));
        let weak = Arc::downgrade(self);
        self.spawn_item_task(async move { load_chapters(weak).await });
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
        let Some(start_ms) = self.party_seek_target(start_ms) else { return };
        self.note_manual_skip_seek(start_ms);
        if !self.party_seek_to(start_ms) {
            if let Some(player) = self.player() {
                player.seek_to(start_ms);
            }
        }
        self.schedule_progress_sync_after_seek();
        self.set_controls_visible(true);
    }
}

/// `loadChaptersIfNeeded`: retries for a few seconds, as files list chapters only after they open.
async fn load_chapters(session: Weak<PlaybackSession>) {
    // After a switch the player still lists the old file's chapters until the new one has loaded.
    for _ in 0..240 {
        let Some(me) = session.upgrade() else { return };
        if me.initial_load_completed() {
            break;
        }
        drop(me);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let mut attempts = 0;
    let loaded = loop {
        let Some(me) = session.upgrade() else { return };
        let Some(player) = me.player() else { return };
        drop(me);
        let raw = match tokio::task::spawn_blocking(move || player.chapters()).await {
            Ok(raw) => raw,
            Err(_) => return,
        };
        let normalized = normalize_chapters(&raw);
        if !normalized.is_empty() || attempts >= CHAPTER_RETRIES {
            break normalized;
        }
        attempts += 1;
        tokio::time::sleep(Duration::from_secs(1)).await;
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
    me.push_controls();
}
