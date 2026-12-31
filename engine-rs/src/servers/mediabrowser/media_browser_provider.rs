//! Port of MediaBrowserProvider.kt, MediaBrowserClient.kt, MediaBrowserMapper.kt, MediaBrowserModels.kt,
//! plus emby/EmbyProvider.kt and jellyfin/JellyfinProvider.kt (they only configure this provider).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::content::{MetaDetails, MetaVideo};
use crate::core::{config, Core};
use crate::home::MetaPreview;
use crate::streams::StreamSubtitle;
use crate::tracking::{parse_tracking_external_ids, TrackingExternalIds};

use crate::servers::http_util::*;
use crate::servers::server_models::*;
use crate::servers::server_provider::*;

pub const JELLYFIN_PROVIDER_ID: &str = "jellyfin";
pub const EMBY_PROVIDER_ID: &str = "emby";

const API_KEY: &str = "api_key";
const MAX_STREAMING_BITRATE: i64 = 1_000_000_000;
const TITLE_LOOKUP_LIMIT: i32 = 20;
const LIST_FIELDS: &str = "Overview,Genres,ProviderIds,PremiereDate";
const DETAIL_FIELDS: &str = "Overview,Genres,ProviderIds,People,PremiereDate,EndDate";
const TEXT_SUBTITLES: [&str; 6] = ["srt", "subrip", "ass", "ssa", "vtt", "webvtt"];
const IMAGE_SUBTITLES: [&str; 3] = ["pgssub", "dvdsub", "dvbsub"];
pub(crate) const TICKS_PER_MS: i64 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaBrowserFlavor {
    Jellyfin,
    Emby,
}

