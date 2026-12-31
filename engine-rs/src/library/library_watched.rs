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

/// Kotlin `LibraryWatchedTest`.
#[cfg(test)]
mod tests {
    use super::*;
    use super::super::library_display_settings::{
        decode_library_display_settings, encode_library_display_settings, LibraryDisplaySettingsUiState,
    };
    use serde_json::json;

    fn saved(id: &str) -> LibraryItem {
        serde_json::from_value(json!({
            "id": id, "type": "movie", "name": format!("lib-{id}"), "poster": format!("poster-{id}"),
            "banner": format!("banner-{id}"), "logo": format!("logo-{id}"), "savedAtEpochMs": 0,
        }))
        .expect("item")
    }
    fn watched(id: &str, kind: &str, name: &str, at: i64, episode: Option<(i32, i32)>) -> WatchedItem {
        serde_json::from_value(json!({
            "id": id, "type": kind, "name": name, "markedAtEpochMs": at,
            "season": episode.map(|e| e.0), "episode": episode.map(|e| e.1),
        }))
        .expect("watched")
    }
    fn with_poster(item: WatchedItem) -> WatchedItem {
        WatchedItem { poster: Some(format!("hist-poster-{}", item.id)), ..item }
    }
    fn progress(id: &str, at: i64, episode: Option<(i32, i32)>, background: Option<&str>, completed: bool) -> WatchProgressEntry {
        let kind = if episode.is_none() { "movie" } else { "series" };
        serde_json::from_value(json!({
            "contentType": kind, "parentMetaId": id, "parentMetaType": kind, "videoId": format!("{id}:v"), "title": id,
            "background": background, "seasonNumber": episode.map(|e| e.0), "episodeNumber": episode.map(|e| e.1),
            "lastPositionMs": 1, "durationMs": 1, "lastUpdatedEpochMs": at, "isCompleted": completed,
        }))
        .expect("progress")
    }
    fn ids(entries: &[LibraryWatchedEntry]) -> Vec<&str> { entries.iter().map(|e| e.id.as_str()).collect() }

    #[test]
    fn unsaved_watched_movies_are_included_newest_first() {
        let rows = build_library_watched_rows(
            &[
                with_poster(watched("tt-saved", "movie", "tt-saved", 100, None)),
                with_poster(watched("tt-unsaved", "movie", "tt-unsaved", 500, None)),
            ],
            &[progress("tt-finished", 300, None, None, true)],
            &[saved("tt-saved")],
            LibraryWatchedSortOption::RECENTLY_WATCHED,
        );
        assert_eq!(ids(&rows.movies), ["tt-unsaved", "tt-finished", "tt-saved"]);
        assert!(rows.series.is_empty());
        assert_eq!(rows.movies[2].poster.as_deref(), Some("poster-tt-saved"));
        assert_eq!(rows.movies[2].banner.as_deref(), Some("banner-tt-saved"));
        assert_eq!(rows.movies[2].logo.as_deref(), Some("logo-tt-saved"));
        assert_eq!(rows.movies[0].poster.as_deref(), Some("hist-poster-tt-unsaved"));
        assert_eq!(rows.movies[0].banner, None);
        assert!(!rows.movies[0].needs_artwork());
        assert!(rows.movies[1].needs_artwork());
    }

    #[test]
    fn a_series_is_one_card_for_the_whole_show() {
        let rows = build_library_watched_rows(
            &[
                with_poster(watched("tt9", "series", "tt9", 100, Some((1, 3)))),
                with_poster(watched("tt9", "series", "tt9", 300, Some((2, 8)))),
                with_poster(watched("tt1", "movie", "tt1", 200, None)),
            ],
            &[progress("tt9", 300, Some((2, 8)), Some("show-backdrop"), false)],
            &[],
            LibraryWatchedSortOption::RECENTLY_WATCHED,
        );
        assert_eq!(ids(&rows.movies), ["tt1"]);
        assert_eq!(ids(&rows.series), ["tt9"]);
        assert_eq!(rows.series[0].poster.as_deref(), Some("hist-poster-tt9"));
        assert_eq!(rows.series[0].banner.as_deref(), Some("show-backdrop"));
        assert_eq!(rows.series[0].last_watched_epoch_ms, 300);
    }

    #[test]
    fn each_row_follows_the_chosen_sort_and_the_choice_is_saved() {
        let history = [
            watched("a", "movie", "The Zebra", 300, None),
            watched("b", "movie", "Apple", 100, None),
            watched("c", "movie", "Mango", 200, None),
            watched("s1", "series", "Show B", 50, Some((1, 1))),
            watched("s2", "series", "Show A", 60, Some((1, 1))),
        ];
        let sorted = |option| build_library_watched_rows(&history, &[], &[], option);
        assert_eq!(ids(&sorted(LibraryWatchedSortOption::RECENTLY_WATCHED).movies), ["a", "c", "b"]);
        assert_eq!(ids(&sorted(LibraryWatchedSortOption::OLDEST_WATCHED).movies), ["b", "c", "a"]);
        assert_eq!(ids(&sorted(LibraryWatchedSortOption::TITLE_ASC).movies), ["b", "c", "a"]);
        assert_eq!(ids(&sorted(LibraryWatchedSortOption::TITLE_ASC).series), ["s2", "s1"]);
        assert_eq!(ids(&sorted(LibraryWatchedSortOption::OLDEST_WATCHED).series), ["s1", "s2"]);

        let state = LibraryDisplaySettingsUiState { watched_sort_option: LibraryWatchedSortOption::TITLE_ASC, ..Default::default() };
        let restored = decode_library_display_settings(Some(&encode_library_display_settings(&state)));
        assert_eq!(restored.watched_sort_option, LibraryWatchedSortOption::TITLE_ASC);
        let old = decode_library_display_settings(Some(r#"{"layout_mode":"HORIZONTAL","sort_option":"DEFAULT"}"#));
        assert_eq!(old.watched_sort_option, LibraryWatchedSortOption::RECENTLY_WATCHED);
    }
}
