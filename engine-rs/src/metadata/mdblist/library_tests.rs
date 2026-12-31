//! Kotlin MdbListLibraryServiceTest, MdbListLibrarySorterTest, MdbListTrackingAdaptersTest, MdbListMobileParityTest
//! and the cases of MdbListEpisodeMappingTest that need no TMDB.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::auth::{is_cancelled, MdbListTokens, MdbListUser};
use super::http::MdbListApiException;
use super::library::*;
use super::library_writer_tests::{library_snapshot, seed_library, LIST_KEY};
use super::projection::{in_addon_numbering, EpisodeMappingEntry, MdbListEpisodeMapping, MdbListProgressProjection};
use super::sync::AUTOMATIC_INTERVAL_MS;
use super::sync_tests::{episode, SyncHarness};
use super::values::*;
use crate::content::MetaDetails;
use crate::library::{LibraryItem, LibrarySection, LibrarySortOption, LibrarySourceMode};
use crate::tracking::{
    effective_library_source_mode, effective_watch_progress_source, TrackingEpisode, TrackingExternalIds,
    TrackingLibrarySorter, TrackingLibraryTab, TrackingLibraryTabKind, TrackingMediaKind, TrackingMediaReference,
    TrackingProviderId, TrackingRefreshIntent, TrackingScrobbleAction, TrackingScrobbleEvent,
    TrackingSeekScrobblePolicy, WatchProgressSource,
};
use crate::watch::{watched_item_key, WatchedSyncAdapter};

const EMPTY_LIKED: &str = r#"{"lists":[],"pagination":{"page":1,"limit":100,"offset":0,"total":0,"has_more":false}}"#;
const EMPTY_PAGE: &str = r#"{"movies":[],"shows":[],"pagination":{"offset":0,"limit":1000,"total":0,"has_more":false}}"#;
const MOVIE_PAGE: &str = r#"{"movies":[{"id":278,"imdb_id":"tt0111161","title":"Shawshank","release_year":1994,"rank":1}],"shows":[]}"#;
const SORT_PAGE: &str = r#"[
    {"id":1,"mediatype":"movie","title":"Zulu","rank":0,"added_at":null},
    {"id":1,"mediatype":"show","title":"Alpha","rank":1,"added_at":null},
    {"id":2,"mediatype":"movie","title":"Bravo","rank":2,"added_at":null}
]"#;
const REORDERED: &str = r#"[{"id":2,"mediatype":"movie"},{"id":1,"mediatype":"show"},{"id":1,"mediatype":"movie"}]"#;

fn lists_body(version: Option<&str>) -> String {
    let version = version.map_or("null".to_string(), |v| format!("\"{v}\""));
    format!(
        r#"[{{"id":7,"user_id":42,"name":"Favourites","type":"static","private":true,"items":0,"last_updated_at":{version}}}]"#
    )
}
fn service(s: &SyncHarness) -> &MdbListLibraryService {
    &s.h.tracker().library
}
fn library(s: &SyncHarness) -> MdbListLibrarySnapshot {
    s.repository().current_snapshot().unwrap().library.clone().expect("a library")
}
fn stored_library(s: &SyncHarness) -> MdbListLibrarySnapshot {
    let stored: MdbListSyncSnapshot = serde_json::from_str(&s.stored(1).unwrap()).unwrap();
    stored.library.expect("a stored library")
}
fn seeded_with(library: impl FnOnce(&mut MdbListLibrarySnapshot)) -> SyncHarness {
    let s = SyncHarness::new();
    let mut snapshot = library_snapshot(s.h.now());
    library(&mut snapshot);
    seed_library(&s, snapshot);
    s
}
async fn loaded(s: &SyncHarness) {
    s.repository().ensure_loaded().await.unwrap();
}
fn replies(s: &SyncHarness, bodies: &[&str]) {
    bodies.iter().for_each(|body| s.h.ok(body));
}
async fn user_refresh(s: &SyncHarness) -> anyhow::Result<()> {
    service(s).refresh(TrackingRefreshIntent::UserInitiated).await
}
async fn auto_refresh(s: &SyncHarness) {
    service(s).refresh(TrackingRefreshIntent::Automatic).await.unwrap();
}
fn item(id: &str, kind: &str, name: &str) -> LibraryItem {
    serde_json::from_value(json!({ "id": id, "type": kind, "name": name, "savedAtEpochMs": 0 })).unwrap()
}
fn shawshank() -> LibraryItem {
    item("tt0111161", "movie", "Shawshank")
}
fn page_items(body: &str) -> Vec<MdbListLibraryItem> {
    decode_library_page(body).unwrap().items
}
fn tab_keys(s: &SyncHarness) -> Vec<String> {
    service(s).snapshot().tabs.into_iter().map(|t| t.key).collect()
}
fn list_keys(s: &SyncHarness) -> Vec<BTreeSet<String>> {
    service(s).snapshot().items.into_iter().map(|i| i.list_keys).collect()
}
fn set(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|k| k.to_string()).collect()
}
fn query_of(s: &SyncHarness, index: usize) -> BTreeMap<String, String> {
    s.h.engine.request(index).query.into_iter().collect()
}
fn count_in(library: &MdbListLibrarySnapshot, key: &str) -> usize {
    library.items_by_list.get(key).expect("a list").len()
}
/// Switches to profile 2 (account 84) while the first request is in flight.
fn switch_on_request(s: &SyncHarness) {
    let app = s.h.app.clone();
    let expires = s.h.now() + 120_000;
    s.h.engine.on_request(move |_| {
        let tracker = &app.metadata.mdb_list_tracker;
        tracker.active_profile.set(2);
        tracker.store.select_profile(2);
        let tokens = MdbListTokens {
            access_token: "access-one".into(),
            refresh_token: "refresh-one".into(),
            expires_at_epoch_ms: expires,
        };
        tracker.store.authorize(tokens, tracker.store.scope());
        let user = MdbListUser { id: Some(84), ..Default::default() };
        tracker.store.save_user(user, tracker.store.scope());
    });
}

// ---- MdbListLibraryServiceTest ----

#[tokio::test]
async fn unresolved_provider_ids_do_not_break_the_shared_membership_picker() {
    let s = seeded_with(|_| {});
    let membership = service(&s).membership_snapshot(&item("simkl:123", "anime", "Anime")).await.unwrap();
    assert_eq!(set(&[WATCHLIST_KEY, LIST_KEY]), membership.keys().cloned().collect::<BTreeSet<_>>());
    assert!(membership.values().all(|contained| !contained));
    assert_eq!(0, s.h.engine.count());
}

