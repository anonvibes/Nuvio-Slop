//! Kotlin MdbListLibraryWriterTest.
use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use super::auth::is_cancelled;
use super::http::{MdbListApiException, MdbListHttpMethod};
use super::library::*;
use super::sync_tests::SyncHarness;
use super::values::*;
use crate::library::LibraryItem;
use crate::tracking::{LibraryListPrivacy, TrackingListManager};

pub(crate) const LIST_KEY: &str = "mdblist:list:7";

pub(crate) fn library_snapshot(now: i64) -> MdbListLibrarySnapshot {
    let mut items = OrderedMap::default();
    items.insert(WATCHLIST_KEY.to_string(), Vec::new());
    items.insert(LIST_KEY.to_string(), Vec::new());
    MdbListLibrarySnapshot {
        lists: vec![MdbListLibraryList {
            id: 7,
            name: "Favourites".into(),
            private: true,
            description: None,
            media_type: None,
            updated_at: Some("v1".into()),
        }],
        items_by_list: items,
        checked_at_epoch_ms: Some(now),
        items_order: 1,
        ..Default::default()
    }
}

pub(crate) fn seed_library(s: &SyncHarness, library: MdbListLibrarySnapshot) {
    let mut snapshot = s.snapshot(42);
    snapshot.library = Some(library);
    s.seed_with(snapshot);
}

fn seeded() -> SyncHarness {
    let s = SyncHarness::new();
    seed_library(&s, library_snapshot(s.h.now()));
    s
}
fn movie() -> LibraryItem {
    serde_json::from_value(serde_json::json!({ "id": "tt1", "type": "movie", "name": "Movie", "tmdbId": 1, "savedAtEpochMs": 0 }))
        .unwrap()
}
fn changes(watchlist: bool, personal: bool) -> BTreeMap<String, bool> {
    BTreeMap::from([(WATCHLIST_KEY.to_string(), watchlist), (LIST_KEY.to_string(), personal)])
}
fn one(key: &str, desired: bool) -> BTreeMap<String, bool> {
    BTreeMap::from([(key.to_string(), desired)])
}
async fn apply(s: &SyncHarness, input: &LibraryItem, changes: BTreeMap<String, bool>) -> anyhow::Result<()> {
    s.h.tracker().library.apply_membership_changes(input, &changes).await
}
fn writer(s: &SyncHarness) -> MdbListLibraryWriter {
    MdbListLibraryWriter { core: s.h.app.core.clone() }
}
fn library(s: &SyncHarness) -> MdbListLibrarySnapshot {
    s.repository().current_snapshot().unwrap().library.clone().expect("a library")
}
fn count(library: &MdbListLibrarySnapshot, key: &str) -> usize {
    library.items_by_list.get(key).expect("a list").len()
}
fn list_ids(library: &MdbListLibrarySnapshot) -> Vec<i64> {
    library.lists.iter().map(|l| l.id).collect()
}

#[tokio::test]
async fn unchecked_destinations_do_not_fail_edits_for_titles_known_only_to_another_provider() {
    let s = seeded();
    let mut unknown = movie();
    unknown.id = "simkl:123".into();
    unknown.r#type = "anime".into();
    unknown.tmdb_id = None;
    apply(&s, &unknown, changes(false, false)).await.unwrap();
    assert_eq!(0, s.h.engine.count());
    assert!(apply(&s, &unknown, changes(true, false)).await.is_err());
    assert_eq!(0, s.h.engine.count());
}

