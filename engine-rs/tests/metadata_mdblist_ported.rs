//! MdbListLibraryDecoderTest.kt, MdbListMutationTargetTest.kt and the decoding cases of
//! MdbListLibrarySorterTest.kt.

use std::collections::BTreeSet;

use nuvio_engine::metadata::mdblist::library::{
    decode_dynamic_lists, decode_external_lists, decode_library_lists, decode_library_page, decode_liked_lists,
    library_items_path, MdbListDynamicList, MdbListExternalList, MdbListLibraryItem, MdbListLibraryProjection,
    MdbListLibrarySnapshot, MdbListLikedList, WATCHLIST_KEY,
};
use nuvio_engine::metadata::mdblist::values::{
    timestamp_ms, MdbListIds, MdbListItemType, MdbListMedia, MdbListSyncSnapshot, MdbListWatchedRecord, OrderedMap,
};
use nuvio_engine::metadata::mdblist::writes::{
    history_payload, mutation_target, to_mdb_list_ids, MdbListHistoryChange, MdbListMutationTarget,
};
use nuvio_engine::tracking::{
    parse_tracking_external_ids, LibraryListPrivacy, TrackingEpisode, TrackingExternalIds, TrackingLibraryTabKind,
    TrackingMediaKind, TrackingMediaReference,
};
use serde_json::{json, Value};

const LIST_KEY: &str = "mdblist:list:1";
const TIME: &str = "2026-09-06T00:00:00Z";

fn types(values: &Option<Vec<String>>) -> BTreeSet<&str> {
    values.iter().flatten().map(String::as_str).collect()
}

