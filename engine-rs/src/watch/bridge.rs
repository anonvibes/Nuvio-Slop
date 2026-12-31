//! Port of desktop-bridge WatchedBridge.kt, OfflinePlaybackSync.kt, PlaybackResumePrompt.kt.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::app::App;
use crate::bridge::{Bridge, BridgeError, CallContext, MethodOptions, Params};
use crate::core::{Core, StateFlow};
use crate::home::MetaPreview;
use crate::library::LibraryWatchedSortOption;

/// WatchedBridge.PAGE_SIZE: titles a row starts with, and how many more each `watched.loadMore` adds.
pub const PAGE_SIZE: i32 = 18;
const RETRY_AFTER_MS: i64 = 60_000;
const MAX_ARTWORK_REQUEST: usize = 60;

const SORT_OPTIONS: [LibraryWatchedSortOption; 3] =
    [LibraryWatchedSortOption::RECENTLY_WATCHED, LibraryWatchedSortOption::OLDEST_WATCHED, LibraryWatchedSortOption::TITLE_ASC];

fn sort_name(option: LibraryWatchedSortOption) -> &'static str {
    match option {
        LibraryWatchedSortOption::RECENTLY_WATCHED => "RECENTLY_WATCHED",
        LibraryWatchedSortOption::OLDEST_WATCHED => "OLDEST_WATCHED",
        LibraryWatchedSortOption::TITLE_ASC => "TITLE_ASC",
    }
}

/// WatchedBridge.SavedArtwork (stored JSON in `nuvio_watched_artwork`).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedArtwork {
    #[serde(default, skip_serializing_if = "Option::is_none")] pub poster: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub background: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub logo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub release_info: Option<String>,
}

