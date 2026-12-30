//! SubtitleCharsetDetector.kt: BOM / UTF-8 / legacy code page detection for subtitle bytes.

use std::collections::HashMap;
use std::ops::RangeInclusive;

use once_cell::sync::Lazy;

use super::{auto_sync_decode_bytes, auto_sync_is_charset_supported};

const UTF_8: &str = "UTF-8";
const ISO_8859_1: &str = "ISO-8859-1";

fn safe_charset(name: &'static str, fallback: &'static str) -> &'static str {
    if auto_sync_is_charset_supported(name) {
        name
    } else {
        fallback
    }
}

macro_rules! charset {
    ($id:ident, $name:expr) => {
        static $id: Lazy<&'static str> = Lazy::new(|| safe_charset($name, UTF_8));
    };
    ($id:ident, $name:expr, $fallback:expr) => {
        static $id: Lazy<&'static str> = Lazy::new(|| safe_charset($name, $fallback));
    };
}

charset!(CHARSET_WIN1254, "windows-1254");
charset!(CHARSET_WIN1255, "windows-1255");
charset!(CHARSET_WIN1256, "windows-1256");
charset!(CHARSET_WIN1251, "windows-1251");
charset!(CHARSET_WIN1250, "windows-1250");
charset!(CHARSET_WIN1253, "windows-1253");
charset!(CHARSET_WIN1252, "windows-1252", ISO_8859_1);
charset!(CHARSET_WIN874, "windows-874", safe_charset("TIS-620", ISO_8859_1));
charset!(CHARSET_WIN1258, "windows-1258");
charset!(CHARSET_WIN1257, "windows-1257");
charset!(CHARSET_KOI8_R, "KOI8-R");
charset!(CHARSET_GB18030, "GB18030");
charset!(CHARSET_BIG5, "Big5");
charset!(CHARSET_SHIFT_JIS, "Shift_JIS");
charset!(CHARSET_EUC_KR, "EUC-KR");

/// Lenient decode: malformed input becomes U+FFFD.
fn decode_with(bytes: &[u8], charset: &str) -> String {
    if charset == UTF_8 {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        auto_sync_decode_bytes(bytes, 0, bytes.len(), charset, false)
            .unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned())
    }
}

/// Character to byte map of windows-1252, built from the decoder; undefined bytes are left out.
static WIN1252_ENCODING: Lazy<HashMap<char, u8>> = Lazy::new(|| {
    let all: Vec<u8> = (0..=255u8).collect();
    let mut map = HashMap::new();
    for index in 0..256 {
        if let Some(decoded) = auto_sync_decode_bytes(&all, index, 1, &CHARSET_WIN1252, true) {
            let mut chars = decoded.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                if c != '\u{FFFD}' {
                    map.insert(c, all[index]);
                }
            }
        }
    }
    map
});

const MAX_SAMPLE_BYTES: usize = 4096;

// The Unicode blocks the detector scores (same ranges as Character.UnicodeBlock).
const HANGUL_SYLLABLES: RangeInclusive<char> = '\u{AC00}'..='\u{D7AF}';
const CJK_UNIFIED_IDEOGRAPHS: RangeInclusive<char> = '\u{4E00}'..='\u{9FFF}';

/// Java regex `\s`.
fn is_regex_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r')
}

fn base_language(normalized: &str) -> &str {
    let lang = normalized.split('-').next().unwrap_or(normalized);
    lang.split('_').next().unwrap_or(lang)
}

pub struct SubtitleCharsetDetector;

impl SubtitleCharsetDetector {
    /// Kotlin defaults: offset 0, length = rest of the bytes, no language hint.
    pub fn decode(bytes: &[u8], offset: usize, length: usize, language_hint: Option<&str>) -> String {
        let start = offset.min(bytes.len());
        let data = &bytes[start..start + length.min(bytes.len() - start)];
        if data.is_empty() {
            return String::new();
        }
        if data.starts_with(&[0xEF, 0xBB, 0xBF]) {
            let utf8 = String::from_utf8_lossy(&data[3..]);
            return Self::repair_double_encoded_utf8_if_needed(&utf8, language_hint);
        }
        if data.starts_with(&[0xFF, 0xFE]) {
            return decode_with(&data[2..], "UTF-16LE");
        }
        if data.starts_with(&[0xFE, 0xFF]) {
            return decode_with(&data[2..], "UTF-16BE");
        }
        if is_fast_valid_utf8(data) {
            let utf8 = String::from_utf8_lossy(data);
            return Self::repair_double_encoded_utf8_if_needed(&utf8, language_hint);
        }
        let charset = resolve_charset_from_language_hint(data, language_hint)
            .unwrap_or_else(|| detect_universal_charset(data));
        let decoded = decode_with(data, charset);
        Self::repair_double_encoded_utf8_if_needed(&decoded, language_hint)
    }

