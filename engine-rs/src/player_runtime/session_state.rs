//! The "active source" half of PlayerScreenRuntimeState.kt: what is playing now (it changes with every
//! in-place source or episode switch), the derived `playbackSession` / `activePlaybackKey`, and
//! `playerSourceIdentityKey` (PlayerScreenRuntimeSourceActions.kt).

use std::collections::HashMap;

use crate::player_settings::SubtitleRequestExtras;
use crate::streams::{StreamItem, StreamSubtitle};
use crate::watch::WatchProgressPlaybackSession;

use super::session::{PlaybackArgs, PlaybackSession};

#[derive(Clone, Debug, Default)]
pub struct ActiveSource {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub response_headers: Vec<(String, String)>,
    pub clear_keys: Option<String>,
    pub external_subtitles: Vec<StreamSubtitle>,
    pub stream_type: Option<String>,
    pub provider_name: Option<String>,
    pub provider_addon_id: Option<String>,
    pub stream_title: Option<String>,
    pub stream_subtitle: Option<String>,
    pub binge_group: Option<String>,
    pub filename: Option<String>,
    pub info_hash: Option<String>,
    pub identity_key: Option<String>,
    /// Kotlin `activeStream` (None for a downloaded file).
    pub stream: Option<StreamItem>,
    pub subtitle_extras: Option<SubtitleRequestExtras>,
    pub video_id: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_title: Option<String>,
    pub episode_thumbnail: Option<String>,
    pub pause_description: String,
    pub initial_position_ms: i64,
    pub initial_progress_fraction: Option<f32>,
}

impl ActiveSource {
    pub fn from_args(args: &PlaybackArgs) -> Self {
        let filename = args
            .stream
            .as_ref()
            .and_then(|s| s.behavior_hints.filename.clone())
            .or_else(|| source_filename_from_url(&args.source_url));
        let subtitle_extras = args
            .stream
            .as_ref()
            .and_then(|s| SubtitleRequestExtras::from(&s.behavior_hints, Some(args.source_url.as_str())));
        let identity_key = args
            .stream
            .as_ref()
            .and_then(player_source_identity_key)
            .or_else(|| Some(format!("url:{}", args.source_url.trim())).filter(|k| k.len() > 4));
        Self {
            url: args.source_url.clone(),
            headers: args.source_headers.clone(),
            response_headers: args.source_response_headers.clone(),
            clear_keys: args.clear_keys.clone(),
            external_subtitles: args.external_subtitles.clone(),
            stream_type: args.stream_type.clone(),
            provider_name: args.provider_name.clone(),
            provider_addon_id: args.provider_addon_id.clone(),
            stream_title: args.stream_title.clone(),
            stream_subtitle: args.stream_subtitle.clone(),
            binge_group: args.initial_binge_group.clone(),
            filename,
            info_hash: args.stream.as_ref().and_then(|s| s.info_hash.clone()),
            identity_key,
            stream: args.stream.clone(),
            subtitle_extras,
            video_id: args.video_id.clone(),
            season: args.season_number,
            episode: args.episode_number,
            episode_title: args.episode_title.clone(),
            episode_thumbnail: args.episode_thumbnail.clone(),
            pause_description: args.pause_description.clone(),
            initial_position_ms: args.initial_position_ms,
            initial_progress_fraction: args.initial_progress_fraction,
        }
    }

    pub fn header_map(&self) -> HashMap<String, String> {
        self.headers.iter().cloned().collect()
    }

    pub fn is_server_source(&self) -> bool {
        crate::servers::ServerStreams::is_server_source_id(self.provider_addon_id.as_deref())
    }

    /// Request headers of the stream's own subtitles, by URL.
    pub fn external_subtitle_headers(&self) -> HashMap<String, HashMap<String, String>> {
        self.external_subtitles
            .iter()
            .map(|s| (s.url.clone(), s.headers.clone().unwrap_or_default().into_iter().collect()))
            .collect()
    }
}

