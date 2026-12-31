//! Kotlin core/ui: AppTheme, CustomThemeColors, PosterCardStyleRepository/Storage,
//! CardDepthStyleRepository/Storage, AppPresenceState (the non-Compose parts).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::storage::profile_key;
use crate::core::{Core, StateFlow};

pub const POSTER_CARD_STYLE_STORE: &str = "nuvio_poster_card_style";
pub const CARD_DEPTH_STYLE_STORE: &str = "nuvio_card_depth_style";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
pub enum AppTheme {
    #[default]
    GOLD,
    JADE,
    ROSE_GOLD,
    ARCTIC_BLUE,
    GRAPHITE,
    CUSTOM,
    CRIMSON,
    OCEAN,
    VIOLET,
    EMERALD,
    AMBER,
    ROSE,
    WHITE,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomThemeColors {
    pub first: i32,
    pub second: i32,
    pub third: i32,
}

impl Default for CustomThemeColors {
    fn default() -> Self {
        Self { first: 0xB75AFF, second: 0xEC70A9, third: 0xFFB37A }
    }
}

impl CustomThemeColors {
    pub fn colors(&self) -> [i32; 3] {
        [self.first, self.second, self.third]
    }
    pub fn is_solid(&self) -> bool {
        self.first == self.second && self.second == self.third
    }
    pub fn encode(&self) -> String {
        self.colors().iter().map(|c| format_hex_color(*c)).collect::<Vec<_>>().join(",")
    }
    pub fn solid(color: i32) -> Self {
        Self { first: color, second: color, third: color }
    }
    pub fn decode(value: Option<&str>) -> Self {
        let Some(value) = value else { return Self::default() };
        let mut colors = Vec::new();
        for part in value.split(',') {
            match parse_hex_color(part) {
                Some(color) => colors.push(color),
                None => return Self::default(),
            }
        }
        if colors.len() == 3 {
            Self { first: colors[0], second: colors[1], third: colors[2] }
        } else {
            Self::default()
        }
    }
}

pub fn parse_hex_color(value: &str) -> Option<i32> {
    let trimmed = value.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    i32::from_str_radix(hex, 16).ok()
}

pub fn format_hex_color(color: i32) -> String {
    format!("#{:06X}", color)
}

const DEFAULT_POSTER_CARD_WIDTH_DP: i32 = 126;

fn normalize_hover_preview_open_delay_millis(delay: i32) -> i32 {
    (delay.clamp(500, 5_000) as f32 / 500.0).round() as i32 * 500
}

fn normalize_hover_preview_trailer_start_seconds(seconds: i32) -> i32 {
    seconds.clamp(0, 5)
}

/// Kotlin `decodeFromString` with `coerceInputValues`: nulls and unknown enum names fall back to defaults.
fn decode_poster_card_style(payload: &str) -> Option<PosterCardStyleUiState> {
    let mut value: serde_json::Value = serde_json::from_str(payload).ok()?;
    value.as_object_mut()?.retain(|key, v| {
        !v.is_null()
            && (key != "animatedArtworkMode" || !matches!(v.as_str(), Some(s) if !["Always", "OnHover", "Off"].contains(&s)))
    });
    serde_json::from_value(value).ok()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimatedArtworkMode {
    #[default]
    Always,
    OnHover,
    Off,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PosterCardStyleUiState {
    pub width_dp: i32,
    pub height_dp: i32,
    pub corner_radius_dp: i32,
    pub catalog_landscape_mode_enabled: bool,
    pub hide_labels_enabled: bool,
    pub hover_preview_enabled: bool,
    pub hover_preview_open_delay_millis: i32,
    pub hover_preview_trailer_enabled: bool,
    pub hover_preview_trailer_sound_enabled: bool,
    pub hover_preview_trailer_start_seconds: i32,
    pub home_hero_trailer_enabled: bool,
    pub always_show_landscape_clearlogo: bool,
    pub animated_artwork_mode: AnimatedArtworkMode,
    pub show_library_badge: bool,
}

impl Default for PosterCardStyleUiState {
    fn default() -> Self {
        Self {
            width_dp: 126,
            height_dp: 189,
            corner_radius_dp: 12,
            catalog_landscape_mode_enabled: false,
            hide_labels_enabled: false,
            hover_preview_enabled: true,
            hover_preview_open_delay_millis: 2_000,
            hover_preview_trailer_enabled: false,
            hover_preview_trailer_sound_enabled: false,
            hover_preview_trailer_start_seconds: 0,
            home_hero_trailer_enabled: false,
            always_show_landscape_clearlogo: false,
            animated_artwork_mode: AnimatedArtworkMode::Always,
            show_library_badge: false,
        }
    }
}

pub struct PosterCardStyleRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<PosterCardStyleUiState>,
    has_loaded: AtomicBool,
}

impl PosterCardStyleRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(PosterCardStyleUiState::default()), has_loaded: AtomicBool::new(false) }
    }
    pub fn ensure_loaded(&self) {
        if !self.has_loaded.load(Ordering::SeqCst) {
            self.load_from_disk();
        }
    }
    pub fn on_profile_changed(&self) {
        self.load_from_disk();
    }
    pub fn clear_local_state(&self) {
        self.has_loaded.store(false, Ordering::SeqCst);
        self.ui_state.set(PosterCardStyleUiState::default());
    }
    pub fn set_width_dp(&self, width_dp: i32) {
        self.update(|s| {
            s.width_dp = width_dp;
            s.height_dp = width_dp.wrapping_mul(3) / 2;
        });
    }
    pub fn set_corner_radius_dp(&self, corner_radius_dp: i32) {
        self.update(|s| s.corner_radius_dp = corner_radius_dp);
    }
    pub fn set_catalog_landscape_mode_enabled(&self, enabled: bool) {
        self.update(|s| s.catalog_landscape_mode_enabled = enabled);
    }
    pub fn set_show_library_badge(&self, enabled: bool) {
        self.update(|s| s.show_library_badge = enabled);
    }
    pub fn set_hide_labels_enabled(&self, enabled: bool) {
        self.update(|s| s.hide_labels_enabled = enabled);
    }
    pub fn set_hover_preview_enabled(&self, enabled: bool) {
        self.update(|s| s.hover_preview_enabled = enabled);
    }
    pub fn set_hover_preview_trailer_enabled(&self, enabled: bool) {
        self.update(|s| s.hover_preview_trailer_enabled = enabled);
    }
    pub fn set_hover_preview_trailer_sound_enabled(&self, enabled: bool) {
        self.update(|s| s.hover_preview_trailer_sound_enabled = enabled);
    }
    pub fn set_always_show_landscape_clearlogo(&self, enabled: bool) {
        self.update(|s| s.always_show_landscape_clearlogo = enabled);
    }
    pub fn set_hover_preview_open_delay_millis(&self, delay_millis: i32) {
        self.update(|s| s.hover_preview_open_delay_millis = normalize_hover_preview_open_delay_millis(delay_millis));
    }
    pub fn set_hover_preview_trailer_start_seconds(&self, start_seconds: i32) {
        self.update(|s| s.hover_preview_trailer_start_seconds = normalize_hover_preview_trailer_start_seconds(start_seconds));
    }
    pub fn set_animated_artwork_mode(&self, mode: AnimatedArtworkMode) {
        self.update(|s| s.animated_artwork_mode = mode);
    }

    fn key(&self) -> String {
        profile_key("poster_card_style", self.core.app().account.profile_repository.active_profile_id())
    }

    fn update(&self, change: impl FnOnce(&mut PosterCardStyleUiState)) {
        self.ensure_loaded();
        let current = self.ui_state.value();
        let mut next = current.clone();
        change(&mut next);
        if current == next {
            return;
        }
        self.ui_state.set(next.clone());
        self.core.storage.store(POSTER_CARD_STYLE_STORE).put_json(&self.key(), &next);
    }

    fn load_from_disk(&self) {
        self.has_loaded.store(true, Ordering::SeqCst);
        let payload = self.core.storage.store(POSTER_CARD_STYLE_STORE).get_string(&self.key()).unwrap_or_default();
        let next = decode_poster_card_style(payload.trim())
            .map(|mut stored| {
                if stored.width_dp <= 0 {
                    stored.width_dp = DEFAULT_POSTER_CARD_WIDTH_DP;
                }
                if stored.height_dp <= 0 {
                    stored.height_dp = stored.width_dp.wrapping_mul(3) / 2;
                }
                stored.corner_radius_dp = stored.corner_radius_dp.max(0);
                stored.hover_preview_open_delay_millis =
                    normalize_hover_preview_open_delay_millis(stored.hover_preview_open_delay_millis);
                stored.hover_preview_trailer_start_seconds =
                    normalize_hover_preview_trailer_start_seconds(stored.hover_preview_trailer_start_seconds);
                stored
            })
            .unwrap_or_default();
        self.ui_state.set(next);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NuvioCardDepthSurface {
    Posters,
    ContinueWatching,
    EpisodeCards,
    Cast,
    Trailers,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CardDepthStyleUiState {
    pub enabled: bool,
    pub edge_strength: i32,
    pub sheen_strength: i32,
    pub edge_coverage: i32,
    pub posters_enabled: bool,
    pub continue_watching_enabled: bool,
    pub episode_cards_enabled: bool,
    pub cast_enabled: bool,
    pub trailers_enabled: bool,
}

impl Default for CardDepthStyleUiState {
    fn default() -> Self {
        Self {
            enabled: false,
            edge_strength: 28,
            sheen_strength: 10,
            edge_coverage: 0,
            posters_enabled: true,
            continue_watching_enabled: true,
            episode_cards_enabled: true,
            cast_enabled: true,
            trailers_enabled: true,
        }
    }
}

pub struct CardDepthStyleRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<CardDepthStyleUiState>,
    has_loaded: AtomicBool,
}

impl CardDepthStyleRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(CardDepthStyleUiState::default()), has_loaded: AtomicBool::new(false) }
    }
    pub fn ensure_loaded(&self) {
        if !self.has_loaded.load(Ordering::SeqCst) {
            self.load_from_disk();
        }
    }
    pub fn on_profile_changed(&self) {
        self.load_from_disk();
    }
    pub fn clear_local_state(&self) {
        self.has_loaded.store(false, Ordering::SeqCst);
        self.ui_state.set(CardDepthStyleUiState::default());
    }
    pub fn set_enabled(&self, enabled: bool) {
        self.update(|s| s.enabled = enabled);
    }
    pub fn set_edge_strength(&self, strength: i32) {
        self.update(|s| s.edge_strength = strength.clamp(0, 100));
    }
    pub fn set_sheen_strength(&self, strength: i32) {
        self.update(|s| s.sheen_strength = strength.clamp(0, 100));
    }
    pub fn set_edge_coverage(&self, coverage: i32) {
        self.update(|s| s.edge_coverage = coverage.clamp(0, 100));
    }
    pub fn set_surface_enabled(&self, surface: NuvioCardDepthSurface, enabled: bool) {
        self.update(|s| match surface {
            NuvioCardDepthSurface::Posters => s.posters_enabled = enabled,
            NuvioCardDepthSurface::ContinueWatching => s.continue_watching_enabled = enabled,
            NuvioCardDepthSurface::EpisodeCards => s.episode_cards_enabled = enabled,
            NuvioCardDepthSurface::Cast => s.cast_enabled = enabled,
            NuvioCardDepthSurface::Trailers => s.trailers_enabled = enabled,
        });
    }

    fn key(&self) -> String {
        profile_key("card_depth_style_payload", self.core.app().account.profile_repository.active_profile_id())
    }

    fn update(&self, change: impl FnOnce(&mut CardDepthStyleUiState)) {
        self.ensure_loaded();
        let current = self.ui_state.value();
        let mut next = current.clone();
        change(&mut next);
        if current == next {
            return;
        }
        self.ui_state.set(next.clone());
        self.core.storage.store(CARD_DEPTH_STYLE_STORE).put_json(&self.key(), &next);
    }

    fn load_from_disk(&self) {
        self.has_loaded.store(true, Ordering::SeqCst);
        let payload = self.core.storage.store(CARD_DEPTH_STYLE_STORE).get_string(&self.key()).unwrap_or_default();
        let next = serde_json::from_str::<CardDepthStyleUiState>(payload.trim())
            .map(|mut stored| {
                stored.edge_strength = stored.edge_strength.clamp(0, 100);
                stored.sheen_strength = stored.sheen_strength.clamp(0, 100);
                stored.edge_coverage = stored.edge_coverage.clamp(0, 100);
                stored
            })
            .unwrap_or_default();
        self.ui_state.set(next);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PresenceSnapshot {
    Details { title: String },
    Player {
        title: String,
        episode_label: Option<String>,
        poster_url: Option<String>,
        is_playing: bool,
        position_ms: i64,
        duration_ms: i64,
    },
}

pub struct AppPresenceState {
    pub current: StateFlow<Option<PresenceSnapshot>>,
}

impl AppPresenceState {
    pub fn new() -> Self { Self { current: StateFlow::new(None) } }
    pub fn publish(&self, snapshot: Option<PresenceSnapshot>) { self.current.set(snapshot) }
}

impl Default for AppPresenceState {
    fn default() -> Self { Self::new() }
}

/// Port of the storage half of CustomThemeColorsTest.
#[cfg(test)]
mod custom_theme_tests {
    use super::*;

    #[test]
    fn saved_colours_use_the_tv_format_and_bad_ones_fall_back() {
        assert_eq!(CustomThemeColors::default().encode(), "#B75AFF,#EC70A9,#FFB37A");
        let colors = CustomThemeColors { first: 0x000001, second: 0x123ABC, third: 0xFFFFFF };
        assert_eq!(colors.encode(), "#000001,#123ABC,#FFFFFF");
        assert_eq!(CustomThemeColors::decode(Some("000001, #123abc ,ffffff")), colors);
        for bad in ["", "#123456", "#123456,#654321", "#123456,invalid,#FFFFFF", "1,2,3", "#000000,#111111,#222222,#333333"] {
            assert_eq!(CustomThemeColors::decode(Some(bad)), CustomThemeColors::default(), "{bad}");
        }
        assert_eq!(CustomThemeColors::decode(None), CustomThemeColors::default());
    }

    #[test]
    fn hex_input_takes_only_six_digits() {
        assert_eq!(parse_hex_color(" #abcdef "), Some(0xABCDEF));
        assert_eq!(parse_hex_color("000000"), Some(0));
        for bad in ["#FFF", "#FF000000", "GG0000", "12345", "1234567", "##123456", "-12345", ""] {
            assert_eq!(parse_hex_color(bad), None, "{bad}");
        }
    }
}
