//! AddonEvents.kt (stage 1: signatures).
#![allow(dead_code, unused_variables)]

use std::sync::Arc;

use crate::core::Core;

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

pub struct AddonEventDispatcher {
    core: Arc<Core>,
}

impl AddonEventDispatcher {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn has_enabled_addon_for(&self, resource: &str) -> bool { todo!() }
    pub fn player(&self, target: AddonPlayerEventTarget, action: AddonPlayerAction, current_time_ms: i64, duration_ms: i64) { todo!() }
    pub fn library(&self, type_: &str, id: &str, action: AddonLibraryAction) { todo!() }
    pub fn library_videos(&self, type_: &str, id: &str, action: AddonLibraryAction, video_ids: &[String]) { todo!() }
}

pub fn library_video_id_chunks(video_ids: &[String]) -> Vec<Vec<String>> { todo!() }
pub fn build_addon_event_url(manifest_url: &str, resource: &str, type_: &str, id: &str, extra: &[(String, String)]) -> String { todo!() }
