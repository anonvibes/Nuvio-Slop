//! Port of `features/player/PlayerChapters.kt`.

/// A chapter of the playing file, as its container lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerChapter {
    pub start_ms: i64,
    pub title: Option<String>,
}

/// Kotlin `mpvChapters(property)`: reads `chapter-list/count`, `chapter-list/N/time`, `.../title`.
pub fn mpv_chapters(property: &dyn Fn(&str) -> Option<String>) -> Vec<PlayerChapter> {
    let _ = property;
    todo!()
}