/// Kotlin `object WatchedBridge`: methods `watched.snapshot`, `watched.setSort`, `watched.loadMore`, `watched.artwork`.
pub struct WatchedBridge {
    core: Arc<Core>,
    row_limits: parking_lot::Mutex<HashMap<String, i32>>,
    artwork: parking_lot::Mutex<HashMap<String, SavedArtwork>>,
    in_flight: parking_lot::Mutex<HashSet<String>>,
    failed_at: parking_lot::Mutex<HashMap<String, i64>>,
    fetch_limit: Arc<tokio::sync::Semaphore>,
    /// Kotlin `changes`: fires (counter bump) when fetched artwork arrives, so the snapshot is re-emitted.
    pub changes: StateFlow<u64>,
}
impl WatchedBridge {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            row_limits: Default::default(),
            artwork: Default::default(),
            in_flight: Default::default(),
            failed_at: Default::default(),
            fetch_limit: Arc::new(tokio::sync::Semaphore::new(8)),
            changes: StateFlow::new(0),
        }
    }
    fn row_limit(&self, row: &str) -> i32 { self.row_limits.lock().get(row).copied().unwrap_or(PAGE_SIZE) }
    fn store(&self) -> Arc<crate::core::storage::Store> { self.core.storage.store("nuvio_watched_artwork") }

    pub fn snapshot(&self, app: &Arc<App>) -> Value {
        app.watch.watched_repository.ensure_loaded();
        app.watch.watch_progress_repository.ensure_loaded();
        app.library.library_repository.ensure_loaded();
        app.library.library_display_settings_repository.ensure_loaded();
        let watched = app.watch.watched_repository.ui_state.value();
        let sort = app.library.library_display_settings_repository.ui_state.value().watched_sort_option;
        let library_items: Vec<crate::library::LibraryItem> =
            app.library.library_repository.ui_state.value().sections.into_iter().flat_map(|s| s.items).collect();
        let rows = crate::library::build_library_watched_rows(
            &watched.items,
            &app.watch.watch_progress_repository.ui_state.value().entries,
            &library_items,
            sort,
        );
        let movies: Vec<_> = rows.movies.iter().take(self.row_limit("movie").max(0) as usize).collect();
        let series: Vec<_> = rows.series.iter().take(self.row_limit("series").max(0) as usize).collect();
        json!({
            "loading": !watched.is_loaded,
            "sort": sort_name(sort).to_lowercase(),
            "sortOptions": SORT_OPTIONS.iter().map(|o| sort_name(*o).to_lowercase()).collect::<Vec<_>>(),
            "movies": self.row("movie", &movies, rows.movies.len()),
            "series": self.row("series", &series, rows.series.len()),
        })
    }

    fn row(&self, content_type: &str, preview: &[&crate::library::LibraryWatchedEntry], total: usize) -> Value {
        json!({
            "key": format!("watched:{content_type}"),
            "total": total,
            "hasMore": preview.len() < total,
            "items": preview.iter().map(|e| self.media_json(&self.with_saved_artwork(e.to_meta_preview()))).collect::<Vec<_>>(),
        })
    }

    fn request_artwork(&self, app: &Arc<App>, titles: Vec<(String, String)>) {
        let now = crate::core::time::now_millis();
        for (t, id) in titles {
            let key = artwork_key(&t, &id);
            if self.saved(&key).is_some() {
                continue;
            }
            if self.failed_at.lock().get(&key).copied().unwrap_or(0) + RETRY_AFTER_MS > now {
                continue;
            }
            if !self.in_flight.lock().insert(key.clone()) {
                continue;
            }
            let app = app.clone();
            let limit = self.fetch_limit.clone();
            tokio::spawn(async move {
                let meta = {
                    let _permit = limit.acquire().await.ok();
                    app.content.meta_details_repository.fetch_card_artwork(&t, &id).await
                };
                let bridge = &app.watch.watched_bridge;
                match meta {
                    Some(m) if m.poster.as_deref().map(|p| !p.trim().is_empty()).unwrap_or(false) => {
                        bridge.save(&key, &m);
                        bridge.failed_at.lock().remove(&key);
                        bridge.changes.modify(|c| *c = c.wrapping_add(1));
                    }
                    _ => {
                        bridge.failed_at.lock().insert(key.clone(), crate::core::time::now_millis());
                    }
                }
                bridge.in_flight.lock().remove(&key);
            });
        }
    }

    fn saved(&self, key: &str) -> Option<SavedArtwork> {
        if let Some(a) = self.artwork.lock().get(key) {
            return Some(a.clone());
        }
        let decoded = self.store().get_string(key).and_then(|raw| serde_json::from_str::<SavedArtwork>(&raw).ok())?;
        self.artwork.lock().insert(key.to_string(), decoded.clone());
        Some(decoded)
    }

    fn save(&self, key: &str, meta: &crate::content::MetaDetails) {
        let nb = |v: &Option<String>| v.clone().filter(|s| !s.trim().is_empty());
        let value = SavedArtwork {
            poster: nb(&meta.poster),
            background: nb(&meta.background),
            logo: nb(&meta.logo),
            release_info: nb(&meta.release_info),
        };
        self.artwork.lock().insert(key.to_string(), value.clone());
        if let Ok(encoded) = serde_json::to_string(&value) {
            self.store().put_string(key, Some(&encoded));
        }
    }

    /// Kotlin `withSavedArtwork(item: MetaPreview)`; the full-screen Watched list reuses the saved artwork.
    pub fn with_saved_artwork(&self, item: MetaPreview) -> MetaPreview {
        let Some(art) = self.saved(&artwork_key(&item.r#type, &item.id)) else { return item };
        MetaPreview {
            poster: item.poster.clone().or(art.poster),
            banner: item.banner.clone().or(art.background),
            logo: item.logo.clone().or(art.logo),
            release_info: item.release_info.clone().or(art.release_info),
            ..item
        }
    }

    pub fn media_json(&self, item: &MetaPreview) -> Value {
        json!({
            "id": item.id,
            "type": item.r#type,
            "name": item.name,
            "poster": item.poster,
            "rawPoster": item.raw_poster_url,
            "background": item.banner.clone().or_else(|| item.landscape_poster.clone()),
            "logo": item.logo,
            "description": item.description,
            "releaseInfo": item.release_info,
            "rating": item.imdb_rating,
            "genres": item.genres,
        })
    }
}

fn artwork_key(t: &str, id: &str) -> String { format!("{t}:{id}") }

pub fn register_methods(app: &Arc<App>, bridge: &Bridge) {
    let a = app.clone();
    bridge.register("watched.snapshot", MethodOptions::SERIAL, move |_params: Params, _ctx: CallContext| {
        let app = a.clone();
        async move { Ok(app.watch.watched_bridge.snapshot(&app)) }
    });

    let a = app.clone();
    bridge.register("watched.setSort", MethodOptions::SERIAL, move |params: Params, _ctx: CallContext| {
        let app = a.clone();
        async move {
            let sort = params.opt_str("sort").ok_or_else(|| BridgeError::failed("sort is required"))?;
            let option = SORT_OPTIONS
                .iter()
                .copied()
                .find(|o| sort_name(*o).eq_ignore_ascii_case(&sort))
                .ok_or_else(|| BridgeError::failed(format!("Unknown watched sort: {sort}")))?;
            app.library.library_display_settings_repository.set_watched_sort_option(option);
            Ok(app.watch.watched_bridge.snapshot(&app))
        }
    });

    let a = app.clone();
    bridge.register("watched.loadMore", MethodOptions::SERIAL, move |params: Params, _ctx: CallContext| {
        let app = a.clone();
        async move {
            let row = params.opt_str("row");
            let row = match row.as_deref() {
                Some(r @ ("movie" | "series")) => r.to_string(),
                _ => return Err(BridgeError::failed("row must be movie or series")),
            };
            let wb = &app.watch.watched_bridge;
            let next = wb.row_limit(&row) + PAGE_SIZE;
            wb.row_limits.lock().insert(row, next);
            Ok(wb.snapshot(&app))
        }
    });

    // The UI reports the poster-less cards that are on screen; only those are looked up.
    let a = app.clone();
    bridge.register("watched.artwork", MethodOptions::SERIAL, move |params: Params, _ctx: CallContext| {
        let app = a.clone();
        async move {
            let requested: Vec<(String, String)> = params
                .opt_array("items")
                .cloned().unwrap_or_default()
                .iter()
                .filter_map(|el| {
                    let obj = el.as_object()?;
                    let t = obj.get("type").and_then(json_content)?;
                    let id = obj.get("id").and_then(json_content)?;
                    Some((t, id))
                })
                .collect();
            let n = requested.len().min(MAX_ARTWORK_REQUEST);
            app.watch.watched_bridge.request_artwork(&app, requested.into_iter().take(MAX_ARTWORK_REQUEST).collect());
            Ok(json!({ "requested": n }))
        }
    });

    // DesktopBridgeRuntime: the "watched" topic follows the watched, progress, library and sort states
    // and the artwork `changes`.
    let a = app.clone();
    bridge.register_snapshot("watched", move || {
        let app = a.clone();
        async move { Some(app.watch.watched_bridge.snapshot(&app)) }
    });
    fn emit(app: &Arc<App>) { app.core.bridge.emit("watched", app.watch.watched_bridge.snapshot(app)) }
    // Kotlin starts these `later`, after the stored profile is loaded. Only changes are followed here:
    // building a snapshot now would load profile 1 before the remembered profile is restored.
    on_change(app, &app.watch.watched_repository.ui_state, emit);
    on_change(app, &app.watch.watch_progress_repository.ui_state, emit);
    on_change(app, &app.library.library_repository.ui_state, emit);
    on_change(app, &app.library.library_display_settings_repository.ui_state, emit);
    // A Watched row's full list fills from the same saved artwork.
    on_change(app, &app.watch.watched_bridge.changes, |app| {
        emit(app);
        if let Some(catalog) = app.home.catalog_bridge.snapshot("catalog") {
            app.core.bridge.emit("catalog", catalog);
        }
    });
}

/// Runs `then` on every change after the current value, once the screens have their session (Kotlin
/// `later`); changes made while waiting are sent afterwards.
fn on_change<T: Clone + Send + Sync + 'static>(app: &Arc<App>, flow: &StateFlow<T>, then: fn(&Arc<App>)) {
    let mut rx = flow.subscribe();
    let app = app.clone();
    rx.borrow_and_update();
    tokio::spawn(async move {
        app.runtime.desktop_bridge_runtime.wait_for_screens().await;
        while rx.changed().await.is_ok() {
            rx.borrow_and_update();
            then(&app);
        }
    });
}