pub fn source_filename_from_url(url: &str) -> Option<String> {
    let path = url.split('?').next()?;
    let name = path.rsplit('/').next()?;
    (!name.trim().is_empty() && name.contains('.')).then(|| name.to_string())
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

pub fn player_source_identity_key(stream: &StreamItem) -> Option<String> {
    if let Some(target) = &stream.server_target {
        return Some(format!("server:{}:{}", target.item.encode(), target.media_source_id.as_deref().unwrap_or_default()));
    }
    // The same release before and after an NZB link was opened.
    if let Some(nzb) = non_blank(stream.nzb_url.as_deref()) {
        return Some(format!("nzb:{nzb}:{}", stream.file_must_include.as_deref().unwrap_or_default()));
    }
    if let Some(hash) = stream.p2p_info_hash().map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty()) {
        return Some(format!("torrent:{hash}:{}", stream.p2p_file_idx().unwrap_or(-1)));
    }
    let hints = &stream.behavior_hints;
    let label = stream.stream_label();
    let subtitle = stream.stream_subtitle().unwrap_or_default();
    if let Some(resolve) = &stream.client_resolve {
        let raw = resolve.stream.as_ref().and_then(|s| s.raw.as_ref());
        let parts: Vec<String> = [
            stream.addon_id.clone(),
            resolve.service.clone().unwrap_or_default(),
            resolve.service_index.map(|i| i.to_string()).unwrap_or_default(),
            resolve.info_hash.as_deref().map(|h| h.trim().to_lowercase()).unwrap_or_default(),
            resolve.file_idx.map(|i| i.to_string()).unwrap_or_default(),
            resolve.magnet_uri.clone().unwrap_or_default(),
            resolve.torrent_name.clone().unwrap_or_default(),
            resolve.filename.clone().unwrap_or_default(),
            raw.and_then(|r| r.torrent_name.clone()).unwrap_or_default(),
            raw.and_then(|r| r.filename.clone()).unwrap_or_default(),
            raw.and_then(|r| r.size).map(|s| s.to_string()).unwrap_or_default(),
            hints.filename.clone().unwrap_or_default(),
            hints.video_size.map(|s| s.to_string()).unwrap_or_default(),
            label.clone(),
            subtitle.clone(),
        ]
        .iter()
        .map(|p| p.trim().to_string())
        .collect();
        if parts.iter().any(|p| !p.is_empty()) {
            return Some(format!("resolve:{}", parts.join("|")));
        }
    }
    if let Some(hash) = non_blank(hints.video_hash.as_deref()) {
        return Some(format!(
            "hash:{}:{hash}:{}:{}",
            stream.addon_id,
            hints.video_size.map(|s| s.to_string()).unwrap_or_default(),
            hints.filename.as_deref().unwrap_or_default()
        ));
    }
    if let Some(url) = stream.playable_direct_url().map(|u| u.trim().to_string()).filter(|u| !u.is_empty()) {
        return Some(format!("url:{url}"));
    }
    let parts: Vec<String> = [
        stream.addon_id.clone(),
        stream.addon_name.clone(),
        label,
        subtitle,
        hints.filename.clone().unwrap_or_default(),
        hints.video_size.map(|s| s.to_string()).unwrap_or_default(),
        stream.source_name.clone().unwrap_or_default(),
        stream.sources.join(","),
    ]
    .iter()
    .map(|p| p.trim().to_string())
    .collect();
    parts.iter().any(|p| !p.is_empty()).then(|| format!("meta:{}", parts.join("|")))
}

impl PlaybackSession {
    pub(super) fn active(&self) -> ActiveSource {
        self.active.lock().clone()
    }

    pub(super) fn active_url(&self) -> String {
        self.active.lock().url.clone()
    }

    /// Kotlin `contentType ?: parentMetaType`.
    pub(super) fn content_type(&self) -> String {
        if self.args.content_type.is_empty() {
            self.args.parent_meta_type.clone()
        } else {
            self.args.content_type.clone()
        }
    }

    /// The saved-link key of the video now playing; none while there is no video.
    pub(super) fn active_stream_cache_key(&self) -> Option<String> {
        let active = self.active();
        if active.video_id.trim().is_empty() {
            return None;
        }
        Some(crate::streams::StreamLinkCacheRepository::content_key(
            &self.content_type(),
            &active.video_id,
            Some(self.args.parent_meta_id.as_str()),
            active.season,
            active.episode,
        ))
    }