#[tokio::test]
async fn hidden_lists_are_left_out_of_tabs_items_and_membership_and_are_not_synced() {
    let s = seeded_with(|l| {
        l.items_by_list.remove(LIST_KEY);
        l.hidden_list_keys.insert(LIST_KEY.into());
    });
    loaded(&s).await;
    assert_eq!(vec![WATCHLIST_KEY], tab_keys(&s));
    let option = MdbListLibraryListOption { key: LIST_KEY.into(), name: "Favourites".into(), visible: false };
    assert_eq!(vec![option], library(&s).list_options());
    let membership = service(&s).membership_snapshot(&shawshank()).await.unwrap();
    assert_eq!(vec![WATCHLIST_KEY], membership.keys().map(String::as_str).collect::<Vec<_>>());

    replies(&s, &[&lists_body(Some("v2")), MOVIE_PAGE, "[]", EMPTY_LIKED]);
    user_refresh(&s).await.unwrap();
    assert_eq!(vec!["/lists/user", "/watchlist/items", "/external/lists/user", "/lists/liked"], s.h.engine.paths());
    assert_eq!(set(&[LIST_KEY]), library(&s).hidden_list_keys);
    assert_eq!(vec![set(&[WATCHLIST_KEY])], list_keys(&s));
    assert_eq!(vec![WATCHLIST_KEY], tab_keys(&s));
}

#[tokio::test]
async fn showing_a_hidden_list_loads_its_items_and_hiding_drops_them() {
    let s = seeded_with(|l| {
        l.items_by_list.remove(LIST_KEY);
        l.hidden_list_keys.insert(LIST_KEY.into());
    });
    s.h.ok(MOVIE_PAGE);
    service(&s).set_list_visible(LIST_KEY, true).await.unwrap();
    assert_eq!(vec!["/lists/7/items"], s.h.engine.paths());
    assert_eq!(vec![WATCHLIST_KEY, LIST_KEY], tab_keys(&s));
    let names: Vec<String> = service(&s).snapshot().items.into_iter().map(|i| i.name).collect();
    assert_eq!(vec!["Shawshank"], names);

    service(&s).set_list_visible(LIST_KEY, false).await.unwrap();
    assert_eq!(1, s.h.engine.count());
    assert_eq!(vec![WATCHLIST_KEY], tab_keys(&s));
    assert!(service(&s).snapshot().items.is_empty());
    assert!(library(&s).items_by_list.get(LIST_KEY).is_none());
    assert!(service(&s).set_list_visible(WATCHLIST_KEY, false).await.is_err());
}

#[tokio::test]
async fn cold_library_uses_five_requests_and_persists_them() {
    let s = SyncHarness::new();
    replies(&s, &[&lists_body(Some("v1")), MOVIE_PAGE, EMPTY_PAGE, "[]", EMPTY_LIKED]);
    user_refresh(&s).await.unwrap();
    assert_eq!(
        vec!["/lists/user", "/watchlist/items", "/lists/7/items", "/external/lists/user", "/lists/liked"],
        s.h.engine.paths()
    );
    assert_eq!(Some("false"), query_of(&s, 0).get("unified").map(String::as_str));
    assert_eq!(library(&s), stored_library(&s));
    let names: Vec<String> = service(&s).snapshot().items.into_iter().map(|i| i.name).collect();
    assert_eq!(vec!["Shawshank"], names);
    assert_eq!(2, service(&s).snapshot().tabs.len());
    assert!(s.remote.calls().is_empty());
}

#[tokio::test]
async fn external_lists_become_read_only_tabs_with_their_items() {
    let s = SyncHarness::new();
    let external = r#"[{"id":9,"name":"IMDb Top","source":"imdb","items":1}]"#;
    replies(&s, &["[]", EMPTY_PAGE, external, MOVIE_PAGE, EMPTY_LIKED]);
    user_refresh(&s).await.unwrap();
    assert_eq!(
        vec!["/lists/user", "/watchlist/items", "/external/lists/user", "/external/lists/9/items", "/lists/liked"],
        s.h.engine.paths()
    );
    let tab = service(&s).snapshot().tabs.into_iter().find(|t| t.key == "mdblist:external:9").expect("tab");
    assert_eq!(TrackingLibraryTabKind::External, tab.kind);
    assert_eq!("IMDb Top", tab.title);
    assert!(!tab.is_membership_destination);
    assert_eq!(vec![set(&["mdblist:external:9"])], list_keys(&s));

    let changes = BTreeMap::from([("mdblist:external:9".to_string(), false)]);
    service(&s).apply_membership_changes(&shawshank(), &changes).await.unwrap();
    assert_eq!(5, s.h.engine.count());
}

