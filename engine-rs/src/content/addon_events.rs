//! AddonEvents.kt: player and library events sent to add-ons, one ordered queue per add-on.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

use crate::core::Core;

use super::addon_models::{
    build_addon_resource_url, encode_addon_path_segment, ADDON_LIBRARY_RESOURCE, ADDON_PLAYER_RESOURCE,
};
use super::addon_platform::http_get_text_with_headers;

const LIBRARY_EVENT_VIDEOS_COUNT: usize = 100;
const EVENT_TIMEOUT_MS: u64 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddonPlayerAction { Start, Pause, Stop }
impl AddonPlayerAction {
    pub fn wire_value(self) -> &'static str {
        match self { Self::Start => "start", Self::Pause => "pause", Self::Stop => "stop" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddonLibraryAction { LibraryAdd, LibraryRemove, Watched, Unwatched }
impl AddonLibraryAction {
    pub fn wire_value(self) -> &'static str {
        match self {
            Self::LibraryAdd => "libraryAdd",
            Self::LibraryRemove => "libraryRemove",
            Self::Watched => "watched",
            Self::Unwatched => "unwatched",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AddonPlayerEventTarget {
    pub type_: String,
    pub video_id: String,
}

struct AddonEvent {
    resource: &'static str,
    type_: String,
    id: String,
    extra: Vec<(String, String)>,
}

struct AddonDelivery {
    addon_id: String,
    resource: &'static str,
    url: String,
}

pub struct AddonEventDispatcher {
    core: Arc<Core>,
    events: Mutex<Option<UnboundedSender<AddonEvent>>>,
}

impl AddonEventDispatcher {
    pub fn new(core: Arc<Core>) -> Self { Self { core, events: Mutex::new(None) } }

    pub fn has_enabled_addon_for(&self, resource: &str) -> bool {
        self.core.app().content.addon_repository.ui_state.with(|state| {
            state.addons.iter().any(|addon| {
                addon.is_active() && addon.manifest.as_ref().is_some_and(|m| m.resources.iter().any(|r| r.name == resource))
            })
        })
    }

    pub fn player(&self, target: AddonPlayerEventTarget, action: AddonPlayerAction, current_time_ms: i64, duration_ms: i64) {
        let extra = vec![
            ("action".to_string(), action.wire_value().to_string()),
            ("currentTime".to_string(), current_time_ms.max(0).to_string()),
            ("duration".to_string(), duration_ms.max(0).to_string()),
        ];
        self.dispatch(ADDON_PLAYER_RESOURCE, &target.type_, &target.video_id, extra);
    }

    pub fn library(&self, type_: &str, id: &str, action: AddonLibraryAction) {
        self.dispatch(ADDON_LIBRARY_RESOURCE, type_, id, vec![("action".to_string(), action.wire_value().to_string())]);
    }

    pub fn library_videos(&self, type_: &str, id: &str, action: AddonLibraryAction, video_ids: &[String]) {
        for chunk in library_video_id_chunks(video_ids) {
            let extra = vec![
                ("action".to_string(), action.wire_value().to_string()),
                ("videoId".to_string(), chunk.join(",")),
            ];
            self.dispatch(ADDON_LIBRARY_RESOURCE, type_, id, extra);
        }
    }

    fn dispatch(&self, resource: &'static str, type_: &str, id: &str, extra: Vec<(String, String)>) {
        if type_.trim().is_empty() || id.trim().is_empty() || crate::servers::ServerItemRef::is_server_id(Some(id)) {
            return;
        }
        let mut events = self.events.lock();
        if events.is_none() {
            let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
            let (tx, mut rx) = unbounded_channel::<AddonEvent>();
            let core = self.core.clone();
            runtime.spawn(async move {
                let mut queues: HashMap<String, UnboundedSender<AddonDelivery>> = HashMap::new();
                while let Some(event) = rx.recv().await {
                    route(&core, &mut queues, event);
                }
            });
            *events = Some(tx);
        }
        if let Some(tx) = events.as_ref() {
            let _ = tx.send(AddonEvent { resource, type_: type_.to_string(), id: id.to_string(), extra });
        }
    }
}

fn route(core: &Arc<Core>, queues: &mut HashMap<String, UnboundedSender<AddonDelivery>>, event: AddonEvent) {
    let addons = core.app().content.addon_repository.ui_state.value().addons;
    let mut seen = HashSet::new();
    for manifest in addons.iter().filter(|a| a.is_active()).filter_map(|a| a.manifest.as_ref()) {
        if !manifest.supports_resource(event.resource, &event.type_, &event.id) || !seen.insert(manifest.transport_url.clone()) {
            continue;
        }
        let url = build_addon_event_url(&manifest.transport_url, event.resource, &event.type_, &event.id, &event.extra);
        let queue = queues.entry(manifest.transport_url.clone()).or_insert_with(|| {
            let (tx, mut rx) = unbounded_channel::<AddonDelivery>();
            let core = core.clone();
            tokio::spawn(async move {
                while let Some(delivery) = rx.recv().await {
                    send(&core, delivery).await;
                }
            });
            tx
        });
        let _ = queue.send(AddonDelivery { addon_id: manifest.id.clone(), resource: event.resource, url });
    }
}

async fn send(core: &Core, delivery: AddonDelivery) {
    let headers = BTreeMap::from([("Cache-Control".to_string(), "no-cache".to_string())]);
    let request = http_get_text_with_headers(core, &delivery.url, &headers);
    match tokio::time::timeout(Duration::from_millis(EVENT_TIMEOUT_MS), request).await {
        Err(_) => crate::core::log::line("AddonEvents", &format!("{} {} event timed out", delivery.addon_id, delivery.resource)),
        Ok(Err(_)) => crate::core::log::line("AddonEvents", &format!("{} {} event failed", delivery.addon_id, delivery.resource)),
        Ok(Ok(_)) => {}
    }
}

pub fn library_video_id_chunks(video_ids: &[String]) -> Vec<Vec<String>> {
    let mut seen = HashSet::new();
    let ids: Vec<String> = video_ids.iter().filter(|v| !v.trim().is_empty() && seen.insert(v.as_str())).cloned().collect();
    ids.chunks(LIBRARY_EVENT_VIDEOS_COUNT).map(<[String]>::to_vec).collect()
}

pub fn build_addon_event_url(manifest_url: &str, resource: &str, type_: &str, id: &str, extra: &[(String, String)]) -> String {
    let segment = extra
        .iter()
        .map(|(name, value)| format!("{}={}", encode_addon_path_segment(name), encode_addon_path_segment(value)))
        .collect::<Vec<_>>()
        .join("&");
    build_addon_resource_url(manifest_url, resource, type_, id, Some(&segment))
}