#[tokio::test]
async fn watchlist_and_static_lists_use_their_different_id_payloads_and_retain_other_memberships() {
    for media_type in ["movie", "series", "anime"] {
        let s = seeded();
        let mut input = movie();
        input.r#type = media_type.into();
        let bucket = if media_type == "movie" { "movies" } else { "shows" };
        s.h.ok(r#"{"added":1,"existing":0,"not_found":0}"#);
        s.h.ok(&format!(r#"{{"added":{{"{bucket}":1}},"existing":{{"{bucket}":0}},"not_found":{{"{bucket}":0}}}}"#));
        apply(&s, &input, changes(true, true)).await.unwrap();
        assert_eq!(vec!["/watchlist/items/add", "/lists/7/items/add"], s.h.engine.paths());
        let bodies: Vec<Value> = s.h.engine.requests.lock().iter()
            .map(|r| {
                let body: Value = serde_json::from_str(&r.body).unwrap();
                assert_eq!(1, body[bucket].as_array().unwrap().len());
                body[bucket][0].clone()
            })
            .collect();
        assert_eq!(1, bodies[0]["ids"]["tmdb"]);
        assert_eq!(1, bodies[1]["tmdb"]);
        assert!(bodies[1].get("ids").is_none());
        s.h.ok(r#"{"removed":1,"not_found":0}"#);
        apply(&s, &input, one(WATCHLIST_KEY, false)).await.unwrap();
        let library = library(&s);
        assert_eq!(0, count(&library, WATCHLIST_KEY));
        assert_eq!(1, count(&library, LIST_KEY));
        assert_eq!(3, s.h.engine.count());
    }
}

#[tokio::test]
async fn already_correct_membership_makes_no_network_writes() {
    let s = seeded();
    apply(&s, &movie(), changes(false, false)).await.unwrap();
    assert_eq!(0, s.h.engine.count());
}

#[tokio::test]
async fn server_already_added_receipt_reconciles_stale_local_membership() {
    let s = seeded();
    s.h.ok(r#"{"added":0,"existing":1,"not_found":0}"#);
    apply(&s, &movie(), one(WATCHLIST_KEY, true)).await.unwrap();
    assert_eq!(1, count(&library(&s), WATCHLIST_KEY));
}

#[tokio::test]
async fn partial_success_is_persisted_when_another_list_write_fails_and_is_not_replayed() {
    let s = seeded();
    s.h.ok(r#"{"added":1,"existing":0,"not_found":0}"#);
    s.h.reply(500, "{}");
    let error = apply(&s, &movie(), changes(true, true)).await.err().unwrap();
    assert!(error.is::<MdbListApiException>());
    let library = library(&s);
    assert_eq!(1, count(&library, WATCHLIST_KEY));
    assert_eq!(0, count(&library, LIST_KEY));
    assert!(library.invalidated);
    assert_eq!(2, s.h.engine.count());
    let stored: MdbListSyncSnapshot = serde_json::from_str(&s.stored(1).unwrap()).unwrap();
    assert_eq!(Some(library), stored.library);
}

#[tokio::test]
async fn unresolved_or_malformed_mutation_receipts_do_not_fabricate_membership() {
    for body in ["{}", r#"{"added":0,"existing":0,"not_found":1}"#, r#"{"added":2}"#, r#"{"added":-1,"existing":2}"#] {
        let s = seeded();
        s.h.ok(body);
        let error = apply(&s, &movie(), one(WATCHLIST_KEY, true)).await.err().unwrap();
        assert!(error.is::<MdbListDecodingException>());
        assert_eq!(0, count(&library(&s), WATCHLIST_KEY));
        assert!(library(&s).invalidated);
        assert_eq!(1, s.h.engine.count());
    }
}

#[tokio::test]
async fn foreign_keys_nonexistent_lists_and_incompatible_item_types_are_rejected_before_writes() {
    for key in ["watchlist", "personal:7", "mdblist:list:../8", "mdblist:list:8"] {
        let s = seeded();
        assert!(apply(&s, &movie(), one(key, true)).await.is_err());
        assert_eq!(0, s.h.engine.count());
    }
    let s = SyncHarness::new();
    let mut shows = library_snapshot(s.h.now());
    shows.lists[0].name = "Shows".into();
    shows.lists[0].updated_at = None;
    shows.lists[0].media_type = Some(MdbListItemType::Show);
    seed_library(&s, shows);
    assert!(apply(&s, &movie(), one(LIST_KEY, true)).await.is_err());
    assert_eq!(0, s.h.engine.count());
}

#[tokio::test]
async fn create_rename_privacy_and_delete_update_cached_tabs_after_confirmed_responses() {
    let s = seeded();
    let writer = writer(&s);
    s.h.reply(201, r#"{"id":8,"slug":"new-list"}"#);
    writer.create_list(" New list ", None, LibraryListPrivacy::Private).await.unwrap();
    assert_eq!("New list", library(&s).lists.last().unwrap().name);
    s.h.ok(r#"{"success":true,"id":8,"name":"Renamed","private":false}"#);
    writer.update_list("mdblist:list:8", "Renamed", None, LibraryListPrivacy::Public).await.unwrap();
    assert!(!library(&s).lists.last().unwrap().private);
    s.h.ok(r#"{"success":true,"id":8,"name":"Renamed"}"#);
    writer.delete_list("mdblist:list:8").await.unwrap();
    assert_eq!(vec![7], list_ids(&library(&s)));
    assert!(!library(&s).items_by_list.contains_key("mdblist:list:8"));
    let methods: Vec<MdbListHttpMethod> = s.h.engine.requests.lock().iter().map(|r| r.method).collect();
    assert_eq!(vec![MdbListHttpMethod::Post, MdbListHttpMethod::Put, MdbListHttpMethod::Delete], methods);
    assert_eq!(r#"{"name":"New list","private":true}"#, s.h.engine.request(0).body);
    assert_eq!(3, s.h.engine.count());
}

#[tokio::test]
async fn unsupported_description_privacy_and_ordering_cannot_silently_discard_user_choices() {
    let s = SyncHarness::new();
    let writer = writer(&s);
    assert!(!writer.capabilities().supports_description);
    assert!(!writer.capabilities().supports_reordering);
    for privacy in [LibraryListPrivacy::Link, LibraryListPrivacy::Friends] {
        assert!(writer.create_list("List", None, privacy).await.is_err());
    }
    assert!(writer.create_list("List", Some("Description"), LibraryListPrivacy::Private).await.is_err());
    assert!(writer.create_list(" ", None, LibraryListPrivacy::Private).await.is_err());
    assert!(writer.reorder_lists(&[LIST_KEY.to_string()]).await.is_err());
    assert_eq!(0, s.h.engine.count());
}

#[tokio::test]
async fn account_list_limit_and_forbidden_changes_retain_lists_without_retrying_the_write() {
    for status in [400, 403, 404, 429, 500] {
        let s = seeded();
        let headers: &[(&str, &str)] = if status == 429 { &[("Retry-After", "600")] } else { &[] };
        s.h.engine.reply(status, "{}", headers);
        let error = writer(&s).create_list("List", None, LibraryListPrivacy::Private).await.err().unwrap();
        assert!(error.is::<MdbListApiException>());
        assert_eq!(vec![7], list_ids(&library(&s)));
        assert!(library(&s).invalidated);
        assert_eq!(1, s.h.engine.count());
    }
}

#[tokio::test]
async fn false_or_mismatched_metadata_confirmations_cannot_rename_or_delete_cached_lists() {
    for body in ["{}", r#"{"success":false,"id":7}"#, r#"{"success":true,"id":8}"#] {
        for delete in [true, false] {
            let s = seeded();
            s.h.ok(body);
            let result = if delete {
                writer(&s).delete_list(LIST_KEY).await
            } else {
                writer(&s).update_list(LIST_KEY, "Changed", None, LibraryListPrivacy::Public).await
            };
            assert!(result.err().unwrap().is::<MdbListDecodingException>());
            let library = library(&s);
            assert_eq!(1, library.lists.len());
            assert_eq!("Favourites", library.lists[0].name);
        }
    }
}

#[tokio::test]
async fn concurrent_duplicate_additions_send_one_write_and_keep_one_cached_item() {
    let s = seeded();
    let release = Arc::new(tokio::sync::Notify::new());
    let held = release.clone();
    s.h.engine.intercept(move |_| {
        let held = held.clone();
        Box::pin(async move { held.notified().await })
    });
    s.h.ok(r#"{"added":1,"existing":0,"not_found":0}"#);
    let item = movie();
    let (first, second, ()) = tokio::join!(
        apply(&s, &item, one(WATCHLIST_KEY, true)),
        apply(&s, &item, one(WATCHLIST_KEY, true)),
        async {
            tokio::task::yield_now().await;
            release.notify_one();
        }
    );
    first.unwrap();
    second.unwrap();
    assert_eq!(1, s.h.engine.count());
    assert_eq!(1, count(&library(&s), WATCHLIST_KEY));
}

#[tokio::test]
async fn switching_profiles_after_server_acceptance_cannot_write_the_new_profile_cache() {
    let s = seeded();
    let app = s.h.app.clone();
    let expires = s.h.now() + 120_000;
    s.h.engine.on_request(move |_| {
        let tracker = &app.metadata.mdb_list_tracker;
        tracker.active_profile.set(2);
        tracker.store.select_profile(2);
        let tokens = super::auth::MdbListTokens {
            access_token: "access-one".into(),
            refresh_token: "refresh-one".into(),
            expires_at_epoch_ms: expires,
        };
        tracker.store.authorize(tokens, tracker.store.scope());
        let user = super::auth::MdbListUser { id: Some(84), ..Default::default() };
        tracker.store.save_user(user, tracker.store.scope());
    });
    s.h.reply(201, r#"{"id":8}"#);
    let error = writer(&s).create_list("List", None, LibraryListPrivacy::Private).await.err().unwrap();
    assert!(is_cancelled(&error));
    s.repository().ensure_loaded().await.unwrap();
    let snapshot = s.repository().current_snapshot().unwrap();
    assert_eq!(84, snapshot.account_id);
    assert!(snapshot.library.is_none());
    assert!(s.stored(2).is_none());
    assert_eq!(1, s.h.engine.count());
}

#[tokio::test]
async fn cancellation_invalidates_uncertain_membership_for_later_reconciliation() {
    let s = seeded();
    s.h.engine.intercept(|_| Box::pin(std::future::pending()));
    let item = movie();
    let mut write = Box::pin(apply(&s, &item, changes(true, false)));
    assert!(futures::poll!(write.as_mut()).is_pending());
    drop(write);
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(library(&s).invalidated);
    assert_eq!(0, count(&library(&s), WATCHLIST_KEY));
}
