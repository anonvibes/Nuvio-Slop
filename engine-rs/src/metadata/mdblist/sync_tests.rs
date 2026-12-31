//! Kotlin MdbListSyncEngineTest, MdbListSyncRemoteTest, MdbListSyncRepositoryTest.
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;

use super::auth::*;
use super::http::MdbListApiException;
use super::sync::*;
use super::test_support::*;
use super::values::*;
use crate::core::storage::profile_key;
use crate::core::time::test_clock;
use crate::tracking::TrackingRefreshIntent;

pub(crate) const TIME: &str = "2026-09-06T00:00:00Z";

pub(crate) fn movie_n(id: i64) -> MdbListWatchedRecord {
    MdbListWatchedRecord {
        r#type: MdbListItemType::Movie,
        media: MdbListMedia {
            ids: MdbListIds { imdb: Some(format!("tt{id}")), tmdb: Some(id), ..Default::default() },
            title: Some(format!("Movie {id}")),
            ..Default::default()
        },
        watched_at: TIME.into(),
        season: None,
        episode: None,
        episode_title: None,
        episode_tmdb_id: None,
        episode_tvdb_id: None,
    }
}
pub(crate) fn movie() -> MdbListWatchedRecord {
    movie_n(1)
}
pub(crate) fn episode(season: i32, number: i32) -> MdbListWatchedRecord {
    MdbListWatchedRecord { r#type: MdbListItemType::Episode, season: Some(season), episode: Some(number), ..movie() }
}
pub(crate) fn playback(progress: f32, updated_at: &str) -> MdbListPlayback {
    MdbListPlayback {
        id: Some(7),
        r#type: MdbListItemType::Movie,
        media: movie().media,
        progress,
        updated_at: updated_at.into(),
        season: None,
        episode: None,
        episode_title: None,
        episode_tmdb_id: None,
        episode_tvdb_id: None,
        runtime_minutes: None,
    }
}
fn activities(keys: &[&str]) -> MdbListActivities {
    MdbListActivities { values: keys.iter().map(|k| (k.to_string(), None)).collect(), server_time: TIME.into() }
}

type Hold = Option<Arc<tokio::sync::Notify>>;
type Failure = Option<Arc<dyn Fn() -> anyhow::Error + Send + Sync>>;

#[derive(Default)]
pub(crate) struct Remote {
    pub calls: Mutex<Vec<String>>,
    pub activities: Mutex<Option<MdbListActivities>>,
    pub watched: Mutex<Vec<MdbListWatchedRecord>>,
    pub journal: Mutex<(Vec<MdbListJournalRecord>, bool)>,
    pub ratings: Mutex<Vec<MdbListRatingRecord>>,
    pub fail_playback: Mutex<bool>,
    pub hold: Mutex<Hold>,
    pub error: Mutex<Failure>,
}
impl Remote {
    fn with(keys: &[&str]) -> Self {
        let remote = Self::default();
        *remote.activities.lock() = Some(activities(keys));
        remote
    }
    pub fn call(&self, name: &str) {
        self.calls.lock().push(name.to_string());
    }
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().clone()
    }
    fn set_key(&self, key: &str) {
        self.activities.lock().as_mut().unwrap().values.insert(key.into(), Some(TIME.into()));
    }
}
#[async_trait]
impl MdbListSyncRemote for Remote {
    async fn activities(&self) -> anyhow::Result<MdbListActivities> {
        self.call("activities");
        let hold = self.hold.lock().clone();
        if let Some(hold) = hold {
            hold.notified().await;
            hold.notify_one();
        }
        let error = self.error.lock().clone();
        match error {
            Some(error) => Err(error()),
            None => Ok(self.activities.lock().clone().unwrap()),
        }
    }
    async fn watched(&self) -> anyhow::Result<Vec<MdbListWatchedRecord>> {
        self.call("watched");
        Ok(self.watched.lock().clone())
    }
    async fn journal(&self, since: &str) -> anyhow::Result<MdbListPage<MdbListJournalRecord>> {
        self.call(&format!("journal:{since}"));
        let (items, full) = self.journal.lock().clone();
        let mut page = MdbListPage::of(items);
        page.requires_full_sync = full;
        Ok(page)
    }
    async fn playback(&self) -> anyhow::Result<Vec<MdbListPlayback>> {
        self.call("playback");
        anyhow::ensure!(!*self.fail_playback.lock(), "Offline");
        Ok(Vec::new())
    }
    async fn dropped(&self) -> anyhow::Result<Vec<MdbListDroppedRecord>> {
        self.call("dropped");
        Ok(Vec::new())
    }
    async fn ratings(&self) -> anyhow::Result<Vec<MdbListRatingRecord>> {
        self.call("ratings");
        Ok(self.ratings.lock().clone())
    }
}