    pub fn repair_double_encoded_utf8_if_needed(text: &str, language_hint: Option<&str>) -> String {
        if text.is_empty() {
            return text.to_string();
        }
        let normalized = language_hint.map(|hint| base_language(&hint.trim().to_lowercase()).to_string());
        let is_hebrew_hint = normalized
            .as_deref()
            .is_some_and(|n| n == "heb" || n == "he" || n == "iw" || n.starts_with("hebrew"));

        // Double-encoded UTF-8 (Windows-1255 Hebrew read as Latin-1) is specific to Hebrew providers.
        if !is_hebrew_hint && normalized.as_deref().is_some_and(|n| !n.trim().is_empty()) {
            return text.to_string();
        }

        let words: Vec<&str> = text
            .split(is_regex_space)
            .filter(|w| w.encode_utf16().count() >= 2 && w.chars().any(char::is_alphabetic))
            .collect();
        if words.is_empty() {
            return text.to_string();
        }

        const PUNCTUATION: &str = "<i></i>-.,!?:'\"<>/\\_()";
        let mojibake = words
            .iter()
            .filter(|w| w.chars().all(|c| ('\u{E0}'..='\u{FA}').contains(&c) || PUNCTUATION.contains(c)))
            .count();

        let threshold = if is_hebrew_hint { 5 } else { 10 };
        if mojibake >= threshold && mojibake * 2 >= words.len() {
            let mut encoded = Vec::with_capacity(text.len());
            for c in text.chars() {
                match WIN1252_ENCODING.get(&c) {
                    Some(&b) => encoded.push(b),
                    None => return text.to_string(),
                }
            }
            let candidate = decode_with(&encoded, &CHARSET_WIN1255);
            if candidate.chars().filter(|c| ('\u{590}'..='\u{5FF}').contains(c)).count() >= 10 {
                return candidate;
            }
        }
        text.to_string()
    }
}

fn resolve_charset_from_language_hint(data: &[u8], language_hint: Option<&str>) -> Option<&'static str> {
    let hint = language_hint?;
    if hint.trim().is_empty() {
        return None;
    }
    let normalized = hint.trim().to_lowercase();
    let lang = base_language(&normalized);
    let is = |codes: &[&str], prefixes: &[&str]| codes.contains(&lang) || prefixes.iter().any(|p| lang.starts_with(p));

    Some(if is(&["heb", "he", "iw"], &["hebrew"]) {
        *CHARSET_WIN1255
    } else if is(&["ara", "ar"], &["arabic"]) {
        *CHARSET_WIN1256
    } else if is(&["ell", "el", "gre"], &["greek"]) {
        *CHARSET_WIN1253
    } else if is(&["tur", "tr"], &["turkish"]) {
        *CHARSET_WIN1254
    } else if is(
        &["rus", "ru", "ukr", "uk", "bel", "be", "bul", "bg", "mkd", "mk", "srp", "sr"],
        &["russian", "ukrainian", "bulgarian", "serbian", "cyrillic"],
    ) {
        if has_koi8_vowels(data) {
            *CHARSET_KOI8_R
        } else {
            *CHARSET_WIN1251
        }
    } else if is(
        &[
            "por", "pt", "spa", "es", "fra", "fre", "fr", "deu", "ger", "de", "ita", "it", "nld", "dut", "nl", "eng",
            "en", "dan", "da", "swe", "sv", "nor", "no", "fin", "fi", "cat", "ca", "glg", "gl", "eus", "baq", "eu",
        ],
        &[
            "portuguese", "spanish", "french", "german", "italian", "dutch", "english", "danish", "swedish",
            "norwegian", "finnish", "catalan", "galician", "basque",
        ],
    ) {
        *CHARSET_WIN1252
    } else if is(&["est", "et"], &["estonian"]) {
        // Windows-1257 and 1252 agree on Estonian's vowels; only 1257 puts š and ž at F0 and FE.
        if data.iter().any(|&b| matches!(b, 0xF0 | 0xFE | 0xD0 | 0xDE)) {
            *CHARSET_WIN1257
        } else {
            *CHARSET_WIN1252
        }
    } else if is(&["tha", "th"], &["thai"]) {
        *CHARSET_WIN874
    } else if is(&["vie", "vi"], &["vietnamese"]) {
        *CHARSET_WIN1258
    } else if is(
        &["pol", "pl", "ces", "cs", "cze", "hun", "hu", "slv", "sl", "hrv", "hr", "ron", "ro", "rum", "slk", "sk"],
        &["polish", "czech", "hungarian", "romanian", "croatian", "slovak", "slovenian"],
    ) {
        *CHARSET_WIN1250
    } else if is(&["zho", "zh", "chi"], &["chinese"]) {
        let has = |needles: &[&str]| needles.iter().any(|n| normalized.contains(n));
        if has(&["tw", "hk", "traditional", "hant"]) {
            *CHARSET_BIG5
        } else if has(&["cn", "sg", "simplified", "hans"]) {
            *CHARSET_GB18030
        } else if is_cjk_clean(data, &CHARSET_BIG5) {
            *CHARSET_BIG5
        } else {
            *CHARSET_GB18030
        }
    } else if is(&["jpn", "ja"], &["japanese"]) {
        *CHARSET_SHIFT_JIS
    } else if is(&["kor", "ko"], &["korean"]) {
        *CHARSET_EUC_KR
    } else {
        return None;
    })
}

