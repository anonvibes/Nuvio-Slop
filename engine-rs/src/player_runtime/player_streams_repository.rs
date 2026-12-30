//! Port of `features/player/PlayerStreamsRepository.kt`: the player's own stream fetcher
//! (sources and episodes panels), separate from the main StreamsRepository so the two do not interfere.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use parking_lot::Mutex;
use tokio::task::JoinHandle;

use crate::content::enabled_addons;
use crate::core::build::AppFeaturePolicy;
use crate::core::{Core, StateFlow};
use crate::servers::ServerStreams;
use crate::streams::{
    embedded_stream_group, prepare_direct_debrid_streams, present_stream_group, stream_addon_instance_id, supports_stream,
    to_plugin_provider_groups, with_group_updated, without_pending_groups, AddonStreamGroup, InstalledStreamAddonTarget,
    PluginResultMerger, PluginsUiState, StreamAutoPlaySelector, StreamLoadCompletion, StreamSearchTargets, StreamsEmptyStateReason,
    StreamsUiState,
};

/// Which of the two panels a fetch belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Sources,
    EpisodeStreams,
}

/// Kotlin `object PlayerStreamsRepository` (`app.player_runtime.player_streams_repository`).
pub struct PlayerStreamsRepository {
    core: Arc<Core>,
    pub source_state: StateFlow<StreamsUiState>,
    pub episode_streams_state: StateFlow<StreamsUiState>,
    source_job: Mutex<Option<JoinHandle<()>>>,
    source_request_key: Mutex<Option<String>>,
    episode_streams_job: Mutex<Option<JoinHandle<()>>>,
    episode_streams_request_key: Mutex<Option<String>>,
}

fn opt_text<T: std::fmt::Display>(value: Option<T>) -> String {
    value.map(|v| v.to_string()).unwrap_or_else(|| "null".to_string())
}

fn with_loading_stopped(state: &StreamsUiState) -> StreamsUiState {
    StreamsUiState {
        is_any_loading: false,
        groups: state
            .groups
            .iter()
            .map(|group| if group.is_loading { AddonStreamGroup { is_loading: false, ..group.clone() } } else { group.clone() })
            .collect(),
        ..state.clone()
    }
}

