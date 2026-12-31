//! Port of PlexProvider.kt. Sign-in goes through plex.tv (see `account`), then a server and a Plex Home user are
//! chosen; the saved token is the one plex.tv hands out for that server and user.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;
use rand::Rng;
use reqwest::Method;

use crate::core::time::now_millis;
use crate::core::Core;
use crate::servers::http_util::{build_url, parse, path_segment};
use crate::servers::server_models::*;
use crate::servers::server_provider::*;
use crate::streams::StreamSubtitle;

use super::plex_account_client::PlexAccountClient;
use super::plex_client::{PlexClient, PlexRequest, TOKEN_HEADER};
use super::plex_mapper::{plex_kind, plex_type_number, PlexMapper};
use super::plex_models::*;

pub const PLEX_PROVIDER_ID: &str = "plex";

const IDENTITY_PATH: &str = "/identity";
const SECTIONS_PATH: &str = "/library/sections";
const METADATA_PATH: &str = "/library/metadata";
const PARTS_PATH: &str = "/library/parts";
const CONTINUE_WATCHING_PATH: &str = "/hubs/continueWatching/items";
const ON_DECK_PATH: &str = "/library/onDeck";
const SCROBBLE_PATH: &str = "/:/scrobble";
const UNSCROBBLE_PATH: &str = "/:/unscrobble";
const TIMELINE_PATH: &str = "/:/timeline";
const TRANSCODE_DECISION_PATH: &str = "/video/:/transcode/universal/decision";
const TRANSCODE_START_PATH: &str = "/video/:/transcode/universal/start.m3u8";
const TRANSCODE_STOP_PATH: &str = "/video/:/transcode/universal/stop";
const LIBRARY_IDENTIFIER: &str = "com.plexapp.plugins.library";
const SESSION_HEADER: &str = "X-Plex-Session-Identifier";
const PROFILE_EXTRA_HEADER: &str = "X-Plex-Client-Profile-Extra";
/// What the player takes from a Plex conversion: HLS in MPEG-TS with H.264 or HEVC, and the common audio codecs.
const PROFILE_EXTRA: &str = "add-transcode-target(type=videoProfile&context=streaming&protocol=hls&container=mpegts&videoCodec=h264,hevc&audioCodec=aac,ac3,eac3,mp3&replace=true)+add-transcode-target-audio-codec(type=videoProfile&context=streaming&protocol=hls&audioCodec=ac3,eac3)+add-direct-play-profile(type=videoProfile&container=mkv,mp4,mov,ts,avi,webm&videoCodec=*&audioCodec=*)";
const DECISION_FAILED_FROM: i32 = 2000;
const PLAY_EXPIRY_MS: i64 = 6 * 60 * 60_000;
const ITEM_TTL_MS: i64 = 30_000;
const LEAVES_TTL_MS: i64 = 60_000;
const MAX_CACHED: usize = 32;
const TITLE_LOOKUP_LIMIT: i32 = 50;
const TEXT_SUBTITLES: [&str; 6] = ["srt", "ass", "ssa", "vtt", "webvtt", "smi"];
const DIRECT_CONTAINERS: [&str; 5] = ["mp4", "m4v", "mkv", "webm", "mov"];
const DIRECT_VIDEO_CODECS: [&str; 5] = ["h264", "hevc", "vp8", "vp9", "av1"];
const DIRECT_AUDIO_CODECS: [&str; 7] = ["aac", "mp3", "ac3", "eac3", "flac", "opus", "vorbis"];
const LEAVES_EXCLUDED: &str = "Media,Genre,Country,Director,Writer,Role,Producer,Similar,Collection,Field,Mood,Style,Rating";

