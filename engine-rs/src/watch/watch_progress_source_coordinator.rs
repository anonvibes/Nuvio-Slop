//! Port of watchprogress/WatchProgressSourceCoordinator.kt (interfaces).
use std::sync::Arc;

use crate::core::{Core, StateFlow};
use crate::tracking::{TrackingProviderId, WatchProgressSource};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct WatchProgressSourceTransitionState {
    pub profile_id: Option<i32>,
    /// Kotlin default DEFAULT_WATCH_PROGRESS_SOURCE.
    pub requested_source: WatchProgressSource,
    /// Kotlin default NUVIO_SYNC.
    pub effective_source: WatchProgressSource,
    pub is_refreshing: bool,
    pub last_refresh_succeeded: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WatchProgressSourceTransitionResult {
    pub requested_source: WatchProgressSource,
    pub effective_source: WatchProgressSource,
    pub progress_refreshed: bool,
    pub watched_history_refreshed: bool,
}
impl WatchProgressSourceTransitionResult {
    pub fn succeeded(&self) -> bool { self.progress_refreshed && self.watched_history_refreshed }
}

/// Kotlin `WatchProgressSourceContext`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SourceContext {
    profile_id: i32,
    requested_source: WatchProgressSource,
    effective_source: WatchProgressSource,
    is_nuvio_authenticated: bool,
}

#[derive(Default)]
struct Inner {
    observe_job: Option<tokio::task::JoinHandle<()>>,
    lifecycle_generation: u64,
    pause_count: u32,
    /// The runner's last successful context.
    last_applied_context: Option<SourceContext>,
}

/// Kotlin `object WatchProgressSourceCoordinator`.
pub struct WatchProgressSourceCoordinator {
    core: Arc<Core>,
    pub ui_state: StateFlow<WatchProgressSourceTransitionState>,
    inner: parking_lot::Mutex<Inner>,
    transition_mutex: tokio::sync::Mutex<()>,
}

/// Stands in for Kotlin's CancellationException: nothing was refreshed.
fn cancelled(context: &SourceContext) -> WatchProgressSourceTransitionResult {
    WatchProgressSourceTransitionResult {
        requested_source: context.requested_source,
        effective_source: context.effective_source,
        progress_refreshed: false,
        watched_history_refreshed: false,
    }
}