impl PlayerStreamsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            source_state: StateFlow::new(StreamsUiState::default()),
            episode_streams_state: StateFlow::new(StreamsUiState::default()),
            source_job: Mutex::new(None),
            source_request_key: Mutex::new(None),
            episode_streams_job: Mutex::new(None),
            episode_streams_request_key: Mutex::new(None),
        }
    }

    fn panel(&self, panel: Panel) -> (&StateFlow<StreamsUiState>, &Mutex<Option<String>>, &Mutex<Option<JoinHandle<()>>>) {
        match panel {
            Panel::Sources => (&self.source_state, &self.source_request_key, &self.source_job),
            Panel::EpisodeStreams => (&self.episode_streams_state, &self.episode_streams_request_key, &self.episode_streams_job),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn load_sources(
        &self,
        r#type: &str,
        video_id: &str,
        season: Option<i32>,
        episode: Option<i32>,
        force_refresh: bool,
        content_title: Option<&str>,
        parent_meta_id: Option<&str>,
    ) {
        self.fetch_streams(r#type, video_id, season, episode, force_refresh, content_title, parent_meta_id, Panel::Sources);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn load_episode_streams(
        &self,
        r#type: &str,
        video_id: &str,
        season: Option<i32>,
        episode: Option<i32>,
        force_refresh: bool,
        content_title: Option<&str>,
        parent_meta_id: Option<&str>,
    ) {
        self.fetch_streams(r#type, video_id, season, episode, force_refresh, content_title, parent_meta_id, Panel::EpisodeStreams);
    }

    pub fn stop_sources_loading(&self) {
        self.core.app().streams.plugin_repository.set_local_plugin_search_paused(true);
        self.cancel_source_job();
    }

    pub fn pause_search_for_playback(&self) {
        self.core.app().streams.plugin_repository.set_local_plugin_search_paused(true);
        self.cancel_source_job();
        self.cancel_episode_streams_job();
    }

    fn cancel_source_job(&self) {
        let Some(job) = self.source_job.lock().take() else { return };
        job.abort();
        *self.source_request_key.lock() = None;
        self.source_state.update(with_loading_stopped);
    }

    fn cancel_episode_streams_job(&self) {
        let Some(job) = self.episode_streams_job.lock().take() else { return };
        job.abort();
        // Keep requestKey and loaded results intact so that a preloaded next episode cache hit is not
        // discarded when the current episode starts playback (pauseSearchForPlayback). Only clear if still loading.
        if self.episode_streams_state.with(|s| s.is_any_loading) {
            *self.episode_streams_request_key.lock() = None;
            self.episode_streams_state.update(with_loading_stopped);
        }
    }

    pub fn select_source_filter(&self, addon_id: Option<&str>) {
        let addon_id = addon_id.map(str::to_string);
        self.source_state.modify(|s| s.selected_filter = addon_id);
    }

    pub fn select_episode_streams_filter(&self, addon_id: Option<&str>) {
        let addon_id = addon_id.map(str::to_string);
        self.episode_streams_state.modify(|s| s.selected_filter = addon_id);
    }

    pub fn clear_episode_streams(&self) {
        self.core.app().streams.plugin_repository.set_local_plugin_search_paused(true);
        // Kotlin cancels the job but keeps the (cancelled) reference.
        if let Some(job) = self.episode_streams_job.lock().as_ref() {
            job.abort();
        }
        *self.episode_streams_request_key.lock() = None;
        self.episode_streams_state.set(StreamsUiState::default());
    }

    pub fn clear_all(&self) {
        self.core.app().streams.plugin_repository.set_local_plugin_search_paused(true);
        if let Some(job) = self.source_job.lock().as_ref() {
            job.abort();
        }
        *self.source_request_key.lock() = None;
        self.source_state.set(StreamsUiState::default());
        self.clear_episode_streams();
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch_streams(
        &self,
        r#type: &str,
        video_id: &str,
        season: Option<i32>,
        episode: Option<i32>,
        force_refresh: bool,
        content_title: Option<&str>,
        _parent_meta_id: Option<&str>,
        panel: Panel,
    ) {
        let app = self.core.app();
        let (state_flow, request_key_holder, job_holder) = self.panel(panel);
        let plugin_ui_state = if AppFeaturePolicy::PLUGINS_ENABLED {
            app.streams.plugin_repository.initialize();
            app.streams.plugin_repository.ui_state.value()
        } else {
            PluginsUiState { plugins_enabled: false, ..PluginsUiState::default() }
        };
        let request_key = format!(
            "{}::{}::{}::{}::pluginsGrouped={}::title={}::titlePreference={}",
            r#type,
            video_id,
            opt_text(season),
            opt_text(episode),
            plugin_ui_state.group_streams_by_repository,
            opt_text(content_title),
            app.debrid.debrid_settings_repository.snapshot().stream_preferences.prefer_matching_release_titles
        );
        app.streams.plugin_repository.set_local_plugin_search_paused(false);
        let current = state_flow.value();
        let cached_key = request_key_holder.lock().clone();
        if !force_refresh
            && cached_key.as_deref() == Some(request_key.as_str())
            && (!current.groups.is_empty() || current.empty_state_reason.is_some() || current.is_any_loading)
        {
            return;
        }

        *request_key_holder.lock() = Some(request_key);
        if let Some(job) = job_holder.lock().as_ref() {
            job.abort();
        }
        state_flow.set(StreamsUiState::default());

        let debrid_settings = app.debrid.debrid_settings_repository.snapshot();
        let stream_badge_rules = app.streams.stream_badge_settings_repository.snapshot();
        let embedded_streams = app.content.meta_details_repository.find_embedded_streams(video_id);
        if !embedded_streams.is_empty() {
            let presented_group = embedded_stream_group(
                &embedded_streams,
                content_title,
                debrid_settings.stream_preferences.prefer_matching_release_titles,
                &stream_badge_rules,
            );
            state_flow.set(StreamsUiState {
                groups: vec![presented_group],
                active_addon_ids: BTreeSet::from(["embedded".to_string()]),
                is_any_loading: false,
                ..StreamsUiState::default()
            });
            return;
        }

        let is_native_server_request = ServerStreams::is_native_request(video_id);
        let server_sources = app.servers.server_streams.sources(r#type, video_id, season, episode, force_refresh);
        let preferred_group_ids: BTreeSet<String> = server_sources.iter().filter(|it| it.preferred).map(|it| it.addon_id.clone()).collect();
        let installed_addons = if is_native_server_request {
            Vec::new()
        } else {
            enabled_addons(&app.content.addon_repository.ui_state.value().addons)
        };
        app.player_settings.player_settings_repository.ensure_loaded();
        let player_settings = app.player_settings.player_settings_repository.ui_state.value();
        let plugin_scrapers = if AppFeaturePolicy::PLUGINS_ENABLED && !is_native_server_request {
            app.streams.plugin_repository.get_enabled_scrapers_for_type(r#type)
        } else {
            Vec::new()
        };
        let plugin_provider_groups =
            to_plugin_provider_groups(&plugin_scrapers, &plugin_ui_state.repositories, plugin_ui_state.group_streams_by_repository);
        if installed_addons.is_empty() && plugin_provider_groups.is_empty() && server_sources.is_empty() {
            state_flow.set(StreamsUiState {
                is_any_loading: false,
                empty_state_reason: Some(StreamsEmptyStateReason::NoAddonsInstalled),
                ..StreamsUiState::default()
            });
            return;
        }

        let stream_addons: Vec<InstalledStreamAddonTarget> = installed_addons
            .iter()
            .filter_map(|addon| {
                let manifest = addon.manifest.as_ref()?;
                if !supports_stream(manifest, r#type, video_id) {
                    return None;
                }
                let display = addon.display_title();
                Some(InstalledStreamAddonTarget {
                    addon_name: if display.trim().is_empty() { manifest.name.clone() } else { display },
                    addon_id: stream_addon_instance_id(addon, &manifest.id),
                    manifest: manifest.clone(),
                    manifest_url: addon.manifest_url.clone(),
                })
            })
            .collect();

        if stream_addons.is_empty() && plugin_provider_groups.is_empty() && server_sources.is_empty() {
            state_flow.set(StreamsUiState {
                is_any_loading: false,
                empty_state_reason: Some(StreamsEmptyStateReason::NoCompatibleAddons),
                ..StreamsUiState::default()
            });
            return;
        }

        // The same targets as the stream screen, so both share one search.
        let installed_addon_order: Vec<String> = stream_addons.iter().map(|it| it.addon_name.clone()).collect();
        let mut loading_groups: Vec<AddonStreamGroup> = stream_addons
            .iter()
            .map(|addon| AddonStreamGroup {
                addon_name: addon.addon_name.clone(),
                addon_id: addon.addon_id.clone(),
                streams: Vec::new(),
                is_loading: true,
                error: None,
            })
            .collect();
        loading_groups.extend(plugin_provider_groups.iter().map(|g| AddonStreamGroup {
            addon_name: g.addon_name.clone(),
            addon_id: g.addon_id.clone(),
            streams: Vec::new(),
            is_loading: true,
            error: None,
        }));
        loading_groups.extend(server_sources.iter().map(|s| s.loading_group()));
        let initial_groups = StreamAutoPlaySelector::order_addon_streams(&loading_groups, &installed_addon_order, &preferred_group_ids);
        let is_initially_loading = initial_groups.iter().any(|it| it.is_loading);
        state_flow.set(StreamsUiState {
            active_addon_ids: initial_groups.iter().map(|it| it.addon_id.clone()).collect(),
            groups: initial_groups,
            is_any_loading: is_initially_loading,
            ..StreamsUiState::default()
        });

        let installed_addon_ids: HashSet<String> = stream_addons.iter().map(|it| it.addon_id.clone()).collect();
        let installed_addon_names: HashSet<String> = installed_addon_order.iter().cloned().collect();
        let search_targets = StreamSearchTargets {
            type_: r#type.to_string(),
            video_id: video_id.to_string(),
            season,
            episode,
            stream_addons,
            server_sources,
            plugin_provider_groups: plugin_provider_groups.clone(),
        };
        let state = state_flow.clone();
        let content_title = content_title.map(str::to_string);
        let task_app = app.clone();
        let job = tokio::spawn(async move {
            let app = task_app;
            let mut plugin_results = PluginResultMerger::new(&plugin_provider_groups);
            let present_group = |group: AddonStreamGroup| present_stream_group(group, &stream_badge_rules, &debrid_settings, content_title.as_deref());
            let publish_group = |addon_id: &str, transform: &dyn Fn(AddonStreamGroup) -> AddonStreamGroup| {
                state.update(|it| with_group_updated(it, addon_id, &installed_addon_order, &preferred_group_ids, transform));
            };

            let profile_id = app.account.profile_repository.active_profile_id();
            let mut completions = app.streams.stream_search_sessions.search(profile_id, search_targets, force_refresh);
            while let Some(completion) = completions.recv().await {
                match completion {
                    StreamLoadCompletion::Addon { group } => {
                        let group = present_group(group);
                        let addon_id = group.addon_id.clone();
                        publish_group(&addon_id, &move |_| group.clone());
                    }
                    StreamLoadCompletion::PluginScraper { addon_id, streams, error } => {
                        let merge = plugin_results.merge(&addon_id, streams, error);
                        publish_group(&addon_id, &|it| present_group(merge(it)));
                    }
                }
            }

            // A search dropped before it finished leaves its remaining sources without a result.
            state.update(without_pending_groups);

            prepare_direct_debrid_streams(&app, &state, &installed_addon_ids, season, episode, &player_settings, &installed_addon_names).await;
        });
        *job_holder.lock() = Some(job);
    }
}
