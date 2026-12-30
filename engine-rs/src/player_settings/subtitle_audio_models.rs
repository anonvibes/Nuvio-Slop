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
        format!("#{:08X}", self.0)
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
        match self {
            Self::Ass => "ASS",
            Self::Pgs => "PGS",
            Self::VobSub => "VobSub",
            Self::Dvb => "DVB",
        }
    }
}

pub fn subtitle_format_badge_for_codec(codec: Option<&str>) -> Option<SubtitleFormatBadge> {
    match codec?.trim().to_lowercase().as_str() {
        "ass" | "ssa" => Some(SubtitleFormatBadge::Ass),
        "hdmv_pgs_subtitle" | "pgssub" => Some(SubtitleFormatBadge::Pgs),
        "dvd_subtitle" | "dvdsub" => Some(SubtitleFormatBadge::VobSub),
        "dvb_subtitle" | "dvbsub" => Some(SubtitleFormatBadge::Dvb),
        _ => None,
    }
}

pub fn subtitle_format_badge_from_name(names: &[Option<&str>]) -> Option<SubtitleFormatBadge> {
    // Kotlin Java `\b` is ASCII based here.
    static WORDS: std::sync::OnceLock<Vec<(regex::Regex, SubtitleFormatBadge)>> = std::sync::OnceLock::new();
    let words = WORDS.get_or_init(|| {
        [
            (r"(?i-u:\b(pgs|pgssub|sup|hdmv)\b)", SubtitleFormatBadge::Pgs),
            (r"(?i-u:\b(vobsub|dvdsub|idx)\b)", SubtitleFormatBadge::VobSub),
            (r"(?i-u:\b(dvb|dvbsub)\b)", SubtitleFormatBadge::Dvb),
            (r"(?i-u:\b(ass|ssa)\b)", SubtitleFormatBadge::Ass),
        ]
        .into_iter()
        .filter_map(|(pattern, badge)| regex::Regex::new(pattern).ok().map(|regex| (regex, badge)))
        .collect()
    });
    names
        .iter()
        .flatten()
        .find_map(|name| words.iter().find(|(regex, _)| regex.is_match(name)).map(|(_, badge)| *badge))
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
    pub const ENTRIES: [AudioOutputChannels; 10] = [
        Self::Channels2_0,
        Self::Channels2_1,
        Self::Channels3_0,
        Self::Channels3_1,
        Self::Channels4_0,
        Self::Channels4_1,
        Self::Channels5_0,
        Self::Channels5_1,
        Self::Channels7_0,
        Self::Channels7_1,
    ];
    pub fn setting_value(&self) -> &'static str {
        match self {
            Self::Channels2_0 => "2.0",
            Self::Channels2_1 => "2.1",
            Self::Channels3_0 => "3.0",
            Self::Channels3_1 => "3.1",
            Self::Channels4_0 => "4.0",
            Self::Channels4_1 => "4.1",
            Self::Channels5_0 => "5.0",
            Self::Channels5_1 => "5.1",
            Self::Channels7_0 => "7.0",
            Self::Channels7_1 => "7.1",
        }
    }
    pub fn from_setting_value(value: Option<&str>) -> Self {
        Self::ENTRIES.into_iter().find(|c| Some(c.setting_value()) == value).unwrap_or_default()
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
    pub const ENTRIES: [NightMode; 4] = [Self::Off, Self::Light, Self::Medium, Self::Strong];
    pub fn setting_value(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Light => "light",
            Self::Medium => "medium",
            Self::Strong => "strong",
        }
    }
    pub fn from_setting_value(value: Option<&str>) -> Self {
        Self::ENTRIES.into_iter().find(|m| Some(m.setting_value()) == value).unwrap_or_default()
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
    [0xFFFF_FFFF, 0xFFFF_D700, 0xFF00_E5FF, 0xFFFF_5C5C, 0xFF00_FF88, 0xFF9B_59B6, 0xFFF9_7316, 0xFF22_C55E, 0xFF3B_82F6, 0xFF00_0000]
        .into_iter()
        .map(Color)
        .collect()
}

pub fn subtitle_color_from_storage(value: Option<&str>) -> Option<Color> {
    let trimmed = value?.trim();
    let normalized = trimmed.strip_prefix('#').unwrap_or(trimmed);
    let argb = match normalized.chars().count() {
        6 => format!("FF{normalized}"),
        8 => normalized.to_string(),
        _ => return None,
    };
    let parsed = i64::from_str_radix(&argb, 16).ok()?;
    Some(Color((parsed & 0xFFFF_FFFF) as u32))
}

pub fn localized_track_display_name(label: Option<&str>, language: Option<&str>, index: i32) -> String {
    if let Some(label) = label.filter(|l| !l.trim().is_empty()) {
        return label.to_string();
    }
    if let Some(language) = language.filter(|l| !l.trim().is_empty()) {
        return super::player_language_preferences::language_label_for_code(Some(language));
    }
    format!("Track {}", index + 1)
}