#[test]
fn only_owned_explicitly_static_movie_and_show_lists_become_editable_tabs() {
    let rows = [
        r#"{"id":1,"user_id":42,"type":"static","private":false,"name":"Movies","mediatype":"movie"}"#,
        r#"{"ids":[2],"user_id":42,"type":"static","dynamic":false,"private":true,"name":"Mixed"}"#,
        r#"{"id":3,"user_id":43,"type":"static","private":false,"name":"Another user"}"#,
        r#"{"id":4,"type":"dynamic","dynamic":true,"name":"Rules"}"#,
        r#"{"id":5,"type":"feed","dynamic":false,"name":"Feed"}"#,
        r#"{"id":6,"type":"external","name":"External"}"#,
        r#"{"id":7,"type":"official","name":"Official"}"#,
        r#"{"id":8,"dynamic":false,"name":"Unknown"}"#,
        r#"{"id":9,"type":"static","mediatype":"episode","name":"Episodes"}"#,
        r#"{"id":10,"type":"static","dynamic":true,"name":"Inconsistent"}"#,
        r#"{"id":11,"user_id":43,"type":"dynamic","dynamic":true,"name":"Another user's rules"}"#,
    ];
    let body = format!("[{}]", rows.join(","));
    let lists = decode_library_lists(&body, 42).expect("lists");
    assert_eq!(lists.iter().map(|l| l.id).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(types(&lists[0].tab().supported_content_types), BTreeSet::from(["movie"]));
    assert!(["movie", "series", "show", "anime", "tv"].iter().all(|t| lists[1].tab().supports_content_type(t)));
    assert!(!lists[0].tab().supports_content_type("anime"));
    assert!(!lists[1].tab().supports_content_type("episode"));
    assert_eq!(lists[0].tab().privacy, Some(LibraryListPrivacy::Public));
    assert_eq!(lists[1].tab().privacy, Some(LibraryListPrivacy::Private));
    let dynamic = decode_dynamic_lists(&body, 42).expect("dynamic");
    assert_eq!(dynamic.iter().map(|l| l.id).collect::<Vec<_>>(), vec![4, 10]);
}

#[test]
fn owned_dynamic_lists_become_read_only_tabs() {
    let lists = decode_dynamic_lists(
        r#"[
          {"id":12,"user_id":42,"type":"dynamic","dynamic":true,"private":false,"name":"Top Horror","mediatype":"movie",
           "description":"Rated above 7","last_updated_at":"2026-10-01T10:00:00Z"},
          {"ids":[13],"user_id":42,"dynamic":true,"name":"Mixed rules"},
          {"id":14,"user_id":42,"dynamic":true,"mediatype":"episode","name":"Episodes"}
        ]"#,
        42,
    )
    .expect("lists");
    assert_eq!(
        lists,
        vec![
            MdbListDynamicList {
                id: 12,
                name: "Top Horror".into(),
                description: Some("Rated above 7".into()),
                media_type: Some(MdbListItemType::Movie),
                updated_at: Some("2026-10-01T10:00:00Z".into()),
            },
            MdbListDynamicList { id: 13, name: "Mixed rules".into(), description: None, media_type: None, updated_at: None },
        ]
    );
    let tab = lists[0].tab();
    assert_eq!(tab.key, "mdblist:dynamic:12");
    assert_eq!(tab.kind, TrackingLibraryTabKind::External);
    assert_eq!(types(&tab.supported_content_types), BTreeSet::from(["movie"]));
    assert!(!tab.is_membership_destination);
    assert_eq!(library_items_path(&tab.key).unwrap(), "/lists/12/items");
    assert!(decode_dynamic_lists(r#"[{"type":"dynamic","dynamic":true,"name":"Missing ID"}]"#, 42).is_err());
}

#[test]
fn liked_lists_skip_the_accounts_own_lists_and_page_by_offset() {
    let page = decode_liked_lists(
        r#"{"lists":[
          {"id":79776,"user_id":41631,"user_name":"dinkysniff","name":"Best New Shows","description":"Rated over 60",
           "mediatype":"show","type":"static","dynamic":false,"last_updated_at":"2026-10-14T00:00:00Z","liked_at":"2026-10-14T10:00:00Z"},
          {"id":5,"user_id":42,"name":"Mine"},
          {"id":6,"user_id":43,"name":"Episodes","mediatype":"episode"}
        ],"pagination":{"page":1,"limit":3,"offset":0,"total":5,"has_more":true}}"#,
        42,
    )
    .expect("page");
    assert_eq!(
        page.items,
        vec![MdbListLikedList {
            id: 79776,
            name: "Best New Shows".into(),
            description: Some("Rated over 60".into()),
            media_type: Some(MdbListItemType::Show),
            updated_at: Some("2026-10-14T00:00:00Z".into()),
        }]
    );
    assert_eq!(page.next_offset, Some(3));
    let tab = page.items[0].tab();
    assert_eq!(tab.key, "mdblist:liked:79776");
    assert_eq!(tab.kind, TrackingLibraryTabKind::External);
    assert!(tab.supports_content_type("series"));
    assert!(!tab.supports_content_type("movie"));
    assert!(!tab.is_membership_destination);
    assert_eq!(library_items_path(&tab.key).unwrap(), "/lists/79776/items");
    for body in ["[]", r#"{"pagination":{}}"#, r#"{"lists":[{"user_id":43,"name":"Missing ID"}]}"#] {
        assert!(decode_liked_lists(body, 42).is_err(), "{body}");
    }
}

#[test]
fn sparse_invalid_or_ambiguous_static_list_responses_cannot_clear_the_cache() {
    for body in [
        "{}",
        "null",
        r#"[{"type":"static","private":true,"name":"Missing ID"}]"#,
        r#"[{"id":7,"type":"static","name":"Missing privacy"}]"#,
        r#"[{"ids":[7,8],"type":"static","private":true,"name":"Ambiguous"}]"#,
    ] {
        assert!(decode_library_lists(body, 42).is_err(), "{body}");
    }
    assert!(decode_library_lists("[]", 42).unwrap().is_empty());
}

