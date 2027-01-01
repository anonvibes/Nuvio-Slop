//! The subtitle panel's style and manual sync controls: the style cases of `handlePlayerControlsAction`
//! (`updateActiveSubtitleStyle`, fonts) and the subtitle line picker of PlayerScreenRuntimeSubtitleActions.kt.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::json;

use crate::native::PlayerEngineController;
use crate::player_settings as ps;
use crate::player_settings::{Color, SubtitleStyleState, SubtitleSyncCue};

use super::session::PlaybackSession;

const SUBTITLE_SYNC_MAX_BYTES: usize = 4 * 1024 * 1024;
const NO_LINES: &str = "No subtitle lines found";
const LINES_LOAD_ERROR: &str = "Unable to load subtitle lines";

/// The lines of the selected add-on subtitle and the moment the user marked.
#[derive(Default)]
pub struct CueState {
    captured_position_ms: Option<i64>,
    cues: Vec<SubtitleSyncCue>,
    is_loading: bool,
    error: Option<String>,
}

impl CueState {
    /// The five lines closest to the marked moment.
    fn nearest(&self) -> Vec<SubtitleSyncCue> {
        let Some(captured) = self.captured_position_ms else { return Vec::new() };
        let mut cues = self.cues.clone();
        cues.sort_by_key(|cue| (cue.start_time_ms - captured).abs());
        cues.truncate(5);
        cues
    }
}

fn cue_time_label(time_ms: i64) -> String {
    let total = (time_ms / 1000).max(0);
    format!("{}:{:02}", total / 60, total % 60)
}

/// `color.copy(alpha = from.alpha)`
fn with_alpha_of(color: Color, from: Color) -> Color {
    Color((color.0 & 0x00FF_FFFF) | (from.0 & 0xFF00_0000))
}

fn with_opacity(color: Color, percent: f64) -> Color {
    let alpha = ((percent / 100.0).clamp(0.0, 1.0) * 255.0).round() as u32;
    Color((color.0 & 0x00FF_FFFF) | (alpha << 24))
}

impl PlaybackSession {
    pub(super) fn publish_subtitle_cues(&self) {
        let (captured, cues, is_loading, error) = {
            let tracks = self.tracks.lock();
            (
                tracks.cues.captured_position_ms,
                tracks.cues.nearest(),
                tracks.cues.is_loading,
                tracks.cues.error.clone(),
            )
        };
        let items: Vec<serde_json::Value> = cues
            .iter()
            .enumerate()
            .map(|(index, cue)| {
                json!({
                    "index": index,
                    "timeLabel": cue_time_label(cue.start_time_ms),
                    "text": cue.text,
                })
            })
            .collect();
        self.set_control_array("subtitleAutoSyncCues", json!(items));
        self.set_control_scalar("subtitleAutoSyncCapturedPositionMs", json!(captured.unwrap_or(-1)));
        self.set_control_scalar("subtitleAutoSyncIsLoading", json!(is_loading));
        self.set_control_scalar("subtitleAutoSyncErrorMessage", json!(error.unwrap_or_default()));
        self.push_controls();
    }

    pub(super) fn publish_subtitle_fonts(&self) {
        let Some(app) = self.app() else { return };
        let installed = app.player_settings.subtitle_fonts.installed();
        let items: Vec<serde_json::Value> = ps::BUILT_IN_SUBTITLE_FONTS
            .iter()
            .map(|id| json!({ "id": id, "label": ps::subtitle_font_label(id, Some(installed.as_slice())) }))
            .chain(installed.iter().map(|font| json!({ "id": font.id, "label": font.name })))
            .collect();
        self.set_control_array("subtitleFonts", json!(items));
        let failed = self.tracks.lock().font_import_failed;
        self.set_control_scalar("subtitleFontImportFailed", json!(failed));
    }

    /// `updateActiveSubtitleStyle`: the ASS style while an ASS subtitle shows, the plain one otherwise.
    fn update_active_subtitle_style(self: &Arc<Self>, transform: impl FnOnce(SubtitleStyleState) -> SubtitleStyleState) {
        let Some(app) = self.app() else { return };
        let Some(style) = self.active_subtitle_style() else { return };
        let updated = transform(style);
        let settings = &app.player_settings.player_settings_repository;
        if self.is_ass_subtitle_style_active() {
            settings.set_ass_subtitle_style(updated);
        } else {
            settings.set_subtitle_style(updated);
        }
        self.apply_subtitle_style_to_player(false);
        self.push_controls();
    }

