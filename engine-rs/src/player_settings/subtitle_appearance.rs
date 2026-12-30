//! Port of SubtitleAppearance.kt.

use serde::{Deserialize, Serialize};

use super::subtitle_audio_models::{
    subtitle_color_from_storage, SubtitleStyleState, SUBTITLE_FONT_SIZE_RANGE_SP, SUBTITLE_OUTLINE_WIDTH_DEFAULT,
    SUBTITLE_OUTLINE_WIDTH_RANGE,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SubtitleAppearance {
    // Kotlin does not write default values, so neither does this.
    #[serde(skip_serializing_if = "is_default_font")]
    pub font_id: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub background_radius: i32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shadow_enabled: bool,
    #[serde(skip_serializing_if = "is_default_opacity")]
    pub shadow_opacity: i32,
    #[serde(skip_serializing_if = "is_default_shadow_size")]
    pub shadow_size: i32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub customize_ass: bool,
}

fn is_default_font(value: &str) -> bool {
    value == "default"
}
fn is_zero(value: &i32) -> bool {
    *value == 0
}
fn is_default_opacity(value: &i32) -> bool {
    *value == 75
}
fn is_default_shadow_size(value: &i32) -> bool {
    *value == 2
}

/// `custom-<uuid>`, the id of an imported font.
pub(crate) fn is_custom_font_id(id: &str) -> bool {
    id.strip_prefix("custom-").is_some_and(|rest| {
        rest.len() == 36 && rest.bytes().all(|b| matches!(b, b'a'..=b'f' | b'0'..=b'9' | b'-'))
    })
}

impl Default for SubtitleAppearance {
    fn default() -> Self {
        Self {
            font_id: "default".into(),
            background_radius: 0,
            shadow_enabled: false,
            shadow_opacity: 75,
            shadow_size: 2,
            customize_ass: false,
        }
    }
}

impl SubtitleAppearance {
    pub fn normalized(&self) -> SubtitleAppearance {
        let known = BUILT_IN_SUBTITLE_FONTS.contains(&self.font_id.as_str()) || is_custom_font_id(&self.font_id);
        SubtitleAppearance {
            font_id: if known { self.font_id.clone() } else { "default".into() },
            background_radius: self.background_radius.clamp(0, 24),
            shadow_opacity: self.shadow_opacity.clamp(0, 100),
            shadow_size: self.shadow_size.clamp(1, 8),
            ..self.clone()
        }
    }
    pub fn encode(&self) -> String {
        serde_json::to_string(&self.normalized()).unwrap_or_else(|_| "{}".into())
    }
}

pub const BUILT_IN_SUBTITLE_FONTS: [&str; 4] = ["default", "sans", "serif", "mono"];

pub fn decode_subtitle_appearance(value: Option<&str>) -> SubtitleAppearance {
    value
        .and_then(|v| serde_json::from_str::<SubtitleAppearance>(v).ok())
        .map(|a| a.normalized())
        .unwrap_or_default()
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StoredAssSubtitleStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    text_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outline_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outline_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outline_width: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_size_sp: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bottom_offset: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    appearance: Option<SubtitleAppearance>,
}

pub fn decode_ass_subtitle_style(value: Option<&str>) -> SubtitleStyleState {
    let defaults = SubtitleStyleState::default();
    let Some(stored) = value.and_then(|v| serde_json::from_str::<StoredAssSubtitleStyle>(v).ok()) else {
        return defaults;
    };
    let color = |value: &Option<String>, fallback| subtitle_color_from_storage(value.as_deref()).unwrap_or(fallback);
    SubtitleStyleState {
        text_color: color(&stored.text_color, defaults.text_color),
        background_color: color(&stored.background_color, defaults.background_color),
        outline_color: color(&stored.outline_color, defaults.outline_color),
        outline_enabled: stored.outline_enabled.unwrap_or(defaults.outline_enabled),
        outline_width: stored
            .outline_width
            .unwrap_or(defaults.outline_width)
            .clamp(*SUBTITLE_OUTLINE_WIDTH_RANGE.start(), *SUBTITLE_OUTLINE_WIDTH_RANGE.end()),
        bold: stored.bold.unwrap_or(defaults.bold),
        font_size_sp: stored
            .font_size_sp
            .unwrap_or(defaults.font_size_sp)
            .clamp(*SUBTITLE_FONT_SIZE_RANGE_SP.start(), *SUBTITLE_FONT_SIZE_RANGE_SP.end()),
        bottom_offset: stored.bottom_offset.unwrap_or(defaults.bottom_offset).clamp(0, 200),
        appearance: stored.appearance.map(|a| a.normalized()).unwrap_or_else(|| defaults.appearance.clone()),
        ..defaults
    }
}

/// Kotlin `SubtitleStyleState.encodeAssStyle()`.
pub fn encode_ass_style(style: &SubtitleStyleState) -> String {
    let stored = StoredAssSubtitleStyle {
        text_color: Some(style.text_color.to_storage_hex_string()),
        background_color: Some(style.background_color.to_storage_hex_string()),
        outline_color: Some(style.outline_color.to_storage_hex_string()),
        outline_enabled: Some(style.outline_enabled),
        outline_width: Some(style.outline_width),
        bold: Some(style.bold),
        font_size_sp: Some(style.font_size_sp),
        bottom_offset: Some(style.bottom_offset),
        appearance: Some(style.appearance.normalized()),
    };
    serde_json::to_string(&stored).unwrap_or_else(|_| "{}".into())
}

/// Kotlin `SubtitleStyleState.usesStyledOverlay`.
pub fn uses_styled_overlay(style: &SubtitleStyleState) -> bool {
    style.appearance.font_id != "default"
        || (style.background_color.0 >> 24) > 0
        || style.appearance.shadow_enabled
        || (style.outline_enabled && style.outline_width != SUBTITLE_OUTLINE_WIDTH_DEFAULT)
}

/// Kotlin `SubtitleStyleState.resetAppearance()`.
pub fn reset_appearance(style: &SubtitleStyleState) -> SubtitleStyleState {
    SubtitleStyleState {
        strip_sdh: style.strip_sdh,
        use_forced_subtitles: style.use_forced_subtitles,
        show_only_preferred_languages: style.show_only_preferred_languages,
        ..SubtitleStyleState::default()
    }
}

/// Kotlin `object SubtitleRendering`.
pub struct SubtitleRendering;

impl SubtitleRendering {
    pub fn ass_override(codec: &str, customize_ass: bool, ass_scale: f64) -> String {
        let is_ass = codec.eq_ignore_ascii_case("ass") || codec.eq_ignore_ascii_case("ssa");
        let value = if !is_ass {
            "no"
        } else if customize_ass {
            "force"
        } else if (ass_scale - 1.0).abs() > 0.001 {
            "scale"
        } else {
            "no"
        };
        value.to_string()
    }
    pub fn supports_text_overlay(codec: &str) -> bool {
        matches!(
            codec.to_lowercase().as_str(),
            "subrip" | "srt" | "webvtt" | "text" | "mov_text" | "microdvd" | "mpl2" | "subviewer" | "subviewer1" | "sami" | "realtext"
        )
    }
}