// ---- MdbListSyncEngineTest ----

const ALL: [&str; 4] = ["activities", "watched", "playback", "dropped"];

fn engine_remote() -> Remote {
    Remote::with(&["watched_at", "journal_at"])
}
fn engine_snapshot() -> MdbListSyncSnapshot {
    MdbListSyncSnapshot {
        watched: vec![movie()],
        activities: Some(activities(&["watched_at", "journal_at"])),
        watermark: Some(TIME.into()),
        is_initialized: true,
        ..MdbListSyncSnapshot::new(42)
    }
}
async fn sync(remote: &Remote, previous: &MdbListSyncSnapshot) -> anyhow::Result<MdbListSyncSnapshot> {
    synchronize(remote, previous, false).await
}
fn change(id: i64, removed: bool) -> MdbListJournalRecord {
    MdbListJournalRecord {
        r#type: MdbListItemType::Movie,
        ids: MdbListIds { tmdb: Some(id), ..Default::default() },
        removed,
        action_at: TIME.into(),
        watched_at: (!removed).then(|| "2020-01-01T00:00:00Z".to_string()),
        season: None,
        episode: None,
        episode_tmdb_id: None,
        episode_tvdb_id: None,
    }
}
fn tmdb_ids(records: &[MdbListWatchedRecord]) -> Vec<Option<i64>> {
    records.iter().map(|r| r.media.ids.tmdb).collect()
}

#[tokio::test]
async fn bootstrap_fetches_required_buckets_once_and_saves_server_time_rather_than_device_clock() {
    let remote = engine_remote();
    *remote.watched.lock() = vec![movie()];
    test_clock::set(Some(999));
    let result = sync(&remote, &MdbListSyncSnapshot::new(42)).await;
    test_clock::set(None);
    let result = result.unwrap();
    assert_eq!(ALL.to_vec(), remote.calls());
    assert_eq!(Some(TIME.to_string()), result.watermark);
    assert_eq!(Some(999), result.checked_at_epoch_ms);
    assert!(result.is_initialized);
    assert_eq!(vec![movie()], result.watched);
}

#[tokio::test]
async fn unchanged_account_only_requests_activities_and_reuses_data() {
    let previous = engine_snapshot();
    let remote = engine_remote();
    let result = sync(&remote, &previous).await.unwrap();
    assert_eq!(vec!["activities"], remote.calls());
    assert_eq!(previous.watched, result.watched);
    assert_eq!(previous.playback, result.playback);
    assert_eq!(previous.dropped, result.dropped);
}

#[tokio::test]
async fn unrelated_library_activity_never_triggers_a_history_or_playback_request() {
    let remote = engine_remote();
    remote.set_key("watchlisted_at");
    sync(&remote, &engine_snapshot()).await.unwrap();
    assert_eq!(vec!["activities"], remote.calls());
}

#[tokio::test]
async fn watched_changes_fetch_journal_alone_with_previous_server_watermark() {
    let remote = engine_remote();
    remote.set_key("journal_at");
    *remote.journal.lock() = (vec![change(1, true), change(2, false)], false);
    let result = sync(&remote, &engine_snapshot()).await.unwrap();
    assert_eq!(vec!["activities".to_string(), format!("journal:{TIME}")], remote.calls());
    assert_eq!(vec![Some(2)], tmdb_ids(&result.watched));
    assert_eq!("2020-01-01T00:00:00Z", result.watched[0].watched_at);
    assert_eq!(Some(TIME.to_string()), result.watermark);
}