#[tokio::test]
async fn dynamic_lists_become_read_only_tabs_that_can_be_hidden() {
    let dynamic = |stamp: &str| {
        format!(r#"[{{"id":12,"user_id":42,"type":"dynamic","dynamic":true,"name":"Top Horror","last_updated_at":"{stamp}"}}]"#)
    };
    let key = "mdblist:dynamic:12";
    let s = SyncHarness::new();
    replies(&s, &[&dynamic("d1"), EMPTY_PAGE, MOVIE_PAGE, "[]", EMPTY_LIKED]);
    user_refresh(&s).await.unwrap();
    assert_eq!(
        vec!["/lists/user", "/watchlist/items", "/lists/12/items", "/external/lists/user", "/lists/liked"],
        s.h.engine.paths()
    );
    let tab = service(&s).snapshot().tabs.into_iter().find(|t| t.key == key).expect("tab");
    assert_eq!(TrackingLibraryTabKind::External, tab.kind);
    assert_eq!("Top Horror", tab.title);
    assert!(!tab.is_membership_destination);
    assert_eq!(vec![set(&[key])], list_keys(&s));

    service(&s).apply_membership_changes(&shawshank(), &BTreeMap::from([(key.to_string(), false)])).await.unwrap();
    assert_eq!(5, s.h.engine.count());
    let option = MdbListLibraryListOption { key: key.into(), name: "Top Horror".into(), visible: true };
    assert_eq!(Some(&option), library(&s).list_options().last());
    service(&s).set_list_visible(key, false).await.unwrap();
    assert_eq!(vec![WATCHLIST_KEY], tab_keys(&s));

    replies(&s, &[&dynamic("d2"), EMPTY_PAGE, "[]", EMPTY_LIKED]);
    user_refresh(&s).await.unwrap();
    assert_eq!(
        vec!["/lists/user", "/watchlist/items", "/external/lists/user", "/lists/liked"],
        s.h.engine.paths().split_off(5)
    );
    assert_eq!(set(&[key]), library(&s).hidden_list_keys);
}

#[tokio::test]
async fn unchanged_dynamic_lists_reuse_their_cache() {
    let movie = page_items(MOVIE_PAGE);
    let cached = movie.clone();
    let s = seeded_with(move |l| {
        l.dynamic_lists = vec![MdbListDynamicList {
            id: 12,
            name: "Top Horror".into(),
            description: None,
            media_type: None,
            updated_at: Some("d1".into()),
        }];
        l.items_by_list.insert("mdblist:dynamic:12".into(), cached);
    });
    s.h.advance(AUTOMATIC_INTERVAL_MS);
    let lists = r#"[{"id":7,"user_id":42,"name":"Favourites","type":"static","private":true,"last_updated_at":"v1"},
        {"id":12,"user_id":42,"name":"Top Horror","type":"dynamic","dynamic":true,"last_updated_at":"d1"}]"#;
    replies(&s, &[lists, EMPTY_PAGE, "[]", EMPTY_LIKED]);
    auto_refresh(&s).await;
    assert_eq!(vec!["/lists/user", "/watchlist/items", "/external/lists/user", "/lists/liked"], s.h.engine.paths());
    assert_eq!(Some(&movie), library(&s).items_by_list.get("mdblist:dynamic:12"));
}