impl WatchProgressSourceCoordinator {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(Default::default()),
            inner: Default::default(),
            transition_mutex: Default::default(),
        }
    }

    fn generation(&self) -> u64 {
        self.inner.lock().lifecycle_generation
    }

    pub fn ensure_started(&self) {
        self.ensure_started_for_generation(self.generation());
    }

    fn ensure_started_for_generation(&self, expected_generation: u64) {
        if expected_generation != self.generation() {
            return;
        }
        self.ensure_source_state_loaded();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let mut inner = self.inner.lock();
        if expected_generation != inner.lifecycle_generation {
            return;
        }
        if inner.observe_job.as_ref().is_some_and(|job| !job.is_finished()) {
            return;
        }
        let core = self.core.clone();
        inner.observe_job = Some(runtime.spawn(observe_sources(core)));
    }

    fn ensure_source_state_loaded(&self) {
        let app = self.core.app();
        crate::tracking::ensure_tracking_providers_registered(&app);
        app.tracking.tracking_provider_registry.ensure_loaded();
        app.tracking.tracking_settings_repository.ensure_loaded();
    }

    pub async fn select_source(&self, profile_id: i32, source: WatchProgressSource) -> WatchProgressSourceTransitionResult {
        let generation = self.generation();
        self.ensure_source_state_loaded();
        if generation != self.generation() {
            return cancelled(&self.current_context(profile_id));
        }
        self.core.app().tracking.tracking_settings_repository.set_watch_progress_source(source, Some(profile_id));
        let context = self.current_context(profile_id);
        let result = self.run_transition(context, false, true, Some(generation)).await;
        self.ensure_started_for_generation(generation);
        result
    }

    pub async fn refresh_active_source(&self, profile_id: i32, force: bool) -> WatchProgressSourceTransitionResult {
        let generation = self.generation();
        self.ensure_source_state_loaded();
        let context = self.current_context(profile_id);
        let result = self.run_transition(context, true, force, Some(generation)).await;
        self.ensure_started_for_generation(generation);
        result
    }

    pub async fn refresh_provider_and_active_source<F, Fut>(&self, profile_id: i32, provider_id: TrackingProviderId, refresh_provider: F) -> bool
    where F: FnOnce() -> Fut + Send, Fut: std::future::Future<Output = bool> + Send {
        if !refresh_provider().await {
            return false;
        }
        self.ensure_source_state_loaded();
        if self.current_context(profile_id).effective_source.provider_id() != Some(provider_id) {
            return true;
        }
        self.refresh_active_source(profile_id, false).await.succeeded()
    }

    pub fn clear_local_state(&self) {
        let mut inner = self.inner.lock();
        if let Some(job) = inner.observe_job.take() {
            job.abort();
        }
        inner.lifecycle_generation += 1;
        inner.last_applied_context = None;
        inner.pause_count = 0;
        self.ui_state.set(Default::default());
    }

    pub fn pause_automatic_transitions(&self) {
        self.inner.lock().pause_count += 1;
    }

    pub fn resume_automatic_transitions(&self) {
        {
            let mut inner = self.inner.lock();
            if inner.pause_count == 0 {
                return;
            }
            inner.pause_count -= 1;
            if inner.pause_count > 0 {
                return;
            }
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let core = self.core.clone();
        runtime.spawn(async move {
            let app = core.app();
            let coordinator = &app.watch.watch_progress_source_coordinator;
            let context = coordinator.current_context(coordinator.active_profile_id());
            coordinator.run_transition(context, false, true, None).await;
        });
    }

    fn active_profile_id(&self) -> i32 {
        let app = self.core.app();
        let profiles = &app.account.profile_repository;
        profiles
            .state
            .with(|s| s.active_profile.as_ref().map(|p| p.profile_index))
            .unwrap_or_else(|| profiles.active_profile_id())
    }

    fn current_context(&self, profile_id: i32) -> SourceContext {
        let app = self.core.app();
        let registry = &app.tracking.tracking_provider_registry;
        let requested = app.tracking.tracking_settings_repository.ui_state.value().watch_progress_source;
        let connected = registry.connected_provider_ids_snapshot();
        let effective = crate::tracking::effective_watch_progress_source(requested, |id| {
            connected.contains(&id) && registry.progress_provider(id).is_some() && registry.watched_provider(id).is_some()
        });
        SourceContext {
            profile_id,
            requested_source: requested,
            effective_source: effective,
            is_nuvio_authenticated: matches!(
                app.account.auth_repository.state.value(),
                crate::account::AuthState::Authenticated { is_anonymous: false, .. }
            ),
        }
    }

    async fn run_transition(
        &self,
        context: SourceContext,
        refresh_if_unchanged: bool,
        force_snapshot: bool,
        expected_generation: Option<u64>,
    ) -> WatchProgressSourceTransitionResult {
        let generation = self.generation();
        if expected_generation.is_some_and(|expected| expected != generation) {
            return cancelled(&context);
        }
        let _guard = self.transition_mutex.lock().await;
        let resolved = self.current_context(self.active_profile_id());
        if resolved.profile_id != context.profile_id || generation != self.generation() {
            return cancelled(&context);
        }
        self.ui_state.set(WatchProgressSourceTransitionState {
            profile_id: Some(resolved.profile_id),
            requested_source: resolved.requested_source,
            effective_source: resolved.effective_source,
            is_refreshing: true,
            last_refresh_succeeded: None,
        });
        let result = self.transition(resolved, refresh_if_unchanged, force_snapshot, generation).await;
        if generation != self.generation() {
            return cancelled(&resolved);
        }
        self.ui_state.modify(|state| {
            state.profile_id = Some(resolved.profile_id);
            state.requested_source = result.requested_source;
            state.effective_source = result.effective_source;
            state.is_refreshing = false;
            state.last_refresh_succeeded = Some(result.succeeded());
        });
        if !result.succeeded() {
            tracing::warn!(
                "Source refresh incomplete for profile {}: source={} progress={} watched={}",
                resolved.profile_id,
                resolved.effective_source.name(),
                result.progress_refreshed,
                result.watched_history_refreshed
            );
        }
        result
    }

    /// Kotlin `WatchProgressSourceTransitionRunner.transition` (serialized by the transition mutex).
    async fn transition(
        &self,
        context: SourceContext,
        refresh_if_unchanged: bool,
        force_snapshot: bool,
        generation: u64,
    ) -> WatchProgressSourceTransitionResult {
        let effects = AppEffects(self.core.app());
        transition_sources(&self.inner, &effects, context, refresh_if_unchanged, force_snapshot, generation).await
    }
}