/// Kotlin `jsonPrimitive.contentOrNull` (strings and other primitives, not null/objects).
fn json_content(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// OfflinePlaybackSync.kt `OfflinePlaybackSyncContext`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct OfflinePlaybackSyncContext { pub online: bool, pub account_id: Option<String>, pub profile_ids: Vec<i32> }

/// OfflinePlaybackSync.kt `startOfflinePlaybackSync` (retry_delay_ms default 30_000): retry saved changes at
/// reconnection/startup and retain failures for later attempts. The Kotlin push lambdas are the two repositories'
/// `pushPendingToCloud`; failures are logged (Kotlin onFailure).
pub fn start_offline_playback_sync(app: &Arc<App>, contexts: StateFlow<OfflinePlaybackSyncContext>, retry_delay_ms: u64) -> tokio::task::JoinHandle<()> {
    let progress_app = app.clone();
    let push_progress: PushPending = Arc::new(move |profile_id: i32, account_id: String| -> PushFuture {
        let app = progress_app.clone();
        Box::pin(async move { app.watch.watch_progress_repository.push_pending_to_cloud(profile_id, &account_id).await })
    });
    let watched_app = app.clone();
    let push_watched: PushPending = Arc::new(move |profile_id: i32, account_id: String| -> PushFuture {
        let app = watched_app.clone();
        Box::pin(async move { app.watch.watched_repository.push_pending_to_cloud(profile_id, &account_id).await })
    });
    run_offline_playback_sync(contexts, retry_delay_ms, push_progress, push_watched)
}

type PushFuture = futures::future::BoxFuture<'static, ()>;
/// Uploads one repository's saved changes for (profile, account).
type PushPending = Arc<dyn Fn(i32, String) -> PushFuture + Send + Sync>;

fn run_offline_playback_sync(
    contexts: StateFlow<OfflinePlaybackSyncContext>,
    retry_delay_ms: u64,
    push_progress: PushPending,
    push_watched: PushPending,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // collectLatest over distinctUntilChanged: a new context cancels the running loop.
        let mut current: Option<tokio::task::JoinHandle<()>> = None;
        let mut last: Option<OfflinePlaybackSyncContext> = None;
        let mut rx = contexts.subscribe();
        loop {
            let context = contexts.value();
            if last.as_ref() != Some(&context) {
                last = Some(context.clone());
                if let Some(h) = current.take() {
                    h.abort();
                }
                if let (Some(account_id), true) = (context.account_id.clone(), context.online) {
                    let push_progress = push_progress.clone();
                    let push_watched = push_watched.clone();
                    let profile_ids = context.profile_ids.clone();
                    current = Some(tokio::spawn(async move {
                        loop {
                            for profile_id in &profile_ids {
                                let p = push_progress(*profile_id, account_id.clone());
                                let w = push_watched(*profile_id, account_id.clone());
                                tokio::join!(p, w);
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(retry_delay_ms)).await;
                        }
                    }));
                }
            }
            if rx.changed().await.is_err() {
                break;
            }
        }
        if let Some(h) = current.take() {
            h.abort();
        }
    })
}

