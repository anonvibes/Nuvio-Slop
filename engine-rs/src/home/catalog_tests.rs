//! Port of WatchedCatalogStateTest.kt.

use serde_json::{json, Value};

use super::*;
use crate::library::{LibraryUiState, LibraryWatchedSortOption};
use crate::watch::{WatchProgressUiState, WatchedItem, WatchedUiState};

fn item(value: Value) -> WatchedItem {
    serde_json::from_value(value).unwrap()
}

fn watched() -> WatchedUiState {
    WatchedUiState {
        items: vec![
            item(json!({ "id": "m1", "type": "movie", "name": "Zulu", "markedAtEpochMs": 300 })),
            item(json!({ "id": "m2", "type": "movie", "name": "Alpha", "markedAtEpochMs": 100 })),
            item(json!({ "id": "s1", "type": "series", "name": "Show", "season": 1, "episode": 2, "markedAtEpochMs": 200 })),
            item(json!({ "id": "s1", "type": "series", "name": "Show", "season": 1, "episode": 3, "markedAtEpochMs": 250 })),
        ],
        is_loaded: true,
        ..Default::default()
    }
}

fn state(content_type: &str, sort_option: LibraryWatchedSortOption, watched: &WatchedUiState) -> CatalogUiState {
    watched_catalog_state(
        &CatalogTarget::Watched { content_type: content_type.into(), sort_option },
        watched,
        &WatchProgressUiState::default(),
        &LibraryUiState::default(),
    )
}

fn ids(state: &CatalogUiState) -> Vec<&str> {
    state.items.iter().map(|i| i.id.as_str()).collect()
}

#[test]
fn lists_every_watched_title_of_the_rows_type_in_the_chosen_order() {
    let movies = state("movie", LibraryWatchedSortOption::TITLE_ASC, &watched());
    assert_eq!(ids(&movies), ["m2", "m1"]);
    assert!(!movies.is_loading);

    let series = state("series", LibraryWatchedSortOption::default(), &watched());
    assert_eq!(ids(&series), ["s1"]);
}

#[test]
fn shows_loading_until_the_watch_history_has_loaded() {
    let state = state("movie", LibraryWatchedSortOption::default(), &WatchedUiState::default());
    assert!(state.is_loading);
    assert!(state.items.is_empty());
}
