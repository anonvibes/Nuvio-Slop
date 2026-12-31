//! Ports of HomeCatalogAddonsOrderTest.kt and HomeCollectionDefinitionsTest.kt.

use serde_json::json;

use super::*;

const ADDON_KEYS: [&str; 6] = ["a1", "a2", "a3", "b1", "b2", "c1"];

fn owner_of(key: &str) -> Option<String> {
    match key {
        "a1" | "a2" | "a3" => Some("A".into()),
        "b1" | "b2" => Some("B".into()),
        "c1" => Some("C".into()),
        _ => None,
    }
}

fn keys(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

fn set(values: &[&str]) -> HashSet<String> {
    values.iter().map(|v| v.to_string()).collect()
}

fn follow(collections: &[&str], reference: &[&str]) -> Vec<String> {
    follow_addons_order_keys(&keys(&ADDON_KEYS), &keys(collections), &keys(reference), &owner_of)
}

#[test]
fn without_a_saved_order_catalogs_follow_the_addons_and_collections_go_last() {
    assert_eq!(follow(&["collection_x"], &[]), keys(&["a1", "a2", "a3", "b1", "b2", "c1", "collection_x"]));
}

#[test]
fn a_custom_catalog_order_is_replaced_by_the_addon_order() {
    assert_eq!(follow(&[], &["c1", "b2", "a1", "b1", "a3", "a2"]), keys(&ADDON_KEYS));
}

#[test]
fn a_collection_keeps_its_place_between_addons() {
    assert_eq!(
        follow(&["collection_x"], &["a1", "a2", "a3", "collection_x", "b1", "b2", "c1"]),
        keys(&["a1", "a2", "a3", "collection_x", "b1", "b2", "c1"])
    );
}

#[test]
fn a_collection_inside_an_addon_moves_to_the_end_of_that_addon() {
    assert_eq!(
        follow(&["collection_x"], &["a1", "collection_x", "a2", "a3", "b1", "b2", "c1"]),
        keys(&["a1", "a2", "a3", "collection_x", "b1", "b2", "c1"])
    );
}

#[test]
fn a_collection_at_the_top_stays_at_the_top() {
    assert_eq!(
        follow(&["collection_x"], &["collection_x", "b1", "a1"]),
        keys(&["collection_x", "a1", "a2", "a3", "b1", "b2", "c1"])
    );
}

#[test]
fn a_collection_moves_over_a_whole_addon() {
    let order = keys(&["a1", "a2", "a3", "collection_x", "b1", "b2", "c1"]);
    let collections = set(&["collection_x"]);
    let pinned = set(&[]);

    assert_eq!(
        move_collection_across_addon_block(&order, "collection_x", 1, &collections, &pinned, &owner_of),
        Some(keys(&["a1", "a2", "a3", "b1", "b2", "collection_x", "c1"]))
    );
    assert_eq!(
        move_collection_across_addon_block(&order, "collection_x", -1, &collections, &pinned, &owner_of),
        Some(keys(&["collection_x", "a1", "a2", "a3", "b1", "b2", "c1"]))
    );
}

#[test]
fn a_collection_dragged_onto_an_addon_passes_the_whole_addon() {
    let order = keys(&["collection_x", "a1", "a2", "a3", "b1"]);
    let expected = keys(&["a1", "a2", "a3", "collection_x", "b1"]);
    let collections = set(&["collection_x"]);
    let pinned = set(&[]);

    assert_eq!(
        drag_collection_over_addon_block(&order, "collection_x", "a1", &collections, &pinned, &owner_of),
        Some(expected.clone())
    );
    assert_eq!(
        drag_collection_over_addon_block(&expected, "collection_x", "a3", &collections, &pinned, &owner_of),
        Some(order)
    );
}

#[test]
fn a_dragged_collection_passes_a_single_catalog_addon_at_once() {
    assert_eq!(
        drag_collection_over_addon_block(
            &keys(&["a1", "a2", "a3", "b1", "b2", "collection_x", "c1"]),
            "collection_x",
            "c1",
            &set(&["collection_x"]),
            &set(&[]),
            &owner_of,
        ),
        Some(keys(&["a1", "a2", "a3", "b1", "b2", "c1", "collection_x"]))
    );
}

#[test]
fn two_dragged_collections_swap_places() {
    assert_eq!(
        drag_collection_over_addon_block(
            &keys(&["a1", "collection_x", "collection_y", "b1"]),
            "collection_x",
            "collection_y",
            &set(&["collection_x", "collection_y"]),
            &set(&[]),
            &owner_of,
        ),
        Some(keys(&["a1", "collection_y", "collection_x", "b1"]))
    );
}

#[test]
fn a_catalog_or_a_pinned_collection_does_not_move() {
    let order = keys(&["collection_p", "a1", "a2", "collection_x", "b1"]);
    let collections = set(&["collection_p", "collection_x"]);
    let pinned = set(&["collection_p"]);

    assert_eq!(move_collection_across_addon_block(&order, "a1", 1, &collections, &pinned, &owner_of), None);
    assert_eq!(move_collection_across_addon_block(&order, "collection_p", 1, &collections, &pinned, &owner_of), None);
    assert_eq!(
        move_collection_across_addon_block(
            &keys(&["collection_x", "a1"]),
            "collection_x",
            -1,
            &collections,
            &set(&[]),
            &owner_of,
        ),
        None
    );
}

#[test]
fn visible_home_collections_ignore_duplicate_ids_and_empty_collections() {
    let collections: Vec<Collection> = [
        ("duplicate", "First", true),
        ("empty", "Empty", false),
        ("duplicate", "Second", true),
        ("other", "Other", true),
    ]
    .into_iter()
    .map(|(id, title, has_folder)| {
        let folders = if has_folder { json!([{ "id": "folder", "title": "Folder" }]) } else { json!([]) };
        serde_json::from_value(json!({ "id": id, "title": title, "folders": folders })).unwrap()
    })
    .collect();

    let result = visible_collections_with_unique_ids(&collections);

    assert_eq!(result.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["duplicate", "other"]);
    assert_eq!(result[0].title, "First");
}
