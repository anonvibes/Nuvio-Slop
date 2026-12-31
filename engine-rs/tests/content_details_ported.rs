//! HeroTrailerSelectorTest.kt and MetaDetailsLoadingSectionsTest.kt

use std::collections::BTreeSet;

use nuvio_engine::content::{
    original_trailer_first, pending_tmdb_sections, select_original_trailer, MetaDetails, MetaDetailsSection,
    MetaTrailer,
};
use nuvio_engine::metadata::tmdb_settings::TmdbSettings;
use serde_json::{json, Value};

fn trailer(id: &str, fields: Value) -> MetaTrailer {
    let mut value = json!({ "id": id, "key": id, "name": id, "site": "YouTube", "type": "Trailer", "official": false });
    for (key, field) in fields.as_object().expect("object") {
        value[key.as_str()] = field.clone();
    }
    serde_json::from_value(value).expect("trailer")
}

fn selected(trailers: &[MetaTrailer]) -> Option<String> {
    select_original_trailer(trailers).map(|t| t.id)
}

#[test]
fn original_selector_prefers_the_earliest_official_trailer_over_later_cuts() {
    let trailers = [
        trailer("international", json!({ "name": "International Trailer", "official": true, "publishedAt": "2026-04-02T10:00:00.000Z" })),
        trailer("trailer-2", json!({ "name": "Official Trailer 2", "official": true, "publishedAt": "2026-03-01T10:00:00.000Z" })),
        trailer("original", json!({ "name": "Official Trailer", "official": true, "publishedAt": "2026-01-15T10:00:00.000Z" })),
        trailer("early-teaser", json!({ "type": "Teaser", "official": true, "publishedAt": "2025-12-01T10:00:00.000Z" })),
    ];
    assert_eq!(selected(&trailers).as_deref(), Some("original"));
}

#[test]
fn original_selector_sends_undated_trailers_last_and_keeps_type_priority() {
    let undated = trailer("undated", json!({ "official": true }));
    let dated = trailer("dated", json!({ "official": true, "publishedAt": "2026-02-01" }));
    assert_eq!(selected(&[undated, dated]).as_deref(), Some("dated"));
    assert_eq!(
        selected(&[
            trailer("older-unofficial", json!({ "publishedAt": "2025-01-01" })),
            trailer("official", json!({ "official": true, "publishedAt": "2026-01-01" })),
        ])
        .as_deref(),
        Some("official")
    );
    assert_eq!(selected(&[]), None);
    assert_eq!(selected(&[trailer("blank", json!({ "key": "" })), trailer("other", json!({ "site": "Vimeo" }))]), None);
}

#[test]
fn original_selector_prefers_a_real_trailer_name_over_earlier_promos() {
    let named = |id: &str, name: &str, at: &str| trailer(id, json!({ "name": name, "official": true, "publishedAt": at }));
    let trailers = [
        named("first-look", "Comic-Con First Look", "2015-07-11"),
        named("official-1", "Official Trailer 1", "2016-01-19"),
        named("blitz", "Blitz Trailer", "2016-03-15"),
        named("imax", "Suicide Squad IMAX® Trailer #2", "2016-04-01"),
        named("remix", "Official Comic-Con Soundtrack Remix", "2015-07-12"),
    ];
    assert_eq!(selected(&trailers).as_deref(), Some("official-1"));
}

#[test]
fn original_ordering_lists_oldest_first_with_undated_last() {
    let mut trailers = vec![
        trailer("c", json!({ "publishedAt": "2026-03-01" })),
        trailer("none", json!({})),
        trailer("a", json!({ "publishedAt": "2026-01-01" })),
        trailer("b", json!({ "publishedAt": "2026-02-01" })),
    ];
    trailers.sort_by(original_trailer_first);
    assert_eq!(trailers.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec!["a", "b", "c", "none"]);
}

fn meta(fields: Value) -> MetaDetails {
    let mut value = json!({ "id": "tmdb:1", "type": "movie", "name": "Title" });
    for (key, field) in fields.as_object().expect("object") {
        value[key.as_str()] = field.clone();
    }
    serde_json::from_value(value).expect("meta")
}

fn all_modules() -> TmdbSettings {
    TmdbSettings { enabled: true, ..Default::default() }
}

#[test]
fn pending_sections_follow_enabled_modules_and_empty_content() {
    use MetaDetailsSection as S;
    let empty = meta(json!({}));
    assert_eq!(
        pending_tmdb_sections(&empty, &all_modules(), true),
        BTreeSet::from([S::Details, S::Production, S::Cast, S::Trailers, S::MoreLikeThis])
    );
    let disabled = TmdbSettings {
        use_details: false,
        use_productions: false,
        use_networks: false,
        use_credits: false,
        use_trailers: false,
        use_collections: false,
        use_more_like_this: false,
        ..all_modules()
    };
    assert!(pending_tmdb_sections(&empty, &disabled, true).is_empty());
    assert!(pending_tmdb_sections(&empty, &all_modules(), false).is_empty());
    let off = TmdbSettings { enabled: false, ..all_modules() };
    assert!(pending_tmdb_sections(&empty, &off, true).is_empty());
}

fn loaded(cast: Value) -> MetaDetails {
    meta(json!({
        "status": "Released", "runtime": "117m", "ageRating": "PG", "country": "US", "language": "en",
        "cast": cast,
        "trailers": [{ "id": "v1", "key": "k", "name": "Trailer", "site": "YouTube" }],
        "collectionName": "Saga",
        "collectionItems": [{ "id": "tmdb:2", "type": "movie", "name": "Sequel" }],
        "moreLikeThis": [{ "id": "tmdb:3", "type": "movie", "name": "Related" }],
        "productionCompanies": [{ "name": "Studio" }],
    }))
}

#[test]
fn already_loaded_content_is_preserved_instead_of_being_replaced_by_a_skeleton() {
    let full = loaded(json!([{ "name": "Actor" }]));
    assert!(pending_tmdb_sections(&full, &all_modules(), true).is_empty());
    let partial = meta(json!({ "status": "Released" }));
    assert!(pending_tmdb_sections(&partial, &all_modules(), true).contains(&MetaDetailsSection::Details));
    let no_credits = TmdbSettings { use_credits: false, ..all_modules() };
    assert!(!pending_tmdb_sections(&loaded(json!([])), &no_credits, true).contains(&MetaDetailsSection::Cast));
}

#[test]
fn a_single_loaded_production_list_suppresses_the_whole_production_skeleton() {
    let meta = meta(json!({ "productionCompanies": [{ "name": "Studio" }] }));
    assert!(!pending_tmdb_sections(&meta, &all_modules(), true).contains(&MetaDetailsSection::Production));
}