/// PlaybackResumePrompt.kt: shutdown releases the player like Back but keeps the launch marker.
#[derive(Default)]
pub struct PlaybackResumePrompt { preserve_on_exit: std::sync::atomic::AtomicBool }
impl PlaybackResumePrompt {
    pub fn enter(&self, app: &Arc<App>, video_id: &str) { app.watch.resume_prompt_repository.mark_player_entered(video_id) }
    pub fn preserve_for_shutdown(&self) { self.preserve_on_exit.store(true, std::sync::atomic::Ordering::SeqCst) }
    pub fn exit(&self, app: &Arc<App>) { if !self.preserve_on_exit.load(std::sync::atomic::Ordering::SeqCst) { app.watch.resume_prompt_repository.mark_player_exited_normally() } }
}

/// OfflinePlaybackSyncTest.kt. Kotlin steps a virtual clock; here the retry delay is real and short.
#[cfg(test)]
mod offline_playback_sync_tests {
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use parking_lot::Mutex;

    use super::*;

    const RETRY_MS: u64 = 500;
    /// Long enough for two retries to have happened if the loop were still running.
    const TWO_RETRIES: Duration = Duration::from_millis(1_200);

    fn context(online: bool, account_id: Option<&str>, profile_ids: &[i32]) -> OfflinePlaybackSyncContext {
        OfflinePlaybackSyncContext {
            online,
            account_id: account_id.map(str::to_string),
            profile_ids: profile_ids.to_vec(),
        }
    }

