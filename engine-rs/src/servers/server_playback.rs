//! Port of ServerPlayback.kt.

use std::sync::Arc;

use crate::core::Core;
use crate::streams::StreamItem;

use super::server_models::*;

pub struct ServerPlayback {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl ServerPlayback {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub async fn prepare(&self, stream: StreamItem) -> anyhow::Result<StreamItem> {
        let _ = stream;
        todo!()
    }

    pub async fn fallback(&self, url: &str) -> Option<ServerPlaybackSession> {
        todo!("{}", url.len())
    }

    pub async fn switch_audio(&self, url: &str, audio_stream_index: i32) -> Option<ServerPlaybackSession> {
        todo!("{} {audio_stream_index}", url.len())
    }

    pub async fn switch_subtitle(&self, url: &str, subtitle_stream_index: Option<i32>) -> Option<ServerPlaybackSession> {
        todo!("{} {subtitle_stream_index:?}", url.len())
    }

    pub fn audio_tracks(&self, url: Option<&str>) -> Vec<ServerTrack> {
        todo!("{}", url.is_some())
    }

    pub fn burn_in_subtitles(&self, url: Option<&str>) -> Vec<ServerTrack> {
        todo!("{}", url.is_some())
    }

    pub fn session(&self, url: Option<&str>) -> Option<ServerPlaybackSession> {
        todo!("{}", url.is_some())
    }

    pub async fn newer_resume_position_ms(&self, url: Option<&str>, saved_at_epoch_ms: Option<i64>) -> Option<i64> {
        todo!("{} {saved_at_epoch_ms:?}", url.is_some())
    }

    pub fn is_server_source(&self, url: Option<&str>) -> bool {
        todo!("{}", url.is_some())
    }

    pub fn on_playback_snapshot(&self, url: Option<&str>, position_ms: i64, is_playing: bool, is_loading: bool, is_ended: bool) {
        todo!("{} {position_ms} {is_playing} {is_loading} {is_ended}", url.is_some())
    }

    pub fn stop(&self, url: Option<&str>) {
        todo!("{}", url.is_some())
    }
}