/// What a refused request's HTTP status means.
pub fn server_failure_for(status: u16) -> ServerFailure {
    match status {
        401 => ServerFailure::AuthRequired,
        403 => ServerFailure::Forbidden,
        404 => ServerFailure::NotFound,
        500..=599 => ServerFailure::Unreachable,
        _ => ServerFailure::Failed,
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct PublicInfo {
    server_name: Option<String>,
    version: Option<String>,
    product_name: Option<String>,
    id: Option<String>,
    #[serde(rename = "aiostreams")]
    aio_streams: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AuthResult {
    #[serde(default)]
    user: Option<UserInfo>,
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    server_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct UserInfo {
    id: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct ItemsResult {
    items: Vec<BaseItem>,
    total_record_count: Option<i32>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct BaseItem {
    id: String,
    name: Option<String>,
    #[serde(rename = "Type")]
    kind: Option<String>,
    collection_type: Option<String>,
    overview: Option<String>,
    production_year: Option<i32>,
    premiere_date: Option<String>,
    end_date: Option<String>,
    status: Option<String>,
    community_rating: Option<f64>,
    official_rating: Option<String>,
    run_time_ticks: Option<i64>,
    genres: Vec<String>,
    people: Vec<PersonInfo>,
    provider_ids: Map<String, Value>,
    image_tags: BTreeMap<String, String>,
    backdrop_image_tags: Vec<String>,
    parent_backdrop_item_id: Option<String>,
    parent_backdrop_image_tags: Vec<String>,
    parent_logo_item_id: Option<String>,
    parent_logo_image_tag: Option<String>,
    series_id: Option<String>,
    series_name: Option<String>,
    series_primary_image_tag: Option<String>,
    index_number: Option<i32>,
    index_number_end: Option<i32>,
    parent_index_number: Option<i32>,
    location_type: Option<String>,
    user_data: Option<UserItemData>,
    media_sources: Vec<MediaSource>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct PersonInfo {
    id: Option<String>,
    name: Option<String>,
    role: Option<String>,
    #[serde(rename = "Type")]
    kind: Option<String>,
    primary_image_tag: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct UserItemData {
    playback_position_ticks: Option<i64>,
    played: bool,
    last_played_date: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct MediaSource {
    id: String,
    #[serde(rename = "Type")]
    kind: Option<String>,
    name: Option<String>,
    path: Option<String>,
    container: Option<String>,
    size: Option<i64>,
    #[serde(rename = "ETag")]
    e_tag: Option<String>,
    supports_direct_play: bool,
    supports_direct_stream: bool,
    transcoding_url: Option<String>,
    default_audio_stream_index: Option<i32>,
    media_streams: Vec<MediaStream>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct MediaStream {
    #[serde(rename = "Type")]
    kind: Option<String>,
    index: Option<i32>,
    language: Option<String>,
    display_title: Option<String>,
    width: Option<i32>,
    height: Option<i32>,
    delivery_method: Option<String>,
    delivery_url: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaybackInfoRequest {
    user_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio_stream_index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subtitle_stream_index: Option<i32>,
    max_streaming_bitrate: i64,
    enable_direct_play: bool,
    enable_direct_stream: bool,
    enable_transcoding: bool,
    allow_video_stream_copy: bool,
    allow_audio_stream_copy: bool,
    auto_open_live_stream: bool,
    is_playback: bool,
    device_profile: Value,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct PlaybackInfoResult {
    media_sources: Vec<MediaSource>,
    play_session_id: Option<String>,
    error_code: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaybackReport<'a> {
    item_id: &'a str,
    media_source_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    play_session_id: Option<&'a str>,
    position_ticks: i64,
    is_paused: bool,
    play_method: &'a str,
    can_seek: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    event_name: Option<&'a str>,
}

struct Endpoint {
    path: String,
    query: Vec<(&'static str, String)>,
}

impl Endpoint {
    fn new(path: impl Into<String>) -> Self {
        Self { path: path.into(), query: Vec::new() }
    }
    fn user(path: impl Into<String>, user_id: &str) -> Self {
        Self { path: path.into(), query: vec![("userId", user_id.to_string())] }
    }
}

type Query = Vec<(&'static str, Option<String>)>;

fn some(value: impl ToString) -> Option<String> {
    Some(value.to_string())
}

fn is(value: &Option<String>, expected: &str) -> bool {
    value.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(expected))
}

pub(crate) fn normalize_server_address(input: &str, api_path: &str) -> Option<String> {
    let mut value = input.trim().trim_end_matches('/').to_string();
    if value.is_empty() {
        return None;
    }
    if !value.contains("://") {
        value = format!("http://{value}");
    }
    let url = web_url(&value)?;
    if url.host_str().map_or(true, str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some_and(|p| !p.is_empty())
    {
        return None;
    }
    let mut path = url.path().trim_end_matches('/');
    path = path.strip_suffix("/web/index.html").unwrap_or(path);
    path = path.strip_suffix("/web").unwrap_or(path).trim_end_matches('/');
    if !api_path.is_empty() && path.len() >= api_path.len() {
        let cut = path.len() - api_path.len();
        if path.get(cut..).is_some_and(|end| end.eq_ignore_ascii_case(api_path)) {
            path = &path[..cut];
        }
    }
    Some(format!("{}{path}", origin(&url)).trim_end_matches('/').to_string())
}

fn header_value(value: &str) -> String {
    value.chars().filter(|c| !matches!(c, '"' | '\r' | '\n')).collect()
}

fn item_type(kind: ServerMediaKind) -> &'static str {
    match kind {
        ServerMediaKind::Movie => "Movie",
        ServerMediaKind::Series => "Series",
        ServerMediaKind::Collection => "BoxSet",
        ServerMediaKind::Mixed => "Movie,Series",
    }
}

fn media_kind(item: &BaseItem) -> Option<ServerMediaKind> {
    if is(&item.kind, "Movie") {
        Some(ServerMediaKind::Movie)
    } else if is(&item.kind, "Series") {
        Some(ServerMediaKind::Series)
    } else if is(&item.kind, "BoxSet") || is(&item.kind, "Folder") {
        Some(ServerMediaKind::Collection)
    } else {
        None
    }
}

fn external_ids(item: &BaseItem) -> TrackingExternalIds {
    let mut ids = TrackingExternalIds::default();
    for (key, value) in &item.provider_ids {
        let Some(id) = value.as_str().map(str::trim).filter(|v| !v.is_empty()) else { continue };
        let name = key.trim().to_lowercase();
        let namespace = if name == "myanimelist" { "mal" } else { &name };
        ids = ids.merge_missing(&parse_tracking_external_ids(Some(&format!("{namespace}:{id}"))));
    }
    ids.imdb = ids.imdb.filter(|v| v.starts_with("tt"));
    ids
}

fn library_kind(collection_type: Option<&str>, kind: Option<&str>) -> Option<ServerMediaKind> {
    match collection_type.map(str::to_lowercase).as_deref() {
        Some("movies") => Some(ServerMediaKind::Movie),
        Some("tvshows") => Some(ServerMediaKind::Series),
        Some("boxsets") => Some(ServerMediaKind::Collection),
        None | Some("") | Some("mixed") => kind
            .is_some_and(|k| k.eq_ignore_ascii_case("CollectionFolder"))
            .then_some(ServerMediaKind::Mixed),
        _ => None,
    }
}

fn ticks_to_minutes(ticks: i64) -> i32 {
    (ticks / TICKS_PER_MS / 60_000) as i32
}

fn format_rating(value: f64) -> String {
    format!("{:?}", (value * 10.0).round() / 10.0)
}

fn resolution_label(stream: &MediaStream) -> Option<String> {
    let width = stream.width.unwrap_or(0);
    let height = stream.height.unwrap_or(0);
    if width >= 3200 || height >= 2000 {
        Some("4K".into())
    } else if width >= 1800 || height >= 1000 {
        Some("1080p".into())
    } else if width >= 1200 || height >= 700 {
        Some("720p".into())
    } else if height > 0 {
        Some(format!("{height}p"))
    } else {
        None
    }
}

struct Mapper<'a> {
    base_url: String,
    connection_id: &'a str,
}

impl Mapper<'_> {
    fn reference(&self, item_id: &str) -> String {
        ServerItemRef { connection_id: self.connection_id.to_string(), item_id: item_id.to_string() }.encode()
    }

    fn image(&self, item_id: &str, kind: &str, tag: &str, width: Option<i32>, height: Option<i32>) -> Option<String> {
        build_url(
            &self.base_url,
            &format!("/Items/{}/Images/{kind}", path_segment(item_id)),
            &[
                ("tag", some(tag)),
                ("maxWidth", width.map(|w| w.to_string())),
                ("maxHeight", height.map(|h| h.to_string())),
                ("quality", some("90")),
            ],
        )
        .ok()
    }

    fn primary_image(&self, item: &BaseItem) -> Option<String> {
        item.image_tags.get("Primary").and_then(|t| self.image(&item.id, "Primary", t, None, Some(600)))
    }

    fn backdrop_image(&self, item: &BaseItem) -> Option<String> {
        match item.backdrop_image_tags.first() {
            Some(tag) => self.image(&item.id, "Backdrop/0", tag, Some(1920), None),
            None => item.parent_backdrop_item_id.as_ref().and_then(|parent| {
                item.parent_backdrop_image_tags
                    .first()
                    .and_then(|tag| self.image(parent, "Backdrop/0", tag, Some(1920), None))
            }),
        }
    }

    fn logo_image(&self, item: &BaseItem) -> Option<String> {
        match item.image_tags.get("Logo") {
            Some(tag) => self.image(&item.id, "Logo", tag, Some(800), None),
            None => item.parent_logo_item_id.as_ref().and_then(|parent| {
                item.parent_logo_image_tag.as_ref().and_then(|tag| self.image(parent, "Logo", tag, Some(800), None))
            }),
        }
    }

    fn release_info(&self, item: &BaseItem, kind: ServerMediaKind) -> Option<String> {
        let start = item.production_year?;
        if kind != ServerMediaKind::Series {
            return Some(start.to_string());
        }
        let end = item.end_date.as_ref().and_then(|d| d.chars().take(4).collect::<String>().parse::<i32>().ok());
        Some(if is(&item.status, "Continuing") {
            format!("{start}\u{2013}")
        } else {
            match end {
                Some(end) if end != start => format!("{start}\u{2013}{end}"),
                _ => start.to_string(),
            }
        })
    }

    fn preview(&self, item: &BaseItem) -> Option<MetaPreview> {
        let kind = media_kind(item)?;
        let base =
            new_preview(self.reference(&item.id), kind.content_type(), item.name.clone().unwrap_or_default()).ok()?;
        Some(MetaPreview {
            poster: self.primary_image(item),
            banner: self.backdrop_image(item),
            logo: self.logo_image(item),
            description: item.overview.clone(),
            release_info: item.production_year.map(|y| y.to_string()),
            raw_release_date: item.premiere_date.as_ref().map(|d| d.chars().take(10).collect()),
            imdb_rating: item.community_rating.map(format_rating),
            genres: item.genres.clone(),
            ..base
        })
    }

    fn title(&self, item: &BaseItem) -> Option<ServerTitle> {
        self.preview(item).map(|preview| ServerTitle { preview, external_ids: external_ids(item) })
    }

    fn resume_title(&self, item: &BaseItem) -> Option<ServerTitle> {
        if !is(&item.kind, "Episode") {
            return self.title(item);
        }
        let series_id = item.series_id.as_ref()?;
        let name = item.series_name.clone().or_else(|| item.name.clone()).unwrap_or_default();
        let base = new_preview(self.reference(series_id), ServerMediaKind::Series.content_type(), name).ok()?;
        let preview = MetaPreview {
            poster: item
                .series_primary_image_tag
                .as_ref()
                .and_then(|t| self.image(series_id, "Primary", t, None, Some(600))),
            banner: self.backdrop_image(item),
            logo: self.logo_image(item),
            description: item.overview.clone(),
            ..base
        };
        Some(ServerTitle { preview, external_ids: TrackingExternalIds::default() })
    }

    fn details(&self, item: &BaseItem, episodes: &[BaseItem]) -> ServerResult<MetaDetails> {
        let kind = media_kind(item).unwrap_or(ServerMediaKind::Movie);
        let base =
            new_details(self.reference(&item.id), kind.content_type(), item.name.clone().unwrap_or_default())?;
        let names = |role: &str| -> Vec<String> {
            item.people.iter().filter(|p| is(&p.kind, role)).filter_map(|p| p.name.clone()).collect()
        };
        let mut cast = Vec::new();
        for person in &item.people {
            let Some(name) = person.name.clone().filter(|n| !n.trim().is_empty()) else { continue };
            if !is(&person.kind, "Actor") {
                continue;
            }
            let mut entry = new_person(name)?;
            entry.role = person.role.clone();
            entry.photo = person.id.as_ref().and_then(|id| {
                person.primary_image_tag.as_ref().and_then(|t| self.image(id, "Primary", t, None, Some(300)))
            });
            cast.push(entry);
        }
        let videos = episodes.iter().map(|e| self.video(e)).collect::<ServerResult<Vec<_>>>()?;
        Ok(MetaDetails {
            imdb_id: external_ids(item).imdb,
            poster: self.primary_image(item),
            background: self.backdrop_image(item),
            logo: self.logo_image(item),
            description: item.overview.clone(),
            release_info: self.release_info(item, kind),
            status: item.status.clone(),
            imdb_rating: item.community_rating.map(format_rating),
            age_rating: item.official_rating.clone(),
            runtime: item.run_time_ticks.map(|t| format!("{} min", ticks_to_minutes(t))),
            genres: item.genres.clone(),
            director: names("Director"),
            writer: names("Writer"),
            cast,
            videos,
            ..base
        })
    }

    fn user_state(&self, item: &BaseItem) -> Option<ServerUserState> {
        let data = item.user_data.as_ref()?;
        Some(ServerUserState {
            video_id: self.reference(&item.id),
            position_ms: data.playback_position_ticks.unwrap_or(0) / TICKS_PER_MS,
            duration_ms: item.run_time_ticks.unwrap_or(0) / TICKS_PER_MS,
            played: data.played,
            last_played_epoch_ms: data.last_played_date.as_deref().and_then(crate::core::time::iso_to_millis),
            season: item.parent_index_number,
            episode: item.index_number,
            title: item.name.clone(),
        })
    }

    fn video(&self, item: &BaseItem) -> ServerResult<MetaVideo> {
        let base = new_video(self.reference(&item.id), item.name.clone().unwrap_or_default())?;
        Ok(MetaVideo {
            released: item.premiere_date.clone(),
            available: !is(&item.location_type, "Virtual"),
            thumbnail: item.image_tags.get("Primary").and_then(|t| self.image(&item.id, "Primary", t, Some(640), None)),
            season: item.parent_index_number,
            episode: item.index_number,
            overview: item.overview.clone(),
            runtime: item.run_time_ticks.map(ticks_to_minutes),
            rating: item.community_rating,
            ..base
        })
    }

    fn candidates(&self, item: &BaseItem) -> Vec<ServerCandidate> {
        if is(&item.location_type, "Virtual") {
            return Vec::new();
        }
        let item_ref = ServerItemRef { connection_id: self.connection_id.to_string(), item_id: item.id.clone() };
        let sources: Vec<&MediaSource> = item.media_sources.iter().filter(|s| !is(&s.kind, "Placeholder")).collect();
        sources
            .iter()
            .map(|source| {
                let video = source.media_streams.iter().find(|s| is(&s.kind, "Video"));
                let audio = source.media_streams.iter().find(|s| is(&s.kind, "Audio"));
                let description = [
                    video.and_then(|v| v.display_title.clone()),
                    audio.and_then(|a| a.display_title.clone()),
                    source.container.as_ref().map(|c| c.to_uppercase()),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" \u{2022} ");
                ServerCandidate {
                    target: ServerPlaybackTarget { item: item_ref.clone(), media_source_id: Some(source.id.clone()) },
                    title: source
                        .name
                        .clone()
                        .filter(|n| !n.trim().is_empty() && sources.len() > 1)
                        .or_else(|| video.and_then(resolution_label))
                        .unwrap_or_else(|| source.name.clone().unwrap_or_default()),
                    description: Some(description).filter(|d| !d.trim().is_empty()),
                    filename: source.path.as_ref().map(|p| {
                        let name = p.rsplit('/').next().unwrap_or(p);
                        name.rsplit('\\').next().unwrap_or(name).to_string()
                    }),
                    size_bytes: source.size,
                }
            })
            .collect()
    }
}

fn track(stream: &MediaStream, selected: Option<i32>) -> Option<ServerTrack> {
    let index = stream.index?;
    Some(ServerTrack {
        index,
        label: stream.display_title.clone().or_else(|| stream.language.clone()).unwrap_or_else(|| index.to_string()),
        language: stream.language.clone(),
        selected: Some(index) == selected,
    })
}

fn device_profile(capabilities: &ServerPlayerCapabilities) -> Value {
    let direct = if capabilities.direct_play_all && capabilities.allow_direct_play {
        serde_json::json!([{ "Type": "Video" }])
    } else {
        serde_json::json!([{
            "Type": "Video",
            "Container": "mp4,m4v,mkv,webm,mov",
            "VideoCodec": "h264,hevc,vp8,vp9,av1",
            "AudioCodec": "aac,mp3,ac3,eac3,flac,opus,vorbis",
        }])
    };
    let profile = |format: &str, method: &str| serde_json::json!({ "Format": format, "Method": method });
    let mut subtitles: Vec<Value> = TEXT_SUBTITLES
        .iter()
        .copied()
        .chain(["mov_text"])
        .chain(IMAGE_SUBTITLES)
        .map(|f| profile(f, "Embed"))
        .collect();
    subtitles.extend(TEXT_SUBTITLES.iter().map(|f| profile(f, "External")));
    subtitles.extend(IMAGE_SUBTITLES.iter().map(|f| profile(f, "Encode")));
    serde_json::json!({
        "Name": "Nuvio",
        "MaxStreamingBitrate": MAX_STREAMING_BITRATE,
        "DirectPlayProfiles": direct,
        "TranscodingProfiles": [{
            "Type": "Video",
            "Container": "ts",
            "VideoCodec": "hevc,h264",
            "AudioCodec": "aac,mp3,ac3",
            "Protocol": "hls",
            "Context": "Streaming",
            "MaxAudioChannels": "6",
            "MinSegments": 1,
            "BreakOnNonKeyFrames": false,
        }],
        "SubtitleProfiles": subtitles,
    })
}

fn with_api_key(url: String, token: &str) -> String {
    if query_value(&url, API_KEY).is_some() || query_value(&url, "ApiKey").is_some() {
        return url;
    }
    let separator = if url.contains('?') { "&" } else { "?" };
    format!("{url}{separator}{API_KEY}={token}")
}

pub struct MediaBrowserProvider {
    core: Arc<Core>,
    pub flavor: MediaBrowserFlavor,
    id: &'static str,
    aio_streams_servers: Mutex<HashMap<String, bool>>,
    library_genres: Mutex<HashMap<String, String>>,
}

/// Kotlin `object JellyfinProvider`.
pub type JellyfinProvider = MediaBrowserProvider;
/// Kotlin `object EmbyProvider`.
pub type EmbyProvider = MediaBrowserProvider;

impl MediaBrowserProvider {
    pub fn jellyfin(core: Arc<Core>) -> Self {
        Self::build(core, MediaBrowserFlavor::Jellyfin, JELLYFIN_PROVIDER_ID)
    }

    pub fn emby(core: Arc<Core>) -> Self {
        Self::build(core, MediaBrowserFlavor::Emby, EMBY_PROVIDER_ID)
    }

    fn build(core: Arc<Core>, flavor: MediaBrowserFlavor, id: &'static str) -> Self {
        Self { core, flavor, id, aio_streams_servers: Default::default(), library_genres: Default::default() }
    }

    fn jellyfin_like(&self) -> bool {
        self.flavor == MediaBrowserFlavor::Jellyfin
    }

    fn api_path(&self) -> &'static str {
        if self.jellyfin_like() {
            ""
        } else {
            "/emby"
        }
    }

    fn api_root(&self, session: &ServerSession) -> String {
        format!("{}{}", session.connection.address, self.api_path())
    }

    fn resolve(&self, session: &ServerSession, server_url: &str) -> String {
        let api_path = self.api_path();
        if !api_path.is_empty()
            && server_url.get(..api_path.len()).is_some_and(|p| p.eq_ignore_ascii_case(api_path))
        {
            format!("{}{server_url}", session.connection.address)
        } else {
            format!("{}{server_url}", self.api_root(session))
        }
    }

    fn device_id(&self) -> String {
        let app = self.core.app();
        let client = app.account.sync_client_identity.current_client_id();
        app.servers.server_repository.profile_device_id(&client)
    }

    pub(crate) fn authorization_value(&self, device_id: &str, token: Option<&str>) -> String {
        let platform = header_value(&crate::runtime::get_platform().name);
        let mut value = format!(
            "MediaBrowser Client=\"Nuvio\", Device=\"{platform}\", DeviceId=\"{}\", Version=\"{}\"",
            header_value(device_id),
            header_value(config::VERSION_NAME)
        );
        if let Some(token) = token {
            value.push_str(&format!(", Token=\"{}\"", header_value(token)));
        }
        value
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute(
        &self,
        method: Method,
        base_url: &str,
        path: &str,
        token: Option<&str>,
        query: &[(&str, Option<String>)],
        body: Option<String>,
        allow_redirect: bool,
    ) -> ServerResult<ApiResponse> {
        let url = build_url(base_url, path, query)?;
        let header = if self.jellyfin_like() { "Authorization" } else { "X-Emby-Authorization" };
        let mut headers = vec![
            ("Accept", "application/json".to_string()),
            (header, self.authorization_value(&self.device_id(), token)),
        ];
        if body.is_some() {
            headers.push(("Content-Type", "application/json".to_string()));
        }
        let response = send(&self.core, method, &url, &headers, body).await?;
        if allow_redirect && (300..400).contains(&response.status) {
            return Ok(response);
        }
        if !(200..300).contains(&response.status) {
            return Err(ServerException::new(
                server_failure_for(response.status),
                Some(format!("HTTP {}", response.status)),
            ));
        }
        Ok(response)
    }

    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        session: &ServerSession,
        endpoint: Endpoint,
        query: Query,
    ) -> ServerResult<T> {
        // Endpoint parameters come first; a later parameter of the same name replaces it.
        let mut all: Query = endpoint
            .query
            .into_iter()
            .filter(|(k, _)| !query.iter().any(|(q, _)| q == k))
            .map(|(k, v)| (k, Some(v)))
            .collect();
        all.extend(query);
        let response = self
            .execute(Method::GET, &self.api_root(session), &endpoint.path, Some(&session.token), &all, None, false)
            .await?;
        parse(&response.body)
    }

    fn views_endpoint(&self, user: &str) -> Endpoint {
        if self.jellyfin_like() {
            Endpoint::user("/UserViews", user)
        } else {
            Endpoint::new(format!("/Users/{}/Views", path_segment(user)))
        }
    }

    fn items_endpoint(&self, user: &str) -> Endpoint {
        if self.jellyfin_like() {
            Endpoint::user("/Items", user)
        } else {
            Endpoint::new(format!("/Users/{}/Items", path_segment(user)))
        }
    }

    fn item_endpoint(&self, user: &str, item: &str) -> Endpoint {
        if self.jellyfin_like() {
            Endpoint::user(format!("/Items/{}", path_segment(item)), user)
        } else {
            Endpoint::new(format!("/Users/{}/Items/{}", path_segment(user), path_segment(item)))
        }
    }

    fn resume_endpoint(&self, user: &str) -> Endpoint {
        if self.jellyfin_like() {
            Endpoint::user("/UserItems/Resume", user)
        } else {
            Endpoint::new(format!("/Users/{}/Items/Resume", path_segment(user)))
        }
    }

    fn played_endpoint(&self, user: &str, item: &str) -> Endpoint {
        if self.jellyfin_like() {
            Endpoint::user(format!("/UserPlayedItems/{}", path_segment(item)), user)
        } else {
            Endpoint::new(format!("/Users/{}/PlayedItems/{}", path_segment(user), path_segment(item)))
        }
    }

    fn title_lookup_query(&self, query: &ServerTitleQuery) -> Option<(&'static str, String)> {
        if self.jellyfin_like() {
            return query
                .name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(|n| ("searchTerm", n.to_string()));
        }
        let ids: Vec<String> = [
            query.ids.imdb.as_ref().map(|v| format!("imdb.{v}")),
            query.ids.tmdb.map(|v| format!("tmdb.{v}")),
            query.ids.tvdb.as_ref().map(|v| format!("tvdb.{v}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!ids.is_empty()).then(|| ("anyProviderIdEquals", ids.join(",")))
    }

    fn title_retry_query(&self, query: &ServerTitleQuery) -> Option<(&'static str, String)> {
        if !self.jellyfin_like() {
            return None;
        }
        let original = query.original_name.as_deref().map(str::trim).filter(|n| !n.is_empty())?;
        let name = query.name.as_deref().map(str::trim).map(str::to_lowercase);
        (name != Some(original.to_lowercase())).then(|| ("searchTerm", original.to_string()))
    }

    pub(crate) fn is_supported_version(&self, version: Option<&str>) -> bool {
        let Some(version) = version else { return false };
        let actual: Vec<Option<i32>> = version
            .split('.')
            .map(|part| part.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok())
            .collect();
        if actual.first().copied().flatten().is_none() {
            return false;
        }
        for (index, minimum) in self.minimum_version().split('.').filter_map(|p| p.parse::<i32>().ok()).enumerate() {
            let part = actual.get(index).copied().flatten().unwrap_or(0);
            if part != minimum {
                return part > minimum;
            }
        }
        true
    }

    fn is_supported(&self, info: &PublicInfo) -> bool {
        if !self.jellyfin_like()
            && info.product_name.as_ref().is_some_and(|p| p.to_lowercase().contains("jellyfin"))
        {
            return false;
        }
        self.is_supported_version(info.version.as_deref())
    }

    async fn public_info(&self, base_url: &str) -> ServerResult<(String, PublicInfo)> {
        let path = "/System/Info/Public";
        let api_path = self.api_path();
        let root = format!("{base_url}{api_path}");
        let response = self.execute(Method::GET, &root, path, None, &[], None, true).await?;
        if (300..400).contains(&response.status) {
            let redirected = response
                .location
                .as_deref()
                .map(|l| l.split(&format!("{api_path}{path}")).next().unwrap_or(l))
                .and_then(|l| normalize_server_address(l, api_path))
                .filter(|l| l != base_url)
                .ok_or_else(|| ServerException::new(ServerFailure::Failed, None))?;
            let root = format!("{redirected}{api_path}");
            let retried = self.execute(Method::GET, &root, path, None, &[], None, false).await?;
            return Ok((redirected, parse(&retried.body)?));
        }
        Ok((base_url.to_string(), parse(&response.body)?))
    }

    fn mapper<'a>(&self, session: &'a ServerSession) -> Mapper<'a> {
        Mapper { base_url: self.api_root(session), connection_id: &session.connection.id }
    }

    async fn library_items(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        start: i32,
        limit: i32,
        genre_id: Option<&str>,
    ) -> ServerResult<ItemsResult> {
        let collection = library.kind == ServerMediaKind::Collection;
        let query: Query = vec![
            ("parentId", some(&library.id)),
            ("recursive", some(!collection)),
            ("includeItemTypes", (!collection).then(|| item_type(library.kind).to_string())),
            ("fields", some(LIST_FIELDS)),
            ("imageTypeLimit", some("1")),
            ("enableImageTypes", some("Primary,Backdrop,Logo")),
            ("genreIds", genre_id.filter(|g| !g.is_empty()).map(str::to_string)),
            ("sortBy", some(if collection { "SortName" } else { "DateCreated,SortName" })),
            ("sortOrder", some(if collection { "Ascending" } else { "Descending" })),
            ("startIndex", some(start)),
            ("limit", some(limit)),
            ("enableTotalRecordCount", some("true")),
        ];
        self.get(session, self.items_endpoint(&session.connection.remote_user_id), query).await
    }

    async fn is_aio_streams(&self, session: &ServerSession) -> bool {
        let root = self.api_root(session);
        if let Some(known) = self.aio_streams_servers.lock().get(&root) {
            return *known;
        }
        let Ok((_, info)) = self.public_info(&session.connection.address).await else { return false };
        let detected = info.aio_streams.is_some_and(|v| !v.is_null());
        self.aio_streams_servers.lock().insert(root, detected);
        detected
    }

    async fn item(&self, session: &ServerSession, item_id: &str, fields: &str) -> ServerResult<BaseItem> {
        let endpoint = self.item_endpoint(&session.connection.remote_user_id, item_id);
        self.get(session, endpoint, vec![("fields", some(fields))]).await
    }

    async fn title_entries(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        filter: (&'static str, String),
    ) -> ServerResult<Vec<ServerIndexEntry>> {
        let query: Query = vec![
            ("parentId", some(&library.id)),
            ("recursive", some("true")),
            ("includeItemTypes", some(item_type(library.kind))),
            ("fields", some("ProviderIds,ProductionYear")),
            ("enableImages", some("false")),
            ("enableUserData", some("false")),
            ("limit", some(TITLE_LOOKUP_LIMIT)),
            (filter.0, Some(filter.1)),
        ];
        let result: ItemsResult =
            self.get(session, self.items_endpoint(&session.connection.remote_user_id), query).await?;
        Ok(result
            .items
            .iter()
            .map(|i| ServerIndexEntry { item_id: i.id.clone(), ids: external_ids(i), year: i.production_year })
            .collect())
    }

    fn playback_session(
        &self,
        session: &ServerSession,
        request: &ServerPlaybackRequest,
        info: PlaybackInfoResult,
        device_id: &str,
    ) -> ServerResult<ServerPlaybackSession> {
        let item_id = &request.target.item.item_id;
        match info.error_code.as_deref() {
            None => {}
            Some("NotAllowed") => return Err(ServerException::new(ServerFailure::Forbidden, None)),
            Some(code) => return Err(ServerException::new(ServerFailure::Unsupported, Some(code.to_string()))),
        }
        let source = info
            .media_sources
            .iter()
            .find(|s| Some(&s.id) == request.target.media_source_id.as_ref())
            .or_else(|| info.media_sources.iter().find(|s| !is(&s.kind, "Placeholder")))
            .ok_or_else(|| ServerException::new(ServerFailure::NotFound, None))?;
        let (url, method) = if source.supports_direct_play && request.capabilities.allow_direct_play {
            let url = build_url(
                &self.api_root(session),
                &format!("/Videos/{}/stream", path_segment(item_id)),
                &[
                    ("static", some("true")),
                    ("mediaSourceId", some(&source.id)),
                    ("playSessionId", info.play_session_id.clone()),
                    ("deviceId", some(device_id)),
                    ("tag", source.e_tag.clone()),
                    (API_KEY, some(&session.token)),
                ],
            )?;
            (url, ServerPlayMethod::DirectPlay)
        } else if let Some(transcoding) = &source.transcoding_url {
            let url = with_api_key(self.resolve(session, transcoding), &session.token);
            let method = if source.supports_direct_stream {
                ServerPlayMethod::DirectStream
            } else {
                ServerPlayMethod::Transcode
            };
            (url, method)
        } else {
            return Err(ServerException::new(ServerFailure::Unsupported, None));
        };
        let subtitles: Vec<StreamSubtitle> = source
            .media_streams
            .iter()
            .filter(|s| is(&s.kind, "Subtitle") && is(&s.delivery_method, "External"))
            .filter_map(|stream| {
                let delivery = stream.delivery_url.as_ref()?;
                serde_json::from_value(serde_json::json!({
                    "url": with_api_key(self.resolve(session, delivery), &session.token),
                    "language": stream.language.as_deref().unwrap_or("und"),
                    "name": stream.display_title,
                }))
                .ok()
            })
            .collect();
        let index_of = |name: &str| query_value(&url, name).and_then(|v| v.parse::<i32>().ok());
        let selected_audio =
            index_of("AudioStreamIndex").or(request.audio_stream_index).or(source.default_audio_stream_index);
        let selected_subtitle = index_of("SubtitleStreamIndex");
        let audio_tracks =
            source.media_streams.iter().filter(|s| is(&s.kind, "Audio")).filter_map(|s| track(s, selected_audio)).collect();
        let burn_in_subtitles = source
            .media_streams
            .iter()
            .filter(|s| is(&s.kind, "Subtitle") && is(&s.delivery_method, "Encode"))
            .filter_map(|s| track(s, selected_subtitle))
            .collect();
        let transcode_reasons = query_value(&url, "TranscodeReasons")
            .map(decode)
            .map(|v| v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect())
            .unwrap_or_default();
        Ok(ServerPlaybackSession {
            target: request.target.clone(),
            media_source_id: source.id.clone(),
            url,
            headers: Default::default(),
            subtitles,
            play_session_id: info.play_session_id.clone(),
            play_method: method,
            audio_tracks,
            burn_in_subtitles,
            transcode_reasons,
        })
    }
}

const CAPABILITIES: [ServerCapability; 5] = [
    ServerCapability::Search,
    ServerCapability::ExternalIdLookup,
    ServerCapability::UserStateRead,
    ServerCapability::UserStateWrite,
    ServerCapability::Transcoding,
];

#[async_trait]
impl ServerProvider for MediaBrowserProvider {
    fn id(&self) -> &str {
        self.id
    }
    fn display_name(&self) -> &str {
        match self.flavor {
            MediaBrowserFlavor::Jellyfin => "Jellyfin",
            MediaBrowserFlavor::Emby => "Emby",
        }
    }
    fn capabilities(&self) -> &[ServerCapability] {
        &CAPABILITIES
    }
    fn minimum_version(&self) -> &str {
        match self.flavor {
            MediaBrowserFlavor::Jellyfin => "10.9",
            MediaBrowserFlavor::Emby => "4.7",
        }
    }

    async fn sign_in(&self, address: &str, username: &str, password: &str) -> ServerResult<ServerSignIn> {
        let normalized = normalize_server_address(address, self.api_path())
            .ok_or_else(|| ServerException::new(ServerFailure::NotFound, None))?;
        let (base_url, info) = self.public_info(&normalized).await?;
        if !self.is_supported(&info) {
            return Err(ServerException::new(ServerFailure::Unsupported, None));
        }
        crate::core::log::add_secret(password);
        let root = format!("{base_url}{}", self.api_path());
        let body = serde_json::json!({ "Username": username, "Pw": password }).to_string();
        let response =
            self.execute(Method::POST, &root, "/Users/AuthenticateByName", None, &[], Some(body), false).await?;
        let result: AuthResult = parse(&response.body)?;
        let auth = || ServerException::new(ServerFailure::AuthRequired, None);
        let user = result.user.ok_or_else(auth)?;
        let token = result.access_token.filter(|t| !t.trim().is_empty()).ok_or_else(auth)?;
        crate::core::log::add_secret(&token);
        let server_id =
            result.server_id.or(info.id).ok_or_else(|| ServerException::new(ServerFailure::Failed, None))?;
        let server_name = info
            .server_name
            .filter(|n| !n.trim().is_empty())
            .or_else(|| web_url(&base_url).and_then(|u| u.host_str().map(str::to_string)))
            .unwrap_or_default();
        Ok(ServerSignIn {
            address: base_url,
            server_name,
            server_id,
            user_id: user.id,
            user_name: user.name.unwrap_or_else(|| username.to_string()),
            token,
        })
    }

    async fn sign_out(&self, session: &ServerSession) -> ServerResult<()> {
        let root = self.api_root(session);
        self.execute(Method::POST, &root, "/Sessions/Logout", Some(&session.token), &[], None, false).await?;
        Ok(())
    }

    async fn libraries(&self, session: &ServerSession) -> ServerResult<Vec<ServerLibrary>> {
        let result: ItemsResult =
            self.get(session, self.views_endpoint(&session.connection.remote_user_id), Vec::new()).await?;
        Ok(result
            .items
            .into_iter()
            .filter_map(|view| {
                let kind = library_kind(view.collection_type.as_deref(), view.kind.as_deref())?;
                Some(ServerLibrary { id: view.id, name: view.name.unwrap_or_default(), kind, selected: true })
            })
            .collect())
    }

    async fn library_page(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        start: i32,
        limit: i32,
    ) -> ServerResult<ServerPage<ServerTitle>> {
        let key = format!("{}:{}", session.connection.id, library.id);
        let known = self.library_genres.lock().get(&key).cloned();
        let mut result = self.library_items(session, library, start, limit, known.as_deref()).await?;
        if result.items.is_empty() && start == 0 && known.is_none() && library.kind != ServerMediaKind::Collection {
            let genres: ItemsResult = self
                .get(
                    session,
                    Endpoint::new("/Genres"),
                    vec![
                        ("parentId", some(&library.id)),
                        ("userId", some(&session.connection.remote_user_id)),
                        ("limit", some("1")),
                    ],
                )
                .await?;
            let genre = genres.items.into_iter().next().map(|g| g.id).unwrap_or_default();
            self.library_genres.lock().insert(key, genre.clone());
            if !genre.is_empty() {
                result = self.library_items(session, library, start, limit, Some(&genre)).await?;
            }
        }
        let mapper = self.mapper(session);
        Ok(ServerPage {
            items: result.items.iter().filter_map(|i| mapper.title(i)).collect(),
            total_count: result.total_record_count,
        })
    }

    async fn collection_page(
        &self,
        session: &ServerSession,
        collection_id: &str,
        start: i32,
        limit: i32,
    ) -> ServerResult<ServerPage<ServerTitle>> {
        let result: ItemsResult = self
            .get(
                session,
                self.items_endpoint(&session.connection.remote_user_id),
                vec![
                    ("parentId", some(collection_id)),
                    ("fields", some(LIST_FIELDS)),
                    ("imageTypeLimit", some("1")),
                    ("enableImageTypes", some("Primary,Backdrop,Logo")),
                    ("startIndex", some(start)),
                    ("limit", some(limit)),
                    ("enableTotalRecordCount", some("true")),
                ],
            )
            .await?;
        let mapper = self.mapper(session);
        Ok(ServerPage {
            items: result.items.iter().filter_map(|i| mapper.title(i)).collect(),
            total_count: result.total_record_count,
        })
    }

    async fn search(
        &self,
        session: &ServerSession,
        kind: ServerMediaKind,
        libraries: &[ServerLibrary],
        query: &str,
        limit: i32,
    ) -> ServerResult<Vec<ServerTitle>> {
        let scopes: Vec<Option<String>> = if self.is_aio_streams(session).await {
            vec![None]
        } else {
            libraries.iter().map(|l| Some(l.id.clone())).collect()
        };
        let pages = futures::future::try_join_all(scopes.into_iter().map(|parent| {
            self.get::<ItemsResult>(
                session,
                self.items_endpoint(&session.connection.remote_user_id),
                vec![
                    ("parentId", parent),
                    ("recursive", some("true")),
                    ("includeItemTypes", some(item_type(kind))),
                    ("searchTerm", some(query)),
                    ("limit", some(limit)),
                    ("fields", some(LIST_FIELDS)),
                    ("imageTypeLimit", some("1")),
                    ("enableImageTypes", some("Primary,Backdrop,Logo")),
                ],
            )
        }))
        .await?;
        let mapper = self.mapper(session);
        let mut seen = HashSet::new();
        Ok(pages
            .iter()
            .flat_map(|p| p.items.iter())
            .filter_map(|i| mapper.title(i))
            .filter(|t| seen.insert(t.preview.id.clone()))
            .take(limit.max(0) as usize)
            .collect())
    }

    async fn resume_items(&self, session: &ServerSession, limit: i32) -> ServerResult<Vec<ServerTitle>> {
        let result: ItemsResult = self
            .get(
                session,
                self.resume_endpoint(&session.connection.remote_user_id),
                vec![
                    ("limit", some(limit)),
                    ("mediaTypes", some("Video")),
                    ("fields", some(LIST_FIELDS)),
                    ("imageTypeLimit", some("1")),
                    ("enableImageTypes", some("Primary,Backdrop,Logo,Thumb")),
                ],
            )
            .await?;
        let libraries = session.connection.selected_libraries_all();
        let mapper = self.mapper(session);
        let mut seen = HashSet::new();
        Ok(result
            .items
            .iter()
            .filter_map(|i| mapper.resume_title(i))
            .filter(|title| {
                ServerMediaKind::from_content_type(Some(&title.preview.r#type))
                    .is_some_and(|kind| libraries.iter().any(|l| l.holds(kind)))
            })
            .filter(|t| seen.insert(t.preview.id.clone()))
            .collect())
    }

    async fn details(&self, session: &ServerSession, item_id: &str) -> ServerResult<ServerItemDetails> {
        let item = self.item(session, item_id, DETAIL_FIELDS).await?;
        let episodes = if media_kind(&item) == Some(ServerMediaKind::Series) {
            let result: ItemsResult = self
                .get(
                    session,
                    Endpoint::new(format!("/Shows/{}/Episodes", path_segment(item_id))),
                    vec![
                        ("userId", some(&session.connection.remote_user_id)),
                        ("fields", some("Overview,ProviderIds")),
                        ("enableUserData", some("true")),
                    ],
                )
                .await?;
            result.items
        } else {
            Vec::new()
        };
        let mapper = self.mapper(session);
        let states: &[BaseItem] = if episodes.is_empty() { std::slice::from_ref(&item) } else { &episodes };
        Ok(ServerItemDetails {
            meta: mapper.details(&item, &episodes)?,
            external_ids: external_ids(&item),
            user_states: states.iter().filter_map(|i| mapper.user_state(i)).collect(),
        })
    }

    async fn candidates(&self, session: &ServerSession, item_id: &str) -> ServerResult<Vec<ServerCandidate>> {
        let item = self.item(session, item_id, "MediaSources").await?;
        Ok(self.mapper(session).candidates(&item))
    }

    async fn set_played(&self, session: &ServerSession, item_id: &str, played: bool) -> ServerResult<()> {
        let endpoint = self.played_endpoint(&session.connection.remote_user_id, item_id);
        let query: Query = endpoint.query.into_iter().map(|(k, v)| (k, Some(v))).collect();
        let method = if played { Method::POST } else { Method::DELETE };
        self.execute(method, &self.api_root(session), &endpoint.path, Some(&session.token), &query, None, false)
            .await?;
        Ok(())
    }

    async fn external_id_index(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        start: i32,
        limit: i32,
    ) -> ServerResult<ServerPage<ServerIndexEntry>> {
        let result: ItemsResult = self
            .get(
                session,
                self.items_endpoint(&session.connection.remote_user_id),
                vec![
                    ("parentId", some(&library.id)),
                    ("recursive", some("true")),
                    ("includeItemTypes", some(item_type(library.kind))),
                    ("fields", some("ProviderIds")),
                    ("enableImages", some("false")),
                    ("enableUserData", some("false")),
                    ("startIndex", some(start)),
                    ("limit", some(limit)),
                    ("enableTotalRecordCount", some("true")),
                ],
            )
            .await?;
        Ok(ServerPage {
            items: result
                .items
                .iter()
                .map(|i| ServerIndexEntry { item_id: i.id.clone(), ids: external_ids(i), year: None })
                .collect(),
            total_count: result.total_record_count,
        })
    }

    async fn lookup_title(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        query: &ServerTitleQuery,
    ) -> ServerResult<Option<Vec<ServerIndexEntry>>> {
        let Some(filter) = self.title_lookup_query(query) else { return Ok(None) };
        let mut found = self.title_entries(session, library, filter).await?;
        if !verified_title_matches(&found, query).is_empty() {
            return Ok(Some(found));
        }
        if let Some(retry) = self.title_retry_query(query) {
            found.extend(self.title_entries(session, library, retry).await?);
        }
        Ok(Some(found))
    }

    async fn find_episode(
        &self,
        session: &ServerSession,
        series_item_id: &str,
        season: i32,
        episode: i32,
    ) -> ServerResult<Option<ServerEpisode>> {
        let result: ItemsResult = self
            .get(
                session,
                Endpoint::new(format!("/Shows/{}/Episodes", path_segment(series_item_id))),
                vec![
                    ("userId", some(&session.connection.remote_user_id)),
                    ("season", some(season)),
                    ("fields", some("PremiereDate")),
                    ("enableImages", some("false")),
                    ("enableUserData", some("false")),
                ],
            )
            .await?;
        let mut matches = result.items.into_iter().filter(|item| {
            item.parent_index_number == Some(season)
                && item.index_number == Some(episode)
                && item.index_number_end.map_or(true, |end| end == episode)
                && !is(&item.location_type, "Virtual")
        });
        Ok(match (matches.next(), matches.next()) {
            (Some(item), None) => Some(ServerEpisode { item_id: item.id, premiere_date: item.premiere_date }),
            _ => None,
        })
    }

    async fn prepare_playback(
        &self,
        session: &ServerSession,
        request: &ServerPlaybackRequest,
    ) -> ServerResult<ServerPlaybackSession> {
        let item_id = &request.target.item.item_id;
        let body = PlaybackInfoRequest {
            user_id: session.connection.remote_user_id.clone(),
            media_source_id: request.target.media_source_id.clone(),
            audio_stream_index: request.audio_stream_index,
            subtitle_stream_index: request.subtitle_stream_index,
            max_streaming_bitrate: MAX_STREAMING_BITRATE,
            enable_direct_play: request.capabilities.allow_direct_play,
            enable_direct_stream: true,
            enable_transcoding: true,
            allow_video_stream_copy: true,
            allow_audio_stream_copy: true,
            auto_open_live_stream: false,
            is_playback: true,
            device_profile: device_profile(&request.capabilities),
        };
        let query: Query = vec![
            ("userId", some(&session.connection.remote_user_id)),
            ("mediaSourceId", body.media_source_id.clone()),
            ("audioStreamIndex", body.audio_stream_index.map(|v| v.to_string())),
            ("subtitleStreamIndex", body.subtitle_stream_index.map(|v| v.to_string())),
            ("maxStreamingBitrate", some(body.max_streaming_bitrate)),
            ("enableDirectPlay", some(body.enable_direct_play)),
        ];
        let text = serde_json::to_string(&body).map_err(|_| ServerException::new(ServerFailure::Failed, None))?;
        let response = self
            .execute(
                Method::POST,
                &self.api_root(session),
                &format!("/Items/{}/PlaybackInfo", path_segment(item_id)),
                Some(&session.token),
                &query,
                Some(text),
                false,
            )
            .await?;
        let info: PlaybackInfoResult = parse(&response.body)?;
        self.playback_session(session, request, info, &self.device_id())
    }

    async fn report(
        &self,
        session: &ServerSession,
        playback: &ServerPlaybackSession,
        event: &ServerPlaybackEvent,
    ) -> ServerResult<()> {
        let path = match event.kind {
            ServerPlaybackEventType::Start => "/Sessions/Playing",
            ServerPlaybackEventType::Stop => "/Sessions/Playing/Stopped",
            _ => "/Sessions/Playing/Progress",
        };
        let report = PlaybackReport {
            item_id: &playback.target.item.item_id,
            media_source_id: &playback.media_source_id,
            play_session_id: playback.play_session_id.as_deref(),
            position_ticks: event.position_ms.max(0).saturating_mul(TICKS_PER_MS),
            is_paused: event.is_paused,
            play_method: playback.play_method.wire_name(),
            can_seek: true,
            event_name: match event.kind {
                ServerPlaybackEventType::Pause => Some("Pause"),
                ServerPlaybackEventType::Resume => Some("Unpause"),
                ServerPlaybackEventType::Progress => Some("TimeUpdate"),
                _ => None,
            },
        };
        let body = serde_json::to_string(&report).map_err(|_| ServerException::new(ServerFailure::Failed, None))?;
        let root = self.api_root(session);
        self.execute(Method::POST, &root, path, Some(&session.token), &[], Some(body), false).await?;
        Ok(())
    }
}

/// Port of the address half of MediaBrowserConnectionTest.
#[cfg(test)]
mod address_tests {
    use super::normalize_server_address;

    #[test]
    fn addresses_are_normalized_and_bad_ones_refused() {
        let plain = |input: &str| normalize_server_address(input, "");
        assert_eq!(plain("192.168.1.10:8096").as_deref(), Some("http://192.168.1.10:8096"));
        assert_eq!(plain(" https://media.example.com/jellyfin/ ").as_deref(), Some("https://media.example.com/jellyfin"));
        assert_eq!(
            plain("https://media.example.com/jellyfin/web/index.html").as_deref(),
            Some("https://media.example.com/jellyfin")
        );
        assert_eq!(plain("http://host:8096/web/?x=1#/home").as_deref(), Some("http://host:8096"));
        assert_eq!(plain("https://media.example.com/emby").as_deref(), Some("https://media.example.com/emby"));
        assert_eq!(
            normalize_server_address("https://media.example.com/emby/web/index.html", "/emby").as_deref(),
            Some("https://media.example.com")
        );
        assert_eq!(normalize_server_address("http://host:8096/EMBY/", "/emby").as_deref(), Some("http://host:8096"));
        for bad in ["", "ftp://host", "https://user:secret@host"] {
            assert_eq!(plain(bad), None, "{bad}");
        }
    }
}

#[cfg(test)]
#[path = "media_browser_tests.rs"]
mod protocol_tests;