#[tokio::test]
async fn liked_lists_become_read_only_tabs_and_keep_their_cache_when_mdblist_cannot_serve_them() {
    let key = "mdblist:liked:79776";
    let s = SyncHarness::new();
    let first = r#"{"lists":[{"id":79776,"user_id":41631,"name":"Best New Shows","last_updated_at":"l1"}],
        "pagination":{"offset":0,"limit":1,"total":2,"has_more":true}}"#;
    replies(&s, &["[]", EMPTY_PAGE, "[]", first, r#"{"lists":[],"pagination":{"has_more":false}}"#, MOVIE_PAGE]);
    user_refresh(&s).await.unwrap();
    assert_eq!(
        vec!["/lists/user", "/watchlist/items", "/external/lists/user", "/lists/liked", "/lists/liked", "/lists/79776/items"],
        s.h.engine.paths()
    );
    assert_eq!(Some("1"), query_of(&s, 4).get("offset").map(String::as_str));
    let tab = service(&s).snapshot().tabs.into_iter().find(|t| t.key == key).expect("tab");
    assert_eq!(TrackingLibraryTabKind::External, tab.kind);
    assert_eq!("Best New Shows", tab.title);
    assert!(!tab.is_membership_destination);
    assert_eq!(vec![set(&[key])], list_keys(&s));

    replies(&s, &["[]", EMPTY_PAGE, "[]"]);
    s.h.reply(404, "{}");
    user_refresh(&s).await.unwrap();
    let library = library(&s);
    assert_eq!(vec![79776], library.liked_lists.iter().map(|l| l.id).collect::<Vec<_>>());
    assert_eq!(1, count_in(&library, key));
}

fn imdb_top() -> MdbListExternalList {
    MdbListExternalList { id: 9, name: "IMDb Top".into(), source: Some("imdb".into()), media_type: None, updated_at: None }
}

#[tokio::test]
async fn hidden_external_lists_stay_hidden_when_mdblist_cannot_serve_them() {
    let s = seeded_with(|l| {
        l.external_lists = vec![imdb_top()];
        l.hidden_list_keys.insert("mdblist:external:9".into());
    });
    replies(&s, &[&lists_body(Some("v1")), EMPTY_PAGE, EMPTY_PAGE]);
    s.h.reply(404, "{}");
    s.h.ok(EMPTY_LIKED);
    user_refresh(&s).await.unwrap();
    let library = library(&s);
    assert_eq!(set(&["mdblist:external:9"]), library.hidden_list_keys);
    assert_eq!(vec![9], library.external_lists.iter().map(|l| l.id).collect::<Vec<_>>());
    let option = MdbListLibraryListOption { key: "mdblist:external:9".into(), name: "IMDb Top".into(), visible: false };
    assert_eq!(Some(&option), library.list_options().last());
}

#[tokio::test]
async fn external_list_failures_keep_the_cached_external_lists() {
    let movie = page_items(MOVIE_PAGE);
    let cached = movie.clone();
    let s = seeded_with(move |l| {
        l.external_lists = vec![imdb_top()];
        l.items_by_list.insert("mdblist:external:9".into(), cached);
    });
    replies(&s, &[&lists_body(Some("v1")), EMPTY_PAGE, EMPTY_PAGE]);
    s.h.reply(404, "{}");
    s.h.ok(EMPTY_LIKED);
    user_refresh(&s).await.unwrap();
    assert_eq!(
        vec!["/lists/user", "/watchlist/items", "/lists/7/items", "/external/lists/user", "/lists/liked"],
        s.h.engine.paths()
    );
    let library = library(&s);
    assert_eq!(vec![9], library.external_lists.iter().map(|l| l.id).collect::<Vec<_>>());
    assert_eq!(Some(&movie), library.items_by_list.get("mdblist:external:9"));
    assert!(tab_keys(&s).iter().any(|k| k == "mdblist:external:9"));
}

#[tokio::test]
async fn cached_library_membership_and_repeated_browsing_make_no_requests() {
    let s = seeded_with(|_| {});
    for _ in 0..5 {
        auto_refresh(&s).await;
        service(&s).membership_snapshot(&item("tt1", "movie", "Movie")).await.unwrap();
        service(&s).snapshot();
    }
    assert_eq!(0, s.h.engine.count());
}

#[tokio::test]
async fn unchanged_list_versions_need_only_metadata_and_watchlist_requests_after_fifteen_minutes() {
    let s = seeded_with(|_| {});
    auto_refresh(&s).await;
    s.h.advance(AUTOMATIC_INTERVAL_MS);
    replies(&s, &[&lists_body(Some("v1")), EMPTY_PAGE, "[]", EMPTY_LIKED]);
    auto_refresh(&s).await;
    assert_eq!(vec!["/lists/user", "/watchlist/items", "/external/lists/user", "/lists/liked"], s.h.engine.paths());
}

#[tokio::test]
async fn libraries_cached_with_an_older_item_order_download_their_lists_once_more() {
    let s = seeded_with(|l| l.items_order = 0);
    replies(&s, &[&lists_body(Some("v1")), EMPTY_PAGE, MOVIE_PAGE, "[]", EMPTY_LIKED]);
    s.h.advance(AUTOMATIC_INTERVAL_MS);
    auto_refresh(&s).await;
    replies(&s, &[&lists_body(Some("v1")), EMPTY_PAGE, "[]", EMPTY_LIKED]);
    s.h.advance(AUTOMATIC_INTERVAL_MS);
    auto_refresh(&s).await;
    assert_eq!(
        vec!["/lists/user", "/watchlist/items", "/lists/7/items", "/external/lists/user", "/lists/liked",
            "/lists/user", "/watchlist/items", "/external/lists/user", "/lists/liked"],
        s.h.engine.paths()
    );
    assert_eq!(1, count_in(&library(&s), LIST_KEY));
}

#[tokio::test]
async fn manual_and_version_changed_refreshes_download_the_list_contents_again() {
    // A manual refresh of an unchanged list ("v1") picks up a new saved sort; changed or missing versions refetch.
    for version in [Some("v1"), Some("v2"), None] {
        let s = seeded_with(|_| {});
        replies(&s, &[&lists_body(version), EMPTY_PAGE, MOVIE_PAGE, "[]", EMPTY_LIKED]);
        user_refresh(&s).await.unwrap();
        assert_eq!(
            vec!["/lists/user", "/watchlist/items", "/lists/7/items", "/external/lists/user", "/lists/liked"],
            s.h.engine.paths()
        );
        assert_eq!(1, count_in(&library(&s), LIST_KEY));
    }
}

#[tokio::test]
async fn removed_or_no_longer_static_lists_disappear_with_their_membership() {
    let movie = page_items(MOVIE_PAGE);
    let s = seeded_with(move |l| l.items_by_list.insert(LIST_KEY.into(), movie));
    let lists = r#"[{"id":7,"type":"feed","dynamic":false,"name":"Changed"}]"#;
    replies(&s, &[lists, EMPTY_PAGE, "[]", EMPTY_LIKED]);
    user_refresh(&s).await.unwrap();
    assert_eq!(vec![WATCHLIST_KEY], tab_keys(&s));
    assert!(service(&s).snapshot().items.is_empty());
}

#[tokio::test]
async fn cursor_and_offset_pagination_preserve_every_page_with_bundled_metadata() {
    for cursor in [true, false] {
        let s = SyncHarness::new();
        let pagination = if cursor {
            r#"{"next_cursor":"page-two","has_more":true}"#
        } else {
            r#"{"offset":0,"limit":1,"total":2}"#
        };
        let first = format!(r#"{{"movies":[{{"id":1}}],"pagination":{pagination}}}"#);
        let second = r#"{"movies":[{"id":2}],"pagination":{"has_more":false}}"#;
        replies(&s, &["[]", &first, second, "[]", EMPTY_LIKED]);
        user_refresh(&s).await.unwrap();
        let tmdb: Vec<Option<i64>> =
            library(&s).items_by_list.get(WATCHLIST_KEY).unwrap().iter().map(|i| i.media.ids.tmdb).collect();
        assert_eq!(vec![Some(1), Some(2)], tmdb);
        let name = if cursor { "cursor" } else { "offset" };
        let expected = if cursor { "page-two" } else { "1" };
        assert_eq!(Some(expected), query_of(&s, 2).get(name).map(String::as_str));
        for index in [1, 2] {
            let q = query_of(&s, index);
            assert_eq!(Some("1000"), q.get("limit").map(String::as_str));
            assert_eq!(Some("poster,description,genres"), q.get("append_to_response").map(String::as_str));
            // No sort, so MDBList applies the sort order saved for the list.
            assert!(!q.contains_key("sort") && !q.contains_key("order"));
        }
    }
}

#[tokio::test]
async fn repeated_cursors_and_unpageable_has_more_headers_never_silently_truncate() {
    let s = SyncHarness::new();
    let same = r#"{"movies":[{"id":1}],"pagination":{"next_cursor":"same"}}"#;
    replies(&s, &["[]", same, same]);
    assert!(user_refresh(&s).await.err().unwrap().is::<MdbListDecodingException>());
    assert_eq!(3, s.h.engine.count());

    drop(s);
    let s = SyncHarness::new();
    s.h.ok("[]");
    s.h.engine.reply(200, EMPTY_PAGE, &[("X-Has-More", "true")]);
    assert!(user_refresh(&s).await.err().unwrap().is::<MdbListDecodingException>());
    assert_eq!(2, s.h.engine.count());
}

#[tokio::test]
async fn failed_refresh_retains_the_entire_cached_library_and_automatic_attempts_back_off() {
    let s = seeded_with(|_| {});
    let before = library_snapshot(s.h.now());
    replies(&s, &[&lists_body(Some("v2")), MOVIE_PAGE, "{}"]);
    assert!(user_refresh(&s).await.err().unwrap().is::<MdbListDecodingException>());
    assert_eq!(before, library(&s));
    for _ in 0..3 {
        auto_refresh(&s).await;
    }
    assert_eq!(3, s.h.engine.count());
    assert!(!service(&s).snapshot().is_loading);
}

#[tokio::test]
async fn rate_limited_refresh_respects_reset_even_when_the_user_requests_another_refresh() {
    let s = seeded_with(|_| {});
    let before = library_snapshot(s.h.now());
    s.h.engine.reply(429, "{}", &[("Retry-After", "3600")]);
    for _ in 0..3 {
        assert!(user_refresh(&s).await.err().unwrap().is::<MdbListApiException>());
    }
    assert_eq!(1, s.h.engine.count());
    assert_eq!(before, library(&s));
}

#[tokio::test]
async fn overlapping_refreshes_coalesce_to_one_request_set() {
    let s = SyncHarness::new();
    let release = Arc::new(tokio::sync::Notify::new());
    let held = release.clone();
    s.h.engine.intercept(move |request| {
        let held = held.clone();
        Box::pin(async move {
            if request.path == "/lists/user" {
                held.notified().await
            }
        })
    });
    replies(&s, &["[]", EMPTY_PAGE, "[]", EMPTY_LIKED]);
    let (first, second, ()) = tokio::join!(user_refresh(&s), user_refresh(&s), async {
        tokio::task::yield_now().await;
        release.notify_one();
    });
    first.unwrap();
    second.unwrap();
    assert_eq!(4, s.h.engine.count());
}

#[tokio::test]
async fn profile_switch_during_refresh_cannot_publish_or_persist_the_previous_account_library() {
    let s = seeded_with(|_| {});
    switch_on_request(&s);
    s.h.ok(&lists_body(Some("v2")));
    let _ = user_refresh(&s).await;
    s.h.engine.on_request(|_| {});
    loaded(&s).await;
    let current = s.repository().current_snapshot().unwrap();
    assert_eq!(84, current.account_id);
    assert!(current.library.is_none());
    assert_eq!(Some("v1".to_string()), stored_library(&s).lists[0].updated_at);
}

#[tokio::test]
async fn disconnect_hides_cached_items_and_membership_before_further_account_requests() {
    let movie = page_items(MOVIE_PAGE);
    let s = seeded_with(move |l| l.items_by_list.insert(WATCHLIST_KEY.into(), movie));
    loaded(&s).await;
    assert_eq!(1, service(&s).snapshot().items.len());
    s.h.store().clear_auth(s.h.scope(), None, None);
    assert!(service(&s).snapshot().items.is_empty());
    assert!(service(&s).snapshot().tabs.is_empty());
    assert!(service(&s).find("tt0111161", Some("movie")).is_none());
    assert_eq!(0, s.h.engine.count());
}

// ---- MdbListLibrarySorterTest ----

fn order_items() -> Vec<MdbListLibraryOrderItem> {
    page_items(SORT_PAGE).into_iter().map(|i| MdbListLibraryOrderItem { r#type: i.r#type, ids: i.media.ids }).collect()
}
/// The library holding only the personal list.
fn only_list(l: &mut MdbListLibrarySnapshot, items: Vec<MdbListLibraryItem>) {
    l.items_by_list = OrderedMap::default();
    l.items_by_list.insert(LIST_KEY.into(), items);
}
fn sorter(s: &SyncHarness) -> MdbListLibrarySorter {
    MdbListLibrarySorter { core: s.h.app.core.clone() }
}
fn keys(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}
fn reversed(values: &[String]) -> Vec<String> {
    values.iter().rev().cloned().collect()
}
async fn first_order(flow: crate::core::StateFlow<Option<Vec<String>>>) -> Vec<String> {
    let mut receiver = flow.subscribe();
    let value = tokio::time::timeout(Duration::from_secs(5), receiver.wait_for(|v| v.is_some()))
        .await
        .expect("an order")
        .expect("flow")
        .clone();
    value.expect("an order")
}
async fn added(s: &SyncHarness, descending: bool) -> Vec<String> {
    first_order(sorter(s).observe_added_order(LIST_KEY, descending)).await
}
async fn order_fails(s: &SyncHarness, descending: bool) {
    let sorter = sorter(s);
    let _flow = sorter.observe_added_order(LIST_KEY, descending);
    let mut failed = sorter.order_failure().expect("failure flow").subscribe();
    tokio::time::timeout(Duration::from_secs(5), failed.wait_for(|f| *f)).await.expect("a failure").expect("flow");
}

#[tokio::test]
async fn each_added_direction_is_fetched_once_and_survives_a_cache_reload() {
    let s = seeded_with(|l| only_list(l, page_items(SORT_PAGE)));
    loaded(&s).await;
    replies(&s, &[SORT_PAGE, REORDERED]);
    let expected = keys(&["movie:tmdb:1", "series:tmdb:1", "movie:tmdb:2"]);
    for _ in 0..3 {
        assert_eq!(expected, added(&s, false).await);
        assert_eq!(reversed(&expected), added(&s, true).await);
    }
    assert_eq!(2, s.h.engine.count());
    assert_eq!(Some("desc"), query_of(&s, 0).get("order").map(String::as_str));
    assert_eq!(Some("asc"), query_of(&s, 1).get("order").map(String::as_str));
    for index in [0, 1] {
        assert_eq!(Some("added"), query_of(&s, index).get("sort").map(String::as_str));
        assert_eq!(Some("true"), query_of(&s, index).get("unified").map(String::as_str));
    }

    let stored = s.stored(1).unwrap();
    let restored = SyncHarness::new();
    restored.seed_with(serde_json::from_str(&stored).unwrap());
    loaded(&restored).await;
    assert_eq!(reversed(&expected), added(&restored, true).await);
    assert_eq!(0, restored.h.engine.count());
}

#[tokio::test]
async fn release_order_is_fetched_once_and_oriented_oldest_first_and_serves_both_directions() {
    for newest_first in [false, true] {
        let s = seeded_with(|l| only_list(l, page_items(SORT_PAGE)));
        loaded(&s).await;
        let mut rows = vec![
            r#"{"id":1,"mediatype":"show","release_year":2026,"release_date":"2026-05-13"}"#,
            r#"{"id":2,"mediatype":"movie"}"#,
            r#"{"id":1,"mediatype":"movie","release_year":2026,"release_date":"2026-09-25"}"#,
        ];
        if newest_first {
            rows.reverse();
        }
        s.h.ok(&format!("[{}]", rows.join(",")));
        let oldest = keys(&["series:tmdb:1", "movie:tmdb:2", "movie:tmdb:1"]);
        for _ in 0..2 {
            assert_eq!(oldest, first_order(sorter(&s).observe_release_order(LIST_KEY, false)).await);
            assert_eq!(reversed(&oldest), first_order(sorter(&s).observe_release_order(LIST_KEY, true)).await);
        }
        assert_eq!(1, s.h.engine.count());
        assert_eq!(Some("released"), query_of(&s, 0).get("sort").map(String::as_str));
        assert_eq!(Some("desc"), query_of(&s, 0).get("order").map(String::as_str));
        let cached = library(&s);
        let cached = cached.added_orders.get(LIST_KEY).unwrap();
        assert_eq!(vec!["released_oldest"], cached.keys().map(String::as_str).collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn unified_order_follows_header_cursors_across_mixed_media_pages() {
    let s = seeded_with(|_| {});
    loaded(&s).await;
    s.h.engine.reply(200, r#"[{"id":1,"mediatype":"show"}]"#, &[("X-Has-More", "true"), ("X-Next-Cursor", "next")]);
    s.h.engine.reply(200, r#"[{"id":1,"mediatype":"movie"}]"#, &[("X-Has-More", "false")]);
    assert_eq!(keys(&["series:tmdb:1", "movie:tmdb:1"]), added(&s, true).await);
    assert_eq!(Some("next"), query_of(&s, 1).get("cursor").map(String::as_str));
    for index in [0, 1] {
        assert_eq!(Some("added"), query_of(&s, index).get("sort").map(String::as_str));
        assert_eq!(Some("asc"), query_of(&s, index).get("order").map(String::as_str));
    }
}

#[tokio::test]
async fn order_identifiers_resolve_to_the_same_aliases_used_by_library_cards() {
    let s = seeded_with(|l| {
        let mut aliased = page_items(SORT_PAGE);
        aliased.iter_mut().for_each(|i| i.media.ids.imdb = i.media.ids.tmdb.map(|id| format!("tt{id}")));
        only_list(l, aliased);
    });
    loaded(&s).await;
    s.h.ok(SORT_PAGE);
    assert_eq!(keys(&["movie:tt1", "series:tt1", "movie:tt2"]), added(&s, false).await);
}

#[tokio::test]
async fn additional_identifiers_in_sort_responses_do_not_change_existing_card_keys() {
    let s = seeded_with(|l| only_list(l, page_items(SORT_PAGE)));
    loaded(&s).await;
    s.h.ok(r#"[{"id":1,"imdb_id":"tt1","mediatype":"movie"}]"#);
    assert_eq!(keys(&["movie:tmdb:1"]), added(&s, false).await);
}

#[tokio::test]
async fn failed_later_page_never_caches_a_partial_order() {
    let s = seeded_with(|l| {
        l.added_orders.insert(LIST_KEY.into(), BTreeMap::from([("desc".to_string(), order_items())]));
    });
    loaded(&s).await;
    let before = library(&s);
    s.h.engine.reply(200, SORT_PAGE, &[("X-Next-Cursor", "next")]);
    s.h.ok("{}");
    order_fails(&s, true).await;
    assert_eq!(before, library(&s));
}

#[tokio::test]
async fn concurrent_requests_for_the_same_order_share_the_cache_fill() {
    let s = seeded_with(|_| {});
    loaded(&s).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let held = release.clone();
    s.h.engine.intercept(move |_| {
        let held = held.clone();
        Box::pin(async move { held.notified().await })
    });
    s.h.ok(SORT_PAGE);
    let (first, second, ()) = tokio::join!(added(&s, true), added(&s, true), async {
        tokio::task::yield_now().await;
        release.notify_one();
    });
    assert_eq!(first, second);
    assert_eq!(1, s.h.engine.count());
}

#[tokio::test]
async fn refresh_keeps_unchanged_static_orders_and_invalidates_watchlist_and_changed_lists() {
    let mut backwards = order_items();
    backwards.reverse();
    let orders = BTreeMap::from([("asc".to_string(), order_items()), ("desc".to_string(), backwards)]);
    let seeded = orders.clone();
    let s = seeded_with(move |l| {
        l.added_orders.insert(WATCHLIST_KEY.into(), seeded.clone());
        l.added_orders.insert(LIST_KEY.into(), seeded);
    });
    replies(&s, &[&lists_body(Some("v1")), EMPTY_PAGE, SORT_PAGE, "[]", EMPTY_LIKED]);
    user_refresh(&s).await.unwrap();
    let kept = library(&s);
    assert!(kept.added_orders.get(WATCHLIST_KEY).is_none());
    assert_eq!(Some(&orders), kept.added_orders.get(LIST_KEY));
    replies(&s, &[&lists_body(Some("v2")), EMPTY_PAGE, SORT_PAGE, "[]", EMPTY_LIKED]);
    user_refresh(&s).await.unwrap();
    assert!(library(&s).added_orders.iter().next().is_none());
}

#[tokio::test]
async fn membership_writes_invalidate_only_the_changed_list_order() {
    let orders = BTreeMap::from([("asc".to_string(), order_items())]);
    let seeded = orders.clone();
    let s = seeded_with(move |l| {
        l.added_orders.insert(WATCHLIST_KEY.into(), seeded.clone());
        l.added_orders.insert(LIST_KEY.into(), seeded);
    });
    s.h.ok(r#"{"added":{"movies":1}}"#);
    let changes = BTreeMap::from([(LIST_KEY.to_string(), true)]);
    service(&s).apply_membership_changes(&item("tmdb:1", "movie", "Movie"), &changes).await.unwrap();
    let library = library(&s);
    assert_eq!(Some(&orders), library.added_orders.get(WATCHLIST_KEY));
    assert!(library.added_orders.get(LIST_KEY).is_none());
}

#[tokio::test]
async fn active_order_reloads_automatically_after_a_list_version_changes() {
    let s = seeded_with(|l| {
        only_list(l, page_items(SORT_PAGE));
        l.added_orders.insert(LIST_KEY.into(), BTreeMap::from([("asc".to_string(), order_items())]));
    });
    loaded(&s).await;
    let flow = sorter(&s).observe_added_order(LIST_KEY, true);
    assert_eq!(keys(&["movie:tmdb:1", "series:tmdb:1", "movie:tmdb:2"]), first_order(flow.clone()).await);
    replies(&s, &[&lists_body(Some("v2")), EMPTY_PAGE, SORT_PAGE, "[]", EMPTY_LIKED, REORDERED]);
    user_refresh(&s).await.unwrap();
    let expected = keys(&["movie:tmdb:2", "series:tmdb:1", "movie:tmdb:1"]);
    let mut receiver = flow.subscribe();
    tokio::time::timeout(Duration::from_secs(5), receiver.wait_for(|v| v.as_ref() == Some(&expected)))
        .await
        .expect("the new order")
        .expect("flow");
    assert_eq!(6, s.h.engine.count());
    assert_eq!(Some("added"), query_of(&s, 5).get("sort").map(String::as_str));
}

#[tokio::test]
async fn profile_switch_during_an_order_request_cannot_save_it_to_another_account() {
    let s = seeded_with(|_| {});
    loaded(&s).await;
    s.h.ok(SORT_PAGE);
    switch_on_request(&s);
    order_fails(&s, true).await;
    assert!(stored_library(&s).added_orders.iter().next().is_none());
    assert!(s.stored(2).is_none());
}

// ---- MdbListTrackingAdaptersTest ----

/// The details of the test show are already known and list no episodes, so no add-on or TMDB lookup is made.
fn known_show_without_episodes(s: &SyncHarness) {
    for kind in ["series", "tv"] {
        let meta: MetaDetails = serde_json::from_value(json!({ "id": "tt1", "type": kind, "name": "Show" })).unwrap();
        s.h.app.content.meta_details_repository.cache_for_test(meta);
    }
}
fn watching(season: i32, number: i32) -> SyncHarness {
    let s = SyncHarness::new();
    let mut snapshot = s.snapshot(42);
    snapshot.watched = vec![episode(season, number)];
    s.seed_with(snapshot);
    s
}

#[tokio::test]
async fn progress_and_watched_ports_expose_cached_episodes_and_clear_on_profile_change() {
    let s = watching(1, 1);
    known_show_without_episodes(&s);
    s.h.tracker().register();
    loaded(&s).await;
    let registry = &s.h.app.tracking.tracking_provider_registry;
    let progress = registry.progress_provider(TrackingProviderId::Mdblist).expect("progress");
    let watched = registry.watched_provider(TrackingProviderId::Mdblist).expect("watched");
    let entries = progress.snapshot().entries;
    assert_eq!(1, entries.len());
    assert!(entries[0].is_completed);
    assert!(progress.owns_completed_history_projection());
    let siblings: HashSet<String> = ["tt1", "imdb:tt1", "tmdb:1"].iter().map(|v| v.to_string()).collect();
    assert_eq!(Some(&siblings), progress.show_id_siblings().get("tt1"));
    let items = watched.pull(1, 100).await.unwrap();
    assert_eq!(1, items.len());
    assert_eq!(Some("tt1:1:1".to_string()), items[0].video_id);
    let extra = watched.pull_extra_watched_keys(1).await.unwrap();
    assert!(extra.contains(&watched_item_key("series", "tmdb:1", Some(1), Some(1))));
    s.switch(2, Some(99));
    assert!(progress.snapshot().entries.is_empty());
    assert!(is_cancelled(&watched.pull(1, 100).await.err().unwrap()));
}

#[tokio::test]
async fn shared_scrobbler_uses_the_seek_policy_and_rejects_the_wrong_profile_before_writing() {
    let s = SyncHarness::new();
    s.h.tracker().register();
    let scrobbler = s.h.app.tracking.tracking_provider_registry.scrobbler(TrackingProviderId::Mdblist).expect("scrobbler");
    assert_eq!(TrackingSeekScrobblePolicy::StopAndRestart, scrobbler.seek_scrobble_policy());
    let event = TrackingScrobbleEvent {
        media: TrackingMediaReference {
            kind: TrackingMediaKind::Movie,
            title: None,
            year: None,
            ids: TrackingExternalIds { tmdb: Some(1), ..Default::default() },
            episode: None::<TrackingEpisode>,
            catalog: None,
            poster_url: None,
        },
        progress_percent: 50.45989227294922,
    };
    let error = scrobbler.scrobble(2, TrackingScrobbleAction::Pause, &event).await.err().unwrap();
    assert!(is_cancelled(&error));
    assert_eq!(0, s.h.engine.count());
    s.h.ok(r#"{"id":7,"action":"pause","progress":50.45,"paused_at":"2026-09-06T00:00:00Z"}"#);
    scrobbler.scrobble(1, TrackingScrobbleAction::Pause, &event).await.unwrap();
    assert_eq!(1, s.h.engine.count());
    let body: Value = serde_json::from_str(&s.h.engine.request(0).body).unwrap();
    assert!((body["progress"].as_f64().unwrap() - 50.45).abs() < 1e-4);
    assert_eq!(Some(50.45), s.repository().current_projection().progress[0].progress_percent);
}

#[tokio::test]
async fn library_port_retains_distinct_tabs_and_honors_membership_profile() {
    let s = seeded_with(|_| {});
    s.h.tracker().register();
    loaded(&s).await;
    let provider =
        s.h.app.tracking.tracking_provider_registry.library_provider(TrackingProviderId::Mdblist).expect("library");
    let tabs: Vec<String> = provider.snapshot().tabs.into_iter().map(|t| t.key).collect();
    assert_eq!(vec![WATCHLIST_KEY, LIST_KEY], tabs);
    assert_eq!(Some(&true), provider.toggled_default_membership(&BTreeMap::new()).get(WATCHLIST_KEY));
    let changes = BTreeMap::from([(WATCHLIST_KEY.to_string(), true)]);
    let result = provider.apply_membership(2, &item("tt1", "movie", "Movie"), &changes, false).await;
    assert!(is_cancelled(&result.err().unwrap()));
    assert_eq!(0, s.h.engine.count());
}

// ---- MdbListEpisodeMappingTest (the cases that need no TMDB) ----

fn entry(season: i32, episode: i32, title: Option<&str>, video_id: Option<String>) -> EpisodeMappingEntry {
    EpisodeMappingEntry { season, episode, title: title.map(str::to_string), video_id }
}
/// The add-on splits into seasons of 24 and 23 what TMDB lists as one season of 47.
fn split_show() -> Arc<MdbListEpisodeMapping> {
    let addon: Vec<EpisodeMappingEntry> = [(1, 24), (2, 23)]
        .into_iter()
        .flat_map(|(s, n)| (1..=n).map(move |e| entry(s, e, None, Some(format!("tt1:{s}:{e}")))))
        .collect();
    let tmdb: Vec<EpisodeMappingEntry> = (1..=47).map(|e| entry(1, e, None, None)).collect();
    Arc::new(MdbListEpisodeMapping::between(&addon, &tmdb))
}
fn numbers(entry: Option<&EpisodeMappingEntry>) -> Option<(i32, i32)> {
    entry.map(|e| (e.season, e.episode))
}
fn projection_of(watched: Vec<MdbListWatchedRecord>) -> MdbListProgressProjection {
    MdbListProgressProjection::new(&MdbListSyncSnapshot { watched, ..MdbListSyncSnapshot::new(42) })
}

#[test]
fn episodes_move_between_one_tmdb_season_and_the_addons_two_seasons() {
    let mapping = split_show();
    assert!(mapping.remaps());
    assert_eq!(Some(&entry(2, 11, None, Some("tt1:2:11".into()))), mapping.to_addon(1, 35));
    assert_eq!(Some((1, 35)), numbers(mapping.to_tmdb(2, 11, None)));
    assert_eq!(Some((1, 35)), numbers(mapping.to_tmdb(9, 9, Some("tt1:2:11"))));
    assert_eq!(Some((1, 24)), numbers(mapping.to_tmdb(1, 24, None)));
}

#[test]
fn episodes_match_by_title_before_position() {
    let titled = |s, e, t| entry(s, e, Some(t), None);
    let mapping = MdbListEpisodeMapping::between(
        &[titled(1, 1, "Arrival"), titled(1, 2, "Departure"), titled(2, 1, "Return"), titled(2, 2, "Farewell")],
        &[titled(1, 1, "Arrival"), titled(1, 2, "Return"), titled(1, 3, "Farewell")],
    );
    assert_eq!(Some((2, 1)), numbers(mapping.to_addon(1, 2)));
    assert_eq!(Some((1, 3)), numbers(mapping.to_tmdb(2, 2, None)));
}

#[test]
fn watched_episodes_next_up_seeds_and_specials_come_in_the_addons_numbering() {
    let mapping = split_show();
    let projection = projection_of(vec![episode(1, 35)]);
    let watched = projection.watched_items(&|_| Some(mapping.clone()));
    assert_eq!(Some("tt1:2:11".to_string()), watched[0].video_id);
    let extra = projection.watched_keys(&|_| Some(mapping.clone()));
    assert!(extra.contains(&watched_item_key("series", "tmdb:1", Some(2), Some(11))));
    assert!(!extra.contains(&watched_item_key("series", "tt1", Some(1), Some(35))));
    let seed = in_addon_numbering(projection.next_up_seeds[0].clone(), &mapping);
    assert_eq!((Some(2), Some(11)), (seed.season_number, seed.episode_number));
    assert_eq!("tt1:2:11", seed.video_id);

    let specials = projection_of(vec![episode(0, 1)]).watched_items(&|_| Some(mapping.clone()));
    assert_eq!(Some("tt1:0:1".to_string()), specials[0].video_id);
}

#[tokio::test]
async fn missing_addon_episodes_leave_the_mapping_unresolved() {
    let s = SyncHarness::new();
    known_show_without_episodes(&s);
    let mappings = &s.h.tracker().episode_mappings;
    assert!(mappings.resolve("tt1", &MdbListProgressProjection::empty()).await.is_none());
    assert!(mappings.cached("tt1").is_none());
}

// ---- MdbListMobileParityTest ----

#[test]
fn library_ranks_are_specific_to_each_list() {
    let ranked = |id: &str, a: i32, b: i32| -> LibraryItem {
        serde_json::from_value(json!({ "id": id, "type": "movie", "name": id, "listRanks": { "a": a, "b": b },
            "savedAtEpochMs": 0 }))
        .unwrap()
    };
    let items = vec![ranked("tt1", 1, 2), ranked("tt2", 2, 1)];
    let section = |key: &str| LibrarySection { r#type: key.into(), display_title: key.to_uppercase(), items: items.clone() };
    let sorted = crate::library::sort_library_sections(
        &[section("a"), section("b")],
        LibrarySortOption::DEFAULT,
        LibrarySourceMode::Mdblist,
        &HashMap::new(),
    );
    let ids = |i: usize| sorted[i].items.iter().map(|item| item.id.as_str()).collect::<Vec<_>>();
    assert_eq!(vec!["tt1", "tt2"], ids(0));
    assert_eq!(vec!["tt2", "tt1"], ids(1));
}

#[test]
fn sources_remain_independent_and_same_named_destinations_identify_the_provider() {
    let mdblist = |id: TrackingProviderId| id == TrackingProviderId::Mdblist;
    assert_eq!(LibrarySourceMode::Mdblist, effective_library_source_mode(LibrarySourceMode::Mdblist, mdblist));
    assert_eq!(WatchProgressSource::NuvioSync, effective_watch_progress_source(WatchProgressSource::Mdblist, |_| false));
    assert_eq!(WatchProgressSource::Mdblist, effective_watch_progress_source(WatchProgressSource::Mdblist, mdblist));
    let names: Vec<String> = [TrackingProviderId::Simkl, TrackingProviderId::Mdblist]
        .into_iter()
        .map(|id| {
            TrackingLibraryTab {
                key: "watchlist".into(),
                title: "Watchlist".into(),
                provider_id: Some(id),
                kind: TrackingLibraryTabKind::Watchlist,
                selection_group: None,
                supported_content_types: None,
                is_membership_destination: true,
                description: None,
                privacy: None,
            }
            .membership_title()
        })
        .collect();
    assert_eq!(vec!["Simkl \u{b7} Watchlist", "MDBList \u{b7} Watchlist"], names);
}

#[test]
fn next_up_skips_a_dropped_season_and_uses_the_shared_release_policy() {
    let record = episode(1, 1);
    let dropped = MdbListDroppedRecord { ids: record.media.ids.clone(), season: Some(2) };
    let projection = MdbListProgressProjection::new(&MdbListSyncSnapshot {
        watched: vec![record],
        dropped: vec![dropped],
        ..MdbListSyncSnapshot::new(42)
    });
    let meta: MetaDetails = serde_json::from_value(json!({ "id": "tt1", "type": "series", "name": "Show", "videos": [
        { "id": "tt1:1:1", "title": "First", "season": 1, "episode": 1, "released": "2026-01-01" },
        { "id": "tt1:2:1", "title": "Dropped", "season": 2, "episode": 1, "released": "2026-02-01" },
        { "id": "tt1:3:1", "title": "Next", "season": 3, "episode": 1, "released": "2026-03-01" },
    ] }))
    .unwrap();
    let action = meta
        .series_primary_action(&projection.next_up_seeds, &projection.watched_items, "2026-09-06", true, false,
            &BTreeSet::new(), false)
        .expect("action");
    assert_eq!((Some(3), Some(1)), (action.season_number, action.episode_number));
}
