//! LibraryWatched.kt (the enum LibraryWatchedSortOption lives in library_display_settings.rs).

use crate::home::MetaPreview;
use crate::watch::{WatchProgressEntry, WatchedItem};
use super::library_display_settings::LibraryWatchedSortOption;
use super::library_models::LibraryItem;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryWatchedEntry {
    pub id: String,
    pub r#type: String,
    pub name: String,
    pub poster: Option<String>,
    pub banner: Option<String>,
    pub logo: Option<String>,
    pub release_info: Option<String>,
    pub last_watched_epoch_ms: i64,
}

impl LibraryWatchedEntry {
    pub fn is_movie(&self) -> bool { self.r#type == "movie" }
    pub fn needs_artwork(&self) -> bool { self.poster.is_none() }
    pub fn to_meta_preview(&self) -> MetaPreview { todo!() }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryWatchedRows {
    pub movies: Vec<LibraryWatchedEntry>,
    pub series: Vec<LibraryWatchedEntry>,
}

pub fn build_library_watched_rows(
    watched_items: &[WatchedItem],
    progress_entries: &[WatchProgressEntry],
    library_items: &[LibraryItem],
    sort_option: LibraryWatchedSortOption,
) -> LibraryWatchedRows {
    let _ = (watched_items, progress_entries, library_items, sort_option);
    todo!()
}