    pub(super) fn is_series(&self) -> bool {
        self.args.parent_meta_type == "series"
    }

    /// PlayerScreenRuntimePlaybackActions.kt `playbackSession`.
    pub(super) fn playback_session(&self) -> WatchProgressPlaybackSession {
        let a = self.active();
        let args = &self.args;
        let video_id = if a.video_id.trim().is_empty() {
            crate::watch::build_playback_video_id(&args.parent_meta_id, a.season, a.episode, Some(a.video_id.as_str()))
        } else {
            a.video_id.clone()
        };
        let server = a.is_server_source();
        WatchProgressPlaybackSession {
            profile_id: args.profile_id,
            content_type: self.content_type(),
            parent_meta_id: args.parent_meta_id.clone(),
            parent_meta_type: args.parent_meta_type.clone(),
            video_id,
            title: args.title.clone(),
            logo: args.logo.clone(),
            poster: args.poster.clone(),
            background: args.background.clone(),
            season_number: a.season,
            episode_number: a.episode,
            episode_title: a.episode_title,
            episode_thumbnail: a.episode_thumbnail,
            provider_name: a.provider_name,
            provider_addon_id: a.provider_addon_id,
            last_stream_title: a.stream_title,
            last_stream_subtitle: a.stream_subtitle,
            pause_description: Some(a.pause_description).filter(|d| !d.is_empty()),
            last_source_url: (!server).then_some(a.url),
        }
    }
}

#[cfg(test)]
mod tests {
    //! PlayerSourceIdentityTest.kt and the subtitle extras case of PlayerScreenRuntimeStateTest.kt.
    use super::*;
    use serde_json::{json, Value};

    fn stream(fields: Value) -> StreamItem {
        let mut value = json!({ "name": "1080p", "addonName": "Provider", "addonId": "provider" });
        for (key, field) in fields.as_object().expect("object") {
            value[key.as_str()] = field.clone();
        }
        serde_json::from_value(value).expect("stream")
    }

    fn active(stream: Option<StreamItem>, url: &str) -> ActiveSource {
        ActiveSource::from_args(&PlaybackArgs { stream, source_url: url.to_string(), ..Default::default() })
    }

    #[test]
    fn a_resolved_debrid_source_keeps_its_original_identity() {
        let debrid = |filename: &str| stream(json!({ "clientResolve": { "service": "debrid", "filename": filename } }));
        let selected = debrid("selected.mkv");
        let key = active(Some(selected.clone()), "https://cdn.example/resolved").identity_key;
        assert_eq!(key, player_source_identity_key(&selected));
        assert_ne!(key, player_source_identity_key(&debrid("other.mkv")));
    }

    #[test]
    fn direct_streams_match_their_entry_in_a_reloaded_list() {
        let direct = |hash: &str| {
            stream(json!({ "url": "https://example/movie", "behaviorHints": { "videoHash": hash, "filename": "movie.mkv" } }))
        };
        let key = active(Some(direct("video-hash")), "https://example/movie").identity_key;
        assert_eq!(key, player_source_identity_key(&direct("video-hash")));
        assert_ne!(key, player_source_identity_key(&direct("other-hash")));
    }

    #[test]
    fn a_source_without_a_stream_is_known_by_its_url() {
        assert_eq!(active(None, "https://example/movie").identity_key.as_deref(), Some("url:https://example/movie"));
    }

    #[test]
    fn the_subtitle_request_extras_come_from_the_picked_stream() {
        let picked = stream(json!({ "behaviorHints": { "filename": "Movie.2024.mkv", "videoSize": 42 } }));
        let extras = active(Some(picked), "https://example/movie").subtitle_extras;
        assert_eq!(
            extras,
            Some(SubtitleRequestExtras { filename: Some("Movie.2024.mkv".to_string()), video_size: Some(42), video_hash: None })
        );
        assert_eq!(active(None, "https://example/movie").subtitle_extras, None);
    }
}
