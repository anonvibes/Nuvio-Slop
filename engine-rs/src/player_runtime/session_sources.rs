//! Sources panel of the headless player runtime (PlayerScreenRuntimeSourceActions.kt `switchToSource`,
//! PlayerScreenRuntimeUi.kt `buildPlayerControlFilters` / `buildPlayerControlStreamItems`).
//!
//! Wired: opening and reloading the panel (PlayerStreamsRepository.loadSources), the filter and stream
//! rows, and switching to a direct (http) source in the same window (`switch_to_stream`, also meant for the
//! next-episode work). Not ported: debrid / server / YouTube resolution, P2P and external sources (logged
//! and ignored), the episodes panel, add-on subtitles.

use std::sync::Arc;

use serde_json::json;

use crate::streams::{AddonStreamGroup, StreamItem, StreamsUiState};

use super::session::PlaybackSession;
use super::session_host::sanitize_playback_headers;

/// Per-playback state of the sources panel.
#[derive(Default)]
pub struct SourcesState {
    /// PlayerScreenRuntime.activeSourceUrl once a source was switched (None = args.source_url).
    pub active_source_url: Option<String>,
    /// The panel watcher runs once per playback.
    pub watcher_started: bool,
}

fn log(text: &str) {
    crate::core::log::line("PlayerRuntime", text);
}

