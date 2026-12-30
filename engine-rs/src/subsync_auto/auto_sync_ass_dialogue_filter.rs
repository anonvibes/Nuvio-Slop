//! Kotlin `AutoSyncAssDialogueFilter.kt` (stateless).

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;

use crate::player_settings::SubtitleSyncCue;

pub struct AutoSyncAssDialogueFilter;

const MIN_DIALOGUE_EVENTS: usize = 20;
const TYPESET_STYLE_RATIO: f64 = 0.5;
const MIN_DIALOGUE_DURATION_MS: i64 = 300;
const MAX_DIALOGUE_DURATION_MS: i64 = 12_000;
const BURST_WINDOW_MS: i64 = 1_000;
const BURST_MIN_STARTS: usize = 5;

fn non_dialogue_name() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(concat!(
            r"(?:^|[^a-z])(?:signs?|songs?|lyrics?|karaoke|kara|kfx|fx|op|ed|opening|ending|insert|",
            r"romaji|kanji|title|eyecatch|preview|next|logo|credits?|staff|notes?|tl ?note|",
            r"typeset|ts|ruby|furigana|screen|text)(?:$|[^a-z])"
        ))
        .expect("static regex")
    })
}

fn dialogue_name() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(concat!(
            r"(?:^|[^a-z])(?:default|main|dialog|dialogue|dial|italics?|flashback|thoughts?|",
            r"internal|narrat[0-9A-Za-z_]*|overlap|top|alt|sub|subs|subtitles?)(?:$|[^a-z])"
        ))
        .expect("static regex")
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub name: String,
    pub alignment: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub start_time_ms: i64,
    pub end_time_ms: i64,
    pub style: String,
    pub name: String,
    pub effect: String,
    pub raw_text: String,
}

impl AutoSyncAssDialogueFilter {
    /// The dialogue events among `events`; falls back to every event when too few would be left.
    pub fn dialogue_events(events: &[Event], styles: &[Style]) -> Vec<Event> {
        if events.len() < MIN_DIALOGUE_EVENTS {
            return events.to_vec();
        }
        // Kotlin associateBy: last wins.
        let mut styles_by_name: HashMap<String, &Style> = HashMap::new();
        for s in styles {
            styles_by_name.insert(s.name.to_lowercase(), s);
        }

        let mut style_names: Vec<String> = Vec::with_capacity(events.len());
        let mut is_typeset = vec![false; events.len()];
        let mut style_totals: HashMap<String, i32> = HashMap::new();
        let mut style_typeset_counts: HashMap<String, i32> = HashMap::new();

        for (i, ev) in events.iter().enumerate() {
            let lowered = ev.style.to_lowercase();
            let ts = Self::has_typeset_tag(&ev.raw_text);
            is_typeset[i] = ts;
            *style_totals.entry(lowered.clone()).or_insert(0) += 1;
            if ts {
                *style_typeset_counts.entry(lowered.clone()).or_insert(0) += 1;
            }
            style_names.push(lowered);
        }

        let mut dialogue_styles: HashSet<String> = HashSet::new();
        for (style_name, total) in &style_totals {
            let typeset_count = style_typeset_counts.get(style_name).copied().unwrap_or(0);
            if is_dialogue_style_counts(style_name, styles_by_name.get(style_name).copied(), *total, typeset_count) {
                dialogue_styles.insert(style_name.clone());
            }
        }

        let mut dialogue = Vec::with_capacity(events.len());
        for (i, ev) in events.iter().enumerate() {
            if dialogue_styles.contains(&style_names[i]) && !is_typeset[i] && is_dialogue_event_without_typeset(ev) {
                dialogue.push(ev.clone());
            }
        }
        if dialogue.len() < MIN_DIALOGUE_EVENTS {
            events.to_vec()
        } else {
            dialogue
        }
    }

    /// The likely dialogue of an embedded ASS/SSA track known only by its timing.
    pub fn indexed_dialogue_cues(cues: &[SubtitleSyncCue], estimated_end_starts_ms: &HashSet<i64>) -> Vec<SubtitleSyncCue> {
        if cues.len() < MIN_DIALOGUE_EVENTS {
            return cues.to_vec();
        }
        let mut sorted = cues.to_vec();
        sorted.sort_by_key(|c| c.start_time_ms); // stable, like Kotlin sortedBy
        let n = sorted.len();
        let mut dialogue = Vec::with_capacity(n);
        let mut left = 0usize;
        let mut right = 0usize;
        for index in 0..n {
            let cue = &sorted[index];
            let center = cue.start_time_ms;
            while left < index && center - sorted[left].start_time_ms > BURST_WINDOW_MS {
                left += 1;
            }
            while right + 1 < n && sorted[right + 1].start_time_ms - center <= BURST_WINDOW_MS {
                right += 1;
            }
            let duration_ms = cue.end_time_ms - center;
            let explicit = !estimated_end_starts_ms.contains(&center);
            if explicit && !(MIN_DIALOGUE_DURATION_MS..=MAX_DIALOGUE_DURATION_MS).contains(&duration_ms) {
                continue;
            }
            // right may be < left when nothing advanced yet (Kotlin same arithmetic, Int).
            let window = right as i64 - left as i64 + 1;
            if window < BURST_MIN_STARTS as i64 {
                dialogue.push(cue.clone());
            }
        }
        if dialogue.len() < MIN_DIALOGUE_EVENTS {
            cues.to_vec()
        } else {
            dialogue
        }
    }

