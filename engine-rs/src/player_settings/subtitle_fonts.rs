//! Port of SubtitleFonts(.desktop).kt and SubtitleFontPicker.kt (label only).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::Core;

pub const MAX_SUBTITLE_FONT_BYTES: usize = 10 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubtitleFont {
    pub id: String,
    pub name: String,
}

/// Kotlin `object SubtitleFonts` (files in `<root>/subtitle-fonts`).
pub struct SubtitleFonts {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl SubtitleFonts {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn installed(&self) -> Vec<SubtitleFont> { todo!() }
    pub fn import(&self, name: &str, bytes: &[u8]) -> anyhow::Result<SubtitleFont> { let _ = (name, bytes); todo!() }
    pub fn remove(&self, id: &str) { let _ = id; todo!() }
}

pub fn is_supported_subtitle_font(name: &str, bytes: &[u8]) -> bool { let _ = (name, bytes); todo!() }
pub fn subtitle_font_label(id: &str, fonts: Option<&[SubtitleFont]>) -> String { let _ = (id, fonts); todo!() }

/// Kotlin `object SubtitleFontResolver` (active fonts in `<cache>/subtitle-font-active`).
pub struct SubtitleFontResolver {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl SubtitleFontResolver {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn mpv_font_name(&self, id: &str) -> String { let _ = id; todo!() }
    pub fn fonts_dir(&self) -> String { todo!() }
}