#[test]
fn list_payloads_merge_nested_and_legacy_external_ids_with_bundled_metadata() {
    let page = decode_library_page(
        r#"{
          "movies":[{"id":278,"imdb_id":"tt0111161","ids":{"mdblist":"a0","tvdb":190,"imdb":null},
          "title":"Shawshank","release_year":1994,"poster":"/poster.jpg","description":"Plot","genres":["crime",{"name":"Drama"}],"rank":2}],
          "shows":[{"id":1396,"imdb_id":"tt0903747","mediatype":"show","title":"Breaking Bad","rank":1}],
          "episodes":[{}],"seasons":[{}],"pagination":{"next_cursor":"cursor-one","has_more":true}
        }"#,
    )
    .expect("page");
    assert_eq!(page.items.len(), 2);
    let movie = &page.items[0];
    assert_eq!(
        movie.media.ids,
        MdbListIds {
            imdb: Some("tt0111161".into()),
            tmdb: Some(278),
            tvdb: Some(190),
            trakt: None,
            mdblist: Some("a0".into()),
        }
    );
    assert_eq!(movie.media.poster.as_deref(), Some("https://image.tmdb.org/t/p/w500/poster.jpg"));
    assert_eq!(movie.media.year, Some(1994));
    assert_eq!(movie.genres, vec!["crime", "Drama"]);
    assert_eq!(movie.description.as_deref(), Some("Plot"));
    assert_eq!(page.items[1].r#type, MdbListItemType::Show);
    assert_eq!(page.next_cursor.as_deref(), Some("cursor-one"));
}

#[test]
fn watchlist_timestamps_use_the_provider_local_datetime() {
    let page = decode_library_page(r#"[{"id":1,"mediatype":"movie","watchlist_at":"2025-02-02 17:28:22.000000"}]"#).unwrap();
    assert_eq!(page.items[0].listed_at, timestamp_ms("2025-02-02 17:28:22.000000").unwrap());
    assert_eq!(page.items[0].listed_at, timestamp_ms("2025-02-02T17:28:22Z").unwrap());
}

#[test]
fn unusual_item_dates_do_not_discard_the_list() {
    let page = decode_library_page(
        r#"[{"id":1,"mediatype":"movie","listed_at":"2025-02-02"},{"id":2,"mediatype":"movie","listed_at":"not a date"}]"#,
    )
    .unwrap();
    assert_eq!(
        page.items.iter().map(|i| i.listed_at).collect::<Vec<_>>(),
        vec![timestamp_ms("2025-02-02T00:00:00Z").unwrap(), 0]
    );
}

#[test]
fn external_lists_decode_their_source_and_update_time() {
    let lists = decode_external_lists(
        r#"[{"id":168202,"user_id":261168,"name":"IMDb Watchlist",
          "updated":"2026-09-29T12:32:29.000Z","items":1115,"source":"imdbwatchlist","private":false}]"#,
    )
    .unwrap();
    assert_eq!(
        lists,
        vec![MdbListExternalList {
            id: 168202,
            name: "IMDb Watchlist".into(),
            source: Some("imdbwatchlist".into()),
            media_type: None,
            updated_at: Some("2026-09-29T12:32:29.000Z".into()),
        }]
    );
}

