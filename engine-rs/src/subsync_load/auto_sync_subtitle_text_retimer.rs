//! AutoSyncSubtitleTextRetimer.kt: rewrites cue timestamps in the subtitle text, for players that
//! load the file themselves (mpv). SRT, WebVTT and ASS/SSA; None for anything else.

use std::fmt::Write;

use super::auto_sync_subtitle_cue_parser::is_kotlin_whitespace;
use super::AutoSyncSubtitleCueParser as Parser;
use crate::subsync_auto::{AutoSyncTimelineRetimeResult, AutoSyncTimelineTimeMapper, SubtitleTimeMapping};

const ASS_DEFAULT_FIELD_COUNT: usize = 10;
const ASS_DEFAULT_START_INDEX: usize = 1;
const ASS_DEFAULT_END_INDEX: usize = 2;
const ASS_MIN_DURATION_MS: i64 = 10;

struct TimingEntry {
    start_ts_from: usize,
    start_ts_to: usize,
    end_ts_from: usize,
    end_ts_to: usize,
    start_has_hours: bool,
    start_separator: char,
    end_has_hours: bool,
    end_separator: char,
    original_start_ms: i64,
    original_end_ms: i64,
    start_ms: i64,
    end_ms: i64,
}

pub struct AutoSyncSubtitleTextRetimer;

impl AutoSyncSubtitleTextRetimer {
    /// Kotlin `retime(body, timeline)`.
    pub fn retime_timeline(body: &str, timeline: &AutoSyncTimelineRetimeResult) -> Option<String> {
        Self::retime(body, &AutoSyncTimelineTimeMapper::new(timeline.clone()))
    }

    /// Kotlin `retime(body, mapper)`.
    pub fn retime(body: &str, mapper: &dyn SubtitleTimeMapping) -> Option<String> {
        let text = Parser::clean_text(body);
        if Parser::is_ttml(&text) {
            return None;
        }
        // Not a prefix sample: embedded [Fonts] or [Graphics] can push [Events] far into the file.
        if Parser::has_ass_events_header(&text) {
            retime_ass(&text, mapper)
        } else {
            retime_timing_lines(&text, mapper)
        }
    }
}

fn line_end_at(text: &str, pos: usize) -> usize {
    text[pos..].find('\n').map_or(text.len(), |i| pos + i)
}

/// SRT and WebVTT: every `start --> end` line, keeping cue settings after the end time.
fn retime_timing_lines(text: &str, mapper: &dyn SubtitleTimeMapping) -> Option<String> {
    let len = text.len();
    let mut entries = Vec::new();
    let mut pos = 0;
    while pos <= len {
        let line_end = line_end_at(text, pos);
        if let Some(arrow) = Parser::index_of_arrow(text, pos, line_end) {
            if let Some(entry) = parse_timing_line(text, pos, line_end, arrow, mapper) {
                entries.push(entry);
            }
        }
        if line_end >= len {
            break;
        }
        pos = line_end + 1;
    }
    if entries.is_empty() {
        return None;
    }

    clamp_introduced_overlaps(&mut entries);

    let mut out = String::with_capacity(len + 64);
    let mut cursor = 0;
    for entry in &entries {
        out.push_str(&text[cursor..entry.start_ts_from]);
        append_formatted_like(&mut out, entry.start_ms, entry.start_has_hours, entry.start_separator);
        out.push_str(&text[entry.start_ts_to..entry.end_ts_from]);
        append_formatted_like(&mut out, entry.end_ms, entry.end_has_hours, entry.end_separator);
        cursor = entry.end_ts_to;
    }
    out.push_str(&text[cursor..]);
    Some(out)
}