/// What the Kotlin runner is constructed with.
#[async_trait::async_trait]
trait TransitionEffects: Send + Sync {
    fn current_applied_source(&self) -> Option<WatchProgressSource>;
    fn invalidate_cache(&self, profile_id: i32, source: WatchProgressSource);
    fn activate_progress_source(&self, source: WatchProgressSource);
    fn activate_watched_source(&self, source: WatchProgressSource);
    async fn refresh_progress(&self, profile_id: i32, source: WatchProgressSource, source_changed: bool, force: bool) -> bool;
    async fn refresh_watched(&self, profile_id: i32, source: WatchProgressSource, force: bool) -> bool;
}

struct AppEffects(Arc<crate::app::App>);

#[async_trait::async_trait]
impl TransitionEffects for AppEffects {
    fn current_applied_source(&self) -> Option<WatchProgressSource> {
        Some(self.0.watch.watch_progress_repository.active_source_state.value())
    }
    fn invalidate_cache(&self, profile_id: i32, source: WatchProgressSource) {
        self.0.watch.continue_watching_enrichment_cache.invalidate(profile_id, Some(&source));
    }
    fn activate_progress_source(&self, source: WatchProgressSource) {
        self.0.watch.watch_progress_repository.activate_source(source);
    }
    fn activate_watched_source(&self, source: WatchProgressSource) {
        self.0.watch.watched_repository.activate_source(source);
    }
    async fn refresh_progress(&self, profile_id: i32, source: WatchProgressSource, source_changed: bool, force: bool) -> bool {
        self.0.watch.watch_progress_repository.refresh_for_source_changed(source, profile_id, source_changed, force).await
    }
    async fn refresh_watched(&self, profile_id: i32, source: WatchProgressSource, force: bool) -> bool {
        self.0.watch.watched_repository.refresh_for_source(source, profile_id, force).await
    }
}

async fn transition_sources(
    inner: &parking_lot::Mutex<Inner>,
    effects: &dyn TransitionEffects,
    context: SourceContext,
    refresh_if_unchanged: bool,
    force_snapshot: bool,
    generation: u64,
) -> WatchProgressSourceTransitionResult {
    let previous = inner.lock().last_applied_context;
    let source_changed = effects.current_applied_source().is_some_and(|applied| applied != context.effective_source)
        || previous.is_some_and(|p| {
            p.profile_id != context.profile_id || p.effective_source != context.effective_source
        });
    if source_changed {
        effects.invalidate_cache(context.profile_id, context.effective_source);
    }
    effects.activate_watched_source(context.effective_source);
    effects.activate_progress_source(context.effective_source);

    if !refresh_if_unchanged && !source_changed && previous == Some(context) {
        return WatchProgressSourceTransitionResult {
            requested_source: context.requested_source,
            effective_source: context.effective_source,
            progress_refreshed: true,
            watched_history_refreshed: true,
        };
    }

    let (progress_refreshed, watched_history_refreshed) = tokio::join!(
        effects.refresh_progress(context.profile_id, context.effective_source, source_changed, force_snapshot),
        effects.refresh_watched(context.profile_id, context.effective_source, force_snapshot),
    );

    {
        let mut inner = inner.lock();
        // An account reset while refreshing: nothing of this run counts.
        if inner.lifecycle_generation != generation {
            return cancelled(&context);
        }
        if progress_refreshed && watched_history_refreshed {
            inner.last_applied_context = Some(context);
        }
    }
    WatchProgressSourceTransitionResult {
        requested_source: context.requested_source,
        effective_source: context.effective_source,
        progress_refreshed,
        watched_history_refreshed,
    }
}

