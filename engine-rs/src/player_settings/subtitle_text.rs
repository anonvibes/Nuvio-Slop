//! Port of PlayerSubtitleCueParser.kt, SubtitleSdhFilter.kt, PlayerSubtitleMatching.kt.

use std::sync::OnceLock;

use regex::Regex;

use super::subtitle_audio_models::SubtitleSyncCue;

/// A constant pattern compiled once.
macro_rules! pattern {
    ($text:expr) => {{
        static CELL: OnceLock<Regex> = OnceLock::new();
        CELL.get_or_init(|| Regex::new($text).expect("constant pattern"))
    }};
}

#[derive(Clone, Copy, PartialEq)]
enum SubtitleFormatHint {
    Srt,
    WebVtt,
    Ass,
    Ttml,
}

const DEFAULT_ASS_FORMAT_FIELDS: usize = 10;

fn clean_text(raw: &str) -> String {
    raw.replace('\u{feff}', "").replace("\r\n", "\n").replace('\r', "\n")
}

fn detect_subtitle_format(source_url: Option<&str>, text: &str) -> SubtitleFormatHint {
    let path = source_url
        .map(|u| u.split('?').next().unwrap_or("").split('#').next().unwrap_or("").to_lowercase())
        .unwrap_or_default();
    let sample: String = text.chars().take(4_096).collect::<String>().to_lowercase();
    let head: String = text.chars().take(512).collect();
    let ends = |suffixes: &[&str]| suffixes.iter().any(|s| path.ends_with(s));
    if ends(&[".vtt", ".webvtt"]) || text.trim_start().starts_with("WEBVTT") {
        SubtitleFormatHint::WebVtt
    } else if ends(&[".ass", ".ssa"]) || (sample.contains("[events]") && sample.contains("dialogue:")) {
        SubtitleFormatHint::Ass
    } else if ends(&[".ttml", ".dfxp", ".xml"]) || pattern!(r"(?i)<tt[\s>]").is_match(&head) {
        SubtitleFormatHint::Ttml
    } else {
        SubtitleFormatHint::Srt
    }
}

fn cue(start: i64, end: i64, text: String) -> SubtitleSyncCue {
    SubtitleSyncCue { start_time_ms: start, end_time_ms: end, text }
}

fn parse_srt(text: &str) -> Vec<SubtitleSyncCue> {
    let mut cues = Vec::new();
    for block in pattern!(r"\n\s*\n").split(text) {
        let lines: Vec<&str> = block.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect();
        if lines.is_empty() {
            continue;
        }
        let mut index = 0;
        if lines[0].chars().all(|c| c.is_numeric()) && lines.len() > 1 {
            index = 1;
        }
        let Some(timing) = lines.get(index) else { continue };
        if !timing.contains("-->") {
            continue;
        }
        let Some((start, end)) = parse_start_end_time_ms(timing) else { continue };
        if end - start <= 0 {
            continue;
        }
        let body = normalize_cue_text(&lines[index + 1..].join("\n"));
        if body.trim().is_empty() {
            continue;
        }
        cues.push(cue(start, end, body));
    }
    cues
}

fn parse_vtt(text: &str) -> Vec<SubtitleSyncCue> {
    let lines: Vec<&str> = text.split('\n').map(str::trim_end).collect();
    let next_line = |i: usize| lines.get(i).map(|l| l.trim()).unwrap_or("");
    let mut cues = Vec::new();
    let mut cursor = 0;
    while cursor < lines.len() {
        let line = lines[cursor].trim();
        if line.is_empty() || line.starts_with("WEBVTT") {
            cursor += 1;
            continue;
        }
        if is_web_vtt_metadata_block_header(line) {
            let next = next_line(cursor + 1);
            if next.is_empty() || !next.contains("-->") {
                cursor = skip_web_vtt_block(&lines, cursor + 1);
                continue;
            }
        }
        let mut timing = line;
        let mut text_start = cursor + 1;
        if !timing.contains("-->") {
            timing = next_line(cursor + 1);
            text_start = cursor + 2;
        }
        if !timing.contains("-->") {
            cursor += 1;
            continue;
        }
        let Some((start, end)) = parse_start_end_time_ms(timing) else {
            cursor += 1;
            continue;
        };
        if end - start <= 0 {
            cursor += 1;
            continue;
        }
        let mut parts = Vec::new();
        let mut i = text_start;
        while i < lines.len() && !lines[i].trim().is_empty() {
            parts.push(lines[i].trim());
            i += 1;
        }
        let body = normalize_cue_text(&parts.join("\n"));
        if !body.trim().is_empty() {
            cues.push(cue(start, end, body));
        }
        cursor = i + 1;
    }
    cues
}

