//! Kotlin `AutoSyncSdhCueFilter.kt` (stateless).

use crate::player_settings::SubtitleSyncCue;

pub struct AutoSyncSdhCueFilter;

const MIN_DIALOGUE_CUES: usize = 20;
const MIN_SDH_CUES_TO_FILTER: usize = 10;
const MIN_SDH_RATIO_TO_FILTER: f64 = 0.05;

impl AutoSyncSdhCueFilter {
    /// Only dialogue cues when enough pure SDH cues exist and enough dialogue remains; else `cues`.
    pub fn dialogue_cues(cues: &[SubtitleSyncCue]) -> Vec<SubtitleSyncCue> {
        let total = cues.len();
        if total < MIN_DIALOGUE_CUES + MIN_SDH_CUES_TO_FILTER {
            return cues.to_vec();
        }
        let mut sdh_count = 0usize;
        let mut is_sdh = vec![false; total];
        for i in 0..total {
            if Self::is_pure_sdh_cue_text(&cues[i].text) {
                is_sdh[i] = true;
                sdh_count += 1;
            }
        }
        let remaining = total - sdh_count;
        if sdh_count < MIN_SDH_CUES_TO_FILTER
            || remaining < MIN_DIALOGUE_CUES
            || (sdh_count as f64) / (total as f64) < MIN_SDH_RATIO_TO_FILTER
        {
            return cues.to_vec();
        }
        cues.iter().zip(is_sdh.iter()).filter(|(_, s)| !**s).map(|(c, _)| c.clone()).collect()
    }

    /// True only when every non-blank line of `text` is purely a sound/music description.
    pub fn is_pure_sdh_cue_text(text: &str) -> bool {
        let text: Vec<char> = text.chars().collect();
        let len = text.len();
        if len == 0 {
            return false;
        }
        let mut line_start = 0usize;
        let mut non_blank_lines = 0;
        while line_start <= len {
            let line_end = text[line_start..].iter().position(|&c| c == '\n').map(|p| p + line_start).unwrap_or(len);
            let s = trim_start_index(&text, line_start, line_end);
            let e = trim_end_index(&text, s, line_end);
            if s < e {
                non_blank_lines += 1;
                if !is_pure_sdh_line(&text, s, e) {
                    return false;
                }
            }
            if line_end >= len {
                break;
            }
            line_start = line_end + 1;
        }
        non_blank_lines > 0
    }
}

/// Kotlin `AutoSyncSubtitleCueParser.trimStartIndex` (on chars).
fn trim_start_index(text: &[char], start: usize, end: usize) -> usize {
    let mut i = start;
    while i < end && text[i].is_whitespace() {
        i += 1;
    }
    i
}

/// Kotlin `AutoSyncSubtitleCueParser.trimEndIndex` (on chars).
fn trim_end_index(text: &[char], start: usize, end: usize) -> usize {
    let mut i = end;
    while i > start && text[i - 1].is_whitespace() {
        i -= 1;
    }
    i
}

fn is_pure_sdh_line(text: &[char], raw_start: usize, raw_end: usize) -> bool {
    let mut s = raw_start;
    let e = raw_end;
    if s < e && (text[s] == '-' || text[s] == '\u{2013}' || text[s] == '\u{2014}') {
        s = trim_start_index(text, s + 1, e);
    }
    if s >= e {
        return false;
    }
    let mut has_music = false;
    let mut has_letter_or_digit = false;
    for &ch in &text[s..e] {
        if is_music_symbol(ch) {
            has_music = true;
        } else if ch.is_alphanumeric() {
            has_letter_or_digit = true;
        }
    }
    if (has_music && !has_letter_or_digit) || (e - s >= 2 && is_music_symbol(text[s]) && is_music_symbol(text[e - 1])) {
        return true;
    }
    let mut cursor = s;
    let mut found_group = false;
    while cursor < e {
        let ch = text[cursor];
        if ch == '[' || ch == '(' {
            let close_char = if ch == '[' { ']' } else { ')' };
            let mut depth = 1;
            let mut j = cursor + 1;
            while j < e && depth > 0 {
                let c = text[j];
                j += 1;
                if c == ch {
                    depth += 1;
                } else if c == close_char {
                    depth -= 1;
                }
            }
            if depth != 0 {
                return false;
            }
            found_group = true;
            cursor = j;
        } else if ch.is_whitespace() || ",.:;-".contains(ch) || is_music_symbol(ch) {
            cursor += 1;
        } else {
            return false;
        }
    }
    found_group
}

fn is_music_symbol(ch: char) -> bool {
    ('\u{2669}'..='\u{266C}').contains(&ch)
}