/// Runs a transition whenever the requested source, connections, sign-in or profile change.
/// A newer context replaces a transition still in flight (Kotlin `collectLatest`).
async fn observe_sources(core: Arc<Core>) {
    let app = core.app();
    let mut settings = app.tracking.tracking_settings_repository.ui_state.subscribe();
    let mut connected = app.tracking.tracking_provider_registry.connected_provider_ids.subscribe();
    let mut auth = app.account.auth_repository.state.subscribe();
    let mut profile = app.account.profile_repository.state.subscribe();
    let mut last: Option<SourceContext> = None;
    let mut running = tokio::task::JoinSet::new();
    loop {
        settings.borrow_and_update();
        connected.borrow_and_update();
        auth.borrow_and_update();
        profile.borrow_and_update();
        let coordinator = &app.watch.watch_progress_source_coordinator;
        let context = coordinator.current_context(coordinator.active_profile_id());
        if last != Some(context) {
            last = Some(context);
            running.abort_all();
            let paused = coordinator.inner.lock().pause_count > 0;
            if !paused {
                let core = core.clone();
                running.spawn(async move {
                    let app = core.app();
                    app.watch.watch_progress_source_coordinator.run_transition(context, false, true, None).await;
                });
            }
        }
        while running.try_join_next().is_some() {}
        let changed = tokio::select! {
            r = settings.changed() => r,
            r = connected.changed() => r,
            r = auth.changed() => r,
            r = profile.changed() => r,
        };
        if changed.is_err() {
            break;
        }
    }
}