    fn push(work: impl Fn(i32, String) -> PushFuture + Send + Sync + 'static) -> PushPending {
        Arc::new(work)
    }

    async fn settle() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    async fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[derive(Default)]
    struct Uploads {
        pending_progress: BTreeSet<i32>,
        pending_watched: BTreeSet<i32>,
        fail: bool,
        failures: usize,
        progress: Vec<i32>,
        watched: Vec<i32>,
    }

    #[tokio::test]
    async fn retries_partial_progress_and_watched_independently_across_all_profiles() {
        let contexts = StateFlow::new(context(false, Some("account"), &[1, 2]));
        let state = Arc::new(Mutex::new(Uploads {
            pending_progress: BTreeSet::from([1, 2]),
            pending_watched: BTreeSet::from([1, 2]),
            fail: true,
            ..Default::default()
        }));
        let progress_state = state.clone();
        let push_progress = push(move |profile, _| {
            let state = progress_state.clone();
            Box::pin(async move {
                let mut state = state.lock();
                if !state.pending_progress.contains(&profile) {
                    return;
                }
                if state.fail {
                    // The upload failed: the change stays pending.
                    state.failures += 1;
                    return;
                }
                state.progress.push(profile);
                state.pending_progress.remove(&profile);
            })
        });
        let watched_state = state.clone();
        let push_watched = push(move |profile, _| {
            let state = watched_state.clone();
            Box::pin(async move {
                let mut state = state.lock();
                if state.pending_watched.remove(&profile) {
                    state.watched.push(profile);
                }
            })
        });
        let job = run_offline_playback_sync(contexts.clone(), RETRY_MS, push_progress, push_watched);

        settle().await;
        assert!(state.lock().watched.is_empty());
        contexts.set(context(true, Some("account"), &[1, 2]));
        wait_until("the first round", || state.lock().failures >= 2).await;
        {
            let mut state = state.lock();
            assert_eq!(state.watched, [1, 2]);
            assert_eq!(state.pending_progress, BTreeSet::from([1, 2]));
            assert_eq!(state.failures, 2);
            state.fail = false;
        }
        wait_until("the retry", || state.lock().progress.len() >= 2).await;
        assert_eq!(state.lock().progress, [1, 2]);
        assert!(state.lock().pending_progress.is_empty());
        tokio::time::sleep(TWO_RETRIES).await;
        assert_eq!(state.lock().progress, [1, 2]);
        assert_eq!(state.lock().watched, [1, 2]);
        job.abort();
    }

