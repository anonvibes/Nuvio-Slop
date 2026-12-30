//! Kotlin core/ui: AppTheme, CustomThemeColors, PosterCardStyleRepository/Storage,
//! CardDepthStyleRepository/Storage, AppPresenceState (the non-Compose parts).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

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
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<PosterCardStyleUiState>,
}

impl PosterCardStyleRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(PosterCardStyleUiState::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn set_width_dp(&self, width_dp: i32) { let _ = width_dp; todo!() }
    pub fn set_corner_radius_dp(&self, corner_radius_dp: i32) { let _ = corner_radius_dp; todo!() }
    pub fn set_catalog_landscape_mode_enabled(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_show_library_badge(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_hide_labels_enabled(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_hover_preview_enabled(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_hover_preview_open_delay_millis(&self, delay_millis: i32) { let _ = delay_millis; todo!() }
    pub fn set_hover_preview_trailer_enabled(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_hover_preview_trailer_sound_enabled(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_hover_preview_trailer_start_seconds(&self, start_seconds: i32) { let _ = start_seconds; todo!() }
    pub fn set_always_show_landscape_clearlogo(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_animated_artwork_mode(&self, mode: AnimatedArtworkMode) { let _ = mode; todo!() }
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
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<CardDepthStyleUiState>,
}

impl CardDepthStyleRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(CardDepthStyleUiState::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn set_enabled(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_edge_strength(&self, strength: i32) { let _ = strength; todo!() }
    pub fn set_sheen_strength(&self, strength: i32) { let _ = strength; todo!() }
    pub fn set_edge_coverage(&self, coverage: i32) { let _ = coverage; todo!() }
    pub fn set_surface_enabled(&self, surface: NuvioCardDepthSurface, enabled: bool) { let _ = (surface, enabled); todo!() }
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