#[tokio::test]
async fn playback_and_dropped_invalidations_refresh_only_their_own_buckets() {
    for (key, expected) in [("paused_at", "playback"), ("episode_paused_at", "playback"), ("dropped_at", "dropped")] {
        let remote = engine_remote();
        remote.set_key(key);
        let result = sync(&remote, &engine_snapshot()).await.unwrap();
        assert_eq!(vec!["activities", expected], remote.calls());
        assert_eq!(1, result.watched.len());
    }
}

#[tokio::test]
async fn expired_or_future_watermarks_use_complete_snapshots_without_journal_replay() {
    for watermark in [None, Some("2026-08-01T00:00:00Z"), Some("2026-09-07T00:00:00Z")] {
        let remote = engine_remote();
        let previous = MdbListSyncSnapshot { watermark: watermark.map(str::to_string), ..engine_snapshot() };
        sync(&remote, &previous).await.unwrap();
        assert_eq!(ALL.to_vec(), remote.calls());
    }
}

#[tokio::test]
async fn server_journal_expiry_falls_back_to_authoritative_watched_replacement() {
    let remote = engine_remote();
    remote.set_key("journal_at");
    *remote.journal.lock() = (Vec::new(), true);
    *remote.watched.lock() = vec![movie_n(2)];
    let result = sync(&remote, &engine_snapshot()).await.unwrap();
    assert_eq!(vec!["activities".to_string(), format!("journal:{TIME}"), "watched".into()], remote.calls());
    assert_eq!(vec![Some(2)], tmdb_ids(&result.watched));
}

#[tokio::test]
async fn failure_after_successful_watched_read_leaves_original_cache_and_watermark_untouched() {
    let original = MdbListSyncSnapshot { is_initialized: false, ..engine_snapshot() };
    let remote = engine_remote();
    *remote.watched.lock() = vec![movie_n(2)];
    *remote.fail_playback.lock() = true;
    assert!(sync(&remote, &original).await.is_err());
    assert_eq!(vec![movie()], original.watched);
    assert_eq!(Some(TIME.to_string()), original.watermark);
    assert!(!original.is_initialized);
}

#[test]
fn journal_aliases_retain_titles_and_episode_metadata_across_identifier_changes() {
    let known = MdbListWatchedRecord { episode_title: Some("Second".into()), episode_tmdb_id: Some(200), ..episode(1, 2) };
    let snapshot = MdbListSyncSnapshot { watched: vec![known], ..engine_snapshot() };
    let update = MdbListJournalRecord {
        r#type: MdbListItemType::Episode,
        ids: MdbListIds { tmdb: Some(1), mdblist: Some("public".into()), ..Default::default() },
        season: Some(1),
        episode: Some(2),
        ..change(1, false)
    };
    let result = apply_journal(&snapshot, vec![update]).unwrap();
    assert_eq!(1, result.len());
    assert_eq!(Some("Movie 1".to_string()), result[0].media.title);
    assert_eq!(Some("tt1".to_string()), result[0].media.ids.imdb);
    assert_eq!(Some("public".to_string()), result[0].media.ids.mdblist);
    assert_eq!(Some("Second".to_string()), result[0].episode_title);
    assert_eq!(Some(200), result[0].episode_tmdb_id);
}