fn parse_ass(text: &str) -> Vec<SubtitleSyncCue> {
    let mut in_events = false;
    let mut format_fields: Option<Vec<String>> = None;
    let mut cues = Vec::new();
    for raw in text.split('\n') {
        let line = raw.trim();
        let starts = |prefix: &str| line.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix));
        let after_colon = line.split_once(':').map(|(_, rest)| rest).unwrap_or(line);
        if line.eq_ignore_ascii_case("[Events]") {
            in_events = true;
        } else if line.starts_with('[') && line.ends_with(']') {
            in_events = false;
        } else if in_events && starts("Format:") {
            format_fields = Some(after_colon.split(',').map(|f| f.trim().to_string()).collect());
        } else if in_events && starts("Dialogue:") {
            cues.extend(parse_ass_dialogue(after_colon, format_fields.as_deref()));
        }
    }
    cues.sort_by_key(|c| c.start_time_ms);
    cues
}

fn parse_ass_dialogue(payload: &str, format_fields: Option<&[String]>) -> Option<SubtitleSyncCue> {
    let fields = format_fields.unwrap_or(&[]);
    let limit = if fields.is_empty() { DEFAULT_ASS_FORMAT_FIELDS } else { fields.len() };
    let parts: Vec<&str> = payload.splitn(limit, ',').map(str::trim).collect();
    let index_of =
        |name: &str, fallback: usize| fields.iter().position(|f| f.eq_ignore_ascii_case(name)).unwrap_or(fallback);
    let start_index = index_of("Start", 1);
    let end_index = index_of("End", 2);
    let text_index = index_of("Text", 9);
    if parts.len() <= start_index || parts.len() <= text_index {
        return None;
    }
    let start = parse_timestamp_ms(parts[start_index])?;
    let end = parts.get(end_index).and_then(|p| parse_timestamp_ms(p)).unwrap_or(start + 3000);
    if end - start <= 0 {
        return None;
    }
    let body = pattern!(r"\{[^}]*\}")
        .replace_all(parts[text_index], "")
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ");
    let body = normalize_cue_text(&body);
    (!body.trim().is_empty()).then(|| cue(start, end, body))
}

fn parse_ttml(text: &str) -> Vec<SubtitleSyncCue> {
    let mut cues: Vec<SubtitleSyncCue> = pattern!(r"(?is)<p\b([^>]*)>(.*?)</p>")
        .captures_iter(text)
        .filter_map(|found| {
            let attrs = found.get(1).map_or("", |m| m.as_str());
            let start_raw = attribute_value(attrs, "begin").or_else(|| attribute_value(attrs, "start"))?;
            let end_raw = attribute_value(attrs, "end");
            let start = parse_ttml_timestamp(&start_raw)?;
            let end = end_raw.and_then(|e| parse_ttml_timestamp(&e)).unwrap_or(start + 3000);
            if end - start <= 0 {
                return None;
            }
            let inner = found.get(2).map_or("", |m| m.as_str());
            let body = normalize_cue_text(&pattern!(r"(?i)<br\s*/?>").replace_all(inner, "\n"));
            (!body.trim().is_empty()).then(|| cue(start, end, body))
        })
        .collect();
    cues.sort_by_key(|c| c.start_time_ms);
    cues
}

