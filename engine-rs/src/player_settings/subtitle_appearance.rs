//! Port of SubtitleAppearance.kt.

use serde::{Deserialize, Serialize};

use super::subtitle_audio_models::SubtitleStyleState;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SubtitleAppearance {
    pub font_id: String,
    pub background_radius: i32,
    pub shadow_enabled: bool,
    pub shadow_opacity: i32,
    pub shadow_size: i32,
    pub customize_ass: bool,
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
        todo!()
    }
    pub fn encode(&self) -> String {
        todo!()
    }
}

pub const BUILT_IN_SUBTITLE_FONTS: [&str; 4] = ["default", "sans", "serif", "mono"];

pub fn decode_subtitle_appearance(value: Option<&str>) -> SubtitleAppearance {
    let _ = value;
    todo!()
}

pub fn decode_ass_subtitle_style(value: Option<&str>) -> SubtitleStyleState {
    let _ = value;
    todo!()
}

/// Kotlin `SubtitleStyleState.encodeAssStyle()`.
pub fn encode_ass_style(style: &SubtitleStyleState) -> String {
    let _ = style;
    todo!()
}

/// Kotlin `SubtitleStyleState.usesStyledOverlay`.
pub fn uses_styled_overlay(style: &SubtitleStyleState) -> bool {
    let _ = style;
    todo!()
}

/// Kotlin `SubtitleStyleState.resetAppearance()`.
pub fn reset_appearance(style: &SubtitleStyleState) -> SubtitleStyleState {
    let _ = style;
    todo!()
}

/// Kotlin `object SubtitleRendering`.
pub struct SubtitleRendering;

impl SubtitleRendering {
    pub fn ass_override(codec: &str, customize_ass: bool, ass_scale: f64) -> String {
        let _ = (codec, customize_ass, ass_scale);
        todo!()
    }
    pub fn supports_text_overlay(codec: &str) -> bool {
        let _ = codec;
        todo!()
    }
}