fn has_koi8_vowels(data: &[u8]) -> bool {
    let mut russian = 0;
    let mut koi8 = 0;
    for &b in data.iter().take(MAX_SAMPLE_BYTES) {
        if matches!(b, 0xEE | 0xE0 | 0xE5 | 0xE8 | 0xFF | 0xFB) {
            russian += 1;
        }
        if matches!(b, 0xCF | 0xC1 | 0xC5 | 0xC9 | 0xD5 | 0xDF) {
            koi8 += 1;
        }
    }
    koi8 > russian && koi8 >= 3
}

fn is_fast_valid_utf8(data: &[u8]) -> bool {
    let end = data.len();
    let mut i = 0;
    while i < end {
        let b1 = data[i];
        i += 1;
        if b1 <= 0x7F {
            continue;
        }
        let extra = match b1 {
            0xC2..=0xDF => 1,
            0xE0..=0xEF => 2,
            0xF0..=0xF4 => 3,
            _ => return false,
        };
        if i + extra > end || data[i..i + extra].iter().any(|b| b & 0xC0 != 0x80) {
            return false;
        }
        i += extra;
    }
    true
}

fn detect_universal_charset(data: &[u8]) -> &'static str {
    let total_end = data.len();
    let start_offset = data.iter().position(|&b| b >= 0x80).unwrap_or(total_end);
    if start_offset >= total_end {
        return UTF_8;
    }
    let sample_offset = start_offset - start_offset.min(100);
    let mut end = sample_offset + (total_end - sample_offset).min(MAX_SAMPLE_BYTES);
    if end < total_end {
        // Cut the sample at a line break, so the strict decoders never see half a character.
        let mut line_end = end;
        while line_end > start_offset && data[line_end - 1] != b'\n' {
            line_end -= 1;
        }
        if line_end > start_offset {
            end = line_end;
        }
    }
    let sample = &data[sample_offset..end];

    let mut ascii_letters = 0usize;
    let mut non_ascii = 0usize;
    let mut consecutive = 0usize;
    let mut max_consecutive = 0usize;
    for &b in sample {
        if b.is_ascii_alphabetic() {
            ascii_letters += 1;
            consecutive = 0;
        } else if b >= 0x80 {
            non_ascii += 1;
            consecutive += 1;
            max_consecutive = max_consecutive.max(consecutive);
        } else {
            consecutive = 0;
        }
    }
    if non_ascii == 0 {
        return UTF_8;
    }

    // Japanese Shift_JIS check (Hiragana in 0x82 0x9F..0xF1)
    let mut hiragana = 0;
    let mut i = 0;
    while i + 1 < sample.len() {
        if sample[i] == 0x82 && (0x9F..=0xF1).contains(&sample[i + 1]) {
            hiragana += 1;
            i += 1;
        }
        i += 1;
    }
    if hiragana >= 2 {
        return *CHARSET_SHIFT_JIS;
    }

    // Korean EUC-KR syllables check (Hangul block match)
    let hangul_score = count_block_matches(sample, &CHARSET_EUC_KR, HANGUL_SYLLABLES);
    let gb_hanzi_score = count_block_matches(sample, &CHARSET_GB18030, CJK_UNIFIED_IDEOGRAPHS);
    if hangul_score >= 4 && hangul_score >= gb_hanzi_score && max_consecutive >= 4 {
        return *CHARSET_EUC_KR;
    }

    // Thai single-byte consonants check (0xA1..0xBF). Mostly ASCII letters in short accent runs
    // means Latin text; long runs keep styled Thai files on the Thai path.
    let thai = sample.iter().filter(|b| (0xA1..=0xBF).contains(*b)).count();
    if thai * 4 >= non_ascii && thai >= 4 && (ascii_letters < non_ascii || max_consecutive >= 6) {
        return *CHARSET_WIN874;
    }

    if gb_hanzi_score >= 4 && max_consecutive >= 6 {
        let mut big5_trails = 0;
        let mut i = 0;
        while i + 1 < sample.len() {
            if (0xA1..=0xF9).contains(&sample[i]) && (0x40..=0x7E).contains(&sample[i + 1]) {
                big5_trails += 1;
                i += 1;
            }
            i += 1;
        }
        if big5_trails >= 2 && is_cjk_clean(sample, &CHARSET_BIG5) {
            return *CHARSET_BIG5;
        }
        return *CHARSET_GB18030;
    }

    let mut turkish = 0;
    let mut central = 0;
    let mut vietnamese = 0;
    for &b in sample {
        if matches!(b, 0xCC | 0xD2) {
            vietnamese += 1;
        }
        if matches!(b, 0xF0 | 0xFE | 0xFD | 0xD0 | 0xDE | 0xDD) {
            turkish += 1;
        }
        // Only unambiguous Central European characters (no overlap with Italian/French accents).
        if matches!(b, 0xB9 | 0xB3 | 0x9C | 0x9F | 0x9A | 0x9E | 0x8C | 0x8F | 0x8A | 0x8E | 0x8D | 0x9D | 0xCF | 0xEF | 0xBE) {
            central += 1;
        }
    }

    // Predominantly Latin text: Western, Turkish, Central European, Vietnamese only.
    if ascii_letters >= non_ascii || max_consecutive <= 2 {
        if turkish >= 2 && turkish > central {
            return *CHARSET_WIN1254;
        }
        if central >= 2 && central >= vietnamese {
            return *CHARSET_WIN1250;
        }
        if vietnamese >= 2 {
            return *CHARSET_WIN1258;
        }
        return *CHARSET_WIN1252;
    }

    // Statistical evaluation for non-Latin single-byte alphabets
    let mut hebrew = 0usize;
    let mut arabic_al = 0;
    let mut russian = 0;
    let mut koi8 = 0;
    let mut greek = 0;
    let mut c0_to_df = 0;
    for (i, &b) in sample.iter().enumerate() {
        if (0xE0..=0xFA).contains(&b) {
            hebrew += 1;
        }
        if (0xC0..=0xDF).contains(&b) {
            c0_to_df += 1;
        }
        if matches!(b, 0xEE | 0xE0 | 0xE5 | 0xE8 | 0xFF | 0xFB | 0xF3 | 0xFD | 0xFE) {
            russian += 1;
        }
        if matches!(b, 0xCF | 0xC1 | 0xC5 | 0xC9 | 0xD5 | 0xDF) {
            koi8 += 1;
        }
        if matches!(b, 0xE1 | 0xEF | 0xE5 | 0xE7 | 0xFD | 0xFE | 0xE9 | 0xF5 | 0xF9 | 0xDC | 0xDD | 0xDE | 0xDF | 0xFA | 0xFB | 0xFC) {
            greek += 1;
        }
        if b == 0xC7 && sample.get(i + 1) == Some(&0xE1) {
            arabic_al += 1;
        }
    }

    if hebrew == non_ascii && hebrew >= 4 && c0_to_df == 0 {
        return *CHARSET_WIN1255;
    }
    if arabic_al > 0 {
        return *CHARSET_WIN1256;
    }
    if koi8 > russian && koi8 >= 3 {
        return *CHARSET_KOI8_R;
    }
    if russian > greek && russian >= 4 {
        return *CHARSET_WIN1251;
    }
    if greek > russian && greek >= 4 {
        return *CHARSET_WIN1253;
    }
    if turkish > central && turkish > 0 {
        return *CHARSET_WIN1254;
    }
    if central > 0 && central >= vietnamese {
        return *CHARSET_WIN1250;
    }
    if vietnamese >= 2 {
        return *CHARSET_WIN1258;
    }
    *CHARSET_WIN1252
}