fn attribute_value(attrs: &str, name: &str) -> Option<String> {
    let pattern = format!(r#"(?i)\b{}\s*=\s*["']([^"']+)["']"#, regex::escape(name));
    let value = Regex::new(&pattern).ok()?.captures(attrs)?.get(1)?.as_str().to_string();
    (!value.trim().is_empty()).then_some(value)
}

fn parse_ttml_timestamp(raw: &str) -> Option<i64> {
    let cleaned = raw.trim().split(' ').next().unwrap_or("");
    if cleaned.is_empty() {
        return None;
    }
    if let Some(value) = parse_clock_time_with_frames(cleaned).or_else(|| parse_timestamp_ms(cleaned)) {
        return Some(value);
    }
    let found = pattern!(r"(?i)^([0-9]+(?:\.[0-9]+)?)(ms|h|m|s)$").captures(cleaned)?;
    let value: f64 = found.get(1)?.as_str().parse().ok()?;
    let multiplier = match found.get(2)?.as_str().to_lowercase().as_str() {
        "h" => 3_600_000.0,
        "m" => 60_000.0,
        "s" => 1_000.0,
        "ms" => 1.0,
        _ => return None,
    };
    Some(((value * multiplier) as i64).max(0))
}

fn parse_clock_time_with_frames(raw: &str) -> Option<i64> {
    let parts: Vec<&str> = raw.split(':').collect();
    if parts.len() != 4 {
        return None;
    }
    let number = |p: &str| p.parse::<i64>().ok();
    let hours = number(parts[0])?;
    let minutes = number(parts[1])?;
    let seconds = number(parts[2])?;
    let frames = number(parts[3].split('.').next().unwrap_or(""))?;
    Some(
        hours
            .saturating_mul(3_600_000)
            .saturating_add(minutes.saturating_mul(60_000))
            .saturating_add(seconds.saturating_mul(1_000))
            .saturating_add(frames.saturating_mul(1_000) / 30)
            .max(0),
    )
}

fn is_web_vtt_metadata_block_header(line: &str) -> bool {
    line == "STYLE" || line == "REGION" || line == "NOTE" || line.starts_with("NOTE ") || line.starts_with("NOTE\t")
}

fn skip_web_vtt_block(lines: &[&str], start: usize) -> usize {
    let mut cursor = start;
    while cursor < lines.len() && !lines[cursor].trim().is_empty() {
        cursor += 1;
    }
    if cursor < lines.len() {
        cursor + 1
    } else {
        cursor
    }
}

fn parse_start_end_time_ms(timing: &str) -> Option<(i64, i64)> {
    let parts: Vec<&str> = timing.split("-->").collect();
    if parts.len() != 2 {
        return None;
    }
    let time = |p: &str| parse_timestamp_ms(p.trim().split(' ').next().unwrap_or(""));
    Some((time(parts[0])?, time(parts[1])?))
}

fn parse_timestamp_ms(raw: &str) -> Option<i64> {
    let found = pattern!(r"^(?:([0-9]+):)?([0-9]{1,2}):([0-9]{2})([.,]([0-9]+))?$").captures(raw.trim())?;
    let number = |i: usize| found.get(i).and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
    let millis_raw = found.get(5).map_or("", |m| m.as_str());
    let millis = match millis_raw.len() {
        0 => 0,
        1 => number(5) * 100,
        2 => number(5) * 10,
        _ => millis_raw.get(..3).and_then(|m| m.parse().ok()).unwrap_or(0),
    };
    let seconds = number(1).saturating_mul(3600).saturating_add(number(2) * 60 + number(3));
    Some(seconds.saturating_mul(1000).saturating_add(millis))
}

fn normalize_cue_text(text: &str) -> String {
    let text = pattern!(r"<(?:[0-9]+:)?[0-9]{1,2}:[0-9]{2}(?:[.,][0-9]+)?>").replace_all(text, "");
    let text = pattern!(r"</?[a-zA-Z0-9._-]+(?: [^>]*)?>").replace_all(&text, "");
    let text = text
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"");
    text.split('\n')
        .map(|line| pattern!(r"[ \t]+").replace_all(line, " ").trim().to_string())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

pub struct PlayerSubtitleCueParser;
impl PlayerSubtitleCueParser {
    pub fn parse(text: &str, source_url: Option<&str>) -> Vec<SubtitleSyncCue> {
        let cleaned = clean_text(text);
        match detect_subtitle_format(source_url, &cleaned) {
            SubtitleFormatHint::WebVtt => parse_vtt(&cleaned),
            SubtitleFormatHint::Ass => parse_ass(&cleaned),
            SubtitleFormatHint::Ttml => parse_ttml(&cleaned),
            SubtitleFormatHint::Srt => parse_srt(&cleaned),
        }
    }

    pub fn parse_from_text(raw_text: &str, source_url: &str) -> Vec<SubtitleSyncCue> {
        let cleaned = clean_text(raw_text);
        match detect_subtitle_format(Some(source_url), &cleaned) {
            SubtitleFormatHint::WebVtt => parse_vtt(&cleaned),
            SubtitleFormatHint::Srt => parse_srt(&cleaned),
            SubtitleFormatHint::Ass | SubtitleFormatHint::Ttml => Vec::new(),
        }
    }

    pub fn file_extension(text: &str, source_url: &str) -> &'static str {
        match detect_subtitle_format(Some(source_url), &clean_text(text)) {
            SubtitleFormatHint::Srt => "srt",
            SubtitleFormatHint::WebVtt => "vtt",
            SubtitleFormatHint::Ass => "ass",
            SubtitleFormatHint::Ttml => "ttml",
        }
    }
}