/// Kotlin `WatchProgressSourceCoordinatorTest`.
#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use parking_lot::Mutex;

    use super::*;
    use WatchProgressSource::{NuvioSync, Simkl};

    type Call = (i32, WatchProgressSource, bool, bool);

    #[derive(Default)]
    struct Fake {
        /// None = the Kotlin runner's default `currentAppliedSource`.
        applied: Mutex<Option<WatchProgressSource>>,
        follows_applied: bool,
        invalidations: Mutex<Vec<(i32, WatchProgressSource)>>,
        activated_progress: Mutex<Vec<WatchProgressSource>>,
        activated_watched: Mutex<Vec<WatchProgressSource>>,
        progress_refreshes: Mutex<Vec<Call>>,
        watched_refreshes: Mutex<Vec<Call>>,
        refreshed_sources: Mutex<Vec<WatchProgressSource>>,
        watched_failures: AtomicUsize,
        fail_simkl_watched: AtomicBool,
        watched_attempts: AtomicUsize,
        block_progress: AtomicBool,
        started: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }

    #[async_trait::async_trait]
    impl TransitionEffects for Fake {
        fn current_applied_source(&self) -> Option<WatchProgressSource> {
            *self.applied.lock()
        }
        fn invalidate_cache(&self, profile_id: i32, source: WatchProgressSource) {
            self.invalidations.lock().push((profile_id, source));
        }
        fn activate_progress_source(&self, source: WatchProgressSource) {
            if self.follows_applied {
                *self.applied.lock() = Some(source);
            }
            self.activated_progress.lock().push(source);
        }
        fn activate_watched_source(&self, source: WatchProgressSource) {
            self.activated_watched.lock().push(source);
        }
        async fn refresh_progress(&self, profile_id: i32, source: WatchProgressSource, source_changed: bool, force: bool) -> bool {
            self.progress_refreshes.lock().push((profile_id, source, source_changed, force));
            self.refreshed_sources.lock().push(source);
            if self.block_progress.swap(false, Ordering::SeqCst) {
                self.started.notify_one();
                self.release.notified().await;
            }
            true
        }
        async fn refresh_watched(&self, profile_id: i32, source: WatchProgressSource, force: bool) -> bool {
            self.watched_refreshes.lock().push((profile_id, source, false, force));
            self.refreshed_sources.lock().push(source);
            self.watched_attempts.fetch_add(1, Ordering::SeqCst);
            if source == Simkl && self.fail_simkl_watched.load(Ordering::SeqCst) {
                return false;
            }
            self.watched_failures.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_err()
        }
    }

    fn context(source: WatchProgressSource, authenticated: bool) -> SourceContext {
        SourceContext { profile_id: 1, requested_source: source, effective_source: source, is_nuvio_authenticated: authenticated }
    }

    async fn run(
        inner: &Mutex<Inner>,
        fake: &Fake,
        context: SourceContext,
        refresh_if_unchanged: bool,
        force_snapshot: bool,
    ) -> WatchProgressSourceTransitionResult {
        let generation = inner.lock().lifecycle_generation;
        transition_sources(inner, fake, context, refresh_if_unchanged, force_snapshot, generation).await
    }

    fn refresh_count(fake: &Fake) -> usize {
        fake.progress_refreshes.lock().len() + fake.watched_refreshes.lock().len()
    }

    #[tokio::test]
    async fn serialized_transition_uses_latest_source_for_the_same_profile() {
        // Kotlin `resolveSerializedWatchProgressContext`: `run_transition` re-reads the context and drops
        // the queued one when the profile no longer matches.
        let app = crate::testing::test_app(None);
        let coordinator = &app.watch.watch_progress_source_coordinator;
        let profile = coordinator.active_profile_id();
        let current = coordinator.current_context(profile);
        let other_source = if current.effective_source == Simkl { NuvioSync } else { Simkl };
        let queued = SourceContext { requested_source: other_source, effective_source: other_source, ..current };
        let latest = coordinator.run_transition(queued, true, false, None).await;
        assert_eq!(latest.effective_source, current.effective_source);
        assert_eq!(latest.requested_source, current.requested_source);
        let stale = SourceContext { profile_id: profile + 1, ..queued };
        let dropped = coordinator.run_transition(stale, true, false, None).await;
        assert!(!dropped.succeeded());
        assert_eq!(dropped.effective_source, other_source);
    }

    #[tokio::test]
    async fn source_transition_invalidates_target_cache_and_refreshes_both_read_models() {
        let (inner, fake) = (Mutex::new(Inner::default()), Fake::default());
        run(&inner, &fake, context(NuvioSync, true), false, false).await;
        fake.invalidations.lock().clear();
        fake.activated_progress.lock().clear();
        fake.activated_watched.lock().clear();
        fake.progress_refreshes.lock().clear();
        fake.watched_refreshes.lock().clear();

        let result = run(&inner, &fake, context(Simkl, true), true, true).await;

        assert!(result.succeeded());
        assert_eq!(*fake.invalidations.lock(), [(1, Simkl)]);
        assert_eq!(*fake.activated_progress.lock(), [Simkl]);
        assert_eq!(*fake.activated_watched.lock(), [Simkl]);
        assert_eq!(*fake.progress_refreshes.lock(), [(1, Simkl, true, true)]);
        assert_eq!(*fake.watched_refreshes.lock(), [(1, Simkl, false, true)]);
    }

    #[tokio::test]
    async fn first_coordinated_transition_detects_a_different_already_applied_source() {
        let (inner, fake) = (Mutex::new(Inner::default()), Fake::default());
        *fake.applied.lock() = Some(NuvioSync);
        run(&inner, &fake, context(Simkl, true), false, true).await;
        assert!(fake.progress_refreshes.lock()[0].2);
        assert_eq!(*fake.invalidations.lock(), [(1, Simkl)]);
    }

    #[tokio::test]
    async fn same_observed_context_does_not_refetch_without_force() {
        let (inner, fake) = (Mutex::new(Inner::default()), Fake::default());
        run(&inner, &fake, context(NuvioSync, true), false, false).await;
        run(&inner, &fake, context(NuvioSync, true), false, false).await;
        assert_eq!(refresh_count(&fake), 2, "the initial transition refreshes progress and watched once");
        assert!(fake.invalidations.lock().is_empty());
    }

    #[tokio::test]
    async fn authentication_change_refreshes_same_effective_source_without_invalidating_it() {
        let (inner, fake) = (Mutex::new(Inner::default()), Fake::default());
        run(&inner, &fake, context(NuvioSync, false), false, false).await;
        run(&inner, &fake, context(NuvioSync, true), false, false).await;
        assert_eq!(refresh_count(&fake), 4);
        assert!(fake.invalidations.lock().is_empty());
    }

    #[tokio::test]
    async fn partial_backend_failure_is_surfaced() {
        let (inner, fake) = (Mutex::new(Inner::default()), Fake::default());
        fake.watched_failures.store(1, Ordering::SeqCst);
        let result = run(&inner, &fake, context(Simkl, true), true, true).await;
        assert!(result.progress_refreshed);
        assert!(!result.watched_history_refreshed);
        assert!(!result.succeeded());
    }

    #[tokio::test]
    async fn failed_transition_retries_the_same_observed_context() {
        let (inner, fake) = (Mutex::new(Inner::default()), Fake::default());
        fake.watched_failures.store(1, Ordering::SeqCst);
        let first = run(&inner, &fake, context(Simkl, true), false, true).await;
        let retry = run(&inner, &fake, context(Simkl, true), false, true).await;
        assert!(!first.succeeded());
        assert!(retry.succeeded());
        assert_eq!(fake.watched_attempts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn reverting_after_a_failed_source_switch_reactivates_and_refreshes_the_last_successful_source() {
        let inner = Mutex::new(Inner::default());
        let fake = Fake { applied: Mutex::new(Some(NuvioSync)), follows_applied: true, ..Default::default() };
        fake.fail_simkl_watched.store(true, Ordering::SeqCst);
        assert!(run(&inner, &fake, context(NuvioSync, true), true, true).await.succeeded());
        assert!(!run(&inner, &fake, context(Simkl, true), false, true).await.succeeded());
        fake.fail_simkl_watched.store(false, Ordering::SeqCst);
        let reverted = run(&inner, &fake, context(NuvioSync, true), false, true).await;
        assert!(reverted.succeeded());
        assert_eq!(*fake.applied.lock(), Some(NuvioSync));
        assert_eq!(*fake.invalidations.lock(), [(1, Simkl), (1, NuvioSync)]);
        assert_eq!(*fake.refreshed_sources.lock(), [NuvioSync, NuvioSync, Simkl, Simkl, NuvioSync, NuvioSync]);
    }

    #[tokio::test]
    async fn account_reset_rejects_an_in_flight_transition_and_forgets_its_context() {
        let inner = Arc::new(Mutex::new(Inner::default()));
        let fake = Arc::new(Fake::default());
        fake.block_progress.store(true, Ordering::SeqCst);
        let stale = tokio::spawn({
            let (inner, fake) = (inner.clone(), fake.clone());
            async move { run(&inner, &fake, context(Simkl, true), false, true).await }
        });
        fake.started.notified().await;
        {
            // What `clear_local_state` does.
            let mut inner = inner.lock();
            inner.lifecycle_generation += 1;
            inner.last_applied_context = None;
        }
        fake.release.notify_one();
        assert!(!stale.await.expect("task").succeeded());
        assert!(inner.lock().last_applied_context.is_none());

        run(&inner, &fake, context(Simkl, true), false, true).await;
        assert_eq!(fake.progress_refreshes.lock().len(), 2);
    }
}
