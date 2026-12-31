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

#[cfg(test)]
mod tests {
    //! ChapterSkipIntervalsTest.kt and MergeSkipIntervalsTest.kt
    use super::*;
    use crate::player_runtime::player_chapters::normalize_chapters;

    const DURATION_MS: i64 = 24 * 60_000;

    fn chapters(entries: &[(i64, &str)]) -> Vec<PlayerChapter> {
        let list: Vec<PlayerChapter> = entries
            .iter()
            .map(|(start_ms, title)| PlayerChapter { start_ms: *start_ms, title: Some(title.to_string()) })
            .collect();
        normalize_chapters(&list)
    }

    fn intervals(entries: &[(i64, &str)], duration_ms: i64) -> Vec<SkipInterval> {
        from_chapters(&chapters(entries), duration_ms)
    }

    fn of_type<'a>(list: &'a [SkipInterval], r#type: &str) -> Vec<&'a SkipInterval> {
        list.iter().filter(|it| it.r#type == r#type).collect()
    }

    #[test]
    fn op_chapter_produces_intro_interval() {
        let found = intervals(&[(0, "Prologue"), (90_000, "OP"), (180_000, "Episode"), (1_320_000, "ED")], DURATION_MS);
        let opening = of_type(&found, "intro")[0];
        assert_eq!((opening.start_time, opening.end_time), (90.0, 180.0));
        assert_eq!(opening.provider, "chapters");
    }

    #[test]
    fn named_chapters_map_to_their_segment() {
        let opening = intervals(&[(0, "Cold Open"), (120_000, "Opening"), (210_000, "Part A")], DURATION_MS);
        assert_eq!(of_type(&opening, "intro")[0].start_time, 120.0);
        let ending = intervals(&[(0, "Episode"), (1_300_000, "ED"), (1_390_000, "Preview")], DURATION_MS);
        assert_eq!(of_type(&ending, "outro")[0].start_time, 1_300.0);
        let recap = intervals(&[(0, "Previously on..."), (60_000, "OP"), (150_000, "Episode")], DURATION_MS);
        assert_eq!(of_type(&recap, "recap")[0].start_time, 0.0);
    }

    #[test]
    fn intro_is_the_opening_only_without_an_op() {
        let alone = intervals(&[(0, "Intro"), (90_000, "Episode"), (1_320_000, "Credits")], DURATION_MS);
        assert_eq!(of_type(&alone, "intro")[0].start_time, 0.0);
        let both = intervals(&[(0, "Intro"), (60_000, "OP"), (150_000, "Episode"), (1_320_000, "ED")], DURATION_MS);
        let intros = of_type(&both, "intro");
        assert_eq!(intros.len(), 1);
        assert_eq!(intros[0].start_time, 60.0);
    }

    #[test]
    fn unknown_or_too_few_chapters_give_nothing() {
        assert!(intervals(&[(0, "Chapter 1"), (300_000, "Chapter 2"), (600_000, "Chapter 3")], DURATION_MS).is_empty());
        let lone = [PlayerChapter { start_ms: 0, title: Some("OP".to_string()) }];
        assert!(from_chapters(&lone, DURATION_MS).is_empty());
    }

    #[test]
    fn matching_ignores_case() {
        let found = intervals(&[(0, "RECAP"), (60_000, "opening"), (150_000, "episode"), (1_300_000, "Ending Credits")], DURATION_MS);
        assert_eq!(found.len(), 3);
    }

    #[test]
    fn very_short_and_very_long_chapters_are_dropped() {
        let short = intervals(&[(0, "Episode"), (1_300_000, "OP"), (1_302_000, "Part B")], DURATION_MS);
        assert!(of_type(&short, "intro").is_empty());
        let long = intervals(&[(0, "OP"), (300_000, "Episode")], DURATION_MS);
        assert!(of_type(&long, "intro").is_empty());
    }

