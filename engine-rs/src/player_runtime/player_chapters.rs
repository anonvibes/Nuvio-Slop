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

/// Kotlin `PlayerChapters.indexAt`: index of the chapter playing at `position_ms`, or -1 before the first one starts.
pub fn chapter_index_at(chapters: &[PlayerChapter], position_ms: i64) -> i32 {
    chapters.iter().rposition(|it| it.start_ms <= position_ms).map(|i| i as i32).unwrap_or(-1)
}

/// Kotlin `mpvChapters(property)`: reads `chapter-list/count`, `chapter-list/N/time`, `.../title`.
pub fn mpv_chapters(property: &dyn Fn(&str) -> Option<String>) -> Vec<PlayerChapter> {
    let Some(count) = property("chapter-list/count").and_then(|s| s.trim().parse::<i32>().ok()) else {
        return Vec::new();
    };
    (0..count.max(0))
        .filter_map(|i| {
            let seconds = property(&format!("chapter-list/{i}/time")).and_then(|s| s.trim().parse::<f64>().ok())?;
            Some(PlayerChapter {
                start_ms: (seconds * 1000.0) as i64,
                title: property(&format!("chapter-list/{i}/title")).map(|s| s.trim().to_string()).filter(|s| !s.trim().is_empty()),
            })
        })
        .collect()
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

    #[test]
    fn the_index_is_the_chapter_playing_at_the_position() {
        let chapters = [chapter(0, "Intro"), chapter(90_000, "Part 1"), chapter(600_000, "Credits")];
        assert_eq!(chapter_index_at(&chapters, 0), 0);
        assert_eq!(chapter_index_at(&chapters, 90_000), 1);
        assert_eq!(chapter_index_at(&chapters, 599_999), 1);
        assert_eq!(chapter_index_at(&chapters, 700_000), 2);
        assert_eq!(chapter_index_at(&[chapter(5_000, "A"), chapter(9_000, "B")], 1_000), -1);
    }
}