type Query = Vec<(&'static str, Option<String>)>;

struct PlexPlay {
    rating_key: String,
    key: String,
    duration_ms: i64,
    transcoded: bool,
    prepared_at_ms: i64,
    playing: bool,
}

pub struct PlexProvider {
    pub account: PlexAccountClient,
    client: PlexClient,
    plays: Mutex<HashMap<String, PlexPlay>>,
    items: Mutex<HashMap<String, (i64, MetadataWire)>>,
    leaves: Mutex<HashMap<String, (i64, Vec<MetadataWire>)>>,
}

fn not_found() -> ServerException {
    ServerException::new(ServerFailure::NotFound, None)
}

fn label(stream: &StreamWire) -> String {
    [&stream.extended_display_title, &stream.display_title, &stream.title, &stream.language]
        .into_iter()
        .find_map(|v| v.clone().filter(|v| !v.trim().is_empty()))
        .or_else(|| stream.codec.as_ref().map(|c| c.to_uppercase()))
        .unwrap_or_else(|| stream.id.to_string())
}

fn section_path(library: &ServerLibrary) -> String {
    format!("{SECTIONS_PATH}/{}/all", path_segment(&library.id))
}

fn section_query(library: &ServerLibrary) -> Query {
    vec![("type", plex_type_number(library.kind).map(str::to_string)), ("includeGuids", Some("1".into()))]
}

fn page(start: i32, size: i32) -> Query {
    vec![
        ("X-Plex-Container-Start", Some(start.max(0).to_string())),
        ("X-Plex-Container-Size", Some(size.max(1).to_string())),
    ]
}

fn mapper(session: &ServerSession) -> PlexMapper<'_> {
    PlexMapper { address: &session.connection.address, connection_id: &session.connection.id }
}

fn new_play_session() -> String {
    let mut rng = rand::thread_rng();
    (0..32).map(|_| std::char::from_digit(rng.gen_range(0..16), 16).unwrap_or('0')).collect()
}

fn container(body: &str) -> Option<MediaContainerWire> {
    parse::<ContainerReply>(body).ok().map(|r| r.container.unwrap_or_default())
}

/// The player only takes some formats itself; desktop plays everything (`direct_play_all`).
fn can_direct_play(media: &MediaWire, capabilities: &ServerPlayerCapabilities) -> bool {
    if capabilities.direct_play_all {
        return true;
    }
    let fits = |value: &Option<String>, supported: &[&str]| match value {
        Some(v) if !v.trim().is_empty() => v.split(',').all(|p| supported.contains(&p.trim().to_lowercase().as_str())),
        _ => true,
    };
    fits(&media.container, &DIRECT_CONTAINERS)
        && fits(&media.video_codec, &DIRECT_VIDEO_CODECS)
        && fits(&media.audio_codec, &DIRECT_AUDIO_CODECS)
}

fn transcode_query(item: &MetadataWire, media_index: usize, play_session: &str, burn_subtitles: bool) -> Query {
    let path = if item.key.trim().is_empty() {
        format!("{METADATA_PATH}/{}", item.rating_key)
    } else {
        item.key.clone()
    };
    let text = |v: &str| Some(v.to_string());
    vec![
        ("path", Some(path)),
        ("mediaIndex", Some(media_index.to_string())),
        ("partIndex", text("0")),
        ("protocol", text("hls")),
        ("fastSeek", text("1")),
        ("directPlay", text("0")),
        ("directStream", text("1")),
        ("directStreamAudio", text("1")),
        ("subtitleSize", text("100")),
        ("audioBoost", text("100")),
        ("subtitles", text(if burn_subtitles { "burn" } else { "none" })),
        ("session", text(play_session)),
        (SESSION_HEADER, text(play_session)),
        ("copyts", text("1")),
        ("hasMDE", text("1")),
    ]
}

