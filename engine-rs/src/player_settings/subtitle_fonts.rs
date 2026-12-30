//! Port of SubtitleFonts(.desktop).kt and SubtitleFontPicker.kt (label only).
//! Compose's font import dialog and `FontFamily` loading are drawing code and are not ported.

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::Core;

use super::subtitle_appearance::is_custom_font_id;

pub const MAX_SUBTITLE_FONT_BYTES: usize = 10 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubtitleFont {
    pub id: String,
    pub name: String,
}

/// Kotlin `SubtitleFontStorage`: only `fonts.json` and imported ids are file names.
fn font_file(core: &Core, name: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(name == "fonts.json" || is_custom_font_id(name), "invalid font name");
    Ok(core.storage.root_dir().join("subtitle-fonts").join(name))
}

fn read_font(core: &Core, name: &str) -> Option<Vec<u8>> {
    let path = font_file(core, name).ok()?;
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_SUBTITLE_FONT_BYTES as u64 {
        return None;
    }
    std::fs::read(path).ok()
}

fn write_font(core: &Core, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let target = font_file(core, name)?;
    let parent = target.parent().ok_or_else(|| anyhow::anyhow!("no font folder"))?;
    std::fs::create_dir_all(parent)?;
    let temporary = parent.join(format!("{name}.tmp"));
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, &target)?;
    Ok(())
}

