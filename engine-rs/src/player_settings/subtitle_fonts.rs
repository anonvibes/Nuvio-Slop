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
    /// Random ids this font had before ids came from the file.
    #[serde(default, rename = "legacyIds", skip_serializing_if = "Vec::is_empty")]
    pub legacy_ids: Vec<String>,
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
        let fonts = read_font(&self.core, "fonts.json")
            .and_then(|bytes| serde_json::from_slice::<Vec<SubtitleFont>>(&bytes).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|font| is_custom_font_id(&font.id))
            .collect::<Vec<_>>();
        self.migrate_legacy_ids(fonts)
    }

    // Random ids made the synced font choice point to a file missing on every other device.
    fn migrate_legacy_ids(&self, fonts: Vec<SubtitleFont>) -> Vec<SubtitleFont> {
        if fonts.iter().all(|f| is_content_id(&f.id)) {
            return fonts;
        }
        let mut migrated: Vec<SubtitleFont> = Vec::new();
        let mut moved = Vec::new();
        for mut font in fonts.clone() {
            if !is_content_id(&font.id) {
                if let Some(bytes) = read_font(&self.core, &font.id) {
                    let id = subtitle_font_id(&bytes);
                    if write_font(&self.core, &id, &bytes).is_err() {
                        return fonts;
                    }
                    let old = std::mem::replace(&mut font.id, id);
                    moved.push(old.clone());
                    font.legacy_ids.push(old);
                }
            }
            match migrated.iter_mut().find(|f| f.id == font.id) {
                Some(existing) => existing.legacy_ids.extend(font.legacy_ids),
                None => migrated.push(font),
            }
        }
        // The old files go only once the list points at the new ones.
        let saved = serde_json::to_vec(&migrated)
            .map_err(anyhow::Error::from)
            .and_then(|json| write_font(&self.core, "fonts.json", &json));
        if saved.is_err() {
            return fonts;
        }
        for id in moved {
            let _ = remove_font(&self.core, &id);
        }
        migrated
    }

    /// Maps an id saved before ids came from the file to the id the same font has now.
    pub fn current_id(&self, id: &str) -> String {
        if !id.starts_with("custom-") {
            return id.to_string();
        }
        self.installed()
            .into_iter()
            .find(|f| f.legacy_ids.iter().any(|old| old == id))
            .map_or_else(|| id.to_string(), |f| f.id)
    }

    pub fn import(&self, name: &str, bytes: &[u8]) -> anyhow::Result<SubtitleFont> {
        anyhow::ensure!(is_supported_subtitle_font(name, bytes), "Failed requirement.");
        let mut fonts = self.installed();
        let id = subtitle_font_id(bytes);
        if let Some(font) = fonts.iter().find(|f| f.id == id) {
            return Ok(font.clone());
        }
        let stem = name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(name);
        let font = SubtitleFont {
            id,
            name: stem.chars().take(80).collect(),
            legacy_ids: Vec::new(),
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

/// Same file, same id on every device (and in the TV app): a UUIDv8 built from the file's SHA-256.
pub fn subtitle_font_id(bytes: &[u8]) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(bytes);
    let mut hash = [0u8; 16];
    hash.copy_from_slice(&digest[..16]);
    hash[6] = (hash[6] & 0x0f) | 0x80;
    hash[8] = (hash[8] & 0x3f) | 0x80;
    format!("custom-{}", uuid::Uuid::from_bytes(hash))
}

fn is_content_id(id: &str) -> bool {
    id.as_bytes().get("custom-".len() + 14) == Some(&b'8')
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

/// The family name stored inside a font file (`name` table, ids 1 then 16: libass matches the legacy one).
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
    for name_id in [1usize, 16] {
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

    /// A folder per font, so the player reloads when the choice moves between imports.
    pub fn fonts_dir(&self, id: &str) -> String {
        if !is_custom_font_id(id) {
            return String::new();
        }
        let dir = self.active_dir().join(id);
        if dir.is_dir() {
            dir.to_string_lossy().into_owned()
        } else {
            String::new()
        }
    }

    fn activate(&self, id: &str) -> Option<String> {
        let bytes = read_font(&self.core, id)?;
        let family = family_name(&bytes)?;
        let dir = self.active_dir().join(id);
        let font = dir.join(format!("{id}.ttf"));
        if std::fs::metadata(&font).is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64) {
            return Some(family);
        }
        let _ = std::fs::remove_dir_all(self.active_dir());
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(font, bytes).ok()?;
        Some(family)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font_with_names(names: &[(u16, &str)]) -> Vec<u8> {
        let strings: Vec<Vec<u8>> =
            names.iter().map(|(_, n)| n.encode_utf16().flat_map(u16::to_be_bytes).collect()).collect();
        let mut out = b"OTTO".to_vec();
        let short = |out: &mut Vec<u8>, v: usize| out.extend((v as u16).to_be_bytes());
        for v in [1, 0, 0, 0] {
            short(&mut out, v);
        }
        out.extend(b"name");
        let length = 6 + names.len() * 12 + strings.iter().map(Vec::len).sum::<usize>();
        for v in [0u32, 28, length as u32] {
            out.extend(v.to_be_bytes());
        }
        for v in [0, names.len(), 6 + names.len() * 12] {
            short(&mut out, v);
        }
        let mut offset = 0;
        for (index, (id, _)) in names.iter().enumerate() {
            for v in [3, 1, 0x409, usize::from(*id), strings[index].len(), offset] {
                short(&mut out, v);
            }
            offset += strings[index].len();
        }
        out.extend(strings.concat());
        out
    }

    #[test]
    fn legacy_family_wins_over_typographic_family() {
        let font = font_with_names(&[(1, "thmanyah serif display Med"), (16, "thmanyah serif display")]);
        assert_eq!(family_name(&font).as_deref(), Some("thmanyah serif display Med"));
    }

    #[test]
    fn id_matches_the_tv_app() {
        assert_eq!(subtitle_font_id(b"abc"), "custom-ba7816bf-8f01-8fea-8141-40de5dae2223");
    }

    #[tokio::test]
    async fn legacy_random_id_moves_to_content_id() {
        let app = crate::testing::test_app(None);
        let fonts = &app.player_settings.subtitle_fonts;
        let core = fonts.core.clone();
        let bytes = font_with_names(&[(1, "Family")]);
        let legacy = "custom-0b7c2f1e-5a3d-4c6b-9e8f-1a2b3c4d5e6f";
        write_font(&core, legacy, &bytes).unwrap();
        write_font(&core, "fonts.json", format!(r#"[{{"id":"{legacy}","name":"Old"}}]"#).as_bytes()).unwrap();
        let id = subtitle_font_id(&bytes);

        let expected = SubtitleFont { id: id.clone(), name: "Old".into(), legacy_ids: vec![legacy.into()] };
        assert_eq!(fonts.installed(), vec![expected]);
        assert!(read_font(&core, legacy).is_none());
        assert_eq!(read_font(&core, &id), Some(bytes.clone()));
        assert_eq!(fonts.current_id(legacy), id);
        assert_eq!(fonts.current_id("serif"), "serif");

        // Each import has its own folder, so switching between them reloads the player's fonts.
        let resolver = &app.player_settings.subtitle_font_resolver;
        let other = fonts.import("Other.otf", &font_with_names(&[(1, "Other")])).unwrap();
        assert_eq!(resolver.mpv_font_name(&id), "Family");
        let first = resolver.fonts_dir(&id);
        assert_eq!(resolver.mpv_font_name(&other.id), "Other");
        assert!(!first.is_empty() && first != resolver.fonts_dir(&other.id));
        assert_eq!(resolver.fonts_dir(&id), "");
    }
}