fn parse_timing_line(
    text: &str,
    line_start: usize,
    line_end: usize,
    arrow: usize,
    mapper: &dyn SubtitleTimeMapping,
) -> Option<TimingEntry> {
    let start_ts_from = Parser::trim_start_index(text, line_start, arrow);
    let start_ts_to = Parser::trim_end_index(text, start_ts_from, arrow);
    let start_original = Parser::parse_timestamp_ms_range(text, start_ts_from, start_ts_to)?;

    let end_ts_from = Parser::trim_start_index(text, arrow + 3, line_end);
    let bytes = text.as_bytes();
    let mut end_ts_to = end_ts_from;
    while end_ts_to < line_end && (bytes[end_ts_to].is_ascii_digit() || matches!(bytes[end_ts_to], b':' | b'.' | b',')) {
        end_ts_to += 1;
    }
    let end_original = Parser::parse_timestamp_ms_range(text, end_ts_from, end_ts_to)?;

    let original_end_ms = end_original.max(start_original.saturating_add(1));
    let start_ms = mapper.map_start_ms(start_original);
    Some(TimingEntry {
        start_ts_from,
        start_ts_to,
        end_ts_from,
        end_ts_to,
        start_has_hours: has_hours(&text[start_ts_from..start_ts_to]),
        start_separator: separator(&text[start_ts_from..start_ts_to]),
        end_has_hours: has_hours(&text[end_ts_from..end_ts_to]),
        end_separator: separator(&text[end_ts_from..end_ts_to]),
        original_start_ms: start_original,
        original_end_ms,
        start_ms,
        end_ms: mapper.map_end_ms(original_end_ms).max(start_ms.saturating_add(1)),
    })
}

fn has_hours(timestamp: &str) -> bool {
    timestamp.bytes().filter(|&b| b == b':').count() >= 2
}

fn separator(timestamp: &str) -> char {
    if timestamp.contains('.') {
        '.'
    } else {
        ','
    }
}

/// A retimed cue that now runs into the next one is cut at its start, as long as the source did not overlap.
fn clamp_introduced_overlaps(entries: &mut [TimingEntry]) {
    for index in 0..entries.len().saturating_sub(1) {
        let next_original_start = entries[index + 1].original_start_ms;
        let next_start = entries[index + 1].start_ms;
        let current = &mut entries[index];
        if current.original_end_ms > next_original_start {
            continue;
        }
        if current.end_ms > next_start && next_start > current.start_ms {
            current.end_ms = next_start;
        }
    }
}

