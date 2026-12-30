//! Port of SubtitleAudioModels.kt.

use serde::{Deserialize, Serialize};

use super::subtitle_appearance::SubtitleAppearance;

/// Kotlin Compose `Color`, held as 0xAARRGGBB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Color(pub u32);

impl Color {
    pub const WHITE: Color = Color(0xFFFF_FFFF);
    pub const BLACK: Color = Color(0xFF00_0000);
    pub const TRANSPARENT: Color = Color(0x0000_0000);
    /// Kotlin `Color.toStorageHexString()`.
    pub fn to_storage_hex_string(&self) -> String {
        todo!()
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrack {
    pub index: i32,
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub is_selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SubtitleFormatBadge {
    #[serde(rename = "ASS")]
    Ass,
    #[serde(rename = "PGS")]
    Pgs,
    #[serde(rename = "VOBSUB")]
    VobSub,
    #[serde(rename = "DVB")]
    Dvb,
}

impl SubtitleFormatBadge {
    pub fn label(&self) -> &'static str {
        todo!()
    }
}

pub fn subtitle_format_badge_for_codec(codec: Option<&str>) -> Option<SubtitleFormatBadge> {
    let _ = codec;
    todo!()
}

pub fn subtitle_format_badge_from_name(names: &[Option<&str>]) -> Option<SubtitleFormatBadge> {
    let _ = names;
    todo!()
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleTrack {
    pub index: i32,
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub is_selected: bool,
    #[serde(default)]
    pub is_forced: bool,
    #[serde(default)]
    pub format_badge: Option<SubtitleFormatBadge>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonSubtitle {
    pub id: String,
    pub url: String,
    pub language: String,
    pub display: String,
    #[serde(default)]
    pub addon_name: Option<String>,
    #[serde(default)]
    pub is_selected: bool,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

pub const SUBTITLE_DELAY_MIN_MS: i32 = -60_000;
pub const SUBTITLE_DELAY_MAX_MS: i32 = 60_000;
pub const SUBTITLE_DELAY_STEP_MS: i32 = 100;
pub const SUBTITLE_AUTO_SYNC_REACTION_COMPENSATION_MS: i64 = 300;
pub const AUDIO_DELAY_MIN_MS: i32 = -60_000;
pub const AUDIO_DELAY_MAX_MS: i32 = 60_000;
pub const AUDIO_DELAY_STEP_MS: i32 = 25;
pub const AUDIO_AMPLIFICATION_MIN_DB: i32 = 0;
pub const AUDIO_AMPLIFICATION_MAX_DB: i32 = 10;
pub const CENTER_MIX_LEVEL_MIN_DB: i32 = -10;
pub const CENTER_MIX_LEVEL_MAX_DB: i32 = 30;
pub const SUBTITLE_OUTLINE_WIDTH_DEFAULT: i32 = 2;
pub const SUBTITLE_OUTLINE_WIDTH_RANGE: std::ops::RangeInclusive<i32> = 1..=5;
/// Desktop value of `subtitleFontSizeRangeSp`.
pub const SUBTITLE_FONT_SIZE_RANGE_SP: std::ops::RangeInclusive<i32> = 6..=40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum AudioOutputChannels {
    #[default]
    #[serde(rename = "2.0")]
    Channels2_0,
    #[serde(rename = "2.1")]
    Channels2_1,
    #[serde(rename = "3.0")]
    Channels3_0,
    #[serde(rename = "3.1")]
    Channels3_1,
    #[serde(rename = "4.0")]
    Channels4_0,
    #[serde(rename = "4.1")]
    Channels4_1,
    #[serde(rename = "5.0")]
    Channels5_0,
    #[serde(rename = "5.1")]
    Channels5_1,
    #[serde(rename = "7.0")]
    Channels7_0,
    #[serde(rename = "7.1")]
    Channels7_1,
}

impl AudioOutputChannels {
    pub fn setting_value(&self) -> &'static str {
        todo!()
    }
    pub fn from_setting_value(value: Option<&str>) -> Self {
        let _ = value;
        todo!()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NightMode {
    #[default]
    Off,
    Light,
    Medium,
    Strong,
}

impl NightMode {
    pub fn setting_value(&self) -> &'static str {
        todo!()
    }
    pub fn from_setting_value(value: Option<&str>) -> Self {
        let _ = value;
        todo!()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleStyleState {
    pub text_color: Color,
    pub background_color: Color,
    pub outline_color: Color,
    pub outline_enabled: bool,
    pub outline_width: i32,
    pub bold: bool,
    pub font_size_sp: i32,
    pub bottom_offset: i32,
    pub strip_sdh: bool,
    pub use_forced_subtitles: bool,
    pub show_only_preferred_languages: bool,
    pub appearance: SubtitleAppearance,
}

impl Default for SubtitleStyleState {
    fn default() -> Self {
        Self {
            text_color: Color::WHITE,
            background_color: Color::TRANSPARENT,
            outline_color: Color::BLACK,
            outline_enabled: true,
            outline_width: SUBTITLE_OUTLINE_WIDTH_DEFAULT,
            bold: false,
            font_size_sp: 18,
            bottom_offset: 20,
            strip_sdh: false,
            use_forced_subtitles: true,
            show_only_preferred_languages: false,
            appearance: SubtitleAppearance::default(),
        }
    }
}

impl SubtitleStyleState {
    /// Kotlin `SubtitleStyleState.DEFAULT`.
    pub fn default_style() -> Self {
        Self::default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleSyncCue {
    pub start_time_ms: i64,
    pub end_time_ms: i64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SubtitleAutoSyncUiState {
    pub captured_position_ms: Option<i64>,
    pub cues: Vec<SubtitleSyncCue>,
    pub is_loading: bool,
    pub error_message: Option<String>,
}

/// Kotlin `SubtitleColorSwatches`.
pub fn subtitle_color_swatches() -> Vec<Color> {
    todo!()
}

pub fn subtitle_color_from_storage(value: Option<&str>) -> Option<Color> {
    let _ = value;
    todo!()
}

pub fn localized_track_display_name(label: Option<&str>, language: Option<&str>, index: i32) -> String {
    let _ = (label, language, index);
    todo!()
}