#[test]
fn show_and_season_tombstones_do_not_fabricate_removals_for_unmentioned_episodes() {
    let episode = episode(1, 2);
    let show = MdbListWatchedRecord { r#type: MdbListItemType::Show, season: None, episode: None, ..episode.clone() };
    let season = MdbListWatchedRecord { r#type: MdbListItemType::Season, episode: None, ..episode.clone() };
    let original = MdbListSyncSnapshot { watched: vec![show, season, episode.clone()], ..engine_snapshot() };
    let tombstones = vec![
        MdbListJournalRecord { r#type: MdbListItemType::Show, ..change(1, true) },
        MdbListJournalRecord { r#type: MdbListItemType::Season, season: Some(1), ..change(1, true) },
    ];
    assert_eq!(vec![episode], apply_journal(&original, tombstones).unwrap());
}

#[test]
fn movie_and_show_sharing_a_tmdb_number_remain_separate() {
    let series = MdbListWatchedRecord {
        media: MdbListMedia {
            ids: MdbListIds { tmdb: Some(1), imdb: Some("tt99".into()), ..Default::default() },
            title: Some("Series".into()),
            ..Default::default()
        },
        ..episode(1, 1)
    };
    let normalized = MdbListSyncSnapshot { watched: vec![movie(), series], ..engine_snapshot() }.normalize_media();
    let imdb: Vec<Option<String>> = normalized.watched.iter().map(|r| r.media.ids.imdb.clone()).collect();
    assert_eq!(vec![Some("tt1".to_string()), Some("tt99".to_string())], imdb);
}

// ---- MdbListSyncRemoteTest ----

fn connected() -> Harness {
    let h = Harness::new();
    h.connected();
    h
}
fn http_remote(h: &Harness) -> MdbListHttpSyncRemote {
    MdbListHttpSyncRemote { core: h.app.core.clone(), scope: h.scope() }
}
fn query_of(h: &Harness, index: usize) -> std::collections::BTreeMap<String, String> {
    h.engine.request(index).query.into_iter().collect()
}
fn map(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}
fn movie_page(id: i32, cursor: Option<&str>) -> String {
    let cursor = cursor.map_or("null".to_string(), |c| format!("\"{c}\""));
    format!(r#"{{"movies":[{{"watched_at":"2026-09-01T00:00:00Z","movie":{{"ids":{{"tmdb":{id}}}}}}}],"pagination":{{"next_cursor":{cursor}}}}}"#)
}

#[tokio::test]
async fn watched_cursor_pages_preserve_requested_fields_and_fetch_every_page() {
    let h = connected();
    h.ok(&movie_page(1, Some("opaque+/=")));
    h.ok(&movie_page(2, None));
    let records = http_remote(&h).watched().await.unwrap();
    assert_eq!(vec![Some(1), Some(2)], tmdb_ids(&records));
    assert_eq!(map(&[("append_to_response", "poster"), ("limit", "1000")]), query_of(&h, 0));
    let last = query_of(&h, h.engine.count() - 1);
    assert_eq!("opaque+/=", last["cursor"]);
    assert_eq!("poster", last["append_to_response"]);
    assert!(!last.contains_key("offset"));
}

#[tokio::test]
async fn journal_continuations_never_combine_since_and_cursor_including_filtered_pages() {
    let h = connected();
    h.ok(r#"{"journal":[{"category":"rated"}],"pagination":{"has_more":true,"next_cursor":"next"}}"#);
    h.ok(r#"{"journal":[],"pagination":{"has_more":false}}"#);
    assert!(http_remote(&h).journal("2026-09-01T00:00:00Z").await.unwrap().items.is_empty());
    assert_eq!("2026-09-01T00:00:00Z", query_of(&h, 0)["since"]);
    assert_eq!(map(&[("limit", "1000"), ("cursor", "next")]), query_of(&h, h.engine.count() - 1));
}

#[tokio::test]
async fn expired_journal_can_be_signalled_by_success_or_conflict_and_discards_earlier_pages() {
    for status in [200, 409] {
        let h = connected();
        h.ok(r#"{"journal":[{"category":"watched","item_type":"movie","ids":{"tmdb":1},"status":"removed","action_at":"2026-09-01T00:00:00Z"}],"pagination":{"next_cursor":"next"}}"#);
        h.reply(status, r#"{"requires_full_sync":true}"#);
        let result = http_remote(&h).journal("2026-08-01T00:00:00Z").await.unwrap();
        assert!(result.requires_full_sync);
        assert!(result.items.is_empty());
    }
}

#[tokio::test]
async fn unrelated_journal_conflicts_remain_failures() {
    let h = connected();
    h.reply(409, r#"{"journal":[]}"#);
    let error = http_remote(&h).journal("2026-09-01T00:00:00Z").await.err().unwrap();
    assert!(error.is::<MdbListApiException>());
    assert_eq!(1, h.engine.count());
}

#[tokio::test]
async fn repeated_cursors_stop_without_returning_a_partial_list() {
    let h = connected();
    h.ok(&movie_page(1, Some("same")));
    h.ok(&movie_page(2, Some("same")));
    let error = http_remote(&h).watched().await.err().unwrap();
    assert!(error.is::<MdbListDecodingException>());
    assert_eq!(2, h.engine.count());
}

#[tokio::test]
async fn page_failure_and_profile_change_never_produce_a_partial_result() {
    {
        let h = connected();
        h.ok(&movie_page(1, Some("next")));
        h.reply(403, "{}");
        assert!(http_remote(&h).watched().await.err().unwrap().is::<MdbListApiException>());
    }
    let h = connected();
    let remote = http_remote(&h);
    h.ok(&movie_page(1, Some("next")));
    let app = h.app.clone();
    h.engine.on_request(move |_| app.metadata.mdb_list_tracker.store.select_profile(2));
    assert!(is_cancelled(&remote.watched().await.err().unwrap()));
    assert_eq!(1, h.engine.count());
}

#[tokio::test]
async fn dropped_reads_fetch_both_scopes_with_independent_cursor_streams() {
    let h = connected();
    h.ok(r#"{"shows":[],"pagination":{"next_cursor":"show-page"}}"#);
    h.ok(r#"{"shows":[{"show":{"ids":{"tmdb":1}}}]}"#);
    h.ok(r#"{"seasons":[{"season":{"number":2,"show":{"ids":{"tmdb":1}}}}]}"#);
    let result = http_remote(&h).dropped().await.unwrap();
    assert_eq!(vec![None, Some(2)], result.iter().map(|r| r.season).collect::<Vec<_>>());
    assert_eq!(vec!["/sync/dropped", "/sync/dropped", "/sync/seasons/dropped"], h.engine.paths());
    assert!(!query_of(&h, h.engine.count() - 1).contains_key("cursor"));
}

// ---- MdbListSyncRepositoryTest ----

/// A connected account 42 at TIME with a scripted remote (Kotlin MdbListSyncTestHarness).
pub(crate) struct SyncHarness {
    pub h: Harness,
    pub remote: Arc<Remote>,
}
const STORE: &str = "nuvio_mdblist_sync";
impl SyncHarness {
    pub fn new() -> Self {
        let h = Harness::new();
        h.set_now(timestamp_ms(TIME).unwrap());
        h.connected_with("access-one", "refresh-one", 30 * 24 * 60 * 60 * 1000);
        h.store().save_user(MdbListUser { id: Some(42), username: Some("viewer".into()), ..Default::default() }, h.scope());
        let remote = Arc::new(Remote::with(&["journal_at"]));
        set_sync_remote(Some(remote.clone()));
        Self { h, remote }
    }
    pub fn repository(&self) -> &MdbListSyncRepository {
        &self.h.tracker().sync
    }
    pub fn snapshot(&self, account_id: i64) -> MdbListSyncSnapshot {
        MdbListSyncSnapshot {
            watched: vec![movie()],
            activities: Some(activities(&["journal_at"])),
            watermark: Some(TIME.into()),
            checked_at_epoch_ms: Some(self.h.now()),
            is_initialized: true,
            ..MdbListSyncSnapshot::new(account_id)
        }
    }
    pub fn seed_with(&self, snapshot: MdbListSyncSnapshot) {
        let payload = serde_json::to_string(&snapshot).unwrap();
        self.h.app.core.storage.store(STORE).put_string(&profile_key("mdblist_sync_snapshot", 1), Some(&payload));
    }
    pub fn seed(&self) {
        self.seed_with(self.snapshot(42));
    }
    pub fn stored(&self, profile_id: i32) -> Option<String> {
        self.h.app.core.storage.store(STORE).get_string(&profile_key("mdblist_sync_snapshot", profile_id))
    }
    pub fn switch(&self, profile_id: i32, account_id: Option<i64>) {
        self.h.tracker().active_profile.set(profile_id);
        self.h.store().select_profile(profile_id);
        if let Some(id) = account_id {
            self.h.connected();
            let user = MdbListUser { id: Some(id), username: Some(format!("viewer-{id}")), ..Default::default() };
            self.h.store().save_user(user, self.h.scope());
        }
    }
    async fn refresh(&self, intent: TrackingRefreshIntent) {
        self.repository().refresh(intent).await.unwrap();
    }
    async fn user_refresh(&self) {
        self.refresh(TrackingRefreshIntent::UserInitiated).await;
    }
    async fn automatic(&self) {
        self.refresh(TrackingRefreshIntent::Automatic).await;
    }
    fn state(&self) -> MdbListSyncState {
        self.repository().state.value()
    }
    fn watched(&self) -> Option<Vec<MdbListWatchedRecord>> {
        self.repository().current_snapshot().map(|s| s.watched.clone())
    }
    fn count(&self, name: &str) -> usize {
        self.remote.calls().iter().filter(|c| *c == name).count()
    }
}

#[tokio::test]
async fn cached_account_loads_without_network_and_survives_process_recreation() {
    let s = SyncHarness::new();
    s.seed();
    s.repository().ensure_loaded().await.unwrap();
    assert_eq!(Some(vec![movie()]), s.watched());
    assert!(s.state().has_loaded());
    assert_eq!(0, s.h.engine.count());
    assert!(s.remote.calls().is_empty());
}

#[tokio::test]
async fn cached_data_from_another_account_is_never_exposed() {
    let s = SyncHarness::new();
    s.seed_with(s.snapshot(999));
    s.repository().ensure_loaded().await.unwrap();
    assert_eq!(Some(42), s.repository().current_snapshot().map(|x| x.account_id));
    assert!(s.repository().current_projection().watched_items.is_empty());
    assert!(!s.state().has_loaded());
}

#[tokio::test]
async fn corrupt_snapshot_restarts_bootstrap_without_disconnecting_the_account() {
    let s = SyncHarness::new();
    s.h.app.core.storage.store(STORE).put_string(&profile_key("mdblist_sync_snapshot", 1), Some("broken"));
    s.automatic().await;
    assert!(s.state().has_loaded());
    assert!(s.h.store().state.value().is_authenticated);
    assert_eq!(ALL.to_vec(), s.remote.calls());
}

#[tokio::test]
async fn overlapping_refreshes_join_one_sync_including_manual_refreshes() {
    let s = SyncHarness::new();
    let release = Arc::new(tokio::sync::Notify::new());
    *s.remote.hold.lock() = Some(release.clone());
    tokio::join!(s.user_refresh(), s.user_refresh(), async {
        tokio::task::yield_now().await;
        release.notify_one();
    });
    assert_eq!(1, s.count("activities"));
}

#[tokio::test]
async fn automatic_checks_are_limited_to_fifteen_minutes_while_manual_refresh_can_run_sooner() {
    let s = SyncHarness::new();
    s.automatic().await;
    s.automatic().await;
    s.h.advance(AUTOMATIC_INTERVAL_MS - 1);
    s.automatic().await;
    assert_eq!(1, s.count("activities"));
    s.h.advance(1);
    s.automatic().await;
    s.user_refresh().await;
    assert_eq!(3, s.count("activities"));
}

#[tokio::test]
async fn offline_failures_preserve_cached_history_and_avoid_retry_storms() {
    let s = SyncHarness::new();
    s.seed();
    *s.remote.error.lock() = Some(Arc::new(|| anyhow::anyhow!("Offline")));
    s.user_refresh().await;
    for _ in 0..5 {
        s.automatic().await;
    }
    assert_eq!(1, s.remote.calls().len());
    assert!(s.state().has_loaded());
    assert_eq!(Some(vec![movie()]), s.watched());
    assert_eq!(Some(MdbListSyncError::Unavailable), s.state().error);
    s.h.advance(ERROR_RETRY_MS);
    s.automatic().await;
    assert_eq!(2, s.remote.calls().len());
}

#[tokio::test]
async fn quota_reset_suppresses_both_automatic_and_manual_attempts() {
    let s = SyncHarness::new();
    let reset = s.h.now() + 60_000;
    *s.remote.error.lock() = Some(Arc::new(move || MdbListApiException::new(Some(429), None, Some(reset)).into()));
    s.user_refresh().await;
    s.user_refresh().await;
    assert_eq!(1, s.remote.calls().len());
    *s.remote.error.lock() = None;
    s.h.set_now(reset);
    s.user_refresh().await;
    assert!(s.state().has_loaded());
}

/// Rust reports the cancellation through the state only, so the call itself returns normally.
#[tokio::test]
async fn late_response_after_switching_away_and_back_cannot_overwrite_either_profile() {
    let s = SyncHarness::new();
    s.seed();
    let release = Arc::new(tokio::sync::Notify::new());
    *s.remote.hold.lock() = Some(release.clone());
    let original = s.stored(1);
    tokio::join!(s.user_refresh(), async {
        tokio::task::yield_now().await;
        s.switch(2, Some(84));
        s.switch(1, None);
        release.notify_one();
    });
    s.repository().ensure_loaded().await.unwrap();
    assert_eq!(original, s.stored(1));
    assert!(s.stored(2).is_none());
    assert_eq!(Some(42), s.repository().current_snapshot().map(|x| x.account_id));
}

#[tokio::test]
async fn disconnect_clears_cached_data_and_projections() {
    let s = SyncHarness::new();
    s.seed();
    s.repository().ensure_loaded().await.unwrap();
    s.repository().start();
    tokio::task::yield_now().await;
    s.h.store().clear_auth(s.h.scope(), None, None);
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(s.repository().current_snapshot().is_none());
    assert!(s.stored(1).is_none());
    assert!(s.repository().current_projection().watched_items.is_empty());
}

#[tokio::test]
async fn profile_switch_blocks_writes_even_before_auth_observer_has_caught_up() {
    let s = SyncHarness::new();
    let scope = s.repository().current_scope().unwrap();
    s.h.tracker().active_profile.set(2);
    let result = s
        .repository()
        .mutate(scope, |_| async { Err::<(MdbListSyncSnapshot, ()), _>(anyhow::anyhow!("Must not dispatch")) })
        .await;
    assert!(is_cancelled(&result.err().unwrap()));
    assert_eq!(0, s.h.engine.count());
}

#[tokio::test]
async fn canceled_refresh_clears_its_loading_state() {
    let s = SyncHarness::new();
    *s.remote.hold.lock() = Some(Arc::new(tokio::sync::Notify::new()));
    let mut refresh = Box::pin(s.user_refresh());
    assert!(futures::poll!(refresh.as_mut()).is_pending());
    assert!(s.state().is_loading);
    drop(refresh);
    assert!(!s.state().is_loading);
}

#[tokio::test]
async fn invalidated_bucket_bypasses_freshness_and_only_refetches_the_affected_data() {
    let s = SyncHarness::new();
    s.seed();
    let scope = s.repository().current_scope().unwrap();
    s.repository().invalidate(scope, &[MdbListSyncBucket::Playback]).await.unwrap();
    s.automatic().await;
    assert_eq!(vec!["activities", "playback"], s.remote.calls());
    assert!(s.repository().current_snapshot().unwrap().invalidated_buckets.is_empty());
}
