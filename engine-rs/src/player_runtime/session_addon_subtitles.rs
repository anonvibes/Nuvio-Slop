//! Add-on and stream subtitles of the playing source (PlayerScreenRuntimeSubtitleActions.kt
//! `fetchAddonSubtitlesForActiveItem`, the fetch effect of PlayerScreenRuntimeEffects.kt and the applied
//! listener of PlayerRuntimeAutoSync.kt).

use std::sync::Arc;

use serde_json::json;

use crate::app::App;
use crate::player_settings as ps;
use crate::player_settings::AddonSubtitle;

use super::session::PlaybackSession;

impl PlaybackSession {
    /// The list of the previous source goes; the new one is fetched as soon as the add-ons are known.
    pub(super) fn start_addon_subtitle_fetch(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        app.player_settings.subtitle_repository.clear();
        self.maybe_fetch_addon_subtitles(&app);
        self.refresh_subtitle_panel();
    }

    /// `addonSubtitleFetchKey`: changes when an add-on that can answer for this item appears.
    pub(super) fn addon_subtitle_fetch_key(&self, app: &Arc<App>) -> Option<String> {
        let state = app.content.addon_repository.ui_state.value();
        let content_type = self.content_type();
        let video_id = self.active().video_id;
        ps::build_addon_subtitle_fetch_key(&state.addons, Some(content_type.as_str()), Some(video_id.as_str()))
    }

    /// Fetches once per fetch key. Offline the key stays unset, so the fetch runs when the network is back.
    pub(super) fn maybe_fetch_addon_subtitles(self: &Arc<Self>, app: &Arc<App>) {
        let active = self.active();
        if active.url.starts_with("file:") && !active.external_subtitles.is_empty() {
            return;
        }
        let Some(key) = self.addon_subtitle_fetch_key(app) else { return };
        if self.tracks.lock().fetched_subtitle_key.as_deref() == Some(key.as_str()) {
            return;
        }
        if app.core.network_status.ui_state.value().condition == crate::core::network::status::NetworkCondition::NoInternet {
            return;
        }
        self.tracks.lock().fetched_subtitle_key = Some(key);

        let content_type = self.content_type();
        let video_id = active.video_id.clone();
        if content_type.trim().is_empty() || video_id.trim().is_empty() {
            return;
        }
        let repository = &app.player_settings.subtitle_repository;
        let extras = active.subtitle_extras.clone();
        let url = active.url.clone();
        let lower = url.to_ascii_lowercase();
        let hashable = lower.starts_with("http://") || lower.starts_with("https://");
        if extras.as_ref().and_then(|e| e.video_hash.as_ref()).is_none() && hashable {
            let weak = Arc::downgrade(self);
            let expected_url = url.clone();
            repository.fetch_addon_subtitles_with_hash_computation(
                &content_type,
                &video_id,
                extras,
                &url,
                active.header_map(),
                Box::new(move |enriched| {
                    let Some(me) = weak.upgrade() else { return };
                    {
                        let mut active = me.active.lock();
                        if active.url != expected_url {
                            return;
                        }
                        active.subtitle_extras = Some(enriched.clone());
                    }
                    me.persist_computed_video_hash(enriched.video_hash.as_deref(), enriched.video_size);
                }),
            );
        } else {
            repository.fetch_addon_subtitles(&content_type, &video_id, extras);
        }
    }

    /// Patches the hash into the saved link of this item; never creates one.
    fn persist_computed_video_hash(&self, video_hash: Option<&str>, video_size: Option<i64>) {
        let Some(app) = self.app() else { return };
        if !app.player_settings.player_settings_repository.ui_state.value().stream_reuse_last_link_enabled {
            return;
        }
        let active = self.active();
        if active.video_id.trim().is_empty() {
            return;
        }
        let key = crate::streams::StreamLinkCacheRepository::content_key(
            &self.content_type(),
            &active.video_id,
            Some(self.args.parent_meta_id.as_str()),
            active.season,
            active.episode,
        );
        app.streams.stream_link_cache_repository.update_video_hash(&key, video_hash, video_size);
    }

    /// `addonSubtitles`: the stream's own subtitles with the add-ons' ones.
    pub(super) fn addon_subtitles_merged(&self) -> Vec<AddonSubtitle> {
        let Some(app) = self.app() else { return Vec::new() };
        let external = self.active().external_subtitles;
        ps::merge_stream_and_addon_subtitles(&app.player_settings.subtitle_repository.addon_subtitles.value(), &external)
    }

    /// `visibleAddonSubtitles`: filtered by the language setting, the selected one always included.
    pub(super) fn visible_addon_subtitles(&self) -> Vec<AddonSubtitle> {
        let Some(app) = self.app() else { return Vec::new() };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let all = self.addon_subtitles_merged();
        let mut filtered = ps::filter_addon_subtitles_for_settings(&all, &settings);
        let Some(selected) = self.tracks.lock().selected_addon_id.clone() else { return filtered };
        if filtered.iter().any(|s| ps::addon_matches_selection(s, Some(selected.as_str()))) {
            return filtered;
        }
        if let Some(subtitle) = ps::find_selected_addon(&all, Some(selected.as_str())) {
            filtered.insert(0, subtitle.clone());
        }
        filtered
    }

    /// The listener of an auto sync run that put a synced subtitle on the player.
    pub(super) fn on_auto_sync_applied(&self, url: &str, delay_ms: i32) {
        let merged = self.addon_subtitles_merged();
        let applied = merged.iter().find(|s| s.url == url);
        let explicit = {
            let mut tracks = self.tracks.lock();
            tracks.selected_addon_id =
                Some(applied.map(ps::addon_selection_key).unwrap_or_else(|| url.to_string()));
            tracks.selected_subtitle_index = -1;
            tracks.use_custom_subtitles = true;
            tracks.user_explicit_subtitle
        };
        if let Some(subtitle) = applied.filter(|_| explicit) {
            self.persist_addon_subtitle_preference(subtitle);
        }
        let delay = delay_ms.clamp(ps::SUBTITLE_DELAY_MIN_MS, ps::SUBTITLE_DELAY_MAX_MS);
        self.set_control_scalar("subtitleDelayMs", json!(delay as i64));
        if let Some(app) = self.app() {
            let video_id = self.playback_session().video_id;
            app.player_settings.player_track_preference_storage.save_subtitle_delay_ms(&video_id, delay);
        }
        self.refresh_subtitle_panel();
    }
}
