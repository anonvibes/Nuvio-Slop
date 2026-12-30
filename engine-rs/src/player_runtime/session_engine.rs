//! The engine controller of the current source (PlayerEngine.desktop.kt: one `AutoSyncMpvCoordinator` per
//! source around the native controller) and the auto sync wiring of PlayerRuntimeAutoSync.kt: content,
//! candidates, applied listener, the startup runs, plus the subtitle style applied to the player.

use std::collections::HashMap;
use std::sync::Arc;

use crate::native::{DesktopEngineController, PlayerEngineController, PlayerSession};
use crate::player_settings::{AddonSubtitle, SubtitleStyleState};
use crate::subsync_auto::auto_sync_mpv_coordinator::AutoSyncMpvEngineController;
use crate::subsync_auto::{
    AutoSyncMpvCoordinator, AutoSyncMpvPlatform, AutoSyncPlayerController, AutoSyncSubtitleCandidate,
};

use super::session::PlaybackSession;

pub(super) struct SourceEngine {
    pub controller: Arc<AutoSyncMpvEngineController>,
    pub coordinator: Arc<AutoSyncMpvCoordinator>,
}

impl PlaybackSession {
    pub(super) fn engine(&self) -> Option<Arc<AutoSyncMpvEngineController>> {
        self.engine.lock().as_ref().map(|e| e.controller.clone())
    }

    /// A new coordinator and controller for the active source (`remember(sourceUrl, playbackHeaders)`).
    pub(super) fn rebuild_engine(self: &Arc<Self>, player: &PlayerSession) {
        let Some(app) = self.app() else { return };
        let active = self.active();
        let external = active.external_subtitle_headers();
        let headers: Arc<dyn Fn(&str) -> HashMap<String, String> + Send + Sync> =
            Arc::new(move |url: &str| external.get(url).cloned().unwrap_or_default());
        let weak_app = Arc::downgrade(&app);
        let language: Arc<dyn Fn() -> Option<String> + Send + Sync> = Arc::new(move || {
            weak_app.upgrade().map(|a| {
                a.player_settings.player_settings_repository.ui_state.value().preferred_subtitle_language
            })
        });
        let platform: Arc<dyn AutoSyncMpvPlatform> = app.subsync_auto.desktop_auto_sync_mpv_platform.clone();
        let native = Arc::new(player.clone());
        let url = active.url.clone();
        let source_headers = active.header_map();
        let factory_url = url.clone();
        let factory_headers = source_headers.clone();
        let factory_subtitle_headers = headers.clone();
        let raw: Arc<dyn PlayerEngineController> =
            Arc::new(DesktopEngineController::new(player.clone(), app.core.clone(), headers.clone()));
        let coordinator = AutoSyncMpvCoordinator::new(
            url,
            source_headers,
            headers,
            language,
            platform,
            Some(Arc::new(move || {
                crate::audiosync::create_desktop_audio_sync_fallback(
                    native.clone(),
                    &factory_url,
                    factory_headers.clone(),
                    factory_subtitle_headers.clone(),
                )
            })),
        );
        let replace = raw.clone();
        // setSubtitleUri replaces the external subtitles, so the retimed copy takes the original's place.
        let controller = coordinator.wrap_auto_sync(raw, Arc::new(move |_original: &str, path: &str| replace.set_subtitle_uri(path)));
        let previous = self.engine.lock().replace(SourceEngine { controller, coordinator });
        if let Some(previous) = previous {
            previous.coordinator.set_applied_listener(None);
            previous.coordinator.dispose();
        }
        self.configure_auto_sync();
    }

    pub(super) fn dispose_engine(&self) {
        let engine = self.engine.lock().take();
        if let Some(engine) = engine {
            engine.coordinator.set_applied_listener(None);
            engine.coordinator.dispose();
        }
    }

    /// `configureAutoSyncController`
    fn configure_auto_sync(self: &Arc<Self>) {
        let Some(engine) = self.engine() else { return };
        let content_type = self.content_type();
        let video_id = self.active().video_id;
        engine.set_auto_sync_content(
            Some(content_type.as_str()).filter(|t| !t.trim().is_empty()),
            Some(video_id.as_str()).filter(|v| !v.trim().is_empty()),
        );
        self.publish_auto_sync_candidates();
        let weak = Arc::downgrade(self);
        engine.set_auto_sync_applied_listener(Some(Arc::new(move |url: &str, delay_ms: i32| {
            if let Some(session) = weak.upgrade() {
                session.on_auto_sync_applied(url, delay_ms);
            }
        })));
    }