fn remove_font(core: &Core, name: &str) -> anyhow::Result<()> {
    match std::fs::remove_file(font_file(core, name)?) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// Kotlin `object SubtitleFonts` (files in `<root>/subtitle-fonts`).
pub struct SubtitleFonts {
    core: Arc<Core>,
}

impl SubtitleFonts {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn installed(&self) -> Vec<SubtitleFont> {
        read_font(&self.core, "fonts.json")
            .and_then(|bytes| serde_json::from_slice::<Vec<SubtitleFont>>(&bytes).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|font| is_custom_font_id(&font.id))
            .collect()
    }

    pub fn import(&self, name: &str, bytes: &[u8]) -> anyhow::Result<SubtitleFont> {
        anyhow::ensure!(is_supported_subtitle_font(name, bytes), "Failed requirement.");
        let mut fonts = self.installed();
        if let Some(font) = fonts.iter().find(|f| read_font(&self.core, &f.id).as_deref() == Some(bytes)) {
            return Ok(font.clone());
        }
        let stem = name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(name);
        let font = SubtitleFont {
            id: format!("custom-{}", uuid::Uuid::new_v4()),
            name: stem.chars().take(80).collect(),
        };
        write_font(&self.core, &font.id, bytes)?;
        fonts.push(font.clone());
        let saved = serde_json::to_vec(&fonts)
            .map_err(anyhow::Error::from)
            .and_then(|json| write_font(&self.core, "fonts.json", &json));
        if let Err(error) = saved {
            let _ = remove_font(&self.core, &font.id);
            return Err(error);
        }
        Ok(font)
    }

    pub fn remove(&self, id: &str) {
        let remaining: Vec<SubtitleFont> = self.installed().into_iter().filter(|f| f.id != id).collect();
        let result = serde_json::to_vec(&remaining)
            .map_err(anyhow::Error::from)
            .and_then(|json| write_font(&self.core, "fonts.json", &json))
            .and_then(|()| remove_font(&self.core, id));
        if result.is_err() {
            crate::core::log::line("SubtitleFonts", "Could not remove a subtitle font");
        }
    }
}

pub fn is_supported_subtitle_font(name: &str, bytes: &[u8]) -> bool {
    let extension = name.rsplit_once('.').map(|(_, ext)| ext.to_lowercase()).unwrap_or_default();
    if extension != "ttf" && extension != "otf" {
        return false;
    }
    if !(12..=MAX_SUBTITLE_FONT_BYTES).contains(&bytes.len()) {
        return false;
    }
    if bytes[..4] != [0, 1, 0, 0] && &bytes[..4] != b"OTTO" {
        return false;
    }
    let tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    if tables == 0 || 12 + tables * 16 > bytes.len() {
        return false;
    }
    (0..tables).all(|index| {
        let offset = 12 + index * 16;
        let uint32 = |at: usize| bytes[at..at + 4].iter().fold(0u64, |v, b| (v << 8) | u64::from(*b));
        let start = uint32(offset + 8);
        let length = uint32(offset + 12);
        start <= bytes.len() as u64 && length <= bytes.len() as u64 - start
    })
}

pub fn subtitle_font_label(id: &str, fonts: Option<&[SubtitleFont]>) -> String {
    let label = match id {
        "sans" => "Sans serif",
        "serif" => "Serif",
        "mono" => "Monospace",
        "default" => "Default",
        _ => {
            return fonts
                .and_then(|fonts| fonts.iter().find(|f| f.id == id))
                .map(|f| f.name.clone())
                .unwrap_or_else(|| "Default".to_string())
        }
    };
    label.to_string()
}

/// The family name stored inside a font file (`name` table, ids 16 then 1).
fn family_name(bytes: &[u8]) -> Option<String> {
    let u16_at = |offset: usize| -> Option<usize> {
        let pair = bytes.get(offset..offset.checked_add(2)?)?;
        Some(usize::from(u16::from_be_bytes([pair[0], pair[1]])))
    };
    let u32_at = |offset: usize| -> Option<usize> { Some((u16_at(offset)? << 16) | u16_at(offset + 2)?) };
    let table_count = u16_at(4)?;
    let mut name_table = None;
    for index in 0..table_count {
        let at = 12 + index * 16;
        if bytes.get(at..at + 4)? == b"name" {
            name_table = Some(u32_at(at + 8)?);
            break;
        }
    }
    let name_table = name_table?;
    let count = u16_at(name_table.checked_add(2)?)?;
    let strings = name_table.checked_add(u16_at(name_table + 4)?)?;
    let records: Vec<usize> = (0..count).map(|i| name_table + 6 + i * 12).collect();
    for name_id in [16usize, 1] {
        let mut matching = Vec::new();
        for record in &records {
            if u16_at(record + 6)? == name_id {
                matching.push((u16_at(*record)?, *record));
            }
        }
        matching.sort_by_key(|(platform, _)| if *platform == 3 { 0 } else { 1 });
        for (platform, record) in matching {
            let length = u16_at(record + 8)?;
            let offset = strings.checked_add(u16_at(record + 10)?)?;
            let raw = bytes.get(offset..offset.checked_add(length)?)?;
            let text = if platform == 3 || platform == 0 {
                let units: Vec<u16> =
                    raw.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
                String::from_utf16_lossy(&units)
            } else {
                raw.iter().map(|b| *b as char).collect()
            };
            if !text.trim().is_empty() {
                return Some(text);
            }
        }
    }
    None
}

/// Kotlin `object SubtitleFontResolver` (active fonts in `<cache>/subtitle-font-active`).
pub struct SubtitleFontResolver {
    core: Arc<Core>,
}

impl SubtitleFontResolver {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    fn active_dir(&self) -> PathBuf {
        self.core.storage.cache_dir().join("subtitle-font-active")
    }

    pub fn mpv_font_name(&self, id: &str) -> String {
        match id {
            "serif" => "serif".to_string(),
            "mono" => "monospace".to_string(),
            "default" | "sans" => "sans-serif".to_string(),
            _ => self.activate(id).unwrap_or_else(|| "sans-serif".to_string()),
        }
    }

    pub fn fonts_dir(&self) -> String {
        let dir = self.active_dir();
        if dir.is_dir() {
            dir.to_string_lossy().into_owned()
        } else {
            String::new()
        }
    }

    fn activate(&self, id: &str) -> Option<String> {
        let bytes = read_font(&self.core, id)?;
        let family = family_name(&bytes)?;
        let dir = self.active_dir();
        std::fs::create_dir_all(&dir).ok()?;
        for entry in std::fs::read_dir(&dir).ok()?.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
        std::fs::write(dir.join(format!("{id}.ttf")), bytes).ok()?;
        Some(family)
    }
}