    #[test]
    fn post_credits_scene_is_a_target_not_a_segment() {
        let found = intervals(&[(0, "Movie"), (5_520_000, "Credits"), (5_700_000, "Post-Credits Scene")], 6_000_000);
        assert!(found.iter().filter(|it| it.start_time == 5_700.0).all(|it| it.r#type == "post-credits"));
        assert!(found.iter().any(|it| it.r#type == "post-credits" && it.start_time == 5_700.0));
        assert!(found.iter().any(|it| it.r#type == "outro" && it.start_time == 5_520.0 && it.end_time == 5_700.0));
    }

    #[test]
    fn mid_credits_scene_is_a_target_not_a_segment() {
        let found = intervals(
            &[(0, "Movie"), (5_400_000, "Credits"), (5_600_000, "Mid-Credits Scene"), (5_700_000, "More Credits")],
            6_000_000,
        );
        assert!(found.iter().filter(|it| it.start_time == 5_600.0).all(|it| it.r#type == "post-credits"));
        assert!(found.iter().any(|it| it.r#type == "post-credits" && it.start_time == 5_600.0));
        assert!(found.iter().any(|it| it.r#type == "outro" && it.start_time == 5_400.0 && it.end_time == 5_600.0));
    }

    #[test]
    fn scene_names_do_not_match() {
        let scenes = [(0, "The Opening"), (600_000, "The Journey"), (1_200_000, "The Ending"), (1_500_000, "Alternate Ending")];
        assert!(intervals(&scenes, 1_800_000).is_empty());
        assert!(intervals(&[(0, "Ed arrives"), (300_000, "The battle")], 600_000).is_empty());
        assert!(intervals(&[(0, "Introduction"), (300_000, "Chapter 2")], DURATION_MS).is_empty());
        assert!(intervals(&[(0, "Opening Night"), (90_000, "Ending Of The War"), (180_000, "Episode")], DURATION_MS).is_empty());
    }

    #[test]
    fn suffixed_labels_match() {
        for title in ["OP 2", "OP: Cruel Angel's Thesis"] {
            let found = intervals(&[(0, "Prologue"), (90_000, title), (180_000, "Episode")], DURATION_MS);
            assert!(!of_type(&found, "intro").is_empty(), "{title}");
        }
        let theme = intervals(&[(0, "Cold Open"), (90_000, "Opening Theme"), (180_000, "Episode")], DURATION_MS);
        assert!(!of_type(&theme, "intro").is_empty());
        let songs = intervals(
            &[
                (0, "Opening 4 - \"Bon Voyage!\" por Bon-Bon Blanco"),
                (111_000, "Parte A"),
                (619_000, "Parte B"),
                (1_315_000, "Ending 13 - \"Dream ship\" por Aiko Ikuta"),
                (1_386_000, "Adelanto"),
            ],
            DURATION_MS,
        );
        assert_eq!(of_type(&songs, "intro")[0].start_time, 0.0);
        assert_eq!(of_type(&songs, "outro")[0].start_time, 1_315.0);
    }

    #[test]
    fn the_last_chapter_ends_with_the_file() {
        let found = intervals(&[(0, "Episode"), (1_200_000, "ED")], DURATION_MS);
        assert_eq!(of_type(&found, "outro")[0].end_time, DURATION_MS as f64 / 1000.0);
    }

    #[test]
    fn only_named_credits_may_run_long() {
        let movie = intervals(&[(0, "Opening Titles"), (5_873_000, "End Credits")], 6_191_000);
        assert_eq!(of_type(&movie, "outro")[0].start_time, 5_873.0);
        let too_long = intervals(&[(0, "Movie"), (5_000_000, "End Credits")], 6_000_000);
        assert!(of_type(&too_long, "outro").is_empty());
        let ed = intervals(&[(0, "Episode"), (1_100_000, "ED")], DURATION_MS);
        assert!(of_type(&ed, "outro").is_empty());
    }

    fn interval(r#type: &str, start_time: f64, end_time: f64, provider: &str) -> SkipInterval {
        SkipInterval { start_time, end_time, r#type: r#type.to_string(), provider: provider.to_string() }
    }

    fn provider_of(list: &[SkipInterval], r#type: &str) -> String {
        of_type(list, r#type)[0].provider.clone()
    }

    #[test]
    fn chapters_win_per_category_and_the_api_fills_gaps() {
        let api = [interval("intro", 85.0, 175.0, "introdb"), interval("recap", 0.0, 60.0, "introdb")];
        let chapter = [interval("intro", 90.0, 180.0, "chapters")];
        let merged = merge_skip_intervals(&api, &chapter, false);
        assert_eq!(merged.len(), 2);
        assert_eq!(provider_of(&merged, "intro"), "chapters");
        assert_eq!(provider_of(&merged, "recap"), "introdb");

        let chapter = [interval("intro", 90.0, 180.0, "chapters"), interval("outro", 1300.0, 1400.0, "chapters")];
        let merged = merge_skip_intervals(&api[..1], &chapter, false);
        assert_eq!(merged.len(), 2);
        assert_eq!(provider_of(&merged, "intro"), "chapters");
        assert_eq!(provider_of(&merged, "outro"), "chapters");
    }

    #[test]
    fn an_empty_side_returns_the_other() {
        let api = vec![interval("intro", 85.0, 175.0, "introdb")];
        let chapter = vec![interval("intro", 90.0, 180.0, "chapters")];
        assert_eq!(merge_skip_intervals(&api, &[], false), api);
        assert_eq!(merge_skip_intervals(&[], &chapter, false), chapter);
        assert!(merge_skip_intervals(&[], &[], false).is_empty());
    }

    #[test]
    fn uncategorized_api_intervals_are_kept() {
        let api = [interval("intro", 85.0, 175.0, "introdb"), interval("post-credits", 1350.0, 1400.0, "introdb")];
        let chapter = [interval("intro", 90.0, 180.0, "chapters")];
        let merged = merge_skip_intervals(&api, &chapter, false);
        assert_eq!(merged.len(), 2);
        assert_eq!(provider_of(&merged, "post-credits"), "introdb");
    }

    #[test]
    fn movies_prefer_api_data_and_fall_back_to_chapters() {
        let api = vec![
            interval("movie-credits", 5400.0, 5700.0, "introdb"),
            interval("post-credits", 5700.0, 5800.0, "introdb"),
        ];
        let chapter = vec![interval("outro", 5400.0, 6000.0, "chapters")];
        assert_eq!(merge_skip_intervals(&api, &chapter, true), api);
        assert_eq!(merge_skip_intervals(&[], &chapter, true), chapter);
    }

    #[test]
    fn all_categories_merge() {
        let api = [
            interval("intro", 85.0, 175.0, "introdb"),
            interval("recap", 0.0, 60.0, "introdb"),
            interval("outro", 1280.0, 1380.0, "introdb"),
            interval("post-credits", 1380.0, 1440.0, "introdb"),
        ];
        let chapter = [
            interval("recap", 0.0, 55.0, "chapters"),
            interval("intro", 90.0, 180.0, "chapters"),
            interval("outro", 1300.0, 1400.0, "chapters"),
        ];
        let merged = merge_skip_intervals(&api, &chapter, false);
        assert_eq!(merged.len(), 4);
        for r#type in ["recap", "intro", "outro"] {
            assert_eq!(provider_of(&merged, r#type), "chapters");
        }
        assert_eq!(provider_of(&merged, "post-credits"), "introdb");
    }
}
