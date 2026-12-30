//! Port of `features/player/ChapterSkipIntervals.kt`.

use super::player_chapters::PlayerChapter;
use super::skip::SkipInterval;

/// Kotlin `ChapterSkipIntervals.fromChapters`.
pub fn from_chapters(chapters: &[PlayerChapter], duration_ms: i64) -> Vec<SkipInterval> {
    let _ = (chapters, duration_ms);
    todo!()
}

pub fn merge_skip_intervals(api_intervals: &[SkipInterval], chapter_intervals: &[SkipInterval], is_movie: bool) -> Vec<SkipInterval> {
    let _ = (api_intervals, chapter_intervals, is_movie);
    todo!()
}