fn is_cjk_clean(data: &[u8], charset: &str) -> bool {
    auto_sync_decode_bytes(data, 0, data.len(), charset, true).is_some()
}

fn count_block_matches(data: &[u8], charset: &str, block: RangeInclusive<char>) -> usize {
    auto_sync_decode_bytes(data, 0, data.len(), charset, true)
        .map_or(0, |text| text.chars().filter(|c| block.contains(c)).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subtitle(lines: &[&str]) -> String {
        lines
            .iter()
            .enumerate()
            .map(|(i, line)| format!("{}\n00:00:0{i}.000 --> 00:00:0{i}.900\n{line}\n\n", i + 1))
            .collect()
    }

    fn decode(bytes: &[u8], hint: Option<&str>) -> String {
        SubtitleCharsetDetector::decode(bytes, 0, bytes.len(), hint)
    }

    fn round_trip(text: &str, charset: &'static encoding_rs::Encoding, hint: Option<&str>) {
        let (bytes, _, errors) = charset.encode(text);
        assert!(!errors);
        assert_eq!(decode(&bytes, hint), text, "{} hint={hint:?}", charset.name());
    }

    fn polish() -> String {
        subtitle(&["Zażółć gęślą jaźń, proszę.", "Łódź i Kraków są piękne.", "Śnieg pada już od rana."])
    }
    fn russian() -> String {
        subtitle(&["Привет, как дела сегодня?", "Это очень хорошая новость.", "Мы поедем завтра утром."])
    }
    fn hebrew() -> String {
        subtitle(&["שלום, מה שלומך היום?", "זה רעיון טוב מאוד.", "נלך מחר בבוקר לים."])
    }
    fn greek() -> String {
        subtitle(&["Καλημέρα, τι κάνεις σήμερα;", "Αυτό είναι πολύ καλό.", "Θα φύγουμε αύριο το πρωί."])
    }
    fn french() -> String {
        subtitle(&["Ça va très bien, merci.", "Où est la gare, s'il vous plaît?", "Il était une fois à Noël."])
    }

    #[test]
    fn utf8_and_boms() {
        assert_eq!(decode(polish().as_bytes(), None), polish());
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(polish().as_bytes());
        assert_eq!(decode(&bom, None), polish());
        let mut le = vec![0xFF, 0xFE];
        le.extend(russian().encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode(&le, None), russian());
        let mut be = vec![0xFE, 0xFF];
        be.extend(russian().encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(decode(&be, None), russian());
    }

    #[test]
    fn legacy_single_byte_charsets_with_and_without_hint() {
        use encoding_rs::*;
        round_trip(&polish(), WINDOWS_1250, Some("pol"));
        round_trip(&russian(), WINDOWS_1251, Some("ru"));
        round_trip(&russian(), KOI8_R, Some("rus"));
        round_trip(&hebrew(), WINDOWS_1255, Some("he"));
        round_trip(&greek(), WINDOWS_1253, Some("el"));
        round_trip(&french(), WINDOWS_1252, Some("fr"));
        round_trip(&russian(), WINDOWS_1251, None);
        round_trip(&hebrew(), WINDOWS_1255, None);
        round_trip(&french(), WINDOWS_1252, None);
        round_trip(&polish(), WINDOWS_1250, None);
    }

    #[test]
    fn cjk_charsets() {
        use encoding_rs::*;
        round_trip(&subtitle(&["你好，今天天气很好。", "我们明天早上去公园散步。", "这是一个非常好的主意。"]), GB18030, Some("zh-CN"));
        round_trip(&subtitle(&["你好，今天天氣很好。", "我們明天早上去公園散步。", "這是一個非常好的主意。"]), BIG5, Some("zh-TW"));
        round_trip(&subtitle(&["こんにちは、元気ですか？", "それはとてもいい考えですね。", "あした の あさ に いきます。"]), SHIFT_JIS, Some("ja"));
        round_trip(&subtitle(&["안녕하세요, 오늘 날씨가 좋네요.", "내일 아침에 공원에 갑시다.", "정말 좋은 생각이에요."]), EUC_KR, Some("ko"));
        let korean = subtitle(&["안녕하세요, 오늘 날씨가 좋네요.", "내일 아침에 공원에 갑시다."]);
        for pad in 0..4 {
            round_trip(&format!("{}{}", " ".repeat(pad), korean.repeat(60)), EUC_KR, None);
        }
    }

    #[test]
    fn double_encoded_hebrew_is_repaired() {
        let text = hebrew();
        let (bytes, _, _) = encoding_rs::WINDOWS_1255.encode(&text);
        let (mojibake, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(&bytes);
        assert_eq!(decode(mojibake.as_bytes(), Some("heb")), text);
    }
}