/// `buildPlayerControlFilters`
fn build_filters(groups: &[AddonStreamGroup], all_label: &str) -> Vec<serde_json::Value> {
    if groups.len() <= 1 {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![json!({ "id": "", "label": all_label, "isSelected": true, "isLoading": false, "hasError": false })];
    for group in groups {
        if !seen.insert(group.addon_id.clone()) {
            continue;
        }
        out.push(json!({
            "id": group.addon_id,
            "label": group.addon_name,
            "isSelected": false,
            "isLoading": group.is_loading,
            "hasError": group.error.is_some(),
        }));
    }
    out
}

/// `formatStreamVideoSize` (English labels).
fn format_size(bytes: Option<i64>) -> String {
    let Some(bytes) = bytes.filter(|b| *b > 0) else { return String::new() };
    let gib = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gib >= 1.0 {
        format!("{} GB", (gib * 10.0).round() / 10.0)
    } else {
        format!("{} MB", (bytes as f64 / (1024.0 * 1024.0)).round() as i64)
    }
}

fn flatten(groups: &[AddonStreamGroup]) -> Vec<(String, StreamItem)> {
    groups.iter().flat_map(|g| g.streams.iter().map(move |s| (g.addon_id.clone(), s.clone()))).collect()
}

impl PlaybackSession {
    /// Returns true when `kind` belongs to the sources panel.
    pub(super) fn handle_sources_control(self: &Arc<Self>, kind: &str, value: f64) -> bool {
        match kind {
            "sources" => self.open_sources_panel(false),
            "reloadSources" => self.open_sources_panel(true),
            "selectSource" => self.select_source(value as i64),
            _ => return false,
        }
        true
    }

    fn active_source_url(&self) -> String {
        self.sources.lock().active_source_url.clone().unwrap_or_else(|| self.args.source_url.clone())
    }

    /// `showSourcesPanel = true` + PlayerStreamsRepository.loadSources.
    fn open_sources_panel(self: &Arc<Self>, force_refresh: bool) {
        let Some(app) = self.app() else { return };
        let content_type = if self.args.content_type.is_empty() { self.args.parent_meta_type.clone() } else { self.args.content_type.clone() };
        app.player_runtime.player_streams_repository.load_sources(
            &content_type,
            &self.args.video_id,
            self.args.season_number,
            self.args.episode_number,
            force_refresh,
            Some(&self.args.title),
            Some(&self.args.parent_meta_id),
        );
        self.set_control_scalar("sourceIsLoading", json!(true));
        self.push_controls_now();
        let start = {
            let mut state = self.sources.lock();
            !std::mem::replace(&mut state.watcher_started, true)
        };
        if start {
            let weak = Arc::downgrade(self);
            self.spawn_session_task(async move { watch_sources(weak).await });
        }
    }

    /// Rebuilds the panel rows from the repository state.
    fn refresh_sources_panel(&self, state: &StreamsUiState) {
        let all_label = "All";
        let active = self.active_source_url();
        let items: Vec<serde_json::Value> = flatten(&state.groups)
            .into_iter()
            .enumerate()
            .map(|(index, (filter_id, stream))| {
                let is_current = stream.playable_direct_url().as_deref() == Some(active.as_str());
                json!({
                    "index": index,
                    "filterId": filter_id,
                    "label": stream.stream_label(),
                    "subtitle": stream.stream_subtitle().unwrap_or_default(),
                    "addonName": stream.addon_name,
                    "addonLogo": stream.addon_logo.clone().unwrap_or_default(),
                    "showAddonLogo": false,
                    "isCurrent": is_current,
                    "isEnabled": !stream.is_usenet(),
                    "badges": [],
                    "formattedSize": format_size(stream.behavior_hints.video_size),
                    "badgePlacement": "BOTTOM",
                })
            })
            .collect();
        self.set_control_array("sourceFilters", json!(build_filters(&state.groups, all_label)));
        self.set_control_array("sourceItems", json!(items));
        self.set_control_scalar("sourceIsLoading", json!(state.is_any_loading));
        self.push_controls_now();
    }

    /// `selectSource`: the row index from `sourceItems`.
    fn select_source(self: &Arc<Self>, index: i64) {
        if index < 0 {
            return;
        }
        let Some(app) = self.app() else { return };
        let state = app.player_runtime.player_streams_repository.source_state.value();
        let Some((_, stream)) = flatten(&state.groups).into_iter().nth(index as usize) else { return };
        self.switch_to_stream(&stream);
    }

    /// `switchToSource` for a direct link: reloads the player in place, keeping the position.
    /// Returns false when the stream was not switched to.
    pub(super) fn switch_to_stream(self: &Arc<Self>, stream: &StreamItem) -> bool {
        if stream.is_usenet() {
            return false;
        }
        let Some(url) = stream.playable_direct_url() else {
            log("switch source: this stream needs debrid, server, YouTube or P2P resolution, not ported yet; ignored");
            return false;
        };
        if url == self.active_source_url() {
            return true;
        }
        let Some(app) = self.app() else { return false };
        let Some(player) = self.player() else { return false };
        let position_ms = self.snapshot().position_ms.max(0);
        self.flush_watch_progress(&app);
        let mut request = self.attach_request(&app);
        request.source_url = url.clone();
        request.headers =
            sanitize_playback_headers(stream.behavior_hints.proxy_headers.as_ref().and_then(|h| h.request.as_ref())).into_iter().collect();
        // Clear keys belonged to the previous stream.
        request.lavf_options = String::new();
        request.initial_position_ms = position_ms;
        request.play_when_ready = true;
        self.sources.lock().active_source_url = Some(url);
        player.replace_source(request);
        app.player_runtime.player_streams_repository.pause_search_for_playback();
        let state = app.player_runtime.player_streams_repository.source_state.value();
        self.refresh_sources_panel(&state);
        true
    }
}

/// Mirrors PlayerStreamsRepository.sourceState into the panel while the playback lives.
async fn watch_sources(session: std::sync::Weak<PlaybackSession>) {
    let mut last: Option<StreamsUiState> = None;
    loop {
        let Some(me) = session.upgrade() else { return };
        let Some(app) = me.app() else { return };
        let state = app.player_runtime.player_streams_repository.source_state.value();
        if last.as_ref() != Some(&state) {
            me.refresh_sources_panel(&state);
            last = Some(state);
        }
        drop(me);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}