    /// Exact zero-regex match inside ASS `{...}` override blocks for
    /// `\\(?:pos|move|org|i?clip)\s*\(|\\t\s*\(|\\p[1-9]|\\[kK][fo]?\d|\\fr[xyz]?-?\d|\\fa[xy]`.
    pub fn has_typeset_tag(raw_text: &str) -> bool {
        let text: Vec<char> = raw_text.chars().collect();
        let len = text.len();
        let index_of = |c: char, from: usize| -> Option<usize> {
            if from >= len {
                return None;
            }
            text[from..].iter().position(|&x| x == c).map(|p| p + from)
        };
        let mut block_start = index_of('{', 0);
        while let Some(bs) = block_start {
            if bs + 2 >= len {
                break;
            }
            let block_end = index_of('}', bs + 1);
            let limit = block_end.unwrap_or(len);
            let mut i_opt = index_of('\\', bs + 1);
            while let Some(i) = i_opt {
                if !(i > bs && i + 1 < limit) {
                    break;
                }
                let c1 = text[i + 1];
                let matched = match c1 {
                    'p' | 'P' => {
                        (c1 == 'p' && i + 2 < limit && ('1'..='9').contains(&text[i + 2]))
                            || matches_tag_with_paren(&text, i + 1, limit, "pos")
                    }
                    'm' | 'M' => matches_tag_with_paren(&text, i + 1, limit, "move"),
                    'o' | 'O' => matches_tag_with_paren(&text, i + 1, limit, "org"),
                    'c' | 'C' => matches_tag_with_paren(&text, i + 1, limit, "clip"),
                    'i' | 'I' => matches_tag_with_paren(&text, i + 1, limit, "iclip"),
                    't' | 'T' => has_optional_spaces_then_open_paren(&text, i + 2, limit),
                    'k' | 'K' => {
                        let mut k = i + 2;
                        if k < limit {
                            let l = lower(text[k]);
                            if l == 'f' || l == 'o' {
                                k += 1;
                            }
                        }
                        k < limit && text[k].is_ascii_digit()
                    }
                    'f' | 'F' => {
                        i + 2 < limit
                            && match lower(text[i + 2]) {
                                'r' => {
                                    let mut k = i + 3;
                                    if k < limit && "xyz".contains(lower(text[k])) {
                                        k += 1;
                                    }
                                    if k < limit && text[k] == '-' {
                                        k += 1;
                                    }
                                    k < limit && text[k].is_ascii_digit()
                                }
                                'a' => i + 3 < limit && "xy".contains(lower(text[i + 3])),
                                _ => false,
                            }
                    }
                    _ => false,
                };
                if matched {
                    return true;
                }
                i_opt = index_of('\\', i + 1);
            }
            match block_end {
                None => break,
                Some(be) => block_start = index_of('{', be + 1),
            }
        }
        false
    }
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn is_dialogue_style_counts(name: &str, style: Option<&Style>, total_events: i32, typeset_events: i32) -> bool {
    let named_dialogue = dialogue_name().is_match(name);
    if !named_dialogue && non_dialogue_name().is_match(name) {
        return false;
    }
    // Numpad alignment: 4-6 is the middle row, where dialogue is not placed.
    if !named_dialogue && matches!(style.and_then(|s| s.alignment), Some(4..=6)) {
        return false;
    }
    (typeset_events as f64) < total_events as f64 * TYPESET_STYLE_RATIO
}

fn is_dialogue_event_without_typeset(event: &Event) -> bool {
    if !event.effect.trim().is_empty() {
        return false;
    }
    if !event.name.is_empty() {
        let actor = event.name.to_lowercase();
        if !dialogue_name().is_match(&actor) && non_dialogue_name().is_match(&actor) {
            return false;
        }
    }
    true
}

fn matches_tag_with_paren(text: &[char], start: usize, limit: usize, tag: &str) -> bool {
    let tag: Vec<char> = tag.chars().collect();
    let after = start + tag.len();
    after < limit
        && after <= text.len()
        && text[start..after].iter().zip(tag.iter()).all(|(a, b)| lower(*a) == lower(*b))
        && has_optional_spaces_then_open_paren(text, after, limit)
}

fn has_optional_spaces_then_open_paren(text: &[char], start: usize, len: usize) -> bool {
    let mut k = start;
    while k < len && text[k].is_whitespace() {
        k += 1;
    }
    k < len && text[k] == '('
}

#[cfg(test)]
mod tests {
    //! Ported from `AutoSyncAssDialogueFilterTest.kt` (the parser-level cases live with the parser
    //! in subsync_load) and the typeset half of `AutoSyncReliabilityAndEdgeCasesTest
    //! .assTypesetTagScannerAndSwappedColumnTextRetimerAreExact`.
    use super::*;