    /// Returns true when `kind` was a subtitle style or manual sync event.
    pub(super) fn handle_subtitle_style_control(self: &Arc<Self>, kind: &str, value: f64) -> bool {
        let amount = value as i32;
        let swatch = || usize::try_from(value as i64).ok().and_then(|i| ps::subtitle_color_swatches().get(i).copied());
        match kind {
            "subtitleAutoSyncCapture" => {
                let position = self.snapshot().position_ms.max(0);
                {
                    let mut tracks = self.tracks.lock();
                    tracks.cues.captured_position_ms = Some(position);
                    tracks.cues.error = None;
                }
                self.load_subtitle_cues(false);
                self.publish_subtitle_cues();
            }
            "subtitleAutoSyncReload" => {
                self.load_subtitle_cues(true);
                self.publish_subtitle_cues();
            }
            "subtitleAutoSyncCue" => {
                let (captured, cue) = {
                    let tracks = self.tracks.lock();
                    let cue = usize::try_from(value as i64).ok().and_then(|i| tracks.cues.nearest().get(i).cloned());
                    (tracks.cues.captured_position_ms, cue)
                };
                if let (Some(captured), Some(cue)) = (captured, cue) {
                    let delay = (captured - cue.start_time_ms - ps::SUBTITLE_AUTO_SYNC_REACTION_COMPENSATION_MS)
                        .clamp(ps::SUBTITLE_DELAY_MIN_MS as i64, ps::SUBTITLE_DELAY_MAX_MS as i64);
                    self.set_subtitle_delay(delay as i32);
                }
            }
            "subtitleCustomStyleToggle" => {
                if self.is_ass_subtitle_style_active()
                    && self.engine().is_some_and(|e| e.supports_ass_style_customization())
                {
                    self.update_active_subtitle_style(|mut style| {
                        style.appearance.customize_ass = !style.appearance.customize_ass;
                        style
                    });
                }
            }
            "subtitleFontSizeDelta" => self.update_active_subtitle_style(|mut style| {
                style.font_size_sp = style
                    .font_size_sp
                    .saturating_add(amount)
                    .clamp(*ps::SUBTITLE_FONT_SIZE_RANGE_SP.start(), *ps::SUBTITLE_FONT_SIZE_RANGE_SP.end());
                style
            }),
            "subtitleOutlineToggle" => self.update_active_subtitle_style(|mut style| {
                style.outline_enabled = !style.outline_enabled;
                style
            }),
            "subtitleBoldToggle" => self.update_active_subtitle_style(|mut style| {
                style.bold = !style.bold;
                style
            }),
            "subtitleBottomOffsetDelta" => self.update_active_subtitle_style(|mut style| {
                style.bottom_offset = style.bottom_offset.saturating_add(amount).clamp(0, 200);
                style
            }),
            "subtitleTextColor" => {
                if let Some(color) = swatch() {
                    self.update_active_subtitle_style(|mut style| {
                        style.text_color = with_alpha_of(color, style.text_color);
                        style
                    });
                }
            }
            "subtitleOutlineColor" => {
                if let Some(color) = swatch() {
                    self.update_active_subtitle_style(|mut style| {
                        style.outline_color = color;
                        style
                    });
                }
            }
            "subtitleBackgroundColor" => {
                if let Some(color) = swatch() {
                    self.update_active_subtitle_style(|mut style| {
                        style.background_color = with_alpha_of(color, style.background_color);
                        style
                    });
                }
            }
            "subtitleBackgroundOpacity" => self.update_active_subtitle_style(|mut style| {
                style.background_color = with_opacity(style.background_color, value);
                style
            }),
            "subtitleTextOpacity" => self.update_active_subtitle_style(|mut style| {
                style.text_color = with_opacity(style.text_color, value);
                style
            }),
            "subtitleShadowToggle" => self.update_active_subtitle_style(|mut style| {
                style.appearance.shadow_enabled = !style.appearance.shadow_enabled;
                style
            }),
            "subtitleShadowOpacityDelta" => self.update_active_subtitle_style(|mut style| {
                style.appearance.shadow_opacity = style.appearance.shadow_opacity.saturating_add(amount).clamp(0, 100);
                style
            }),
            "subtitleShadowSizeDelta" => self.update_active_subtitle_style(|mut style| {
                style.appearance.shadow_size = style.appearance.shadow_size.saturating_add(amount).clamp(1, 8);
                style
            }),
            "subtitleStyleReset" => self.update_active_subtitle_style(|style| ps::reset_appearance(&style)),
            "subtitleFont" => {
                let Some(app) = self.app() else { return true };
                let ids: Vec<String> = ps::BUILT_IN_SUBTITLE_FONTS
                    .iter()
                    .map(|id| id.to_string())
                    .chain(app.player_settings.subtitle_fonts.installed().into_iter().map(|f| f.id))
                    .collect();
                if let Some(id) = usize::try_from(value as i64).ok().and_then(|i| ids.get(i).cloned()) {
                    self.update_active_subtitle_style(move |mut style| {
                        style.appearance.font_id = id;
                        style
                    });
                }
            }
            "subtitleFontImport" => self.import_subtitle_font(),
            "subtitleFontRemove" => self.remove_subtitle_font(value as i64),
            _ => return false,
        }
        true
    }

