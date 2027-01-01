//! AutoSyncSubtitleCueParser.kt: SRT / WebVTT / ASS / TTML cue parsing.
//! Positions are byte offsets (Kotlin's are UTF-16 indices).

use once_cell::sync::Lazy;
use regex::Regex;

use crate::player_settings::SubtitleSyncCue;
use crate::subsync_auto::auto_sync_ass_dialogue_filter::{Event, Style};
use crate::subsync_auto::AutoSyncAssDialogueFilter;

const CANCELLATION_CHECK_INTERVAL: usize = 64;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("constant regex")
}

static TTML_DETECT: Lazy<Regex> = Lazy::new(|| regex(r"(?i)<tt(?:[ \t\n\x0B\x0C\r>])"));
static TTML_PARAGRAPH: Lazy<Regex> = Lazy::new(|| regex(r"(?is)<p(?-u:\b)([^>]*)>(.*?)</p>"));
static TTML_ROOT: Lazy<Regex> = Lazy::new(|| regex(r"(?is)<tt(?-u:\b)([^>]*)>"));
static TTML_BR: Lazy<Regex> = Lazy::new(|| regex(r"(?i)<br[ \t\n\x0B\x0C\r]*/?>"));
static TTML_OFFSET_TIME: Lazy<Regex> = Lazy::new(|| regex(r"(?i)^([0-9]+(?:\.[0-9]+)?)(ms|h|m|s)$"));
fn attr_regex(name: &str) -> Regex {
    regex(&format!(r#"(?i)(?-u:\b){name}[ \t\n\x0B\x0C\r]*=[ \t\n\x0B\x0C\r]*["']([^"']+)["']"#))
}
static TTML_BEGIN: Lazy<Regex> = Lazy::new(|| attr_regex("begin"));
static TTML_START: Lazy<Regex> = Lazy::new(|| attr_regex("start"));
static TTML_END: Lazy<Regex> = Lazy::new(|| attr_regex("end"));
static TTML_TTP_FRAME_RATE: Lazy<Regex> = Lazy::new(|| attr_regex("ttp:frameRate"));
static TTML_FRAME_RATE: Lazy<Regex> = Lazy::new(|| attr_regex("frameRate"));
static TTML_TTP_MULTIPLIER: Lazy<Regex> = Lazy::new(|| attr_regex("ttp:frameRateMultiplier"));
static TTML_MULTIPLIER: Lazy<Regex> = Lazy::new(|| attr_regex("frameRateMultiplier"));

type CancellationCheck<'a> = Option<&'a (dyn Fn() -> anyhow::Result<()> + Send + Sync)>;

/// Kotlin `Char.isWhitespace()`.
pub(crate) fn is_kotlin_whitespace(c: char) -> bool {
    match c {
        '\u{A0}' | '\u{2007}' | '\u{202F}' | '\u{85}' => false,
        '\u{1C}'..='\u{1F}' => true,
        _ => c.is_whitespace(),
    }
}

fn kotlin_trim(s: &str) -> &str {
    s.trim_matches(is_kotlin_whitespace)
}

enum SubtitleFormatHint {
    Srt,
    WebVtt,
    Ass,
    Ttml,
}

struct AssFieldLayout {
    field_count: usize,
    start_index: usize,
    end_index: usize,
    style_index: usize,
    name_index: usize,
    effect_index: usize,
    text_index: usize,
}

const DEFAULT_ASS_LAYOUT: AssFieldLayout = AssFieldLayout {
    field_count: 10,
    start_index: 1,
    end_index: 2,
    style_index: 3,
    name_index: 4,
    effect_index: 8,
    text_index: 9,
};

/// First 512 characters (the Kotlin prefix sample for the TTML test).
fn prefix_512(text: &str) -> &str {
    let mut units = 0;
    for (index, c) in text.char_indices() {
        units += c.len_utf16();
        if units > 512 {
            return &text[..index];
        }
    }
    text
}

pub struct AutoSyncSubtitleCueParser;

impl AutoSyncSubtitleCueParser {
    pub fn parse(
        text: &str,
        source_url: Option<&str>,
        cancellation_check: Option<&(dyn Fn() -> anyhow::Result<()> + Send + Sync)>,
    ) -> anyhow::Result<Vec<SubtitleSyncCue>> {
        if let Some(check) = cancellation_check {
            check()?;
        }
        let cleaned = Self::clean_text(text);
        if let Some(check) = cancellation_check {
            check()?;
        }
        match detect_subtitle_format(source_url, &cleaned) {
            SubtitleFormatHint::WebVtt => parse_vtt(&cleaned, cancellation_check),
            SubtitleFormatHint::Ass => parse_ass(&cleaned, cancellation_check),
            SubtitleFormatHint::Ttml => parse_ttml(&cleaned, cancellation_check),
            SubtitleFormatHint::Srt => parse_srt(&cleaned, cancellation_check),
        }
    }

    pub fn clean_text(raw_text: &str) -> String {
        if !raw_text.contains('\u{FEFF}') && !raw_text.contains('\r') {
            return raw_text.to_string();
        }
        raw_text.replace('\u{FEFF}', "").replace("\r\n", "\n").replace('\r', "\n")
    }

    /// Exact zero-regex equivalent of `^[ \t]*\[Events\][ \t]*$` (ignore case, multiline).
    pub fn has_ass_events_header(text: &str) -> bool {
        let bytes = text.as_bytes();
        let len = bytes.len();
        for (idx, &b) in bytes.iter().enumerate() {
            if b != b'[' || idx + 8 > len || !bytes[idx..idx + 8].eq_ignore_ascii_case(b"[Events]") {
                continue;
            }
            let mut left = idx;
            while left > 0 && matches!(bytes[left - 1], b' ' | b'\t') {
                left -= 1;
            }
            if left != 0 && !matches!(bytes[left - 1], b'\n' | b'\r') {
                continue;
            }
            let mut right = idx + 8;
            while right < len && matches!(bytes[right], b' ' | b'\t') {
                right += 1;
            }
            if right >= len || matches!(bytes[right], b'\n' | b'\r') {
                return true;
            }
        }
        false
    }

    /// The Kotlin TTML detection regex over the first 512 characters.
    pub fn is_ttml(text: &str) -> bool {
        TTML_DETECT.is_match(prefix_512(text))
    }

    pub fn find_next_ass_section_after_bulk(text: &str, start_pos: usize) -> usize {
        let bytes = text.as_bytes();
        let len = bytes.len();
        let mut scan = start_pos;
        while scan < len {
            let Some(found) = bytes[scan..].iter().position(|&b| b == b'[') else { return len };
            let bracket = scan + found;
            let mut line_start = Some(bracket);
            while let Some(at) = line_start {
                if at == 0 || matches!(bytes[at - 1], b'\n' | b'\r') {
                    break;
                }
                line_start = matches!(bytes[at - 1], b' ' | b'\t').then(|| at - 1);
            }
            match line_start {
                Some(line_start) if line_start >= start_pos => {
                    let mut header_end = bracket;
                    while header_end < len && !matches!(bytes[header_end], b'\n' | b'\r') {
                        header_end += 1;
                    }
                    let trim_end = Self::trim_end_index(text, bracket, header_end);
                    if trim_end > bracket + 2
                        && bytes[trim_end - 1] == b']'
                        && is_known_ass_section_header(&bytes[bracket..trim_end])
                    {
                        return line_start;
                    }
                    scan = header_end + 1;
                }
                _ => scan = bracket + 1,
            }
        }
        len
    }

    pub fn index_of_arrow(text: &str, start: usize, end: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        let end = end.min(bytes.len());
        if start >= end {
            return None;
        }
        bytes[start..end].windows(3).position(|w| w == b"-->").map(|i| start + i)
    }

    /// Exact equivalent of `(?:(\d+):)?(\d{1,2}):(\d{2})([.,](\d+))?`.
    pub fn parse_timestamp_ms_range(text: &str, raw_start: usize, raw_end: usize) -> Option<i64> {
        let start = Self::trim_start_index(text, raw_start, raw_end);
        let end = Self::trim_end_index(text, start, raw_end);
        if start >= end {
            return None;
        }
        let bytes = &text.as_bytes()[start..end];
        let len = bytes.len();
        let mut i = 0;
        let number = |i: &mut usize| {
            let mut value = 0i64;
            let mut digits = 0usize;
            while *i < len && bytes[*i].is_ascii_digit() {
                value = value.wrapping_mul(10).wrapping_add(i64::from(bytes[*i] - b'0'));
                digits += 1;
                *i += 1;
            }
            (value, digits)
        };
        let (p1, d1) = number(&mut i);
        if d1 == 0 || i >= len || bytes[i] != b':' {
            return None;
        }
        i += 1;
        let (p2, d2) = number(&mut i);
        if d2 == 0 {
            return None;
        }
        let (hours, minutes, seconds) = if i < len && bytes[i] == b':' {
            i += 1;
            if d2 > 2 {
                return None;
            }
            let (p3, d3) = number(&mut i);
            if d3 != 2 {
                return None;
            }
            (p1, p2, p3)
        } else {
            if d1 > 2 || d2 != 2 {
                return None;
            }
            (0, p1, p2)
        };
        let mut millis = 0i64;
        if i < len {
            if bytes[i] != b'.' && bytes[i] != b',' {
                return None;
            }
            i += 1;
            let mut fraction = 0usize;
            while i < len {
                if !bytes[i].is_ascii_digit() {
                    return None;
                }
                if fraction < 3 {
                    millis = millis * 10 + i64::from(bytes[i] - b'0');
                }
                fraction += 1;
                i += 1;
            }
            match fraction {
                0 => return None,
                1 => millis *= 100,
                2 => millis *= 10,
                _ => {}
            }
        }
        Some(
            hours
                .wrapping_mul(3600)
                .wrapping_add(minutes.wrapping_mul(60))
                .wrapping_add(seconds)
                .wrapping_mul(1000)
                .wrapping_add(millis),
        )
    }

    pub fn trim_start_index(text: &str, start: usize, end: usize) -> usize {
        if start >= end {
            return start;
        }
        let slice = &text[start..end];
        start + (slice.len() - slice.trim_start_matches(is_kotlin_whitespace).len())
    }

    pub fn trim_end_index(text: &str, start: usize, end: usize) -> usize {
        if start >= end {
            return end;
        }
        start + text[start..end].trim_end_matches(is_kotlin_whitespace).len()
    }

    /// Kotlin `splitAssCommaRanges`: splits `text[start..end]` at commas into at most
    /// `max_parts` (at most 32) (start, end) ranges.
    pub(crate) fn split_ass_comma_ranges(
        text: &str,
        start: usize,
        end: usize,
        max_parts: usize,
        trim: bool,
    ) -> Vec<(usize, usize)> {
        let limit = max_parts.min(32);
        let range = |from: usize, to: usize| {
            if trim {
                let a = Self::trim_start_index(text, from, to);
                (a, Self::trim_end_index(text, a, to))
            } else {
                (from, to)
            }
        };
        let mut parts = Vec::with_capacity(limit);
        let mut cursor = start;
        while parts.len() + 1 < limit {
            let Some(comma) = text[cursor..end].find(',').map(|i| cursor + i) else { break };
            parts.push(range(cursor, comma));
            cursor = comma + 1;
        }
        parts.push(range(cursor, end));
        parts
    }
}

fn detect_subtitle_format(source_url: Option<&str>, text: &str) -> SubtitleFormatHint {
    let path = source_url
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("")
        .split('#')
        .next()
        .unwrap_or("")
        .to_lowercase();
    let ends = |suffixes: &[&str]| suffixes.iter().any(|s| path.ends_with(s));
    let start = AutoSyncSubtitleCueParser::trim_start_index(text, 0, text.len());
    if ends(&[".vtt", ".webvtt"]) || text[start..].starts_with("WEBVTT") {
        SubtitleFormatHint::WebVtt
    } else if ends(&[".ass", ".ssa"]) || AutoSyncSubtitleCueParser::has_ass_events_header(text) {
        SubtitleFormatHint::Ass
    } else if ends(&[".ttml", ".dfxp", ".xml"]) || AutoSyncSubtitleCueParser::is_ttml(text) {
        SubtitleFormatHint::Ttml
    } else {
        SubtitleFormatHint::Srt
    }
}

fn line_end_at(text: &str, pos: usize) -> usize {
    text.get(pos..).and_then(|rest| rest.find('\n')).map_or(text.len(), |i| pos + i)
}

/// (trimmed start, trimmed end, line end) of the line starting at `pos`.
fn line_at(text: &str, pos: usize) -> (usize, usize, usize) {
    let line_end = line_end_at(text, pos);
    let start = AutoSyncSubtitleCueParser::trim_start_index(text, pos, line_end);
    let end = AutoSyncSubtitleCueParser::trim_end_index(text, start, line_end);
    (start, end, line_end)
}

fn check_cancellation(
    counter: &mut usize,
    check: Option<&(dyn Fn() -> anyhow::Result<()> + Send + Sync)>,
) -> anyhow::Result<()> {
    let index = *counter;
    *counter += 1;
    match check {
        Some(check) if index & (CANCELLATION_CHECK_INTERVAL - 1) == 0 => check(),
        _ => Ok(()),
    }
}

fn parse_srt(text: &str, check: CancellationCheck<'_>) -> anyhow::Result<Vec<SubtitleSyncCue>> {
    let len = text.len();
    let mut cues = Vec::new();
    let mut buffer = String::with_capacity(128);
    let mut pos = 0;
    let mut counter = 0;

    while pos < len {
        let (mut start, mut end, mut line_end) = line_at(text, pos);
        while start >= end {
            pos = line_end + 1;
            if pos >= len {
                return Ok(cues);
            }
            (start, end, line_end) = line_at(text, pos);
        }

        check_cancellation(&mut counter, check)?;
        let mut timing = (start, end);
        pos = line_end + 1;

        if is_all_digits(text, start, end) && pos < len {
            let (next_start, next_end, next_line_end) = line_at(text, pos);
            pos = next_line_end + 1;
            if next_start >= next_end {
                continue;
            }
            timing = (next_start, next_end);
        }

        let range = parse_start_end_time_ms_range(text, timing.0, timing.1);
        let Some((start_ms, end_ms)) = range.filter(|(a, b)| b > a) else {
            pos = skip_to_blank_line(text, pos);
            continue;
        };

        // Collect cue lines, stopping early if a malformed SRT omits the blank line before the next cue.
        buffer.clear();
        while pos < len {
            let (s, e, n_end) = line_at(text, pos);
            if s >= e {
                pos = n_end + 1;
                break;
            }
            if !buffer.is_empty() {
                if parse_start_end_time_ms_range(text, s, e).is_some() {
                    break;
                }
                if is_all_digits(text, s, e) && n_end + 1 < len {
                    let (peek_start, peek_end, _) = line_at(text, n_end + 1);
                    if peek_start < peek_end && parse_start_end_time_ms_range(text, peek_start, peek_end).is_some() {
                        break;
                    }
                }
            }
            pos = n_end + 1;
            if !buffer.is_empty() {
                buffer.push('\n');
            }
            buffer.push_str(&text[s..e]);
        }
        if buffer.is_empty() {
            continue;
        }
        let cue_text = normalize_cue_text_fast(&buffer);
        if !cue_text.is_empty() {
            cues.push(SubtitleSyncCue { start_time_ms: start_ms, end_time_ms: end_ms, text: cue_text });
        }
    }
    Ok(cues)
}

fn skip_to_blank_line(text: &str, start_pos: usize) -> usize {
    let mut pos = start_pos;
    while pos < text.len() {
        let n_end = line_end_at(text, pos);
        let s = AutoSyncSubtitleCueParser::trim_start_index(text, pos, n_end);
        pos = n_end + 1;
        if s >= n_end {
            break;
        }
    }
    pos
}

fn parse_vtt(text: &str, check: CancellationCheck<'_>) -> anyhow::Result<Vec<SubtitleSyncCue>> {
    let len = text.len();
    let mut cues = Vec::new();
    let mut buffer = String::with_capacity(128);
    let mut pos = 0;
    let mut counter = 0;
    let arrow = |s: usize, e: usize| AutoSyncSubtitleCueParser::index_of_arrow(text, s, e);

    while pos < len {
        check_cancellation(&mut counter, check)?;
        let (start, end, line_end) = line_at(text, pos);
        let next_pos = line_end + 1;

        if start >= end || text[start..].starts_with("WEBVTT") {
            pos = next_pos;
            continue;
        }
        if is_web_vtt_metadata_header(&text[start..end]) {
            let (peek_start, peek_end) = if next_pos < len {
                let (s, e, _) = line_at(text, next_pos);
                (s, e)
            } else {
                (len, len)
            };
            if peek_start >= peek_end || arrow(peek_start, peek_end).is_none() {
                pos = skip_to_blank_line(text, next_pos);
                continue;
            }
        }

        let mut timing = (start, end);
        let mut text_pos = next_pos;
        if arrow(start, end).is_none() {
            if next_pos >= len {
                pos = next_pos;
                continue;
            }
            let (s, e, next_line_end) = line_at(text, next_pos);
            if arrow(s, e).is_none() {
                pos = next_pos;
                continue;
            }
            timing = (s, e);
            text_pos = next_line_end + 1;
        }

        let range = parse_start_end_time_ms_range(text, timing.0, timing.1);
        let Some((start_ms, end_ms)) = range.filter(|(a, b)| b > a) else {
            pos = next_pos;
            continue;
        };

        buffer.clear();
        let mut scan = text_pos;
        while scan < len {
            let (s, e, n_end) = line_at(text, scan);
            scan = n_end + 1;
            if s >= e {
                break;
            }
            if !buffer.is_empty() {
                buffer.push('\n');
            }
            buffer.push_str(&text[s..e]);
        }
        if !buffer.is_empty() {
            let cue_text = normalize_cue_text_fast(&buffer);
            if !cue_text.is_empty() {
                cues.push(SubtitleSyncCue { start_time_ms: start_ms, end_time_ms: end_ms, text: cue_text });
            }
        }
        pos = scan;
    }
    Ok(cues)
}

/// Dialogue only (`AutoSyncAssDialogueFilter`): signs, karaoke and titles differ between releases.
fn parse_ass(text: &str, check: CancellationCheck<'_>) -> anyhow::Result<Vec<SubtitleSyncCue>> {
    let mut section = String::new();
    let mut layout = DEFAULT_ASS_LAYOUT;
    let mut style_format: Option<Vec<String>> = None;
    let mut counter = 0;
    let mut styles: Vec<Style> = Vec::new();
    let mut events: Vec<Event> = Vec::new();

    let len = text.len();
    let mut pos = 0;
    while pos < len {
        check_cancellation(&mut counter, check)?;
        let (start, end, line_end) = line_at(text, pos);
        pos = line_end + 1;
        if start >= end {
            continue;
        }
        let line = &text[start..end];
        if line.starts_with('[') && line.ends_with(']') {
            section = line.to_lowercase();
            // Skip multi-megabyte embedded [Fonts] / [Graphics] payloads in one jump.
            if section == "[fonts]" || section == "[graphics]" {
                pos = AutoSyncSubtitleCueParser::find_next_ass_section_after_bulk(text, pos);
            }
        } else if section == "[events]" {
            if starts_with_ignore_case(line, "Dialogue:") {
                if let Some(event) = parse_ass_dialogue_range(text, start + 9, end, &layout) {
                    events.push(event);
                }
            } else if starts_with_ignore_case(line, "Format:") {
                let fields = parse_ass_format(&line[7..]);
                let index = |name: &str, fallback: usize| index_of_field(&fields, name).unwrap_or(fallback);
                layout = AssFieldLayout {
                    field_count: fields.len(),
                    start_index: index("Start", 1),
                    end_index: index("End", 2),
                    style_index: index("Style", 3),
                    name_index: index("Name", 4),
                    effect_index: index("Effect", 8),
                    text_index: index("Text", 9),
                };
            }
        } else if section.contains("styles") {
            if starts_with_ignore_case(line, "Format:") {
                style_format = Some(parse_ass_format(&line[7..]));
            } else if starts_with_ignore_case(line, "Style:") {
                if let Some(style) = parse_ass_style(&line[6..], style_format.as_deref(), section == "[v4 styles]") {
                    styles.push(style);
                }
            }
        }
    }
    if let Some(check) = check {
        check()?;
    }

    let mut cues = Vec::new();
    for event in AutoSyncAssDialogueFilter::dialogue_events(&events, &styles) {
        let stripped = strip_ass_overrides_and_newlines(&event.raw_text);
        let body = normalize_cue_text_fast(&stripped);
        if !body.is_empty() {
            cues.push(SubtitleSyncCue { start_time_ms: event.start_time_ms, end_time_ms: event.end_time_ms, text: body });
        }
    }
    cues.sort_by_key(|c| c.start_time_ms);
    Ok(cues)
}

fn strip_ass_overrides_and_newlines(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    // Once no '}' is left, later '{' are plain text (keeps a run of them linear).
    let mut may_close = true;
    while let Some(c) = rest.chars().next() {
        if c == '{' && may_close {
            if let Some(close) = rest.find('}') {
                rest = &rest[close + 1..];
                continue;
            }
            may_close = false;
        } else if c == '\\' {
            let replacement = match rest.as_bytes().get(1) {
                Some(b'N' | b'n') => Some('\n'),
                Some(b'h') => Some(' '),
                _ => None,
            };
            if let Some(replacement) = replacement {
                out.push(replacement);
                rest = &rest[2..];
                continue;
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn is_known_ass_section_header(header: &[u8]) -> bool {
    ["[Events]", "[Script Info]", "[V4 Styles]", "[V4+ Styles]", "[Fonts]", "[Graphics]"]
        .iter()
        .any(|known| header.eq_ignore_ascii_case(known.as_bytes()))
        || (header.len() >= 10 && header[..9].eq_ignore_ascii_case(b"[Aegisub "))
}

fn parse_ass_format(payload: &str) -> Vec<String> {
    payload.split(',').map(|s| kotlin_trim(s).to_string()).collect()
}

fn index_of_field(fields: &[String], name: &str) -> Option<usize> {
    fields.iter().position(|f| f.eq_ignore_ascii_case(name))
}

fn parse_ass_style(payload: &str, format_fields: Option<&[String]>, legacy_ssa: bool) -> Option<Style> {
    let fields = format_fields.unwrap_or(&[]);
    let parts: Vec<&str> = payload.split(',').map(kotlin_trim).collect();
    let name_index = index_of_field(fields, "Name").unwrap_or(0);
    let name = parts.get(name_index).filter(|n| !n.is_empty())?;
    let alignment = index_of_field(fields, "Alignment")
        .and_then(|i| parts.get(i))
        .and_then(|p| p.parse::<i32>().ok());
    // SSA v4 numbers alignment 1-3 bottom, 5-7 top, 9-11 middle; ASS uses the numpad.
    let numpad = match alignment {
        Some(a @ 5..=7) if legacy_ssa => Some(a + 2),
        Some(a @ 9..=11) if legacy_ssa => Some(a - 5),
        other => other,
    };
    Some(Style { name: name.to_string(), alignment: numpad })
}

fn parse_ass_dialogue_range(text: &str, payload_start: usize, payload_end: usize, layout: &AssFieldLayout) -> Option<Event> {
    let parts =
        AutoSyncSubtitleCueParser::split_ass_comma_ranges(text, payload_start, payload_end, layout.field_count, true);
    let count = parts.len();
    if count <= layout.start_index || count <= layout.text_index {
        return None;
    }
    let time = |i: usize| AutoSyncSubtitleCueParser::parse_timestamp_ms_range(text, parts[i].0, parts[i].1);
    let start = time(layout.start_index)?;
    let fallback = start.wrapping_add(3000);
    let end = if layout.end_index < count { time(layout.end_index).unwrap_or(fallback) } else { fallback };
    if end <= start {
        return None;
    }
    let field = |i: usize| match parts.get(i) {
        Some(&(a, b)) if a < b => text[a..b].to_string(),
        _ => String::new(),
    };
    Some(Event {
        start_time_ms: start,
        end_time_ms: end,
        style: field(layout.style_index),
        name: field(layout.name_index),
        effect: field(layout.effect_index),
        raw_text: field(layout.text_index),
    })
}

fn parse_ttml(text: &str, check: CancellationCheck<'_>) -> anyhow::Result<Vec<SubtitleSyncCue>> {
    let frame_rate = parse_ttml_frame_rate(text);
    let mut counter = 0;
    let mut cues = Vec::new();
    for paragraph in TTML_PARAGRAPH.captures_iter(text) {
        check_cancellation(&mut counter, check)?;
        let attrs = paragraph.get(1).map_or("", |m| m.as_str());
        let Some(start_raw) = find_attr(attrs, &TTML_BEGIN).or_else(|| find_attr(attrs, &TTML_START)) else {
            continue;
        };
        let end_raw = find_attr(attrs, &TTML_END);
        let Some(start) = parse_ttml_timestamp(start_raw, frame_rate) else { continue };
        let end = end_raw
            .and_then(|raw| parse_ttml_timestamp(raw, frame_rate))
            .unwrap_or_else(|| start.saturating_add(3000));
        if end.wrapping_sub(start) <= 0 {
            continue;
        }
        let raw_body = paragraph.get(2).map_or("", |m| m.as_str());
        let with_breaks = TTML_BR.replace_all(raw_body, "\n");
        let body = normalize_cue_text_fast(&with_breaks);
        if !body.is_empty() {
            cues.push(SubtitleSyncCue { start_time_ms: start, end_time_ms: end, text: body });
        }
    }
    if let Some(check) = check {
        check()?;
    }
    cues.sort_by_key(|c| c.start_time_ms);
    Ok(cues)
}

fn parse_ttml_frame_rate(text: &str) -> f64 {
    let root = TTML_ROOT.captures(text).and_then(|c| c.get(1)).map_or("", |m| m.as_str());
    let number = |s: &str| kotlin_trim(s).parse::<f64>().ok();
    let base = find_attr(root, &TTML_TTP_FRAME_RATE)
        .and_then(number)
        .or_else(|| find_attr(root, &TTML_FRAME_RATE).and_then(number))
        .unwrap_or(30.0);
    let multiplier = find_attr(root, &TTML_TTP_MULTIPLIER)
        .or_else(|| find_attr(root, &TTML_MULTIPLIER))
        .and_then(|raw| {
            let parts: Vec<&str> = kotlin_trim(raw).split_ascii_whitespace().collect();
            match parts.as_slice() {
                [n, d] => match (number(n), number(d)) {
                    (Some(n), Some(d)) if d > 0.0 => Some(n / d),
                    _ => None,
                },
                _ => None,
            }
        })
        .unwrap_or(1.0);
    let effective = base * multiplier;
    if effective.is_finite() && effective > 0.0 {
        effective
    } else {
        30.0
    }
}

fn find_attr<'a>(attrs: &'a str, pattern: &Regex) -> Option<&'a str> {
    pattern
        .captures(attrs)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
        .filter(|v| !kotlin_trim(v).is_empty())
}

fn parse_ttml_timestamp(raw: &str, frame_rate: f64) -> Option<i64> {
    let cleaned = kotlin_trim(raw).split(' ').next().unwrap_or("");
    if kotlin_trim(cleaned).is_empty() {
        return None;
    }
    if let Some(value) = parse_clock_time_with_frames(cleaned, frame_rate) {
        return Some(value);
    }
    if let Some(value) = AutoSyncSubtitleCueParser::parse_timestamp_ms_range(cleaned, 0, cleaned.len()) {
        return Some(value);
    }
    let found = TTML_OFFSET_TIME.captures(cleaned)?;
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

fn parse_clock_time_with_frames(raw: &str, frame_rate: f64) -> Option<i64> {
    let parts: Vec<&str> = raw.split(':').collect();
    if parts.len() != 4 {
        return None;
    }
    let hours: i64 = parts[0].parse().ok()?;
    let minutes: i64 = parts[1].parse().ok()?;
    let seconds: i64 = parts[2].parse().ok()?;
    let frames: f64 = parts[3].parse().ok()?;
    let frame_ms = frames * 1_000.0 / frame_rate;
    let total = hours as f64 * 3_600_000.0 + minutes as f64 * 60_000.0 + seconds as f64 * 1_000.0 + frame_ms;
    Some((total as i64).max(0))
}

fn is_web_vtt_metadata_header(line: &str) -> bool {
    line == "STYLE" || line == "REGION" || line == "NOTE" || line.starts_with("NOTE ") || line.starts_with("NOTE\t")
}

fn parse_start_end_time_ms_range(text: &str, start: usize, end: usize) -> Option<(i64, i64)> {
    let arrow = AutoSyncSubtitleCueParser::index_of_arrow(text, start, end)?;
    // Reject lines with multiple arrows.
    if AutoSyncSubtitleCueParser::index_of_arrow(text, arrow + 3, end).is_some() {
        return None;
    }
    let side = |from: usize, to: usize| {
        let a = AutoSyncSubtitleCueParser::trim_start_index(text, from, to);
        let mut b = AutoSyncSubtitleCueParser::trim_end_index(text, a, to);
        if let Some(space) = text[a..b].find([' ', '\t']) {
            b = a + space;
        }
        AutoSyncSubtitleCueParser::parse_timestamp_ms_range(text, a, b)
    };
    let left = side(start, arrow)?;
    let right = side(arrow + 3, end)?;
    Some((left, right))
}

fn is_all_digits(text: &str, start: usize, end: usize) -> bool {
    start < end && text[start..end].chars().all(|c| c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric()))
}

pub(super) fn starts_with_ignore_case(line: &str, prefix: &str) -> bool {
    line.len() >= prefix.len() && line.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

struct CueTextBuilder {
    out: String,
    line_has_content: bool,
    pending_space: bool,
}

impl CueTextBuilder {
    fn space(&mut self) {
        if self.line_has_content {
            self.pending_space = true;
        }
    }

    fn push(&mut self, c: char) {
        if c == ' ' || c == '\t' {
            self.space();
        } else if c == '\n' {
            self.line_has_content = false;
            self.pending_space = false;
        } else if is_kotlin_whitespace(c) {
            // Other whitespace is kept only inside a line.
            if self.line_has_content {
                if self.pending_space {
                    self.out.push(' ');
                    self.pending_space = false;
                }
                self.out.push(c);
            }
        } else {
            if !self.line_has_content && !self.out.is_empty() {
                self.out.push('\n');
            } else if self.pending_space {
                self.out.push(' ');
            }
            self.pending_space = false;
            self.line_has_content = true;
            self.out.push(c);
        }
    }
}

/// Strips timestamp/HTML tags, decodes the common entities, collapses spaces and drops blank lines.
fn normalize_cue_text_fast(input: &str) -> String {
    let mut builder =
        CueTextBuilder { out: String::with_capacity(input.len()), line_has_content: false, pending_space: false };
    let len = input.len();
    let mut i = 0;
    // The next '>', remembered so many stray '<' stay linear.
    let mut next_close: Option<usize> = None;
    let mut no_more_close = false;

    while i < len {
        let Some(c) = input[i..].chars().next() else { break };
        if c == '<' {
            if !no_more_close && next_close.map_or(true, |close| close <= i) {
                next_close = input[i + 1..].find('>').map(|x| i + 1 + x);
                no_more_close = next_close.is_none();
            }
            if let Some(close) = next_close.filter(|&close| close > i + 1) {
                if is_strippable_tag(input, i + 1, close) {
                    i = close + 1;
                    continue;
                }
            }
            builder.push('<');
            i += 1;
        } else if c == '&' {
            let rest = &input[i..];
            if rest.starts_with("&nbsp;") {
                builder.space();
                i += 6;
            } else if rest.starts_with("&amp;") {
                builder.push('&');
                i += 5;
            } else if rest.starts_with("&lt;") {
                builder.push('<');
                i += 4;
            } else if rest.starts_with("&gt;") {
                builder.push('>');
                i += 4;
            } else if rest.starts_with("&quot;") {
                builder.push('"');
                i += 6;
            } else {
                builder.push('&');
                i += 1;
            }
        } else {
            builder.push(c);
            i += c.len_utf8();
        }
    }

    let mut out = builder.out;
    let keep = out.trim_end_matches(|c| c != '\n' && is_kotlin_whitespace(c)).len();
    out.truncate(keep);
    out
}

/// A VTT timestamp tag or an HTML/cue tag; `start..end` is the content between `<` and `>`.
fn is_strippable_tag(text: &str, start: usize, end: usize) -> bool {
    let bytes = text.as_bytes();
    let mut i = start;
    if bytes[i] == b'/' {
        i += 1;
    }
    let name_start = i;
    while i < end && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'_' | b'-')) {
        i += 1;
    }
    if i > name_start && (i == end || bytes[i] == b' ') {
        return true;
    }
    AutoSyncSubtitleCueParser::parse_timestamp_ms_range(text, start, end).is_some()
}
