//! Sources panel of the headless player runtime (PlayerScreenRuntimeUi.kt
//! `prepareSourcesForPlayerControls`, `buildPlayerControlFilters`, `buildPlayerControlStreamItems`,
//! `isCurrentPlayerControlStream`). Picking a row switches the source in place (session_switch.rs).

use std::collections::HashSet;
use std::sync::{Arc, Weak};

use serde_json::{json, Value};
use tokio::task::JoinHandle;

use crate::app::App;
use crate::streams::{AddonStreamGroup, StreamItem};

use super::session::PlaybackSession;
use super::session_state::player_source_identity_key;

/// Per-playback state of the stream panels.
#[derive(Default)]
pub struct SourcesState {
    /// The pick being resolved; a newer pick replaces it.
    pub pick_job: Option<JoinHandle<()>>,
}

/// `buildPlayerControlFilters`
pub(super) fn stream_filters(groups: &[AddonStreamGroup]) -> Vec<Value> {
    if groups.len() <= 1 {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut out = vec![json!({ "id": "", "label": "All", "isSelected": true, "isLoading": false, "hasError": false })];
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

/// `formatStreamVideoSize`
fn format_size(bytes: Option<i64>) -> String {
    let Some(bytes) = bytes.filter(|b| *b > 0) else { return String::new() };
    let gib = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let label = if gib >= 1.0 {
        format!("{:.1} GB", (gib * 10.0).round() / 10.0)
    } else {
        format!("{} MB", (bytes as f64 / (1024.0 * 1024.0)).round() as i64)
    };
    format!("SIZE {label}")
}

/// `buildPlayerControlStreamItems`
pub(super) fn stream_items(app: &Arc<App>, groups: &[AddonStreamGroup], is_current: impl Fn(&StreamItem) -> bool) -> Vec<Value> {
    let can_resolve_debrid = app.debrid.debrid_settings_repository.snapshot().can_resolve_playable_links();
    let repository = &app.streams.stream_badge_settings_repository;
    repository.ensure_loaded();
    let badge_settings = repository.ui_state.value();
    groups
        .iter()
        .flat_map(|group| group.streams.iter().map(move |stream| (&group.addon_id, stream)))
        .enumerate()
        .map(|(index, (filter_id, stream))| {
            let badges: Vec<Value> = stream
                .badges
                .iter()
                .map(|badge| {
                    json!({
                        "name": badge.name,
                        "imageURL": badge.image_url,
                        "tagColor": badge.tag_color,
                        "tagStyle": badge.tag_style,
                        "borderColor": badge.border_color,
                    })
                })
                .collect();
            let size = if badge_settings.show_file_size_badges {
                format_size(stream.behavior_hints.video_size)
            } else {
                String::new()
            };
            json!({
                "index": index,
                "filterId": filter_id,
                "label": stream.stream_label(),
                "subtitle": stream.stream_subtitle().unwrap_or_default(),
                "addonName": stream.addon_name,
                "addonLogo": stream.addon_logo.clone().unwrap_or_default(),
                "showAddonLogo": badge_settings.show_addon_logo,
                "isCurrent": is_current(stream),
                "isEnabled": stream.is_selectable_for_playback(can_resolve_debrid),
                "badges": badges,
                "formattedSize": size,
                "badgePlacement": badge_settings.badge_placement.name(),
            })
        })
        .collect()
}

pub(super) fn flatten_streams(groups: &[AddonStreamGroup]) -> Vec<StreamItem> {
    groups.iter().flat_map(|g| g.streams.iter().cloned()).collect()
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

    /// `prepareSourcesForPlayerControls`
    pub(super) fn open_sources_panel(&self, force_refresh: bool) {
        self.load_sources(force_refresh);
        self.refresh_sources_panel();
        self.push_controls_now();
    }

    pub(super) fn load_sources(&self, force_refresh: bool) {
        let Some(app) = self.app() else { return };
        let active = self.active();
        if active.video_id.trim().is_empty() {
            return;
        }
        app.player_runtime.player_streams_repository.load_sources(
            &self.content_type(),
            &active.video_id,
            active.season,
            active.episode,
            force_refresh,
            Some(&self.args.title),
            Some(&self.args.parent_meta_id),
        );
    }

    /// Rebuilds the panel rows from the repository state.
    pub(super) fn refresh_sources_panel(&self) {
        let Some(app) = self.app() else { return };
        let state = app.player_runtime.player_streams_repository.source_state.value();
        let active = self.active();
        let items = stream_items(&app, &state.groups, |stream| match &active.identity_key {
            Some(key) => player_source_identity_key(stream).as_ref() == Some(key),
            None => stream.playable_direct_url().is_some_and(|url| url == active.url),
        });
        self.set_control_array("sourceFilters", json!(stream_filters(&state.groups)));
        self.set_control_array("sourceItems", json!(items));
        self.set_control_scalar("sourceIsLoading", json!(state.is_any_loading));
    }

    /// `selectSource`: the row index from `sourceItems`.
    fn select_source(self: &Arc<Self>, index: i64) {
        if index < 0 {
            return;
        }
        let Some(app) = self.app() else { return };
        let state = app.player_runtime.player_streams_repository.source_state.value();
        let Some(stream) = flatten_streams(&state.groups).into_iter().nth(index as usize) else { return };
        self.switch_to_source(stream);
        self.bump_token("closeModalsToken");
        self.push_controls_now();
    }

    /// Mirrors both stream lists of PlayerStreamsRepository into the panels while the playback lives.
    pub(super) fn start_panel_watchers(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        let states = app.player_runtime.player_streams_repository.source_state.subscribe();
        let weak = Arc::downgrade(self);
        self.spawn_session_task(watch_panel(weak, states, |me| me.refresh_sources_panel()));
        let states = app.player_runtime.player_streams_repository.episode_streams_state.subscribe();
        let weak = Arc::downgrade(self);
        self.spawn_session_task(watch_panel(weak, states, |me| me.refresh_episode_streams_panel()));
    }
}

async fn watch_panel<T: Send + Sync + 'static>(
    session: Weak<PlaybackSession>,
    mut states: tokio::sync::watch::Receiver<T>,
    refresh: fn(&PlaybackSession),
) {
    loop {
        states.borrow_and_update();
        let Some(me) = session.upgrade() else { return };
        refresh(&me);
        me.push_controls_now();
        drop(me);
        if states.changed().await.is_err() {
            return;
        }
    }
}