    /// Asks for a font file, installs it and uses it.
    fn import_subtitle_font(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        self.tracks.lock().font_import_failed = false;
        self.publish_subtitle_fonts();
        self.push_controls();
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move {
            let imported = tokio::task::spawn_blocking(move || {
                let path = ps::choose_file("Import font", "Fonts\0*.ttf;*.otf\0\0")?;
                let name = path.file_name()?.to_string_lossy().into_owned();
                let result = std::fs::read(&path)
                    .map_err(anyhow::Error::from)
                    .and_then(|bytes| app.player_settings.subtitle_fonts.import(&name, &bytes));
                Some(result)
            })
            .await
            .ok()
            .flatten();
            let Some(me) = weak.upgrade() else { return };
            match imported {
                Some(Ok(font)) => {
                    me.update_active_subtitle_style(move |mut style| {
                        style.appearance.font_id = font.id;
                        style
                    });
                }
                Some(Err(_)) => me.tracks.lock().font_import_failed = true,
                None => return,
            }
            me.publish_subtitle_fonts();
            me.push_controls();
        });
    }

    /// Removes an imported font (the row counts the built-in ones first).
    fn remove_subtitle_font(self: &Arc<Self>, row: i64) {
        let Some(app) = self.app() else { return };
        let fonts = app.player_settings.subtitle_fonts.installed();
        let Some(font) = usize::try_from(row - ps::BUILT_IN_SUBTITLE_FONTS.len() as i64)
            .ok()
            .and_then(|i| fonts.get(i))
        else {
            return;
        };
        app.player_settings.subtitle_fonts.remove(&font.id);
        let repository = &app.player_settings.player_settings_repository;
        let settings = repository.ui_state.value();
        if settings.subtitle_style.appearance.font_id == font.id {
            let mut style = settings.subtitle_style.clone();
            style.appearance.font_id = "default".to_string();
            repository.set_subtitle_style(style);
        }
        if settings.ass_subtitle_style.appearance.font_id == font.id {
            let mut style = settings.ass_subtitle_style.clone();
            style.appearance.font_id = "default".to_string();
            repository.set_ass_subtitle_style(style);
        }
        self.publish_subtitle_fonts();
        self.apply_subtitle_style_to_player(false);
        self.push_controls();
    }

    /// `loadSubtitleAutoSyncCues`
    fn load_subtitle_cues(self: &Arc<Self>, force: bool) {
        let Some(app) = self.app() else { return };
        let addons = self.addon_subtitles_merged();
        let selected = self.tracks.lock().selected_addon_id.clone();
        let Some(subtitle) = ps::find_selected_addon(&addons, selected.as_deref()).cloned() else { return };
        if !force && !self.tracks.lock().cues.cues.is_empty() {
            return;
        }
        let local = ps::is_local_subtitle_uri(&subtitle.url);
        // Offline the download would only hang.
        if !local && app.core.network_status.ui_state.value().condition == crate::core::network::status::NetworkCondition::NoInternet {
            return;
        }
        {
            let mut tracks = self.tracks.lock();
            tracks.cues.is_loading = true;
            tracks.cues.error = None;
        }
        let headers: BTreeMap<String, String> = self
            .active()
            .external_subtitle_headers()
            .remove(&subtitle.url)
            .unwrap_or_default()
            .into_iter()
            .collect();
        let headers: std::collections::HashMap<String, String> =
            super::session_host::sanitize_playback_headers(Some(&headers)).into_iter().collect();
        let weak = Arc::downgrade(self);
        self.spawn_item_task(async move {
            let body = if local {
                crate::library::downloads_platform_downloader::to_local_file(&subtitle.url)
                    .and_then(|file| std::fs::read_to_string(file).ok())
            } else {
                app.subsync_load
                    .auto_sync_subtitle_http
                    .get(&subtitle.url, &headers, SUBTITLE_SYNC_MAX_BYTES, Some(subtitle.language.as_str()))
                    .await
                    .ok()
                    .filter(|response| (200..300).contains(&response.status))
                    .map(|response| response.body)
            };
            let result = body
                .map(|body| ps::PlayerSubtitleCueParser::parse(&body, Some(subtitle.url.as_str())))
                .ok_or(LINES_LOAD_ERROR);
            let Some(me) = weak.upgrade() else { return };
            // Another subtitle picked meanwhile has its own lines.
            let addons = me.addon_subtitles_merged();
            let selected = me.tracks.lock().selected_addon_id.clone();
            if ps::find_selected_addon(&addons, selected.as_deref()).map(|s| s.url.as_str()) != Some(subtitle.url.as_str()) {
                return;
            }
            {
                let mut tracks = me.tracks.lock();
                tracks.cues.is_loading = false;
                match result {
                    Ok(cues) => {
                        tracks.cues.error = cues.is_empty().then(|| NO_LINES.to_string());
                        tracks.cues.cues = cues;
                    }
                    Err(message) => tracks.cues.error = Some(message.to_string()),
                }
            }
            me.publish_subtitle_cues();
        });
    }
}