    /// The candidate list auto sync searches (`mergeStreamAndAddonSubtitles` of the current source).
    pub(super) fn publish_auto_sync_candidates(&self) {
        let Some(engine) = self.engine() else { return };
        let headers = self.active().external_subtitle_headers();
        let candidates: Vec<AutoSyncSubtitleCandidate> = self
            .addon_subtitles_merged()
            .into_iter()
            .map(|s: AddonSubtitle| AutoSyncSubtitleCandidate {
                headers: headers.get(&s.url).cloned().unwrap_or_default(),
                name: Some(s.addon_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| s.display.clone())),
                url: s.url,
                language: s.language,
            })
            .collect();
        engine.set_auto_sync_subtitle_candidates(candidates);
    }

    /// `AutoSyncPreferencesRepository.claimStartupRun(hashCode(), activePlaybackIdentity)`
    fn claim_startup_auto_sync(self: &Arc<Self>) -> bool {
        let Some(app) = self.app() else { return false };
        let key = Arc::as_ptr(self) as usize as i32;
        app.subsync_load.auto_sync_preferences_repository.claim_startup_run(key, &self.active_url())
    }

    /// `maybeAutoSyncRestoredSubtitleAtStart`
    pub(super) fn maybe_auto_sync_restored_subtitle(self: &Arc<Self>, url: &str) -> bool {
        let Some(engine) = self.engine() else { return false };
        if !self.claim_startup_auto_sync() {
            return false;
        }
        engine.set_subtitle_uri_with_restored_auto_sync(url);
        true
    }

    /// `maybeAutoSyncPreferredSubtitleAtStart`
    pub(super) fn maybe_auto_sync_preferred_subtitle(self: &Arc<Self>, url: &str) -> bool {
        if self.tracks.lock().user_explicit_subtitle {
            return false;
        }
        let Some(app) = self.app() else { return false };
        let preferred = app.player_settings.player_settings_repository.ui_state.value().preferred_subtitle_language;
        let Some(language) = crate::player_settings::normalize_language_code(Some(preferred.as_str())) else { return false };
        if language.trim().is_empty()
            || language == crate::player_settings::SubtitleLanguageOption::NONE
            || language == crate::player_settings::SubtitleLanguageOption::FORCED
        {
            return false;
        }
        let Some(engine) = self.engine() else { return false };
        if !self.claim_startup_auto_sync() {
            return false;
        }
        engine.set_subtitle_uri_with_auto_sync(url);
        true
    }

    /// `activeSubtitleStyle`
    pub(super) fn active_subtitle_style(&self) -> Option<(SubtitleStyleState, bool)> {
        let app = self.app()?;
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let ass = self.is_ass_subtitle_style_active();
        Some((if ass { settings.ass_subtitle_style } else { settings.subtitle_style }, settings.use_libass))
    }

    /// The effect that applies the style whenever the style or the selected subtitle changes; also keeps
    /// the panel's copy of it. `force` re-sends an unchanged style (a new file).
    pub(super) fn apply_subtitle_style_to_player(self: &Arc<Self>, force: bool) {
        let Some((style, use_libass)) = self.active_subtitle_style() else { return };
        let ass = self.is_ass_subtitle_style_active();
        self.set_control_scalar("subtitleStyle", super::session_controls::subtitle_style_json(&style));
        self.set_control_scalar("showCustomSubtitleStyleToggle", serde_json::json!(ass));
        self.set_control_scalar("customSubtitleStylingEnabled", serde_json::json!(ass && style.appearance.customize_ass));
        {
            let mut tracks = self.tracks.lock();
            if !force && tracks.applied_style.as_ref() == Some(&style) {
                return;
            }
            tracks.applied_style = Some(style.clone());
        }
        if let Some(engine) = self.engine() {
            engine.apply_subtitle_style(&style, use_libass);
        }
    }
}