impl PlexProvider {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            account: PlexAccountClient::new(core.clone()),
            client: PlexClient::new(core),
            plays: Default::default(),
            items: Default::default(),
            leaves: Default::default(),
        }
    }

    /// The server's own id at `address`; None when nothing that answers as Plex is there.
    pub async fn machine_id(&self, address: &str) -> Option<String> {
        let response = self.client.execute(Method::GET, address, IDENTITY_PATH, PlexRequest::default()).await.ok()?;
        container(&response.body)?.machine_identifier.filter(|v| !v.trim().is_empty())
    }

    pub async fn reach(&self, server: &PlexServer) -> PlexServer {
        self.account.reach(server, |address| async move { self.machine_id(&address).await }).await
    }

    /// Kotlin `signIn(server, user)`: the connection for `user` on a reached `server`. A server without an address
    /// yields an empty one (`sign_in_checked` is the throwing form).
    pub fn sign_in_with(&self, server: &PlexServer, user: &PlexAccount) -> ServerSignIn {
        ServerSignIn {
            address: server.address.clone().unwrap_or_default(),
            server_name: server.name.clone(),
            server_id: server.machine_id.clone(),
            user_id: user.id.clone(),
            user_name: user.name.clone(),
            token: server.access_token.clone(),
        }
    }

    pub(crate) fn sign_in_checked(&self, server: &PlexServer, user: &PlexAccount) -> ServerResult<ServerSignIn> {
        if server.address.is_none() {
            return Err(ServerException::new(ServerFailure::Unreachable, None));
        }
        Ok(self.sign_in_with(server, user))
    }

    /// `server` as the Plex Home `user` sees it, with that user's own token; keeps the address found for `owner`.
    pub async fn server_for(&self, user: &PlexAccount, owner: &PlexAccount, server: &PlexServer) -> ServerResult<PlexServer> {
        if user.uuid == owner.uuid {
            return Ok(server.clone());
        }
        self.account
            .servers(&user.token)
            .await?
            .into_iter()
            .find(|s| s.machine_id == server.machine_id)
            .map(|s| s.reached(server.reach, server.address.clone()))
            .ok_or_else(|| ServerException::new(ServerFailure::Forbidden, None))
    }

    async fn request(
        &self,
        method: Method,
        session: &ServerSession,
        path: &str,
        query: &[(&str, Option<String>)],
        extra_headers: &[(&str, String)],
    ) -> ServerResult<String> {
        let options = PlexRequest { token: Some(&session.token), query, extra_headers, ..Default::default() };
        Ok(self.client.execute(method, &session.connection.address, path, options).await?.body)
    }

    async fn get(&self, session: &ServerSession, path: &str, query: Query) -> ServerResult<MediaContainerWire> {
        let body = self.request(Method::GET, session, path, &query, &[]).await?;
        container(&body).ok_or_else(|| ServerException::new(ServerFailure::Failed, None))
    }

    async fn item(&self, session: &ServerSession, rating_key: &str, fresh: bool) -> ServerResult<MetadataWire> {
        let key = format!("{}|{rating_key}", session.connection.id);
        if !fresh {
            if let Some((at, item)) = self.items.lock().get(&key) {
                if now_millis() - at < ITEM_TTL_MS {
                    return Ok(item.clone());
                }
            }
        }
        let query = vec![("includeGuids", Some("1".into())), ("includeExtras", Some("0".into()))];
        let reply = self.get(session, &format!("{METADATA_PATH}/{}", path_segment(rating_key)), query).await?;
        let item = reply.metadata.into_iter().next().ok_or_else(not_found)?;
        let mut items = self.items.lock();
        if items.len() >= MAX_CACHED {
            items.clear();
        }
        items.insert(key, (now_millis(), item.clone()));
        Ok(item)
    }

    /// Every episode of a show in one call, kept briefly for the next-episode and matching lookups around a play.
    async fn all_leaves(&self, session: &ServerSession, show_key: &str, fresh: bool) -> ServerResult<Vec<MetadataWire>> {
        let key = format!("{}|{show_key}", session.connection.id);
        if !fresh {
            if let Some((at, episodes)) = self.leaves.lock().get(&key) {
                if now_millis() - at < LEAVES_TTL_MS {
                    return Ok(episodes.clone());
                }
            }
        }
        let query = vec![
            ("excludeElements", Some(LEAVES_EXCLUDED.to_string())),
            ("excludeFields", Some("tagline".to_string())),
        ];
        let reply = self.get(session, &format!("{METADATA_PATH}/{}/allLeaves", path_segment(show_key)), query).await?;
        let episodes: Vec<MetadataWire> =
            reply.metadata.into_iter().filter(|m| !m.rating_key.trim().is_empty()).collect();
        let mut leaves = self.leaves.lock();
        if leaves.len() >= MAX_CACHED {
            leaves.clear();
        }
        leaves.insert(key, (now_millis(), episodes.clone()));
        Ok(episodes)
    }

    fn forget(&self, session: &ServerSession) {
        let prefix = format!("{}|", session.connection.id);
        self.items.lock().retain(|k, _| !k.starts_with(&prefix));
        self.leaves.lock().retain(|k, _| !k.starts_with(&prefix));
    }

    /// Plex refuses the file itself, not the browsing, when it blocks playback away from home without a pass.
    async fn check_readable(&self, session: &ServerSession, path: &str) -> ServerResult<()> {
        let options = PlexRequest { token: Some(&session.token), first_byte_only: true, ..Default::default() };
        match self.client.execute(Method::GET, &session.connection.address, path, options).await {
            Err(error) if error.failure == ServerFailure::Forbidden => {
                Err(ServerException::new(ServerFailure::RemotePlaybackBlocked, None))
            }
            _ => Ok(()),
        }
    }

    async fn decide(&self, session: &ServerSession, query: &[(&str, Option<String>)]) -> ServerResult<MediaContainerWire> {
        let extra = [(PROFILE_EXTRA_HEADER, PROFILE_EXTRA.to_string())];
        let body = match self.request(Method::GET, session, TRANSCODE_DECISION_PATH, query, &extra).await {
            Ok(body) => body,
            Err(error) if error.failure == ServerFailure::Forbidden => {
                return Err(ServerException::new(ServerFailure::RemotePlaybackBlocked, None))
            }
            Err(error) => return Err(error),
        };
        let Some(reply) = container(&body) else { return Ok(MediaContainerWire::default()) };
        if reply.general_decision_code.unwrap_or(0) >= DECISION_FAILED_FROM {
            return Err(ServerException::new(ServerFailure::Unsupported, reply.general_decision_text.clone()));
        }
        Ok(reply)
    }

    /// Plex keeps the chosen audio and subtitle on the file for the user, so both are set before asking for a stream.
    async fn choose_streams(
        &self,
        session: &ServerSession,
        part_id: i64,
        audio: Option<i32>,
        subtitle: Option<i32>,
    ) -> ServerResult<()> {
        let query = [
            ("audioStreamID", audio.map(|v| v.to_string())),
            ("subtitleStreamID", subtitle.map(|v| v.to_string())),
            ("allParts", Some("1".to_string())),
        ];
        self.request(Method::PUT, session, &format!("{PARTS_PATH}/{part_id}"), &query, &[]).await?;
        Ok(())
    }

    fn external_subtitles(&self, session: &ServerSession, part: &PartWire) -> ServerResult<Vec<StreamSubtitle>> {
        let mut result = Vec::new();
        for stream in &part.streams {
            let Some(key) = stream.key.as_ref().filter(|k| k.starts_with('/')) else { continue };
            let text_codec = stream.codec.as_ref().is_some_and(|c| TEXT_SUBTITLES.contains(&c.to_lowercase().as_str()));
            if stream.stream_type != STREAM_SUBTITLE || !text_codec {
                continue;
            }
            let value = serde_json::json!({
                "url": build_url(&session.connection.address, key, &[])?,
                "language": stream.language_code.clone().filter(|l| !l.trim().is_empty()).unwrap_or_else(|| "und".into()),
                "name": label(stream),
                "headers": { TOKEN_HEADER: session.token },
            });
            result.extend(serde_json::from_value::<StreamSubtitle>(value).ok());
        }
        Ok(result)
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
impl ServerProvider for PlexProvider {
    fn id(&self) -> &str {
        PLEX_PROVIDER_ID
    }
    fn display_name(&self) -> &str {
        "Plex"
    }
    fn capabilities(&self) -> &[ServerCapability] {
        &CAPABILITIES
    }
    fn minimum_version(&self) -> &str {
        ""
    }

    async fn libraries(&self, session: &ServerSession) -> ServerResult<Vec<ServerLibrary>> {
        let reply = self.get(session, SECTIONS_PATH, Vec::new()).await?;
        Ok(reply
            .directories
            .into_iter()
            .filter_map(|section| {
                let kind = plex_kind(&section.kind)?;
                if section.key.trim().is_empty() {
                    return None;
                }
                let name = if section.title.trim().is_empty() { section.key.clone() } else { section.title };
                Some(ServerLibrary { id: section.key, name, kind, selected: true })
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
        let mut query = section_query(library);
        query.extend(page(start, limit));
        query.push(("sort", Some("addedAt:desc".into())));
        let reply = self.get(session, &section_path(library), query).await?;
        let mapper = mapper(session);
        Ok(ServerPage {
            items: reply.metadata.iter().filter_map(|m| mapper.title(m)).collect(),
            total_count: reply.total_size,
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
        let replies = futures::future::try_join_all(libraries.iter().filter(|l| l.holds(kind)).map(|library| {
            let mut params = section_query(library);
            params.extend(page(0, limit));
            params.push(("title", Some(query.trim().to_string())));
            async move { self.get(session, &section_path(library), params).await }
        }))
        .await?;
        let mapper = mapper(session);
        let mut seen = HashSet::new();
        Ok(replies
            .iter()
            .flat_map(|r| r.metadata.iter())
            .filter_map(|m| mapper.title(m))
            .filter(|t| seen.insert(t.preview.id.clone()))
            .take(limit.max(0) as usize)
            .collect())
    }

    async fn details(&self, session: &ServerSession, item_id: &str) -> ServerResult<ServerItemDetails> {
        let item = self.item(session, item_id, true).await?;
        let show = item.kind == "show";
        let episodes = if show { self.all_leaves(session, item_id, true).await? } else { Vec::new() };
        let mapper = mapper(session);
        let states: &[MetadataWire] = if show { &episodes } else { std::slice::from_ref(&item) };
        Ok(ServerItemDetails {
            meta: mapper.details(&item, &episodes)?,
            external_ids: super::plex_mapper::external_ids(&item),
            user_states: states.iter().map(|m| mapper.user_state(m)).collect(),
        })
    }

    /// Items started and not finished. Plex's On Deck also lists the next unwatched episode.
    async fn resume_items(&self, session: &ServerSession, limit: i32) -> ServerResult<Vec<ServerTitle>> {
        let mut query = page(0, limit * 2);
        query.push(("includeGuids", Some("1".into())));
        let reply = match self.get(session, CONTINUE_WATCHING_PATH, query.clone()).await {
            Err(error) if error.failure == ServerFailure::NotFound => self.get(session, ON_DECK_PATH, query).await?,
            other => other?,
        };
        let sections: HashSet<String> = session.connection.selected_libraries_all().into_iter().map(|l| l.id).collect();
        let mapper = mapper(session);
        let items = if reply.metadata.is_empty() {
            reply.hubs.into_iter().flat_map(|h| h.metadata).collect()
        } else {
            reply.metadata
        };
        let mut seen = HashSet::new();
        Ok(items
            .iter()
            .filter(|m| m.view_offset.unwrap_or(0) > 0)
            .filter(|m| m.library_section_id.map_or(true, |id| sections.contains(&id.to_string())))
            .filter_map(|m| mapper.resume_title(m))
            .filter(|t| seen.insert(t.preview.id.clone()))
            .take(limit.max(0) as usize)
            .collect())
    }

    async fn set_played(&self, session: &ServerSession, item_id: &str, played: bool) -> ServerResult<()> {
        let query = [("key", Some(item_id.to_string())), ("identifier", Some(LIBRARY_IDENTIFIER.to_string()))];
        let path = if played { SCROBBLE_PATH } else { UNSCROBBLE_PATH };
        self.request(Method::GET, session, path, &query, &[]).await?;
        self.forget(session);
        Ok(())
    }

    async fn external_id_index(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        start: i32,
        limit: i32,
    ) -> ServerResult<ServerPage<ServerIndexEntry>> {
        let mut query = section_query(library);
        query.extend(page(start, limit));
        query.push(("sort", Some("titleSort".into())));
        let reply = self.get(session, &section_path(library), query).await?;
        let mapper = mapper(session);
        Ok(ServerPage {
            items: reply.metadata.iter().map(|m| mapper.index_entry(m)).collect(),
            total_count: reply.total_size,
        })
    }

    /// A title search in `library`, by name and year first; the matcher compares the ids of what comes back.
    async fn lookup_title(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        query: &ServerTitleQuery,
    ) -> ServerResult<Option<Vec<ServerIndexEntry>>> {
        let mut seen = HashSet::new();
        let names: Vec<String> = [&query.name, &query.original_name]
            .into_iter()
            .flatten()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty() && seen.insert(n.clone()))
            .collect();
        if names.is_empty() {
            return Ok(None);
        }
        let mapper = mapper(session);
        let mut found: Vec<ServerIndexEntry> = Vec::new();
        let mut years: Vec<Option<String>> = query.year.map(|y| Some(y.to_string())).into_iter().collect();
        years.push(None);
        for name in &names {
            for year in &years {
                let mut params = section_query(library);
                params.extend(page(0, TITLE_LOOKUP_LIMIT));
                params.push(("title", Some(name.clone())));
                params.push(("year", year.clone()));
                let reply = self.get(session, &section_path(library), params).await?;
                for item in reply.metadata.iter().filter(|m| plex_kind(&m.kind) == Some(library.kind)) {
                    let entry = mapper.index_entry(item);
                    if !found.iter().any(|f| f.item_id == entry.item_id) {
                        found.push(entry);
                    }
                }
                if !verified_title_matches(&found, query).is_empty() {
                    return Ok(Some(found));
                }
            }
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
        let episodes = self.all_leaves(session, series_item_id, false).await?;
        let mut matches = episodes.iter().filter(|m| m.parent_index == Some(season) && m.index == Some(episode));
        Ok(match (matches.next(), matches.next()) {
            (Some(m), None) => Some(ServerEpisode {
                item_id: m.rating_key.clone(),
                premiere_date: m.originally_available_at.clone(),
            }),
            _ => None,
        })
    }

    async fn candidates(&self, session: &ServerSession, item_id: &str) -> ServerResult<Vec<ServerCandidate>> {
        let item = self.item(session, item_id, false).await?;
        Ok(mapper(session).candidates(&item))
    }

    async fn prepare_playback(
        &self,
        session: &ServerSession,
        request: &ServerPlaybackRequest,
    ) -> ServerResult<ServerPlaybackSession> {
        let rating_key = &request.target.item.item_id;
        let item = self.item(session, rating_key, false).await?;
        let media_index = item
            .media
            .iter()
            .position(|m| m.parts.iter().any(|p| Some(p.id.to_string()) == request.target.media_source_id))
            .unwrap_or(0);
        let media = item.media.get(media_index).ok_or_else(not_found)?;
        let part = media.parts.first().ok_or_else(not_found)?;
        if request.audio_stream_index.is_some() || request.subtitle_stream_index.is_some() {
            self.choose_streams(session, part.id, request.audio_stream_index, request.subtitle_stream_index).await?;
        }
        let play_session = new_play_session();
        let mut headers: std::collections::BTreeMap<String, String> =
            self.client.headers().into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        headers.insert(TOKEN_HEADER.into(), session.token.clone());
        headers.insert(SESSION_HEADER.into(), play_session.clone());
        let audio_tracks: Vec<ServerTrack> = part
            .streams
            .iter()
            .filter(|s| s.stream_type == STREAM_AUDIO)
            .map(|s| ServerTrack {
                index: s.id as i32,
                label: label(s),
                language: s.language_code.clone(),
                selected: request.audio_stream_index.map(|a| i64::from(a) == s.id).unwrap_or(s.selected),
            })
            .collect();
        let target = ServerPlaybackTarget { item: request.target.item.clone(), media_source_id: Some(part.id.to_string()) };
        let playback = if request.capabilities.allow_direct_play && can_direct_play(media, &request.capabilities) {
            let path = if part.key.starts_with('/') { part.key.clone() } else { format!("{PARTS_PATH}/{}/file", part.id) };
            self.check_readable(session, &path).await?;
            let url = build_url(&session.connection.address, &path, &[(SESSION_HEADER, Some(play_session.clone()))])?;
            ServerPlaybackSession {
                target,
                media_source_id: part.id.to_string(),
                url,
                headers,
                subtitles: self.external_subtitles(session, part)?,
                play_session_id: Some(play_session.clone()),
                play_method: ServerPlayMethod::DirectPlay,
                audio_tracks,
                burn_in_subtitles: Vec::new(),
                transcode_reasons: Vec::new(),
            }
        } else {
            let query = transcode_query(&item, media_index, &play_session, request.subtitle_stream_index.is_some());
            let decision = self.decide(session, &query).await?;
            let video: Vec<&StreamWire> = decision
                .metadata
                .first()
                .and_then(|m| m.media.first())
                .and_then(|m| m.parts.first())
                .map(|p| p.streams.iter().filter(|s| s.stream_type == STREAM_VIDEO).collect())
                .unwrap_or_default();
            let method = if !video.is_empty() && video.iter().all(|s| s.decision.as_deref() == Some("copy")) {
                ServerPlayMethod::DirectStream
            } else {
                ServerPlayMethod::Transcode
            };
            headers.insert(PROFILE_EXTRA_HEADER.into(), PROFILE_EXTRA.into());
            ServerPlaybackSession {
                target,
                media_source_id: part.id.to_string(),
                url: build_url(&session.connection.address, TRANSCODE_START_PATH, &query)?,
                headers,
                subtitles: self.external_subtitles(session, part)?,
                play_session_id: Some(play_session.clone()),
                play_method: method,
                audio_tracks,
                burn_in_subtitles: part
                    .streams
                    .iter()
                    .filter(|s| s.stream_type == STREAM_SUBTITLE)
                    .map(|s| ServerTrack {
                        index: s.id as i32,
                        label: label(s),
                        language: s.language_code.clone(),
                        selected: request.subtitle_stream_index.map(i64::from) == Some(s.id),
                    })
                    .collect(),
                transcode_reasons: if method == ServerPlayMethod::DirectStream {
                    Vec::new()
                } else {
                    decision.transcode_decision_text.clone().into_iter().filter(|t| !t.trim().is_empty()).collect()
                },
            }
        };
        let play = PlexPlay {
            rating_key: rating_key.clone(),
            key: if item.key.trim().is_empty() { format!("{METADATA_PATH}/{rating_key}") } else { item.key.clone() },
            duration_ms: item.duration.or(media.duration).unwrap_or(0),
            transcoded: playback.play_method != ServerPlayMethod::DirectPlay,
            prepared_at_ms: now_millis(),
            playing: false,
        };
        let mut plays = self.plays.lock();
        plays.insert(play_session, play);
        plays.retain(|_, entry| now_millis() - entry.prepared_at_ms <= PLAY_EXPIRY_MS);
        Ok(playback)
    }

    async fn report(
        &self,
        session: &ServerSession,
        playback: &ServerPlaybackSession,
        event: &ServerPlaybackEvent,
    ) -> ServerResult<()> {
        let Some(play_session) = playback.play_session_id.clone() else { return Ok(()) };
        let stop = event.kind == ServerPlaybackEventType::Stop;
        let state = if stop {
            "stopped"
        } else if event.is_paused || event.kind == ServerPlaybackEventType::Pause {
            "paused"
        } else {
            "playing"
        };
        // A play that never got going has no position worth keeping; a stop at 0 would clear the resume point.
        let (query, sends_timeline, transcoded) = {
            let mut plays = self.plays.lock();
            let Some(play) = plays.get_mut(&play_session) else { return Ok(()) };
            let sends_timeline = !stop || play.playing;
            if !stop {
                play.playing = true;
            }
            let query = [
                ("ratingKey", Some(play.rating_key.clone())),
                ("key", Some(play.key.clone())),
                ("state", Some(state.to_string())),
                ("time", Some(event.position_ms.max(0).to_string())),
                ("duration", (play.duration_ms > 0).then(|| play.duration_ms.to_string())),
                ("hasMDE", Some("1".to_string())),
            ];
            (query, sends_timeline, play.transcoded)
        };
        let header = [(SESSION_HEADER, play_session.clone())];
        let result = if sends_timeline {
            self.request(Method::GET, session, TIMELINE_PATH, &query, &header).await.map(|_| ())
        } else {
            Ok(())
        };
        if stop {
            self.plays.lock().remove(&play_session);
            self.forget(session);
            if transcoded {
                let query = [("session", Some(play_session))];
                let _ = self.request(Method::GET, session, TRANSCODE_STOP_PATH, &query, &header).await;
            }
        }
        result
    }
}

#[cfg(test)]
#[path = "plex_provider_tests.rs"]
mod tests;
