//! Port of `features/player/PlayerChapters.kt`.

use std::collections::HashSet;

/// A chapter of the playing file, as its container lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerChapter {
    pub start_ms: i64,
    pub title: Option<String>,
}

/// Kotlin `PlayerChapters.normalize`: sorted, one per start time, and only when there are at least two
/// (a lone chapter, often a single "Chapter 1" at 0, has nothing to skip to).
pub fn normalize_chapters(chapters: &[PlayerChapter]) -> Vec<PlayerChapter> {
    let mut sorted: Vec<PlayerChapter> = chapters.iter().filter(|it| it.start_ms >= 0).cloned().collect();
    sorted.sort_by_key(|it| it.start_ms);
    let mut seen = HashSet::new();
    sorted.retain(|it| seen.insert(it.start_ms));
    if sorted.len() < 2 {
        Vec::new()
    } else {
        sorted
    }
}

#[cfg(test)]
mod tests {
    //! PlayerChaptersTest.kt
    use super::*;

    fn chapter(start_ms: i64, title: &str) -> PlayerChapter {
        PlayerChapter { start_ms, title: Some(title.to_string()) }
    }

    #[test]
    fn a_lone_chapter_is_no_chapters() {
        assert!(normalize_chapters(&[chapter(0, "Chapter 1")]).is_empty());
    }

    #[test]
    fn normalizing_sorts_and_drops_repeated_starts() {
        let normalized = normalize_chapters(&[chapter(600_000, "C"), chapter(0, "A"), chapter(0, "dup"), chapter(90_000, "B")]);
        let starts: Vec<i64> = normalized.iter().map(|it| it.start_ms).collect();
        assert_eq!(starts, vec![0, 90_000, 600_000]);
        assert_eq!(normalized[0].title.as_deref(), Some("A"));
    }
}
