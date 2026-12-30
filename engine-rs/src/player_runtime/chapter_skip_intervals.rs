//! Port of `features/player/ChapterSkipIntervals.kt`.
//!
//! Derive skip intervals from container chapters (MKV/Matroska). Chapter titles are matched
//! case-insensitively; only titles that are essentially the segment label itself (with an optional
//! number suffix) match, to avoid false positives on scene-named chapters like "The Opening".
//! "Intro" is promoted to opening only when no dedicated OP/Opening chapter exists.

use std::collections::HashSet;

use once_cell::sync::Lazy;
use regex::Regex;

use super::player_chapters::PlayerChapter;
use super::skip::{segment_category, SkipInterval};

const PROVIDER: &str = "chapters";
const MIN_DURATION_SEC: f64 = 5.0;
const MAX_DURATION_SEC: f64 = 240.0; // 4 minutes max for OP/ED/recap
const MAX_CREDITS_DURATION_SEC: f64 = 900.0;

// Java's `\s` and `\d` are ASCII-only; spelled out so the Rust (Unicode) regex matches the same titles.
const WS: &str = r"[ \t\n\x0B\x0C\r]";
const DIGIT: &str = r"[0-9]";

fn song_suffix() -> String {
    format!("({WS}*[-:|(\"\u{2013}\u{2014}]{WS}*.*)?")
}

fn build(pattern: String) -> Regex {
    Regex::new(&format!("(?i){pattern}")).expect("chapter regex")
}

static OPENING_PATTERN: Lazy<Regex> =
    Lazy::new(|| build(format!("^{WS}*(op(ening)?)({WS}*(credits|theme))?{WS}*{DIGIT}*{}{WS}*$", song_suffix())));
static ENDING_PATTERN: Lazy<Regex> =
    Lazy::new(|| build(format!("^{WS}*(ed|ending)({WS}*(credits|theme))?{WS}*{DIGIT}*{}{WS}*$", song_suffix())));
static CREDITS_PATTERN: Lazy<Regex> = Lazy::new(|| build(format!("^{WS}*(end|closing)?{WS}*credits{WS}*$")));
static RECAP_PATTERN: Lazy<Regex> = Lazy::new(|| build(format!("^{WS}*(recap|previously({WS}+on.*)?){WS}*$")));
static INTRO_PATTERN: Lazy<Regex> = Lazy::new(|| build(format!("^{WS}*intro{WS}*$")));
static POST_CREDITS_PATTERN: Lazy<Regex> = Lazy::new(|| build(format!("(post|mid|after)({WS}|-)credits")));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChapterType {
    Opening,
    Ending,
    Credits,
    Recap,
    Intro,
    PostCredits,
}

impl ChapterType {
    fn skip_interval_type(&self) -> &'static str {
        match self {
            Self::Opening => "intro",
            Self::Ending => "outro",
            Self::Credits => "outro",
            Self::Recap => "recap",
            Self::Intro => "intro",
            Self::PostCredits => "post-credits",
        }
    }
}

fn classify_title(title: Option<&str>) -> Option<ChapterType> {
    let title = title.filter(|t| !t.trim().is_empty())?;
    if POST_CREDITS_PATTERN.is_match(title) {
        return Some(ChapterType::PostCredits);
    }
    if OPENING_PATTERN.is_match(title) {
        return Some(ChapterType::Opening);
    }
    if ENDING_PATTERN.is_match(title) {
        return Some(ChapterType::Ending);
    }
    if CREDITS_PATTERN.is_match(title) {
        return Some(ChapterType::Credits);
    }
    if RECAP_PATTERN.is_match(title) {
        return Some(ChapterType::Recap);
    }
    if INTRO_PATTERN.is_match(title) {
        return Some(ChapterType::Intro);
    }
    None
}

/// Kotlin `ChapterSkipIntervals.fromChapters`.
pub fn from_chapters(chapters: &[PlayerChapter], duration_ms: i64) -> Vec<SkipInterval> {
    if chapters.len() < 2 || duration_ms <= 0 {
        return Vec::new();
    }
    let classified: Vec<(&PlayerChapter, i64, Option<ChapterType>)> = chapters
        .iter()
        .enumerate()
        .map(|(index, chapter)| {
            let end_ms = if index + 1 < chapters.len() { chapters[index + 1].start_ms } else { duration_ms };
            (chapter, end_ms, classify_title(chapter.title.as_deref()))
        })
        .collect();

    let has_explicit_opening = classified.iter().any(|c| c.2 == Some(ChapterType::Opening));
    let resolved = classified.into_iter().map(|(chapter, end_ms, t)| {
        let t = if t == Some(ChapterType::Intro) {
            if has_explicit_opening {
                None
            } else {
                Some(ChapterType::Opening)
            }
        } else {
            t
        };
        (chapter, end_ms, t)
    });

    resolved
        .filter_map(|(chapter, end_ms, t)| {
            let t = t?;
            let start_sec = chapter.start_ms as f64 / 1000.0;
            let end_sec = end_ms as f64 / 1000.0;
            let duration = end_sec - start_sec;
            if duration < MIN_DURATION_SEC {
                return None;
            }
            let max_duration = if t == ChapterType::Credits { MAX_CREDITS_DURATION_SEC } else { MAX_DURATION_SEC };
            if t != ChapterType::PostCredits && duration > max_duration {
                return None;
            }
            Some(SkipInterval {
                start_time: start_sec,
                end_time: end_sec,
                r#type: t.skip_interval_type().to_string(),
                provider: PROVIDER.to_string(),
            })
        })
        .collect()
}

/// Kotlin `mergeSkipIntervals(apiIntervals, chapterIntervals, isMovie = false)`: per category chapters win and
/// API intervals fill gaps; uncategorized intervals are kept from both; for movies API data wins outright.
pub fn merge_skip_intervals(api_intervals: &[SkipInterval], chapter_intervals: &[SkipInterval], is_movie: bool) -> Vec<SkipInterval> {
    if chapter_intervals.is_empty() {
        return api_intervals.to_vec();
    }
    if api_intervals.is_empty() {
        return chapter_intervals.to_vec();
    }
    if is_movie {
        return api_intervals.to_vec();
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut chosen: Vec<SkipInterval> = Vec::new();
    for interval in chapter_intervals.iter().chain(api_intervals.iter()) {
        let Some(category) = segment_category(&interval.r#type) else { continue };
        if seen.insert(category) {
            chosen.push(interval.clone());
        }
    }
    let uncategorized = chapter_intervals.iter().chain(api_intervals.iter()).filter(|it| segment_category(&it.r#type).is_none()).cloned();
    chosen.extend(uncategorized);
    chosen
}
