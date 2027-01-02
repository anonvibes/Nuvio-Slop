//! The `PlayerEngineController` side of NativePlayerController.kt: what the player runtime and auto sync
//! call, over a `PlayerSession`.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;

use super::engine::PlayerEngineController;
use super::player::MpvSubtitleStyle;
use super::session::{resolve_file_url, subtitle_style, PlayerSession};
use crate::core::Core;
use crate::player_settings::{
    AudioTrack, PlayerLiveStats, PlayerMediaInfo, SubtitleStyleState, SubtitleTrack,
};

/// `(subtitle url) -> request headers` for add-on and stream subtitles.
pub type SubtitleHeadersFn = Arc<dyn Fn(&str) -> HashMap<String, String> + Send + Sync>;

pub struct DesktopEngineController {
    session: PlayerSession,
    core: Arc<Core>,
    subtitle_headers: SubtitleHeadersFn,
}

fn is_local_path(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    !lower.starts_with("http://") && !lower.starts_with("https://")
}

/// `SubtitleStyleState` as NativePlayerController.applySubtitleStyle hands it to mpv.
pub fn mpv_subtitle_style(core: &Core, style: &SubtitleStyleState) -> MpvSubtitleStyle {
    let shadow = subtitle_style::shadow(
        style.outline_enabled,
        style.outline_width,
        &style.outline_color.to_storage_hex_string(),
        style.appearance.shadow_enabled,
        // Only "fully transparent or not" matters.
        (style.background_color.0 >> 24) as f32 / 255.0,
        style.appearance.shadow_opacity,
        style.appearance.shadow_size,
    );
    let fonts = &core.app().player_settings.subtitle_font_resolver;
    MpvSubtitleStyle {
        text_color: style.text_color.to_storage_hex_string(),
        background_color: style.background_color.to_storage_hex_string(),
        outline_color: shadow.outline_color,
        outline_size: shadow.outline_size,
        bold: style.bold,
        font_size: subtitle_style::font_size(style.font_size_sp as f32),
        sub_pos: subtitle_style::position(style.bottom_offset),
        use_libass: !style.appearance.customize_ass,
        strip_sdh: style.strip_sdh,
        font: fonts.mpv_font_name(&style.appearance.font_id),
        fonts_dir: fonts.fonts_dir(&style.appearance.font_id),
        shadow_color: shadow.color,
        shadow_offset: shadow.offset,
        shadow_blur: shadow.blur,
    }
}

impl DesktopEngineController {
    pub fn new(session: PlayerSession, core: Arc<Core>, subtitle_headers: SubtitleHeadersFn) -> Self {
        Self { session, core, subtitle_headers }
    }
}

#[async_trait]
impl PlayerEngineController for DesktopEngineController {
    fn get_audio_tracks(&self) -> Vec<AudioTrack> {
        self.session
            .audio_tracks()
            .into_iter()
            .map(|t| AudioTrack {
                index: t.index,
                id: t.id,
                label: t.label,
                language: t.language,
                is_selected: t.is_selected,
            })
            .collect()
    }

    fn get_subtitle_tracks(&self) -> Vec<SubtitleTrack> {
        self.session
            .subtitle_tracks()
            .into_iter()
            .map(|t| {
                let is_forced = t.is_forced
                    || crate::player_settings::infer_forced_subtitle_track(
                        Some(t.label.as_str()),
                        t.language.as_deref(),
                        Some(t.id.as_str()),
                        false,
                    );
                let format_badge = crate::player_settings::subtitle_format_badge_for_codec(Some(t.codec.as_str()));
                SubtitleTrack {
                    index: t.index,
                    id: t.id,
                    label: t.label,
                    language: t.language,
                    is_selected: t.is_selected,
                    is_forced,
                    format_badge,
                }
            })
            .collect()
    }

    fn apply_audio_language_preferences(&self, languages: &[String]) {
        self.session.apply_audio_language_preferences(languages);
        let index = crate::player_settings::find_preferred_audio_track_index(&self.get_audio_tracks(), languages);
        if index >= 0 {
            self.session.select_audio_track(index);
        }
    }

    fn select_audio_track(&self, index: i32) {
        self.session.select_audio_track(index)
    }

    fn select_subtitle_track(&self, index: i32) {
        self.session.select_subtitle_track(index)
    }

    fn set_subtitle_uri(&self, url: &str) {
        let request = self.session.begin_subtitle_request();
        if is_local_path(url) {
            self.session.apply_external_subtitle(request, &resolve_file_url(url));
            return;
        }
        // mpv would block playback while fetching a remote file, so it only ever gets a local one.
        let headers = (self.subtitle_headers)(url);
        let session = self.session.clone();
        let core = self.core.clone();
        let url = url.to_string();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            self.session.apply_external_subtitle(request, &url);
            return;
        };
        runtime.spawn(async move {
            let resolved = crate::player_settings::resolve_subtitle_file(&core, &url, &headers)
                .await
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or(url);
            // A newer selection makes this request stale; `apply_external_subtitle` drops it.
            let _ = tokio::task::spawn_blocking(move || session.apply_external_subtitle(request, &resolved)).await;
        });
    }

    fn clear_external_subtitle_and_select(&self, track_index: i32) {
        self.session.clear_external_subtitle_and_select(track_index)
    }

    fn apply_subtitle_style(&self, style: &SubtitleStyleState) {
        self.session.apply_subtitle_style(mpv_subtitle_style(&self.core, style));
    }

    fn set_subtitle_visible(&self, visible: bool) {
        self.session.set_subtitle_visible(visible)
    }

    fn set_subtitle_delay_ms(&self, delay_ms: i32) {
        self.session.set_subtitle_delay_ms(delay_ms)
    }

    fn supports_ass_style_customization(&self) -> bool {
        true
    }

    fn renders_ass_natively(&self) -> bool {
        true
    }

    async fn get_media_info(&self) -> PlayerMediaInfo {
        let session = self.session.clone();
        tokio::task::spawn_blocking(move || {
            crate::player_settings::mpv_media_info(&|name| Some(session.string_property(name)).filter(|v| !v.trim().is_empty()))
        })
        .await
        .unwrap_or_default()
    }

    async fn get_live_stats(&self) -> Option<PlayerLiveStats> {
        let session = self.session.clone();
        tokio::task::spawn_blocking(move || {
            crate::player_settings::mpv_live_stats(&|name| Some(session.string_property(name)).filter(|v| !v.trim().is_empty()))
        })
        .await
        .ok()
    }
}