#[test]
fn unified_items_retain_their_media_namespaces_and_ignore_episodes() {
    for body in [
        r#"[{"id":1,"mediatype":"movie"},{"id":1,"mediatype":"show"},{"mediatype":"episode"}]"#,
        r#"{"items":[{"id":1,"mediatype":"movie"},{"id":1,"mediatype":"show"}]}"#,
    ] {
        let page = decode_library_page(body).unwrap();
        assert_eq!(
            page.items.iter().map(|i| i.r#type).collect::<Vec<_>>(),
            vec![MdbListItemType::Movie, MdbListItemType::Show]
        );
        assert!(!page.items[0].matches(&page.items[1]));
    }
}

#[test]
fn malformed_pages_and_conflicting_media_types_fail_without_inventing_items() {
    for body in [
        "{}",
        "null",
        "[] junk",
        r#"{"movies":[{}]}"#,
        r#"{"movies":[{"id":0}]}"#,
        r#"[{"id":1}]"#,
        r#"{"movies":[{"id":1,"mediatype":"show"}]}"#,
        r#"{"movies":[{"id":1,"mediatype":"unknown"}]}"#,
    ] {
        assert!(decode_library_page(body).is_err(), "{body}");
    }
}

#[test]
fn pagination_derives_a_next_offset_only_when_the_server_proves_more_items_exist() {
    let page = |pagination: &str| decode_library_page(&format!(r#"{{"movies":[],"pagination": {pagination}}}"#));
    assert_eq!(page(r#"{"offset":0,"limit":1000,"total":1001}"#).unwrap().next_offset, Some(1000));
    assert_eq!(page(r#"{"offset":0,"limit":1000,"total":1000}"#).unwrap().next_offset, None);
    assert!(page(r#"{"has_more":true}"#).is_err());
}

fn item(ids: MdbListIds, title: &str, rank: i32) -> MdbListLibraryItem {
    MdbListLibraryItem {
        r#type: MdbListItemType::Movie,
        media: MdbListMedia { ids, title: Some(title.into()), ..Default::default() },
        description: None,
        genres: Vec::new(),
        listed_at: 0,
        rank: Some(rank),
        release_date: None,
    }
}

fn tmdb_ids(id: i64) -> MdbListIds {
    MdbListIds { tmdb: Some(id), ..Default::default() }
}

fn snapshot_of(lists: Vec<(&str, Vec<MdbListLibraryItem>)>) -> MdbListLibrarySnapshot {
    MdbListLibrarySnapshot {
        items_by_list: OrderedMap(lists.into_iter().map(|(k, v)| (k.to_string(), v)).collect()),
        ..Default::default()
    }
}

#[test]
fn projection_merges_aliases_across_lists_preserving_order_and_movie_show_identity() {
    let movie = item(tmdb_ids(1), "Movie", 4);
    let mut aliased = item(
        MdbListIds {
            imdb: Some("tt1".into()),
            tmdb: Some(1),
            tvdb: Some(3),
            trakt: Some(4),
            mdblist: Some("a1".into()),
        },
        "Movie",
        8,
    );
    aliased.r#type = MdbListItemType::Movie;
    let mut show = item(tmdb_ids(1), "Show", 4);
    show.r#type = MdbListItemType::Show;
    let projection = MdbListLibraryProjection::new(&snapshot_of(vec![
        (WATCHLIST_KEY, vec![movie, show]),
        (LIST_KEY, vec![aliased]),
    ]));
    assert_eq!(projection.entries.len(), 2);
    let entry = projection.entries.iter().find(|e| e.r#type == "movie").expect("movie").clone();
    assert_eq!(entry.id, "tt1");
    assert_eq!(entry.tracking_provider_item_id.as_deref(), Some("a1"));
    assert_eq!(
        entry.list_ranks.iter().map(|(k, v)| (k.as_str(), *v)).collect::<BTreeSet<_>>(),
        BTreeSet::from([(WATCHLIST_KEY, 0), (LIST_KEY, 0)])
    );
    let both: BTreeSet<String> = [WATCHLIST_KEY, LIST_KEY].iter().map(|s| s.to_string()).collect();
    for alias in ["tt1", "imdb:tt1", "tmdb:1", "tvdb:3", "trakt:4", "mdblist:a1"] {
        assert_eq!(projection.membership(alias, "movie"), both, "{alias}");
        assert_eq!(projection.find(alias, Some("movie")), Some(entry.clone()), "{alias}");
        assert_eq!(projection.find(alias, Some("episode")), None, "{alias}");
    }
    assert_eq!(projection.membership("tmdb:1", "anime"), BTreeSet::from([WATCHLIST_KEY.to_string()]));
    assert!(projection.membership("tt1", "series").is_empty());
    assert_eq!(projection.find("tmdb:1", Some("anime")).map(|e| e.name), Some("Show".to_string()));
}

const RANKED: &str = r#"[
    {"id":1,"mediatype":"movie","title":"Zulu","rank":0,"added_at":null},
    {"id":1,"mediatype":"show","title":"Alpha","rank":1,"added_at":null},
    {"id":2,"mediatype":"movie","title":"Bravo","rank":2,"added_at":null}
]"#;

fn ranks(items: Vec<MdbListLibraryItem>) -> Vec<Option<i32>> {
    MdbListLibraryProjection::new(&snapshot_of(vec![(LIST_KEY, items)]))
        .entries
        .iter()
        .map(|e| e.list_ranks.get(LIST_KEY).copied())
        .collect()
}

#[test]
fn zero_based_provider_ranks_survive_decoding_and_projection() {
    let items = decode_library_page(RANKED).unwrap().items;
    assert_eq!(ranks(items), vec![Some(0), Some(1), Some(2)]);
}

#[test]
fn older_cached_entries_missing_the_first_rank_retain_provider_sequence() {
    let mut items = decode_library_page(RANKED).unwrap().items;
    items[0].rank = None;
    assert_eq!(ranks(items), vec![Some(0), Some(1), Some(2)]);
}

// MdbListMutationTargetTest.kt

fn imdb(id: &str) -> TrackingExternalIds {
    TrackingExternalIds { imdb: Some(id.into()), ..Default::default() }
}

fn reference(kind: TrackingMediaKind, ids: TrackingExternalIds, episode: Option<TrackingEpisode>) -> TrackingMediaReference {
    TrackingMediaReference { kind, title: None, year: None, ids, episode, catalog: None, poster_url: None }
}

fn number(season: Option<i32>, number: i32) -> TrackingEpisode {
    TrackingEpisode { season, number, title: None, tmdb_id: None, tvdb_id: None, uses_tvdb_season_mapping: false }
}

fn movie() -> TrackingMediaReference {
    reference(TrackingMediaKind::Movie, imdb("tt1"), None)
}

fn series() -> TrackingMediaReference {
    reference(TrackingMediaKind::Show, imdb("tt1"), Some(number(Some(1), 2)))
}

fn snapshot() -> MdbListSyncSnapshot {
    MdbListSyncSnapshot::new(42)
}

fn target(reference: &TrackingMediaReference) -> MdbListMutationTarget {
    mutation_target(&snapshot(), reference).expect("target")
}

fn payload(target: MdbListMutationTarget) -> Value {
    let body = history_payload(&[MdbListHistoryChange { target, watched_at: Some(TIME.into()) }]);
    serde_json::from_str(&body).expect("json")
}

fn keys(value: &Value) -> Vec<&str> {
    value.as_object().expect("object").keys().map(String::as_str).collect()
}

#[test]
fn native_mdblist_identifiers_survive_the_provider_neutral_media_boundary() {
    let ids = parse_tracking_external_ids(Some("mdblist:public:1:2"))
        .merge_missing(&TrackingExternalIds { tmdb: Some(50), ..Default::default() });
    assert_eq!(ids.mdblist.as_deref(), Some("public"));
    assert!(ids.has_any());
    assert_eq!(to_mdb_list_ids(&ids).and_then(|i| i.mdblist).as_deref(), Some("public"));
    let body = target(&TrackingMediaReference { ids, ..movie() }).scrobble_body(Some(10.0)).unwrap();
    assert_eq!(body["movie"]["ids"]["mdblist"], json!("public"));
}

#[test]
fn unresolved_anime_identifiers_are_rejected_instead_of_guessed_from_title() {
    let mut anime = reference(
        TrackingMediaKind::Anime,
        TrackingExternalIds { mal: Some(100), ..Default::default() },
        Some(number(None, 1)),
    );
    anime.title = Some("Series".into());
    assert!(mutation_target(&snapshot(), &anime).is_none());
    anime.ids = imdb("tt1");
    assert!(mutation_target(&snapshot(), &anime).is_none());
}

#[test]
fn movie_scrobbles_contain_only_resolvable_media_ids_and_progress() {
    let body = target(&movie()).scrobble_body(Some(12.5)).unwrap();
    assert_eq!(keys(&body).into_iter().collect::<BTreeSet<_>>(), BTreeSet::from(["movie", "progress"]));
    assert_eq!(body["movie"]["ids"]["imdb"], json!("tt1"));
    assert_eq!(body["progress"].as_f64(), Some(12.5));
}

#[test]
fn player_percentages_use_at_most_two_decimals_without_crossing_the_watched_threshold() {
    let samples = [
        (64.321533203125, 64.32),
        (0.20450681447982788, 0.20),
        (50.45989227294922, 50.45),
        (79.999999, 79.99),
        (80.0, 80.0),
        (100.0, 100.0),
    ];
    for reference in [movie(), series()] {
        let target = target(&reference);
        for (progress, expected) in samples {
            let body = target.scrobble_body(Some(progress)).unwrap();
            assert_eq!(body["progress"].as_f64(), Some(expected));
            let encoded = body["progress"].to_string();
            assert!(encoded.split_once('.').map_or(0, |(_, f)| f.len()) <= 2, "{encoded}");
        }
    }
}

#[test]
fn episode_history_sends_episode_ids_separately_from_parent_show_ids() {
    let mut reference = series();
    reference.episode = Some(TrackingEpisode { tvdb_id: Some(700), tmdb_id: Some(600), ..number(Some(1), 2) });
    let body = payload(target(&reference));
    assert_eq!(keys(&body), vec!["episodes"]);
    let items = body["episodes"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["ids"]["tmdb"], json!(600));
    assert_eq!(items[0]["ids"]["tvdb"], json!(700));
    assert!(items[0]["ids"].get("imdb").is_none());
}

#[test]
fn unresolved_episode_ids_use_exact_nested_coordinates_and_never_expand_the_whole_season() {
    let body = payload(target(&series()));
    let shows = body["shows"].as_array().unwrap();
    assert_eq!(shows.len(), 1);
    let seasons = shows[0]["seasons"].as_array().unwrap();
    assert_eq!(seasons.len(), 1);
    let episodes = seasons[0]["episodes"].as_array().unwrap();
    assert_eq!(episodes.len(), 1);
    assert_eq!(shows[0]["ids"]["imdb"], json!("tt1"));
    assert_eq!(seasons[0]["number"], json!(1));
    assert_eq!(episodes[0]["number"], json!(2));
    assert_eq!(episodes[0]["watched_at"], json!(TIME));
    assert!(shows[0].get("watched_at").is_none());
    assert!(seasons[0].get("watched_at").is_none());
}

#[test]
fn known_episode_mapping_resolves_tvdb_coordinates_to_mdblist_coordinates() {
    let known = MdbListWatchedRecord {
        r#type: MdbListItemType::Episode,
        media: MdbListMedia::of(MdbListIds { imdb: Some("tt1".into()), ..Default::default() }),
        watched_at: TIME.into(),
        season: Some(2),
        episode: Some(4),
        episode_title: None,
        episode_tmdb_id: Some(600),
        episode_tvdb_id: Some(700),
    };
    let mut reference = series();
    reference.episode =
        Some(TrackingEpisode { tvdb_id: Some(700), uses_tvdb_season_mapping: true, ..number(Some(1), 15) });
    let mapped = MdbListSyncSnapshot { watched: vec![known], ..snapshot() };
    let resolved = mutation_target(&mapped, &reference).expect("target");
    assert_eq!(resolved.season, Some(2));
    assert_eq!(resolved.episode, Some(4));
    assert!(resolved.scrobble_coordinates_resolved);
    assert_eq!(resolved.episode_tmdb_id, Some(600));
    assert!(!target(&reference).scrobble_coordinates_resolved);
}
