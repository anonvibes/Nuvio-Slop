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
        let app = self.core.app();
        let previous = self.inner.lock().last_applied_context;
        let applied = app.watch.watch_progress_repository.active_source_state.value();
        let source_changed = applied != context.effective_source
            || previous.is_some_and(|p| {
                p.profile_id != context.profile_id || p.effective_source != context.effective_source
            });
        if source_changed {
            app.watch
                .continue_watching_enrichment_cache
                .invalidate(context.profile_id, Some(&context.effective_source));
        }
        app.watch.watched_repository.activate_source(context.effective_source);
        app.watch.watch_progress_repository.activate_source(context.effective_source);

        if !refresh_if_unchanged && !source_changed && previous == Some(context) {
            return WatchProgressSourceTransitionResult {
                requested_source: context.requested_source,
                effective_source: context.effective_source,
                progress_refreshed: true,
                watched_history_refreshed: true,
            };
        }

        let (progress_refreshed, watched_history_refreshed) = tokio::join!(
            app.watch.watch_progress_repository.refresh_for_source_changed(
                context.effective_source,
                context.profile_id,
                source_changed,
                force_snapshot,
            ),
            app.watch.watched_repository.refresh_for_source(context.effective_source, context.profile_id, force_snapshot),
        );

        {
            let mut inner = self.inner.lock();
            if inner.lifecycle_generation == generation && progress_refreshed && watched_history_refreshed {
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
