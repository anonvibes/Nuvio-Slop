//! LibraryWatched.kt (the enum LibraryWatchedSortOption lives in library_display_settings.rs).

use std::collections::{HashMap, HashSet};

use crate::home::MetaPreview;
use crate::watch::{WatchProgressEntry, WatchedItem};
use super::library_display_settings::{strip_leading_article, LibraryWatchedSortOption};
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
    pub fn to_meta_preview(&self) -> MetaPreview {
        MetaPreview {
            poster: self.poster.clone(),
            banner: self.banner.clone(),
            logo: self.logo.clone(),
            release_info: self.release_info.clone(),
            ..super::library_models::blank_meta_preview(&self.id, &self.r#type, &self.name)
        }
    }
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
    let mut library_by_id: HashMap<&str, &LibraryItem> = HashMap::new();
    for item in library_items {
        library_by_id.entry(item.id.as_str()).or_insert(item);
        if let Some(imdb) = item.imdb_id.as_deref() {
            library_by_id.entry(imdb).or_insert(item);
        }
    }
    let mut progress_by_id: HashMap<&str, Vec<&WatchProgressEntry>> = HashMap::new();
    for entry in progress_entries {
        progress_by_id.entry(entry.parent_meta_id.as_str()).or_default().push(entry);
    }
    // Keyed by content id: the history mixes series summaries and single episodes.
    let mut watched_by_id: HashMap<&str, Vec<&WatchedItem>> = HashMap::new();
    let mut ids: Vec<&str> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for item in watched_items {
        watched_by_id.entry(item.id.as_str()).or_default().push(item);
        if seen.insert(item.id.as_str()) {
            ids.push(&item.id);
        }
    }
    for entry in progress_entries.iter().filter(|e| e.is_effectively_completed()) {
        if seen.insert(entry.parent_meta_id.as_str()) {
            ids.push(&entry.parent_meta_id);
        }
    }

    fn non_blank(value: &Option<String>) -> Option<String> {
        value.clone().filter(|v| !v.trim().is_empty())
    }
    let mut entries: Vec<LibraryWatchedEntry> = ids
        .into_iter()
        .filter_map(|id| {
            let watched = watched_by_id.get(id).map(Vec::as_slice).unwrap_or_default();
            let progress = progress_by_id.get(id).map(Vec::as_slice).unwrap_or_default();
            let library = library_by_id.get(id).copied();
            let first_watched = watched.first();
            let first_progress = progress.first();
            let r#type = library
                .map(|l| l.r#type.clone())
                .or_else(|| first_watched.map(|w| w.r#type.clone()))
                .or_else(|| first_progress.map(|p| p.parent_meta_type.clone()))?;
            let name = library
                .map(|l| l.name.clone())
                .or_else(|| first_watched.map(|w| w.name.clone()))
                .or_else(|| first_progress.map(|p| p.title.clone()))?;
            Some(LibraryWatchedEntry {
                id: id.to_string(),
                r#type,
                name,
                poster: library
                    .and_then(|l| non_blank(&l.poster))
                    .or_else(|| watched.iter().find_map(|w| non_blank(&w.poster)))
                    .or_else(|| progress.iter().find_map(|p| non_blank(&p.poster))),
                banner: library.and_then(|l| non_blank(&l.banner)).or_else(|| progress.iter().find_map(|p| non_blank(&p.background))),
                logo: library.and_then(|l| non_blank(&l.logo)).or_else(|| progress.iter().find_map(|p| non_blank(&p.logo))),
                release_info: library
                    .and_then(|l| l.release_info.clone())
                    .or_else(|| first_watched.and_then(|w| w.release_info.clone())),
                last_watched_epoch_ms: watched
                    .iter()
                    .map(|w| w.marked_at_epoch_ms)
                    .max()
                    .unwrap_or(0)
                    .max(progress.iter().map(|p| p.last_updated_epoch_ms).max().unwrap_or(0)),
            })
        })
        .collect();
    entries.sort_by(|a, b| match sort_option {
        LibraryWatchedSortOption::RECENTLY_WATCHED => {
            b.last_watched_epoch_ms.cmp(&a.last_watched_epoch_ms).then_with(|| title_key(a).cmp(&title_key(b)))
        }
        LibraryWatchedSortOption::OLDEST_WATCHED => {
            a.last_watched_epoch_ms.cmp(&b.last_watched_epoch_ms).then_with(|| title_key(a).cmp(&title_key(b)))
        }
        LibraryWatchedSortOption::TITLE_ASC => {
            title_key(a).cmp(&title_key(b)).then_with(|| b.last_watched_epoch_ms.cmp(&a.last_watched_epoch_ms))
        }
    });
    let (movies, series) = entries.into_iter().partition(LibraryWatchedEntry::is_movie);
    LibraryWatchedRows { movies, series }
}

fn title_key(entry: &LibraryWatchedEntry) -> String {
    let name = if entry.name.trim().is_empty() { &entry.id } else { &entry.name };
    strip_leading_article(&name.trim().to_lowercase())
}