/// ASS/SSA: the Start and End fields of each Dialogue line in [Events].
fn retime_ass(text: &str, mapper: &dyn SubtitleTimeMapping) -> Option<String> {
    let len = text.len();
    let mut out = String::with_capacity(len + 64);
    let mut in_events = false;
    let mut field_count = ASS_DEFAULT_FIELD_COUNT;
    let mut start_index = ASS_DEFAULT_START_INDEX;
    let mut end_index = ASS_DEFAULT_END_INDEX;
    let mut rewritten = 0;
    let mut pos = 0;

    while pos <= len {
        let line_end = line_end_at(text, pos);
        let start = Parser::trim_start_index(text, pos, line_end);
        let end = Parser::trim_end_index(text, start, line_end);
        let mut handled = false;
        if start < end {
            let line = &text[start..end];
            let starts = |prefix: &str| {
                line.len() >= prefix.len() && line.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
            };
            if line.starts_with('[') && line.ends_with(']') {
                in_events = line.eq_ignore_ascii_case("[Events]");
                // Bulk-copy multi-MB [Fonts] / [Graphics] sections verbatim.
                if !in_events && (line.eq_ignore_ascii_case("[Fonts]") || line.eq_ignore_ascii_case("[Graphics]")) {
                    let after = if line_end < len { line_end + 1 } else { len };
                    let next = Parser::find_next_ass_section_after_bulk(text, after);
                    out.push_str(&text[pos..next]);
                    if next >= len {
                        break;
                    }
                    pos = next;
                    continue;
                }
            } else if in_events && starts("Format:") {
                let fields: Vec<&str> = line[7..].split(',').map(|f| f.trim_matches(is_kotlin_whitespace)).collect();
                field_count = fields.len();
                let index = |name: &str, fallback| {
                    fields.iter().position(|f| f.eq_ignore_ascii_case(name)).unwrap_or(fallback)
                };
                start_index = index("Start", ASS_DEFAULT_START_INDEX);
                end_index = index("End", ASS_DEFAULT_END_INDEX);
            } else if in_events && starts("Dialogue:") {
                let parts = Parser::split_ass_comma_ranges(text, start + 9, line_end, field_count, false);
                if start_index != end_index && parts.len() > start_index.max(end_index) {
                    let (s_raw_start, s_raw_end) = parts[start_index];
                    let s_start = Parser::trim_start_index(text, s_raw_start, s_raw_end);
                    let s_end = Parser::trim_end_index(text, s_start, s_raw_end);
                    let (e_raw_start, e_raw_end) = parts[end_index];
                    let e_start = Parser::trim_start_index(text, e_raw_start, e_raw_end);
                    let e_end = Parser::trim_end_index(text, e_start, e_raw_end);
                    if let (Some(start_original), Some(end_original)) = (
                        Parser::parse_timestamp_ms_range(text, s_start, s_end),
                        Parser::parse_timestamp_ms_range(text, e_start, e_end),
                    ) {
                        let start_ms = mapper.map_start_ms(start_original);
                        let end_ms = mapper
                            .map_end_ms(end_original.max(start_original.saturating_add(1)))
                            .max(start_ms.saturating_add(ASS_MIN_DURATION_MS));
                        if start_index < end_index {
                            out.push_str(&text[pos..s_start]);
                            append_ass_timestamp(&mut out, start_ms);
                            out.push_str(&text[s_raw_end..e_start]);
                            append_ass_timestamp(&mut out, end_ms);
                            out.push_str(&text[e_raw_end..line_end]);
                        } else {
                            out.push_str(&text[pos..e_start]);
                            append_ass_timestamp(&mut out, end_ms);
                            out.push_str(&text[e_raw_end..s_start]);
                            append_ass_timestamp(&mut out, start_ms);
                            out.push_str(&text[s_raw_end..line_end]);
                        }
                        rewritten += 1;
                        handled = true;
                    }
                }
            }
        }
        if !handled {
            out.push_str(&text[pos..line_end]);
        }
        if line_end >= len {
            break;
        }
        out.push('\n');
        pos = line_end + 1;
    }
    (rewritten != 0).then_some(out)
}

/// `HH:MM:SS,mmm` in the original's style: same decimal separator, hours only if it had them or needs them.
fn append_formatted_like(out: &mut String, ms: i64, had_hours: bool, separator: char) {
    let hours = ms / 3_600_000;
    if had_hours || hours > 0 {
        if hours < 10 {
            out.push('0');
        }
        let _ = write!(out, "{hours}:");
    }
    append_two_digits(out, (ms / 60_000) % 60);
    out.push(':');
    append_two_digits(out, (ms / 1_000) % 60);
    out.push(separator);
    let millis = ms % 1_000;
    push_digit(out, millis / 100);
    append_two_digits(out, millis % 100);
}

/// ASS time: `H:MM:SS.CC`, rounded to centiseconds.
fn append_ass_timestamp(out: &mut String, ms: i64) {
    let centis = ms.saturating_add(5) / 10;
    let _ = write!(out, "{}:", centis / 360_000);
    append_two_digits(out, (centis / 6_000) % 60);
    out.push(':');
    append_two_digits(out, (centis / 100) % 60);
    out.push('.');
    append_two_digits(out, centis % 100);
}

fn push_digit(out: &mut String, value: i64) {
    out.push(char::from((i64::from(b'0') + value) as u8));
}

