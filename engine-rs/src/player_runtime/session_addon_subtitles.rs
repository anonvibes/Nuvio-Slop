//! Add-on subtitles of the headless player runtime (PlayerScreenRuntime `selectAddonSubtitle`, the
//! add-on subtitle list in the controls, and the startup preferred add-on subtitle).
//!
//! Wired: fetching through player_settings SubtitleRepository once the player is attached, mirroring
//! `addonSubtitles` / `addonSubtitlesLoading` into the controls, `selectAddonSubtitle` (row index, -1 = off),
//! and picking the first add-on subtitle in the preferred language at startup when the player chose none.
//! Not ported: DesktopSubtitleFileCache (remote URLs are handed straight to the native player), video
//! hash computation, the per-title persisted add-on choice.

use std::sync::Arc;

use serde_json::json;

use crate::player_settings::AddonSubtitle;

use super::session::PlaybackSession;

fn log(text: &str) {
    crate::core::log::line("PlayerRuntime", text);
}

/// Per-playback state of the add-on subtitle list.
#[derive(Default)]
pub struct AddonSubtitleState {
    /// Id of the add-on subtitle in use (None = an embedded track or off).
    pub selected_id: Option<String>,
    /// The startup preferred pick is made once.
    pub startup_pick_done: bool,
}

impl PlaybackSession {
    /// Returns true when `kind` belongs to add-on subtitles.
    pub(super) fn handle_addon_subtitle_control(self: &Arc<Self>, kind: &str, value: f64) -> bool {
        match kind {
            "selectAddonSubtitle" => self.select_addon_subtitle(value as i64),
            _ => return false,
        }
        true
    }

    /// Starts the add-on subtitle fetch and the watcher that mirrors it into the controls.
    pub(super) fn start_addon_subtitle_fetch(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        let content_type = if self.args.content_type.is_empty() { self.args.parent_meta_type.clone() } else { self.args.content_type.clone() };
        app.player_settings.subtitle_repository.fetch_addon_subtitles(&content_type, &self.args.video_id, None);
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move { watch_addon_subtitles(weak).await });
    }

    fn addon_subtitle_list(&self) -> Vec<AddonSubtitle> {
        let Some(app) = self.app() else { return Vec::new() };
        let mut list = app.player_settings.subtitle_repository.addon_subtitles.value();
        let selected = self.addon_subtitles.lock().selected_id.clone();
        for s in &mut list {
            s.is_selected = selected.as_deref() == Some(s.id.as_str());
        }
        list
    }

    fn refresh_addon_subtitle_panel(&self) {
        let Some(app) = self.app() else { return };
        let items: Vec<serde_json::Value> = self
            .addon_subtitle_list()
            .iter()
            .enumerate()
            .map(|(index, s)| {
                json!({
                    "index": index,
                    "id": s.id,
                    "label": s.display,
                    "language": s.language,
                    "addonName": s.addon_name.clone().unwrap_or_default(),
                    "isSelected": s.is_selected,
                })
            })
            .collect();
        self.set_control_array("addonSubtitles", json!(items));
        self.set_control_scalar("addonSubtitlesLoading", json!(app.player_settings.subtitle_repository.is_loading.value()));
        self.push_controls_now();
    }

    /// `selectAddonSubtitle`: the row index from `addonSubtitles`; negative turns the add-on subtitle off.
    fn select_addon_subtitle(self: &Arc<Self>, index: i64) {
        let Some(player) = self.player() else { return };
        if index < 0 {
            self.addon_subtitles.lock().selected_id = None;
            player.clear_external_subtitle();
            self.refresh_addon_subtitle_panel();
            return;
        }
        let list = self.addon_subtitle_list();
        let Some(subtitle) = list.get(index as usize) else { return };
        self.apply_addon_subtitle(subtitle);
    }

    fn apply_addon_subtitle(&self, subtitle: &AddonSubtitle) {
        let Some(player) = self.player() else { return };
        {
            let mut state = self.addon_subtitles.lock();
            state.selected_id = Some(subtitle.id.clone());
            state.startup_pick_done = true;
        }
        let request_id = player.begin_subtitle_request();
        player.apply_external_subtitle(request_id, &subtitle.url);
        self.refresh_addon_subtitle_panel();
    }

    /// Startup preferred add-on subtitle: once the list arrives, if nothing was chosen yet and the preferred
    /// language is set (and subtitles are not disabled), use the first add-on subtitle in that language.
    fn maybe_pick_startup_addon_subtitle(&self) {
        if self.addon_subtitles.lock().startup_pick_done {
            return;
        }
        let Some(app) = self.app() else { return };
        let list = app.player_settings.subtitle_repository.addon_subtitles.value();
        if list.is_empty() {
            return;
        }
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let targets = crate::player_settings::resolve_preferred_subtitle_language_targets(
            &settings.preferred_subtitle_language,
            settings.secondary_preferred_subtitle_language.as_deref(),
            &crate::player_settings::DeviceLanguagePreferences::preferred_language_codes(),
        );
        let pick = targets.iter().find_map(|target| {
            let target = target.to_ascii_lowercase();
            list.iter().find(|s| {
                let lang = s.language.to_ascii_lowercase();
                !target.is_empty() && (lang == target || lang.starts_with(&target) || target.starts_with(&lang))
            })
        });
        match pick {
            Some(subtitle) => {
                log("startup: using the preferred add-on subtitle");
                let subtitle = subtitle.clone();
                self.apply_addon_subtitle(&subtitle);
            }
            None => {
                if !app.player_settings.subtitle_repository.is_loading.value() {
                    self.addon_subtitles.lock().startup_pick_done = true;
                }
            }
        }
    }
}

/// Mirrors SubtitleRepository into the controls while the playback lives.
async fn watch_addon_subtitles(session: std::sync::Weak<PlaybackSession>) {
    let mut last: Option<(Vec<AddonSubtitle>, bool)> = None;
    loop {
        let Some(me) = session.upgrade() else { return };
        let Some(app) = me.app() else { return };
        let repo = &app.player_settings.subtitle_repository;
        let current = (repo.addon_subtitles.value(), repo.is_loading.value());
        if last.as_ref() != Some(&current) {
            me.maybe_pick_startup_addon_subtitle();
            me.refresh_addon_subtitle_panel();
            last = Some(current);
        }
        drop(me);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}
