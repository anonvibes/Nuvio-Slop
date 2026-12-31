//! LibraryDisplaySettingsTest.kt

use std::collections::{BTreeMap, HashMap};

use nuvio_engine::library::{
    available_library_sort_options, decode_library_display_settings, effective_library_sort_option,
    encode_library_display_settings, sort_library_items, sort_library_sections, LibraryDisplaySettingsUiState,
    LibraryItem, LibraryLayoutMode, LibrarySection, LibrarySortOption, LibrarySourceMode,
};
use serde_json::json;

fn item(id: &str) -> LibraryItem {
    serde_json::from_value(json!({"id": id, "type": "movie", "name": id, "savedAtEpochMs": 0})).expect("item")
}

fn saved(id: &str, saved_at: i64) -> LibraryItem {
    LibraryItem { saved_at_epoch_ms: saved_at, ..item(id) }
}

fn ranked(id: &str, saved_at: i64, list: &str, rank: i32) -> LibraryItem {
    LibraryItem { list_ranks: BTreeMap::from([(list.to_string(), rank)]), ..saved(id, saved_at) }
}

fn ids(items: &[LibraryItem]) -> Vec<&str> {
    items.iter().map(|i| i.id.as_str()).collect()
}

fn sorted(
    items: &[LibraryItem],
    option: LibrarySortOption,
    source: LibrarySourceMode,
    list: Option<&str>,
) -> Vec<String> {
    sort_library_items(items, option, source, list).into_iter().map(|i| i.id).collect()
}

#[test]
fn the_local_default_is_recently_added_while_trackers_keep_provider_order() {
    let effective = |source| effective_library_sort_option(LibrarySortOption::DEFAULT, source);
    assert_eq!(effective(LibrarySourceMode::Local), LibrarySortOption::ADDED_DESC);
    assert_eq!(effective(LibrarySourceMode::Simkl), LibrarySortOption::DEFAULT);
    assert_eq!(effective(LibrarySourceMode::Mdblist), LibrarySortOption::DEFAULT);

    let input = vec![
        ranked("ranked-second", 3, "list", 2),
        saved("unranked", 4),
        ranked("ranked-first", 1, "list", 1),
        ranked("ranked-first-newer", 2, "list", 1),
    ];
    assert_eq!(
        sorted(&input, LibrarySortOption::DEFAULT, LibrarySourceMode::Simkl, Some("list")),
        vec!["ranked-first-newer", "ranked-first", "ranked-second", "unranked"]
    );
    assert_eq!(
        sorted(&input, LibrarySortOption::DEFAULT, LibrarySourceMode::Local, None),
        vec!["unranked", "ranked-second", "ranked-first-newer", "ranked-first"]
    );
}

#[test]
fn mdblist_provider_order_follows_the_saved_list_order() {
    let key = "mdblist:list:1";
    let entry = |id: &str, name: &str, saved_at, release: &str, rank| LibraryItem {
        name: name.to_string(),
        release_info: Some(release.to_string()),
        ..ranked(id, saved_at, key, rank)
    };
    let items = vec![
        entry("alpha", "The Alpha", 2, "2024", 2),
        entry("zulu", "Zulu", 3, "1999", 0),
        entry("bravo", "Bravo", 1, "2010", 1),
    ];
    let expected = [
        (LibrarySortOption::DEFAULT, ["zulu", "bravo", "alpha"]),
        (LibrarySortOption::ADDED_DESC, ["zulu", "alpha", "bravo"]),
        (LibrarySortOption::ADDED_ASC, ["bravo", "alpha", "zulu"]),
        (LibrarySortOption::RELEASED_DESC, ["alpha", "bravo", "zulu"]),
        (LibrarySortOption::RELEASED_ASC, ["zulu", "bravo", "alpha"]),
        (LibrarySortOption::TITLE_ASC, ["alpha", "bravo", "zulu"]),
        (LibrarySortOption::TITLE_DESC, ["zulu", "bravo", "alpha"]),
    ];
    for (option, order) in expected {
        assert_eq!(sorted(&items, option, LibrarySourceMode::Mdblist, Some(key)), order.to_vec(), "{option:?}");
    }
}