    #[tokio::test]
    async fn startup_online_flushes_saved_changes_and_account_change_cancels_old_uploads() {
        let contexts = StateFlow::new(context(true, Some("old"), &[1]));
        let uploads = Arc::new(Mutex::new(Vec::<String>::new()));
        let old_acknowledged = Arc::new(AtomicBool::new(false));
        let seen = uploads.clone();
        let acknowledged = old_acknowledged.clone();
        let push_progress = push(move |_, account| {
            let seen = seen.clone();
            let acknowledged = acknowledged.clone();
            Box::pin(async move {
                seen.lock().push(account.clone());
                if account == "old" {
                    // Never answers.
                    std::future::pending::<()>().await;
                    acknowledged.store(true, Ordering::SeqCst);
                }
            })
        });
        let push_watched = push(|_, _| Box::pin(async {}));
        let job = run_offline_playback_sync(contexts.clone(), RETRY_MS, push_progress, push_watched);

        wait_until("the first upload", || !uploads.lock().is_empty()).await;
        assert_eq!(*uploads.lock(), ["old"]);
        contexts.set(context(true, Some("new"), &[1]));
        wait_until("the new account", || uploads.lock().len() >= 2).await;
        assert_eq!(*uploads.lock(), ["old", "new"]);
        assert!(!old_acknowledged.load(Ordering::SeqCst));
        contexts.set(context(true, None, &[1]));
        tokio::time::sleep(TWO_RETRIES).await;
        assert_eq!(*uploads.lock(), ["old", "new"]);
        job.abort();
    }

    #[tokio::test]
    async fn offline_and_unauthenticated_states_never_upload() {
        let contexts = StateFlow::new(context(true, None, &[1]));
        let uploads = Arc::new(AtomicUsize::new(0));
        let counter = || {
            let uploads = uploads.clone();
            push(move |_, _| {
                let uploads = uploads.clone();
                Box::pin(async move {
                    uploads.fetch_add(1, Ordering::SeqCst);
                })
            })
        };
        let job = run_offline_playback_sync(contexts.clone(), RETRY_MS, counter(), counter());

        settle().await;
        contexts.set(context(false, Some("account"), &[1]));
        tokio::time::sleep(TWO_RETRIES).await;
        assert_eq!(uploads.load(Ordering::SeqCst), 0);
        job.abort();
    }
}

/// PlaybackResumePromptTest.kt.
#[cfg(test)]
mod playback_resume_prompt_tests {
    use super::*;
    use crate::testing::test_app;

    fn saved(app: &Arc<App>) -> Option<String> {
        app.core.storage.store("nuvio_resume_prompt").get_string("last_player_video_id")
    }

    #[tokio::test]
    async fn normal_player_exit_clears_the_saved_video() {
        let app = test_app(None);
        let prompt = PlaybackResumePrompt::default();
        prompt.enter(&app, "episode-2");
        assert_eq!(saved(&app).as_deref(), Some("episode-2"));
        prompt.exit(&app);
        assert_eq!(saved(&app), None);
    }

    #[tokio::test]
    async fn shutting_down_keeps_the_video_through_release_and_repeated_cleanup() {
        let app = test_app(None);
        let prompt = PlaybackResumePrompt::default();
        prompt.enter(&app, "episode-2");
        prompt.preserve_for_shutdown();
        prompt.exit(&app);
        prompt.exit(&app);
        assert_eq!(saved(&app).as_deref(), Some("episode-2"));
    }

    #[tokio::test]
    async fn a_new_player_session_clears_normally_after_an_earlier_shutdown() {
        let app = test_app(None);
        let first = PlaybackResumePrompt::default();
        first.enter(&app, "episode-2");
        first.preserve_for_shutdown();
        first.exit(&app);
        let next = PlaybackResumePrompt::default();
        next.enter(&app, "episode-3");
        next.exit(&app);
        assert_eq!(saved(&app), None);
    }
}