fn append_two_digits(out: &mut String, value: i64) {
    push_digit(out, value / 10);
    push_digit(out, value % 10);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subsync_auto::AutoSyncRetimedCue;

    /// A constant shift, so these tests do not depend on the matcher's mapper.
    struct Shift(i64);
    impl SubtitleTimeMapping for Shift {
        fn map_start_ms(&self, original_ms: i64) -> i64 {
            original_ms + self.0
        }
        fn map_end_ms(&self, original_ms: i64) -> i64 {
            original_ms + self.0
        }
    }

    fn retime(body: &str, offset: i64) -> Option<String> {
        AutoSyncSubtitleTextRetimer::retime(body, &Shift(offset))
    }

    #[test]
    fn srt_shifts_timestamps_and_keeps_text() {
        let body = "1\n00:00:01,000 --> 00:00:02,500\n<i>Hello</i>\n\n2\n00:00:04,000 --> 00:00:05,000\nWorld";
        assert_eq!(
            retime(body, 1_500).unwrap(),
            "1\n00:00:02,500 --> 00:00:04,000\n<i>Hello</i>\n\n2\n00:00:05,500 --> 00:00:06,500\nWorld"
        );
    }

    #[test]
    fn web_vtt_keeps_cue_settings_and_adds_hours_only_when_needed() {
        let body = "WEBVTT\n\n59:58.000 --> 59:59.500 align:start line:10%\nLate line";
        assert_eq!(
            retime(body, 3_000).unwrap(),
            "WEBVTT\n\n01:00:01.000 --> 01:00:02.500 align:start line:10%\nLate line"
        );
    }

    #[test]
    fn ass_rewrites_only_start_and_end_fields() {
        let body = "[Script Info]\nTitle: Test\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,20\n\n\
            [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\an8}Top, with comma\n\
            Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,note";
        assert_eq!(
            retime(body, 250).unwrap(),
            body.replace("Dialogue: 0,0:00:01.00,0:00:02.50,", "Dialogue: 0,0:00:01.25,0:00:02.75,")
        );
    }

    #[test]
    fn ass_with_embedded_fonts_before_events_is_retimed_as_ass() {
        let fonts: Vec<String> = (0..2_000).map(|i| format!("M9TAT\"\"(\"\"0@*\"<@*\"9{i}")).collect();
        let body = format!(
            "[Script Info]\nTitle: Test\n\n[Fonts]\nfontname: a.ttf\n{}\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,Line",
            fonts.join("\n")
        );
        assert_eq!(
            retime(&body, 250).unwrap(),
            body.replace("0:00:01.00,0:00:02.50", "0:00:01.25,0:00:02.75")
        );
    }

    #[test]
    fn cr_and_crlf_headers() {
        assert!(Parser::has_ass_events_header(
            "[Script Info]\r\nScriptType: v4.00+\r\n\r\n[Events]\r\nFormat: Start, End, Text\r\n"
        ));
        let cr = "[Fonts]\rfontname: a.ttf\rAB[CD\r  [Events]\rFormat: Start, End, Text\r";
        assert_eq!(
            Parser::find_next_ass_section_after_bulk(cr, cr.find('\r').unwrap() + 1),
            cr.find("  [Events]").unwrap()
        );
        let crlf = "[Fonts]\r\nfontname: a.ttf\r\nAB[CD\r\n  [Events]\r\nFormat: Start, End, Text\r\n";
        assert_eq!(
            Parser::find_next_ass_section_after_bulk(crlf, crlf.find('\n').unwrap() + 1),
            crlf.find("  [Events]").unwrap()
        );
    }

    #[test]
    fn formats_without_rewritable_timing_return_none() {
        let ttml = r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><p begin="1s" end="2s">x</p></body></tt>"#;
        assert_eq!(retime(ttml, 1_000), None);
        assert_eq!(retime("no timing here", 1_000), None);
        let colliding = "[Events]\nFormat: Layer, Name, Start, Text\nDialogue: 0,Actor,0:00:01.00,Hello";
        assert_eq!(retime(colliding, 1_000), None);
    }

    #[test]
    fn retimed_cue_running_into_the_next_is_cut() {
        struct Stretch;
        impl SubtitleTimeMapping for Stretch {
            fn map_start_ms(&self, ms: i64) -> i64 {
                if ms == 2_000 { 2_400 } else { ms }
            }
            fn map_end_ms(&self, ms: i64) -> i64 {
                if ms == 2_000 { 2_600 } else { 3_400 }
            }
        }
        let body = "1\n00:00:01,000 --> 00:00:02,000\nFirst\n\n2\n00:00:02,000 --> 00:00:03,000\nSecond";
        let out = AutoSyncSubtitleTextRetimer::retime(body, &Stretch).unwrap();
        assert!(out.contains("00:00:01,000 --> 00:00:02,400"));
        assert!(out.contains("00:00:02,400 --> 00:00:03,400"));
    }

    #[test]
    fn plain_cue_parsing() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\n<i>Hi</i>  there &amp; you\n2\n00:00:03,000 --> 00:00:04,000\n- Yes";
        let cues = Parser::parse(srt, None, None).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "Hi there & you");
        assert_eq!(cues[1].start_time_ms, 3_000);
        let ttml = r#"<tt frameRate="25"><p begin="00:00:01:05" end="2.5s">a<br/>b</p></tt>"#;
        let cues = Parser::parse(ttml, None, None).unwrap();
        assert_eq!((cues[0].start_time_ms, cues[0].end_time_ms, cues[0].text.as_str()), (1_200, 2_500, "a\nb"));
        let _unused: Option<AutoSyncRetimedCue> = None;
    }

    #[test]
    fn times_without_a_nearby_cue_use_the_whole_film_transform() {
        let timeline = AutoSyncTimelineRetimeResult {
            cues: vec![AutoSyncRetimedCue {
                original_start_time_ms: 1_000,
                original_end_time_ms: 2_000,
                start_time_ms: 1_000,
                end_time_ms: 2_000,
            }],
            groups: Vec::new(),
            target_coverage: 1.0,
            reference_coverage: 1.0,
            skipped_target_cues: 0,
            skipped_reference_cues: 0,
            longest_target_skip_run: 0,
            average_group_cost: 0.0,
            one_to_one_groups: 1,
            one_to_two_groups: 0,
            two_to_one_groups: 0,
            one_to_three_groups: 0,
            three_to_one_groups: 0,
            two_to_two_groups: 0,
            confident: true,
            alignment_source: "provided".to_string(),
            alignment_scale: 1.001,
            alignment_intercept_ms: -400.0,
            activity_score: 0.0,
            activity_margin: 0.0,
            coverage_segments_passed: 0,
            simple_group_ratio: 0.0,
            localized_mismatch_ignored: false,
            median_group_residual_ms: 0.0,
            reject_reason: None,
        };
        let body = "1\n00:10:00,000 --> 00:10:01,000\nOnly cue the matcher dropped";
        assert_eq!(
            AutoSyncSubtitleTextRetimer::retime_timeline(body, &timeline).unwrap(),
            "1\n00:10:00,200 --> 00:10:01,201\nOnly cue the matcher dropped"
        );
    }

    #[test]
    fn indented_events_after_embedded_fonts_parse_and_retime() {
        let ass = "[Script Info]\nScriptType: v4.00+\n[Fonts]\nfontname: embedded.ttf\n!!%[not-a-header]abcdef1234567890\n  [Events]\n\
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:05.00,0:00:07.50,Default,,0,0,0,,Hello world\n\
            Dialogue: 0,0:00:10.00,0:00:12.00,Default,,0,0,0,,Second line\n";
        let starts = |text: &str| -> Vec<i64> {
            Parser::parse(text, None, None).unwrap().iter().map(|c| c.start_time_ms).collect()
        };
        assert_eq!(starts(ass), [5_000, 10_000]);
        let retimed = retime(ass, 1_500).unwrap();
        assert!(retimed.contains("fontname: embedded.ttf"));
        assert_eq!(starts(&retimed), [6_500, 11_500]);
    }

    #[test]
    fn legacy_matroska_ass_codec_ids_are_ass() {
        use crate::subsync_load::EmbeddedSubtitleTimelineLoader as Loader;
        for id in ["S_TEXT/ASS", "S_TEXT/SSA", "S_ASS", "S_SSA", "s_ass"] {
            assert!(Loader::is_matroska_ass_codec(Some(id)), "{id}");
        }
        assert!(!Loader::is_matroska_ass_codec(Some("S_TEXT/UTF8")));
        assert!(!Loader::is_matroska_ass_codec(None));
    }
}