/// Removes `(...)` and full-width notes made of plain text, but not bare numbers.
fn strip_parentheses(text: &str) -> String {
    let allowed = |c: char| c.is_ascii_alphanumeric() || " '#.,\"\\-\r\n".contains(c);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let close = match c {
            '(' => Some(')'),
            '\u{ff08}' => Some('\u{ff09}'),
            _ => None,
        };
        if let Some(close) = close {
            let inside = &rest[c.len_utf8()..];
            if let Some(end) = inside.find(close) {
                let content = &inside[..end];
                if content.chars().all(allowed) && !content.chars().all(|c| c.is_ascii_digit()) {
                    rest = inside[end + close.len_utf8()..].trim_start_matches([' ', '\t']);
                    continue;
                }
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

pub struct SubtitleSdhFilter;
impl SubtitleSdhFilter {
    pub fn filter(text: &str) -> Option<String> {
        let speaker = pattern!(r"(?m)^([ \t]*-[ \t]*)?(?:[A-Za-z0-9 ()'#.,]+|\[[^\]\r\n]*\]):");
        let mut without_speakers = String::with_capacity(text.len());
        let mut copied = 0;
        for found in speaker.captures_iter(text) {
            let Some(whole) = found.get(0) else { continue };
            let followed_ok = text[whole.end()..].chars().next().map_or(true, |c| c.is_ascii_whitespace());
            if whole.start() < copied || !followed_ok {
                continue;
            }
            without_speakers.push_str(&text[copied..whole.start()]);
            without_speakers.push_str(found.get(1).map_or("", |m| m.as_str()));
            let after = text[whole.end()..].trim_start_matches([' ', '\t']);
            copied = text.len() - after.len();
        }
        without_speakers.push_str(&text[copied..]);
        let filtered = pattern!(r"\[[^\]]*\][ \t]*").replace_all(&without_speakers, "");
        let filtered = strip_parentheses(&filtered);
        let joined = filtered
            .replace("\r\n", "\n")
            .split(['\n', '\r'])
            .filter(|line| line.chars().any(|c| !c.is_whitespace() && c != '-'))
            .collect::<Vec<_>>()
            .join("\n");
        (!joined.trim().is_empty()).then_some(joined)
    }
}

const LANGUAGE_OVERRIDES: &[(&str, &str)] = &[
    ("pt", "pt"), ("pt-pt", "pt"), ("es-es", "es"), ("es_es", "es"), ("pt_pt", "pt"), ("por", "pt"),
    ("pt-br", "pt-br"), ("pt_br", "pt-br"), ("br", "pt-br"), ("pob", "pt-br"), ("fre", "fr"), ("ger", "de"),
    ("deu", "de"), ("dut", "nl"), ("nld", "nl"), ("chi", "zh"), ("zho", "zh"), ("jpn", "ja"), ("kor", "ko"),
    ("ara", "ar"), ("hin", "hi"), ("rus", "ru"), ("pol", "pl"), ("spa", "es"), ("spl", "es-419"),
    ("es-419", "es-419"), ("es_419", "es-419"), ("es-la", "es-419"), ("es-lat", "es-419"), ("fra", "fr"),
    ("ita", "it"), ("eng", "en"), ("swe", "sv"), ("nor", "no"), ("dan", "da"), ("fin", "fi"), ("tur", "tr"),
    ("ell", "el"), ("gre", "el"), ("heb", "he"), ("tha", "th"), ("vie", "vi"), ("ind", "id"), ("msa", "ms"),
    ("may", "ms"), ("ces", "cs"), ("cze", "cs"), ("hun", "hu"), ("ron", "ro"), ("rum", "ro"), ("ukr", "uk"),
    ("bul", "bg"), ("hrv", "hr"), ("srp", "sr"), ("slk", "sk"), ("slo", "sk"), ("slv", "sl"), ("zht", "zh-tw"),
    ("zhs", "zh-cn"), ("chi-tw", "zh-tw"), ("chi-cn", "zh-cn"), ("zh-tw", "zh-tw"), ("zh_tw", "zh-tw"),
    ("zh-cn", "zh-cn"), ("zh_cn", "zh-cn"), ("cat", "ca"), ("alb", "sq"), ("sqi", "sq"), ("bos", "bs"),
    ("mac", "mk"), ("mkd", "mk"), ("lav", "lv"), ("lit", "lt"), ("est", "et"), ("isl", "is"), ("ice", "is"),
    ("glg", "gl"), ("baq", "eu"), ("eus", "eu"), ("wel", "cy"), ("cym", "cy"), ("gle", "ga"), ("ben", "bn"),
    ("tam", "ta"), ("tel", "te"), ("mal", "ml"), ("kan", "kn"), ("mar", "mr"), ("pan", "pa"), ("guj", "gu"),
    ("urd", "ur"), ("fas", "fa"), ("per", "fa"), ("amh", "am"), ("swa", "sw"), ("zul", "zu"), ("afr", "af"),
    ("mlt", "mt"), ("bel", "be"), ("geo", "ka"), ("kat", "ka"), ("arm", "hy"), ("hye", "hy"), ("aze", "az"),
    ("kaz", "kk"), ("uzb", "uz"), ("mon", "mn"), ("khm", "km"), ("lao", "lo"), ("mya", "my"), ("bur", "my"),
    ("sin", "si"), ("nep", "ne"), ("tgl", "tl"), ("fil", "tl"),
];

const LANGUAGE_NAMES: &[(&str, &str)] = &[
    ("af", "afrikaans"), ("sq", "albanian"), ("am", "amharic"), ("ar", "arabic"), ("hy", "armenian"),
    ("az", "azerbaijani"), ("eu", "basque"), ("be", "belarusian"), ("bn", "bengali"), ("bs", "bosnian"),
    ("bg", "bulgarian"), ("my", "burmese"), ("ca", "catalan"), ("zh", "chinese"), ("zh-cn", "chinese"),
    ("zh-tw", "chinese"), ("hr", "croatian"), ("cs", "czech"), ("da", "danish"), ("nl", "dutch"),
    ("en", "english"), ("et", "estonian"), ("tl", "filipino"), ("fi", "finnish"), ("fr", "french"),
    ("gl", "galician"), ("ka", "georgian"), ("de", "german"), ("el", "greek"), ("gu", "gujarati"),
    ("he", "hebrew"), ("hi", "hindi"), ("hu", "hungarian"), ("is", "icelandic"), ("id", "indonesian"),
    ("ga", "irish"), ("it", "italian"), ("ja", "japanese"), ("kn", "kannada"), ("kk", "kazakh"),
    ("km", "khmer"), ("ko", "korean"), ("lo", "lao"), ("lv", "latvian"), ("lt", "lithuanian"),
    ("mk", "macedonian"), ("ms", "malay"), ("ml", "malayalam"), ("mt", "maltese"), ("mr", "marathi"),
    ("mn", "mongolian"), ("ne", "nepali"), ("no", "norwegian"), ("pa", "punjabi"), ("fa", "persian"),
    ("pl", "polish"), ("pt", "portuguese"), ("pt-br", "portuguese"), ("ro", "romanian"), ("ru", "russian"),
    ("sr", "serbian"), ("si", "sinhala"), ("sk", "slovak"), ("sl", "slovenian"), ("es", "spanish"),
    ("es-419", "spanish"), ("sw", "swahili"), ("sv", "swedish"), ("ta", "tamil"), ("te", "telugu"),
    ("th", "thai"), ("tr", "turkish"), ("uk", "ukrainian"), ("ur", "urdu"), ("uz", "uzbek"),
    ("vi", "vietnamese"), ("cy", "welsh"), ("zu", "zulu"),
];

fn table(list: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    list.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn haystack(name: Option<&str>, language: Option<&str>, track_id: Option<&str>) -> String {
    [name, language, track_id].into_iter().flatten().collect::<Vec<_>>().join(" ").to_lowercase()
}

pub struct SubtitleLanguageMatching;
impl SubtitleLanguageMatching {
    pub const BRAZILIAN_TAGS: &'static [&'static str] =
        &["pt-br", "pt_br", "pob", "brazilian", "brazil", "brasil", "brasileiro", " br", "(br)"];
    pub const EUROPEAN_PT_TAGS: &'static [&'static str] =
        &["pt-pt", "pt_pt", "iberian", "european", "portugal", "europeu", " eu", "(eu)"];
    pub const LATINO_TAGS: &'static [&'static str] = &[
        "es-419", "es_419", "es-la", "es-lat", "latino", "latinoamerica", "latinoamericano", "latam", "lat am",
        "latin america",
    ];
    pub const CASTILIAN_TAGS: &'static [&'static str] =
        &["es-es", "es_es", "castilian", "castellano", "spain", "espa\u{f1}a", "espana", "iberian"];
    pub const INDONESIAN_TAGS: &'static [&'static str] = &["indonesia", "indonesian", "bahasa indonesia"];

    pub fn normalize_language_code(lang: &str) -> String {
        let code = lang.trim().to_lowercase();
        if code.is_empty() {
            return String::new();
        }
        let normalized = code.replace('_', "-");
        let tokenized = normalized.replace(['-', '.', '/'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
        let any = |values: &[&str]| values.iter().any(|v| tokenized.contains(v));
        if any(&["portuguese", "portugues"]) {
            return if any(&["brazil", "brasil", "brazilian", "brasileiro", "pt br", "ptbr", "pob", "(br)"]) {
                "pt-br".to_string()
            } else {
                "pt".to_string()
            };
        }
        if any(&["spanish", "espanol", "espa\u{f1}ol", "castellano"]) {
            // "la" also matches "castellano", as in Kotlin.
            let latin = any(&[
                "latin", "latino", "latinoamerica", "latinoamericano", "lat am", "latam", "es 419", "es419", "la",
                "(419)",
            ]);
            return if latin { "es-419" } else { "es" }.to_string();
        }
        if any(&["bahasa indonesia", "indonesian", "indonesia"]) {
            return "id".to_string();
        }
        if any(&["bahasa malaysia", "bahasa melayu", "malaysian"]) {
            return "ms".to_string();
        }
        table(LANGUAGE_OVERRIDES, &code).map(str::to_string).unwrap_or(normalized)
    }

    pub fn matches_language_code(language: Option<&str>, target: &str) -> bool {
        let Some(language) = language.filter(|l| !l.trim().is_empty()) else { return false };
        let normalized = Self::normalize_language_code(language);
        let target = Self::normalize_language_code(target);
        if Self::matches_normalized(&normalized, &target) {
            return true;
        }
        let lowered = language.trim().to_lowercase().replace('_', "-");
        let subtags: Vec<&str> =
            lowered.split(['-', '.', '/', ' ']).map(str::trim).filter(|s| !s.is_empty()).collect();
        subtags
            .iter()
            .skip(1)
            .filter(|s| s.chars().count() == 3)
            .any(|s| Self::matches_normalized(&Self::normalize_language_code(s), &target))
    }

    fn matches_normalized(language: &str, target: &str) -> bool {
        if target == "pt" || target == "es" {
            return language == target;
        }
        language == target || language.starts_with(&format!("{target}-"))
    }

    pub fn detect_track_language_variant(language: Option<&str>, name: Option<&str>, track_id: Option<&str>) -> String {
        let base = Self::normalize_language_code(language.unwrap_or(""));
        let text = haystack(name, language, track_id);
        let has = |tags: &[&str]| tags.iter().any(|t| text.contains(t));
        if base == "pt" || base == "por" {
            let (brazilian, european) = (has(Self::BRAZILIAN_TAGS), has(Self::EUROPEAN_PT_TAGS));
            if brazilian && !european {
                return "pt-br".into();
            }
            if european && !brazilian {
                return "pt".into();
            }
        } else if base == "es" || base == "spa" {
            let (latino, castilian) = (has(Self::LATINO_TAGS), has(Self::CASTILIAN_TAGS));
            if latino && !castilian {
                return "es-419".into();
            }
            if castilian && !latino {
                return "es".into();
            }
        } else if (base == "ms" || base == "msa" || base == "may") && has(Self::INDONESIAN_TAGS) {
            return "id".into();
        }
        base
    }

    pub fn language_code_to_name(code: &str) -> String {
        let normalized = Self::normalize_language_code(code);
        match normalized.as_str() {
            "none" => return "none".into(),
            "und" | "unknown" | "unk" => return "unknown".into(),
            _ => {}
        }
        table(LANGUAGE_NAMES, &normalized)
            .or_else(|| table(LANGUAGE_NAMES, normalized.split('-').next().unwrap_or("")))
            .map(str::to_string)
            .unwrap_or(normalized)
    }

    pub fn language_code_appears_in_haystack(haystack: &str, normalized_target: &str) -> bool {
        if normalized_target.trim().is_empty() {
            return false;
        }
        let mut from = 0;
        while let Some(found) = haystack.get(from..).and_then(|rest| rest.find(normalized_target)) {
            let start = from + found;
            let end = start + normalized_target.len();
            let boundary_before = !haystack[..start].chars().next_back().is_some_and(char::is_alphanumeric);
            let boundary_after = !haystack[end..].chars().next().is_some_and(char::is_alphanumeric);
            if boundary_before && boundary_after {
                return true;
            }
            from = start + haystack[start..].chars().next().map_or(1, char::len_utf8);
        }
        false
    }

    pub fn track_matches_language(
        name: Option<&str>,
        language: Option<&str>,
        track_id: Option<&str>,
        target: &str,
    ) -> bool {
        if Self::matches_language_code(language, target) {
            return true;
        }
        let normalized = Self::normalize_language_code(target);
        let target_name = Self::language_code_to_name(target);
        let text = haystack(name, language, track_id);
        Self::language_code_appears_in_haystack(&text, &normalized)
            || (!target_name.trim().is_empty() && text.contains(&target_name))
    }

    pub fn subtitle_has_any_tag(
        name: Option<&str>,
        language: Option<&str>,
        track_id: Option<&str>,
        tags: &[&str],
    ) -> bool {
        let text = haystack(name, language, track_id);
        tags.iter().any(|tag| text.contains(tag))
    }
}