    fn cue(start: i64, end: i64) -> SubtitleSyncCue {
        SubtitleSyncCue { start_time_ms: start, end_time_ms: end, text: String::new() }
    }

    #[test]
    fn indexed_timing_drops_karaoke_bursts_and_long_signs() {
        let dialogue: Vec<_> = (0..40).map(|i| { let s = 100_000 + i * 3_000; cue(s, s + 2_000) }).collect();
        let karaoke: Vec<_> = (0..60).map(|i| { let s = 10_000 + i * 150; cue(s, s + 600) }).collect();
        let effects: Vec<_> = (0..10).map(|i| { let s = 50_000 + i * 2_000; cue(s, s + 80) }).collect();
        let title = cue(90_000, 110_000);
        let mut all = dialogue.clone();
        all.extend(karaoke);
        all.extend(effects);
        all.push(title);
        let filtered = AutoSyncAssDialogueFilter::indexed_dialogue_cues(&all, &HashSet::new());
        assert_eq!(dialogue, filtered);
    }

    #[test]
    fn indexed_timing_ignores_estimated_durations() {
        let cues: Vec<_> = (0..30).map(|i| { let s = 100_000 + i * 3_000; cue(s, s + 100) }).collect();
        let estimated: HashSet<i64> = cues.iter().map(|c| c.start_time_ms).collect();
        assert_eq!(cues, AutoSyncAssDialogueFilter::indexed_dialogue_cues(&cues, &estimated));
    }

    #[test]
    fn ass_typeset_tag_scanner_is_exact() {
        let should_match = [
            "{\\pos(10,20)}Sign", "{\\pos (10,20)}Sign", "{\\move(0,0,10,10)}Anim",
            "{\\org(100,100)}Rot", "{\\clip(0,0,10,10)}Clip", "{\\iclip(0,0,10,10)}IClip",
            "{\\t(0,100,\\alpha&HFF&)}Fade", "{\\p1}m 0 0 l 10 10", "{\\k40}ka",
            "{\\kf25}ra", "{\\Ko10}o", "{\\frz-15}tilted", "{\\fr10}rot", "{\\fax0.5}shear", "{\\fay-0.2}shear",
        ];
        let should_not_match = [
            "Plain dialogue line", "{\\i1}Italic{\\i0}", "{\\b1\\an8}Top bold",
            "{\\fad(200,200)}Soft fade", "{\\p0}Reset drawing", "{\\fnArial\\fs40}Styled", "Line with \\N and \\h",
        ];
        for s in should_match {
            assert!(AutoSyncAssDialogueFilter::has_typeset_tag(s), "Expected match: {s}");
        }
        for s in should_not_match {
            assert!(!AutoSyncAssDialogueFilter::has_typeset_tag(s), "Expected NO match: {s}");
        }
    }

    fn event(start: i64, style: &str, text: &str, effect: &str) -> Event {
        Event { start_time_ms: start, end_time_ms: start + 2_000, style: style.into(), name: String::new(), effect: effect.into(), raw_text: text.into() }
    }

    /// Event-level version of `parserKeepsOnlyTheDialogueOfAFansubFile` (same events, no parser).
    #[test]
    fn keeps_only_the_dialogue_of_a_fansub_file() {
        let styles = vec![
            Style { name: "Default".into(), alignment: Some(2) },
            Style { name: "Default - Italics".into(), alignment: Some(2) },
            Style { name: "OP Romaji".into(), alignment: Some(8) },
            Style { name: "Signs".into(), alignment: Some(5) },
            Style { name: "Caption".into(), alignment: Some(2) },
        ];
        let mut events = Vec::new();
        for i in 0..40 { events.push(event(5_000 + i * 400, "OP Romaji", &format!("{{\\k40}}la{i}"), "")); }
        for i in 0..30 {
            let style = if i % 5 == 0 { "Default - Italics" } else { "Default" };
            events.push(event(120_000 + i * 4_000, style, &format!("Line {{\\i1}}number{{\\i0}} {i}"), ""));
        }
        for i in 0..10 {
            let s = 121_000 + i * 9_000;
            events.push(event(s, "Signs", "{\\an5}Shop", ""));
            events.push(event(s + 500, "Default", "{\\pos(320,40)}Station", ""));
        }
        for i in 0..6 { events.push(event(200_000 + i * 1_000, "Caption", "{\\move(0,0,10,10)}Note", "")); }
        events.push(event(300_000, "Default", "Scrolling", "Scroll up;0;100;20"));
        events.push(event(310_000, "Default", "{\\p1}m 0 0 l 100 0 100 100 0 100{\\p0}", ""));
        let kept = AutoSyncAssDialogueFilter::dialogue_events(&events, &styles);
        assert_eq!(30, kept.len());
        assert!(kept.iter().all(|e| e.raw_text.starts_with("Line ")));
    }

    #[test]
    fn too_little_dialogue_keeps_every_event() {
        let events: Vec<_> = (0..25).map(|i| event(10_000 + i * 3_000, "Sign", &format!("{{\\pos(10,10)}}Text {i}"), "")).collect();
        assert_eq!(25, AutoSyncAssDialogueFilter::dialogue_events(&events, &[]).len());
    }
}