#[test]
fn items_without_a_release_year_sort_last_in_both_directions() {
    let items = vec![
        item("unknown"),
        LibraryItem { release_info: Some("1994".to_string()), ..item("old") },
        LibraryItem { release_info: Some("2008-2013".to_string()), ..item("range") },
    ];
    assert_eq!(
        sorted(&items, LibrarySortOption::RELEASED_DESC, LibrarySourceMode::Mdblist, None),
        vec!["range", "old", "unknown"]
    );
    assert_eq!(
        sorted(&items, LibrarySortOption::RELEASED_ASC, LibrarySourceMode::Mdblist, None),
        vec!["old", "range", "unknown"]
    );
}

#[test]
fn release_sorts_are_offered_only_for_mdblist() {
    let released = [LibrarySortOption::RELEASED_DESC, LibrarySortOption::RELEASED_ASC];
    let mdblist = available_library_sort_options(LibrarySourceMode::Mdblist);
    assert!(released.iter().all(|o| mdblist.contains(o)));
    for source in [LibrarySourceMode::Local, LibrarySourceMode::Simkl] {
        let options = available_library_sort_options(source);
        assert!(released.iter().all(|o| !options.contains(o)));
    }
    assert_eq!(
        effective_library_sort_option(LibrarySortOption::RELEASED_ASC, LibrarySourceMode::Mdblist),
        LibrarySortOption::RELEASED_ASC
    );
    assert_eq!(
        effective_library_sort_option(LibrarySortOption::RELEASED_DESC, LibrarySourceMode::Simkl),
        LibrarySortOption::DEFAULT
    );
    assert_eq!(
        effective_library_sort_option(LibrarySortOption::RELEASED_DESC, LibrarySourceMode::Local),
        LibrarySortOption::ADDED_DESC
    );
}

#[test]
fn added_sorting_works_in_both_directions() {
    let input = vec![saved("middle", 2), saved("oldest", 1), saved("newest", 3)];
    assert_eq!(
        sorted(&input, LibrarySortOption::ADDED_DESC, LibrarySourceMode::Local, None),
        vec!["newest", "middle", "oldest"]
    );
    assert_eq!(
        sorted(&input, LibrarySortOption::ADDED_ASC, LibrarySourceMode::Simkl, None),
        vec!["oldest", "middle", "newest"]
    );
}

#[test]
fn title_sorting_ignores_leading_english_articles() {
    let named = |id: &str, name: &str| LibraryItem { name: name.to_string(), ..item(id) };
    let input =
        vec![named("batman", "The Batman"), named("arrival", "Arrival"), named("quiet", "A Quiet Place")];
    assert_eq!(
        sorted(&input, LibrarySortOption::TITLE_ASC, LibrarySourceMode::Local, None),
        vec!["arrival", "batman", "quiet"]
    );
    assert_eq!(
        sorted(&input, LibrarySortOption::TITLE_DESC, LibrarySourceMode::Local, None),
        vec!["quiet", "batman", "arrival"]
    );
}

#[test]
fn sections_sort_independently_without_changing_their_order() {
    let named = |id: &str, name: &str| LibraryItem { name: name.to_string(), ..item(id) };
    let section = |kind: &str, items: Vec<LibraryItem>| LibrarySection {
        r#type: kind.to_string(),
        display_title: kind.to_string(),
        items,
    };
    let sections = vec![
        section("movie", vec![named("z", "Zulu"), named("a", "Alpha")]),
        section("series", vec![named("y", "Yellow"), named("b", "Beta")]),
    ];
    let result = sort_library_sections(&sections, LibrarySortOption::TITLE_ASC, LibrarySourceMode::Local, &HashMap::new());
    assert_eq!(result.iter().map(|s| s.r#type.as_str()).collect::<Vec<_>>(), vec!["movie", "series"]);
    assert_eq!(ids(&result[0].items), vec!["a", "z"]);
    assert_eq!(ids(&result[1].items), vec!["b", "y"]);
}

#[test]
fn display_settings_round_trip_and_invalid_values_fall_back() {
    let state = LibraryDisplaySettingsUiState {
        layout_mode: LibraryLayoutMode::VERTICAL,
        sort_option: LibrarySortOption::TITLE_DESC,
        ..Default::default()
    };
    let payload = encode_library_display_settings(&state);
    assert_eq!(decode_library_display_settings(Some(&payload)), state);
    assert_eq!(
        decode_library_display_settings(Some(r#"{"layout_mode":"unknown","sort_option":"unknown"}"#)),
        LibraryDisplaySettingsUiState::default()
    );
}
