//! SubtitleCharsetDetector.kt: BOM / UTF-8 / legacy code page detection for subtitle bytes.

pub struct SubtitleCharsetDetector;

impl SubtitleCharsetDetector {
    /// Kotlin defaults: offset 0, length = rest of the bytes, no language hint.
    pub fn decode(_bytes: &[u8], _offset: usize, _length: usize, _language_hint: Option<&str>) -> String {
        todo!()
    }

    pub fn repair_double_encoded_utf8_if_needed(_text: &str, _language_hint: Option<&str>) -> String {
        todo!()
    }
}
