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
        let dialogue: Vec<SubtitleSyncCue> = cues.iter().filter(|c| !Self::is_pure_sdh_cue_text(&c.text)).cloned().collect();
        let sdh_count = total - dialogue.len();
        let remaining = dialogue.len();
        if sdh_count < MIN_SDH_CUES_TO_FILTER
            || remaining < MIN_DIALOGUE_CUES
            || (sdh_count as f64) / (total as f64) < MIN_SDH_RATIO_TO_FILTER
        {
            return cues.to_vec();
        }
        dialogue
    }

    /// True only when every non-blank line of `text` is purely a sound/music description.
    pub fn is_pure_sdh_cue_text(text: &str) -> bool {
        let mut lines = text.split('\n').map(str::trim).filter(|line| !line.is_empty()).peekable();
        lines.peek().is_some() && lines.all(is_pure_sdh_line)
    }
}

fn is_pure_sdh_line(line: &str) -> bool {
    let line = line.strip_prefix(['-', '\u{2013}', '\u{2014}']).map_or(line, str::trim_start);
    let text: Vec<char> = line.chars().collect();
    let (s, e) = (0, text.len());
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
