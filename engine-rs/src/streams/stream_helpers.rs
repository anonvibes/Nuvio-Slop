//! Stateless helpers: StreamParser, StreamTitlePreference, StreamClearKeys, PlaybackUrlCredentials,
//! PlaybackAvailability, FilenameEpisodeMatcher, StreamContextStore, YouTubeStreamResolver.
use std::collections::{BTreeMap, HashMap};

use base64::Engine as _;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{Map, Value};

use super::stream_models::*;

/// Kotlin `JsonPrimitive.contentOrNull`: the text of any primitive, None for null/objects/arrays.
pub(crate) fn primitive_content(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn string(obj: &Map<String, Value>, key: &str) -> Option<String> { obj.get(key).and_then(primitive_content) }
fn object<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> { obj.get(key).and_then(Value::as_object) }
fn boolean(obj: &Map<String, Value>, key: &str) -> Option<bool> {
    match obj.get(key) {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("true") => Some(true),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}
fn int(obj: &Map<String, Value>, key: &str) -> Option<i32> { string(obj, key)?.parse().ok() }
fn long(obj: &Map<String, Value>, key: &str) -> Option<i64> { string(obj, key)?.parse().ok() }
fn int_list(obj: &Map<String, Value>, key: &str) -> Vec<i32> {
    obj.get(key).and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| primitive_content(v)?.parse().ok()).collect())
        .unwrap_or_default()
}
/// Kotlin core `JsonObject.stringList`: non-blank primitive entries.
fn string_list(obj: &Map<String, Value>, key: &str) -> Vec<String> {
    obj.get(key).and_then(Value::as_array)
        .map(|a| a.iter().filter_map(primitive_content).filter(|s| !s.trim().is_empty()).collect())
        .unwrap_or_default()
}

/// Kotlin `object StreamParser`.
pub struct StreamParser;
impl StreamParser {
    pub fn parse(payload: &str, addon_name: &str, addon_id: &str, addon_logo: Option<&str>) -> anyhow::Result<Vec<StreamItem>> {
        let root: Value = serde_json::from_str(payload)?;
        let root = root.as_object().ok_or_else(|| anyhow::anyhow!("Stream response is not a JSON object"))?;
        let Some(streams) = root.get("streams").and_then(Value::as_array) else { return Ok(Vec::new()) };
        Ok(streams.iter().filter_map(|element| {
            let obj = element.as_object()?;
            let url = string(obj, "url");
            let info_hash = string(obj, "infoHash");
            let external_url = string(obj, "externalUrl");
            let trimmed = |key: &str| string(obj, key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
            let yt_id = trimmed("ytId");
            let client_resolve = object(obj, "clientResolve").map(to_client_resolve);
            let nzb_url = trimmed("nzbUrl");
            if url.is_none() && info_hash.is_none() && external_url.is_none() && yt_id.is_none()
                && client_resolve.is_none() && nzb_url.is_none()
            {
                return None;
            }
            let hints = object(obj, "behaviorHints");
            let proxy_headers = hints.and_then(|h| object(h, "proxyHeaders")).and_then(to_proxy_headers);
            Some(StreamItem {
                name: string(obj, "name"),
                title: string(obj, "title"),
                description: string(obj, "description").or_else(|| string(obj, "title")),
                url,
                info_hash,
                file_idx: int(obj, "fileIdx"),
                external_url,
                yt_id,
                sources: string_list(obj, "sources"),
                source_name: None,
                addon_name: addon_name.to_string(),
                addon_id: addon_id.to_string(),
                addon_logo: addon_logo.map(str::to_string),
                stream_type: normalize_stream_type(string(obj, "type").as_deref()),
                behavior_hints: StreamBehaviorHints {
                    binge_group: hints.and_then(|h| string(h, "bingeGroup")),
                    not_web_ready: hints.and_then(|h| boolean(h, "notWebReady")).unwrap_or(false) || proxy_headers.is_some(),
                    video_hash: hints.and_then(|h| string(h, "videoHash")),
                    video_size: hints.and_then(|h| long(h, "videoSize")),
                    filename: hints.and_then(|h| string(h, "filename")),
                    proxy_headers,
                    clear_keys: to_stream_clear_keys(hints.and_then(|h| h.get("clearKeys"))),
                },
                client_resolve,
                debrid_cache_status: None,
                external_subtitles: subtitles(obj),
                badges: Vec::new(),
                server_target: None,
                debrid_resolved: false,
                nzb_url,
                nzb_servers: string_list(obj, "servers"),
                file_must_include: string(obj, "fileMustInclude"),
                published_at: None,
                usenet_season: None,
                usenet_episode: None,
            })
        }).collect())
    }
}

/// Kotlin `JsonObject.subtitles()`.
pub fn subtitles(obj: &Map<String, Value>) -> Vec<StreamSubtitle> {
    let text = |o: &Map<String, Value>, key: &str| {
        o.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
    };
    obj.get("subtitles").and_then(Value::as_array).map(|list| {
        list.iter().filter_map(|element| {
            let sub = element.as_object()?;
            Some(StreamSubtitle {
                url: text(sub, "url")?,
                language: text(sub, "lang").or_else(|| text(sub, "language")).unwrap_or_else(|| "und".into()),
                name: text(sub, "label").or_else(|| text(sub, "name")),
                headers: None,
            })
        }).collect()
    }).unwrap_or_default()
}

fn to_client_resolve(o: &Map<String, Value>) -> StreamClientResolve {
    StreamClientResolve {
        type_: string(o, "type"),
        info_hash: string(o, "infoHash"),
        file_idx: int(o, "fileIdx"),
        magnet_uri: string(o, "magnetUri"),
        sources: string_list(o, "sources"),
        torrent_name: string(o, "torrentName"),
        filename: string(o, "filename"),
        media_type: string(o, "mediaType"),
        media_id: string(o, "mediaId"),
        media_only_id: string(o, "mediaOnlyId"),
        title: string(o, "title"),
        season: int(o, "season"),
        episode: int(o, "episode"),
        service: string(o, "service"),
        service_index: int(o, "serviceIndex"),
        service_extension: string(o, "serviceExtension"),
        is_cached: boolean(o, "isCached"),
        stream: object(o, "stream").map(|s| StreamClientResolveStream { raw: object(s, "raw").map(to_raw) }),
    }
}

fn to_raw(o: &Map<String, Value>) -> StreamClientResolveRaw {
    StreamClientResolveRaw {
        torrent_name: string(o, "torrentName"),
        filename: string(o, "filename"),
        size: long(o, "size"),
        folder_size: long(o, "folderSize"),
        tracker: string(o, "tracker"),
        indexer: string(o, "indexer"),
        network: string(o, "network"),
        parsed: object(o, "parsed").map(to_parsed),
    }
}

fn to_parsed(o: &Map<String, Value>) -> StreamClientResolveParsed {
    StreamClientResolveParsed {
        raw_title: string(o, "raw_title"),
        parsed_title: string(o, "parsed_title"),
        year: int(o, "year"),
        resolution: string(o, "resolution"),
        seasons: int_list(o, "seasons"),
        episodes: int_list(o, "episodes"),
        quality: string(o, "quality"),
        hdr: string_list(o, "hdr"),
        codec: string(o, "codec"),
        audio: string_list(o, "audio"),
        channels: string_list(o, "channels"),
        languages: string_list(o, "languages"),
        group: string(o, "group"),
        network: string(o, "network"),
        edition: string(o, "edition"),
        duration: long(o, "duration"),
        bit_depth: string(o, "bit_depth"),
        extended: boolean(o, "extended"),
        theatrical: boolean(o, "theatrical"),
        remastered: boolean(o, "remastered"),
        unrated: boolean(o, "unrated"),
    }
}

/// Kotlin `JsonObject.toProxyHeaders()`.
pub fn to_proxy_headers(obj: &Map<String, Value>) -> Option<StreamProxyHeaders> {
    let map = |key: &str| -> Option<BTreeMap<String, String>> {
        let out: BTreeMap<String, String> = object(obj, key)?.iter()
            .filter_map(|(k, v)| primitive_content(v).filter(|s| !s.trim().is_empty()).map(|s| (k.clone(), s)))
            .collect();
        (!out.is_empty()).then_some(out)
    };
    let request = map("request");
    let response = map("response");
    if request.is_none() && response.is_none() { return None; }
    Some(StreamProxyHeaders { request, response })
}

/// Kotlin `JsonElement?.toStreamClearKeys()`. The keys are secret: never log them.
pub fn to_stream_clear_keys(element: Option<&Value>) -> Option<String> {
    let pairs: Vec<(Option<String>, Option<String>)> = match element? {
        Value::Object(map) => map.iter().map(|(kid, key)| (Some(kid.clone()), primitive_content(key))).collect(),
        Value::Array(list) => list.iter().filter_map(Value::as_object)
            .map(|o| (o.get("kid").and_then(primitive_content), o.get("k").and_then(primitive_content)))
            .collect(),
        other => primitive_content(other).unwrap_or_default().split([',', ';'])
            .map(|part| match part.split_once(':') {
                Some((kid, key)) => (Some(kid.to_string()), Some(key.to_string())),
                None => (None, None),
            })
            .collect(),
    };
    let mut out: Vec<String> = Vec::new();
    for (kid, key) in pairs {
        if let (Some(k), Some(v)) = (clear_key_hex(kid.as_deref()), clear_key_hex(key.as_deref())) {
            let pair = format!("{k}:{v}");
            if !out.contains(&pair) { out.push(pair); }
        }
    }
    (!out.is_empty()).then(|| out.join(","))
}

fn clear_key_hex(value: Option<&str>) -> Option<String> {
    let text = value.map(str::trim).unwrap_or("");
    let hex_text = text.replace('-', "");
    if hex_text.len() == 32 && hex_text.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(hex_text.to_ascii_lowercase());
    }
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::URL_SAFE,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    let bytes = engine.decode(text.replace('+', "-").replace('/', "_")).ok()?;
    (bytes.len() == 16).then(|| hex::encode(bytes))
}

const CREDENTIAL_QUERY_KEYS: [&str; 17] = ["accesskey", "accesssig", "auth", "authkey", "authsig", "e", "exp",
    "expiration", "expire", "hmac", "jwt", "keypairid", "policy", "sig", "signed", "st", "t"];
const CREDENTIAL_KEY_FRAGMENTS: [&str; 4] = ["token", "signature", "expires", "expiry"];

/// Kotlin `String.hasLikelyExpiringPlaybackCredentials()`.
pub fn has_likely_expiring_playback_credentials(url: &str) -> bool {
    let Some((_, query)) = url.split_once('?') else { return false };
    let query = query.split('#').next().unwrap_or("");
    if query.trim().is_empty() { return false; }
    query.split(['&', ';']).any(|parameter| {
        let Some((key, _)) = parameter.split_once('=') else { return false };
        let raw = key.trim().to_lowercase();
        if raw.is_empty() { return false; }
        let compact = raw.replace(['-', '_', '.'], "");
        CREDENTIAL_QUERY_KEYS.contains(&raw.as_str())
            || CREDENTIAL_QUERY_KEYS.contains(&compact.as_str())
            || CREDENTIAL_KEY_FRAGMENTS.iter().any(|f| raw.contains(f) || compact.contains(f))
    })
}

/// Kotlin `AddonManifest.supportsStream(type, videoId)`.
pub fn supports_stream(manifest: &crate::content::AddonManifest, type_: &str, video_id: &str) -> bool {
    manifest.supports_resource("stream", type_, video_id)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Match { Matching, Unknown, Mismatch }

static RELEASE_SUFFIX: Lazy<Regex> = Lazy::new(|| Regex::new(
    r"(?i)\b(?:s\d{1,3}(?:e\d{1,3})?|e\d{1,3}|\d{1,2}x\d{1,3}|season\s+\d{1,3}|(?:480|576|720|1080|2160)p|4k|bluray|blu[ -]ray|web[ -]?(?:dl|rip)|hdtv|dvdrip|remux|[xh][ .-]?26[45]|hevc|avc|aac)\b.*",
).expect("release suffix pattern"));
static YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(?:19|20)\d{2}\b").expect("year pattern"));
static MARKS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\p{M}+").expect("mark pattern"));
static NOT_WORD: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^\p{L}\p{N}]+").expect("word pattern"));
const IGNORED_TOKENS: [&str; 8] = ["the", "a", "an", "of", "and", "in", "on", "to"];

/// Distinct title words in their order (Kotlin's set keeps insertion order).
fn tokens(value: &str, release: bool) -> Vec<String> {
    let folded: String = value.to_lowercase().chars().map(|c| match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
        'è' | 'é' | 'ê' | 'ë' | 'ē' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        other => other,
    }).collect();
    let normalized = MARKS.replace_all(&folded, "").replace(['.', '_'], " ");
    let trimmed = if release { RELEASE_SUFFIX.replace_all(&normalized, " ").into_owned() } else { normalized };
    let cleaned = YEAR.replace_all(&trimmed, " ");
    let mut out: Vec<String> = Vec::new();
    for t in NOT_WORD.split(&cleaned) {
        if !t.trim().is_empty() && !IGNORED_TOKENS.contains(&t) && t.chars().any(char::is_alphabetic)
            && !out.iter().any(|seen| seen == t)
        {
            out.push(t.to_string());
        }
    }
    out
}

fn weak_title(expected: &[String]) -> bool {
    expected.is_empty() || (expected.len() == 1 && expected[0].chars().count() < 4)
}

fn score(stream: &StreamItem, expected: &[String]) -> Match {
    let resolve = stream.client_resolve.as_ref();
    let raw = resolve.and_then(|r| r.stream.as_ref()).and_then(|s| s.raw.as_ref());
    fn present(v: Option<&String>) -> Option<&str> { v.filter(|s| !s.trim().is_empty()).map(String::as_str) }
    let release = present(raw.and_then(|r| r.parsed.as_ref()).and_then(|p| p.parsed_title.as_ref()))
        .or_else(|| present(raw.and_then(|r| r.torrent_name.as_ref())))
        .or_else(|| present(resolve.and_then(|r| r.torrent_name.as_ref())))
        .or_else(|| present(raw.and_then(|r| r.filename.as_ref())))
        .or_else(|| present(resolve.and_then(|r| r.filename.as_ref())))
        .or_else(|| present(stream.behavior_hints.filename.as_ref()))
        .or_else(|| stream.title.as_deref().and_then(|t| t.lines().find(|l| !l.trim().is_empty())))
        .or_else(|| stream.description.as_deref().and_then(|d| d.lines().find(|l| l.trim_start().starts_with('📁'))));
    let Some(release) = release else { return Match::Unknown };
    let name = release.rsplit('/').next().unwrap_or(release);
    let name = name.rsplit('\\').next().unwrap_or(name);
    let actual = tokens(name, true);
    if actual.is_empty() { return Match::Unknown; }
    let compact = expected.concat();
    if compact.chars().count() >= 4 && actual.concat().contains(&compact) { return Match::Matching; }
    let overlap = expected.iter().filter(|t| actual.contains(t)).count() as f64 / expected.len() as f64;
    if overlap >= 0.75 { Match::Matching } else if overlap <= 0.25 { Match::Mismatch } else { Match::Unknown }
}

/// Kotlin `object StreamTitlePreference`.
pub struct StreamTitlePreference;
impl StreamTitlePreference {
    pub fn order(streams: &[StreamItem], content_title: Option<&str>, enabled: bool) -> Vec<StreamItem> {
        if !enabled { return streams.to_vec(); }
        let expected = tokens(content_title.unwrap_or(""), false);
        if weak_title(&expected) { return streams.to_vec(); }
        let scores: Vec<Match> = streams.iter().map(|s| score(s, &expected)).collect();
        if !scores.iter().any(|m| *m == Match::Matching) { return streams.to_vec(); }
        let mut pairs: Vec<(&StreamItem, Match)> = streams.iter().zip(scores).collect();
        pairs.sort_by_key(|(_, m)| *m == Match::Mismatch);
        pairs.into_iter().map(|(s, _)| s.clone()).collect()
    }

    pub fn is_deprioritized(stream: &StreamItem, streams: &[StreamItem], content_title: Option<&str>, enabled: bool) -> bool {
        if !enabled { return false; }
        let expected = tokens(content_title.unwrap_or(""), false);
        if weak_title(&expected) { return false; }
        score(stream, &expected) == Match::Mismatch && streams.iter().any(|s| score(s, &expected) == Match::Matching)
    }
}

static SXEY: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(S)\s*(\d{1,3})\s*(E)\s*(\d{1,4})").expect("sxey"));
// Kotlin uses a lookbehind `(?<!\d)`; the preceding character is matched here instead.
static SEASON_X: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|\D)(\d{1,2})([xX])(\d{1,4})").expect("sxe"));
static EPISODE_ONLY: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(E[Pp]?)([.\s]?)(\d{1,4})\b").expect("ep"));

/// Kotlin `object FilenameEpisodeMatcher`.
pub struct FilenameEpisodeMatcher;
impl FilenameEpisodeMatcher {
    pub fn matches(candidate: Option<&str>, expected: Option<&str>) -> bool {
        match (candidate, expected) {
            (Some(c), Some(e)) if !c.trim().is_empty() && !e.trim().is_empty() => c.to_lowercase() == e.to_lowercase(),
            _ => false,
        }
    }

    pub fn next_filename(filename: &str, next_season: Option<i32>, next_episode: i32) -> String {
        let pad = |value: i64, width: usize| format!("{value:0>width$}");
        let season_of = |text: &str| next_season.map(i64::from).unwrap_or_else(|| text.parse().unwrap_or(0));
        let replace = |start: usize, end: usize, with: String| format!("{}{}{}", &filename[..start], with, &filename[end..]);
        if let Some(c) = SXEY.captures(filename) {
            if let Some(whole) = c.get(0) {
                let with = format!("{}{}{}{}", &c[1], pad(season_of(&c[2]), c[2].len()), &c[3], pad(next_episode.into(), c[4].len()));
                return replace(whole.start(), whole.end(), with);
            }
        }
        if let Some(c) = SEASON_X.captures(filename) {
            if let (Some(season), Some(episode)) = (c.get(1), c.get(3)) {
                let with = format!("{}{}{}", pad(season_of(season.as_str()), season.len()), &c[2], pad(next_episode.into(), episode.len()));
                return replace(season.start(), episode.end(), with);
            }
        }
        if let Some(c) = EPISODE_ONLY.captures(filename) {
            if let Some(whole) = c.get(0) {
                let with = format!("{}{}{}", &c[1], &c[2], pad(next_episode.into(), c[3].len()));
                return replace(whole.start(), whole.end(), with);
            }
        }
        filename.to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct StreamContext { pub pause_description: Option<String> }

/// Kotlin `object StreamContextStore`.
pub struct StreamContextStore { inner: Mutex<(i64, HashMap<i64, StreamContext>)> }
impl Default for StreamContextStore { fn default() -> Self { Self { inner: Mutex::new((1, HashMap::new())) } } }
impl StreamContextStore {
    pub fn put(&self, context: StreamContext) -> i64 {
        let mut inner = self.inner.lock();
        let id = inner.0;
        inner.0 += 1;
        inner.1.insert(id, context);
        id
    }
    pub fn get(&self, context_id: i64) -> Option<StreamContext> { self.inner.lock().1.get(&context_id).cloned() }
    pub fn remove(&self, context_id: i64) { self.inner.lock().1.remove(&context_id); }
    pub fn clear(&self) { *self.inner.lock() = (1, HashMap::new()); }
}

pub type ExtractSingleUrl = std::sync::Arc<dyn Fn(String) -> futures::future::BoxFuture<'static, Option<String>> + Send + Sync>;

/// Kotlin `class YouTubeStreamResolver(inAppPlaybackEnabled, extractSingleUrl)`.
pub struct YouTubeStreamResolver { pub in_app_playback_enabled: bool, pub extract_single_url: ExtractSingleUrl }
impl YouTubeStreamResolver {
    pub fn new(in_app_playback_enabled: bool, extract_single_url: ExtractSingleUrl) -> Self { Self { in_app_playback_enabled, extract_single_url } }

    /// Kotlin `YouTubeStreamResolver.Default`.
    pub fn default_for(app: &std::sync::Arc<crate::app::App>) -> Self {
        let app = app.clone();
        Self::new(IN_APP_TRAILER_PLAYBACK, std::sync::Arc::new(move |url: String| {
            let app = app.clone();
            Box::pin(async move { app.content.trailer_playback_resolver.resolve_single_url_from_you_tube_url(&url).await })
        }))
    }

    pub async fn resolve(&self, stream: &StreamItem) -> Option<StreamItem> {
        let Some(video_id) = stream.you_tube_id_to_resolve() else { return Some(stream.clone()) };
        let watch_url = Self::watch_url(&video_id);
        if !self.in_app_playback_enabled {
            return Some(StreamItem { external_url: Some(watch_url), ..stream.clone() });
        }
        let url = (self.extract_single_url)(watch_url).await?;
        let url = url.trim();
        if url.is_empty() { return None; }
        Some(StreamItem { url: Some(url.to_string()), ..stream.clone() })
    }
    pub fn watch_url(video_id: &str) -> String { format!("https://www.youtube.com/watch?v={video_id}") }
}

/// Kotlin `PlaybackUrlCredentialsTest`.
#[cfg(test)]
mod credential_tests {
    use super::has_likely_expiring_playback_credentials as expiring;

    #[test]
    fn expiring_credentials_are_told_from_format_hints() {
        assert!(expiring("https://example.invalid/playlist/1234.m3u8?token=abc&expires=1234"));
        assert!(expiring("https://example.invalid/proxy?ext=m3u8&t=abc"));
        assert!(expiring("https://example.invalid/video.mp4?expiresIn=300&signature=sig"));
        assert!(!expiring("https://example.invalid/proxy?ext=m3u8"));
        assert!(!expiring("https://example.invalid/video.mp4?quality=1080p&format=mp4"));
        assert!(!expiring("https://example.invalid/video.mkv?api_key=static"));
    }
}

/// Kotlin `StreamParserTest`.
#[cfg(test)]
mod parser_tests {
    use super::*;
    use serde_json::json;

    fn parse(streams: serde_json::Value) -> Vec<StreamItem> {
        StreamParser::parse(&json!({ "streams": streams }).to_string(), "Addon", "addon.id", None).expect("streams")
    }
    fn one(stream: serde_json::Value) -> StreamItem {
        let mut parsed = parse(json!([stream]));
        assert_eq!(parsed.len(), 1);
        parsed.remove(0)
    }

    #[test]
    fn one_odd_field_does_not_drop_the_addons_streams() {
        let parsed = parse(json!([
            {"url": "https://example.invalid/a.mp4", "title": ["x"]},
            {"url": "https://example.invalid/b.mp4", "name": "ok"},
        ]));
        assert_eq!(parsed.len(), 2);
    }

    #[test]
    fn binge_group_and_not_web_ready_follow_the_hints_and_headers() {
        let stream = one(json!({"url": "https://example.invalid/video.mp4", "name": "1080p",
            "behaviorHints": {"bingeGroup": "addon-1080p", "notWebReady": true}}));
        assert_eq!(stream.behavior_hints.binge_group.as_deref(), Some("addon-1080p"));
        assert!(stream.behavior_hints.not_web_ready);

        let stream = one(json!({"url": "https://example.invalid/video.m3u8", "name": "Proxy stream",
            "behaviorHints": {"proxyHeaders": {"request": {"User-Agent": "Stremio"}}}}));
        assert!(stream.behavior_hints.not_web_ready);
        let request = stream.behavior_hints.proxy_headers.and_then(|h| h.request).expect("request headers");
        assert_eq!(request["User-Agent"], "Stremio");

        assert!(!one(json!({"url": "https://example.invalid/video.mp4", "name": "Direct"})).behavior_hints.not_web_ready);

        let stream = one(json!({"url": "https://example.invalid/video.mp4",
            "behaviorHints": {"proxyHeaders": {"response": {"content-type": "video/mp4", "x-test": "ok"}}}}));
        let response = stream.behavior_hints.proxy_headers.and_then(|h| h.response).expect("response headers");
        assert_eq!(response["content-type"], "video/mp4");
        assert_eq!(response["x-test"], "ok");
    }

    #[test]
    fn client_resolve_metadata_is_kept_without_a_direct_url() {
        let stream = one(json!({"name": "Instant", "clientResolve": {
            "type": "debrid", "infoHash": "abc123", "fileIdx": 4, "sources": ["udp://tracker.invalid"],
            "torrentName": "Movie Pack", "filename": "Movie.2024.2160p.mkv", "service": "torbox", "isCached": true,
            "stream": {"raw": {"size": 1610612736, "indexer": "Indexer", "parsed": {
                "parsed_title": "Movie", "year": 2024, "resolution": "2160p", "hdr": ["DV"], "audio": ["Atmos"],
                "episodes": [1, 2], "bit_depth": "10bit"}}}}}));
        assert!(stream.is_direct_debrid_stream());
        assert!(!stream.is_torrent_stream());
        let resolve = stream.client_resolve.expect("client resolve");
        assert_eq!(resolve.info_hash.as_deref(), Some("abc123"));
        assert_eq!(resolve.file_idx, Some(4));
        assert_eq!(resolve.sources, ["udp://tracker.invalid"]);
        let parsed = resolve.stream.and_then(|s| s.raw).and_then(|r| r.parsed).expect("parsed");
        assert_eq!(parsed.resolution.as_deref(), Some("2160p"));
        assert_eq!(parsed.episodes, [1, 2]);
    }

    #[test]
    fn subtitles_are_kept_and_invalid_entries_skipped() {
        let parsed = parse(json!([
            {"url": "https://example.invalid/video.m3u8", "subtitles": [
                {"url": "https://example.invalid/episode.srt", "lang": "eng", "label": "Synced English"},
                null, {"url": {}}, {"url": " "}, {"url": "https://example.invalid/unknown.vtt"}]},
            {"url": "https://example.invalid/another-video.mp4"},
        ]));
        let subtitles: Vec<_> = parsed[0]
            .external_subtitles
            .iter()
            .map(|s| (s.url.as_str(), s.language.as_str(), s.name.as_deref()))
            .collect();
        assert_eq!(subtitles, [
            ("https://example.invalid/episode.srt", "eng", Some("Synced English")),
            ("https://example.invalid/unknown.vtt", "und", None),
        ]);
        assert!(parsed[1].external_subtitles.is_empty());
    }

    #[test]
    fn parsed_torrent_and_external_streams_are_classified() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let torrent = one(json!({"url": format!("torrent://{hash}"), "name": "1080p"}));
        assert!(torrent.is_torrent_stream());
        assert_eq!(torrent.playable_direct_url(), None);
        assert_eq!(torrent.p2p_info_hash().as_deref(), Some(hash));

        let page = "https://megogo.net/ua/search-extended?query=Barbie";
        let external = one(json!({"externalUrl": page, "name": "Watch on Megogo"}));
        assert_eq!(external.playable_direct_url(), None);
        assert_eq!(external.external_open_url().as_deref(), Some(page));
        assert!(external.should_open_externally());
        assert!(external.is_selectable_for_playback(false));
    }

    #[test]
    fn stream_type_is_normalized() {
        let typed = one(json!({"url": "https://cdn.example.invalid/playlist?token=abc", "type": " HLS "}));
        assert_eq!(typed.stream_type.as_deref(), Some("hls"));
        assert_eq!(one(json!({"url": "https://example.invalid/video.mp4"})).stream_type, None);
        let normalize = normalize_stream_type;
        assert_eq!(normalize(Some(" Hls ")).as_deref(), Some("hls"));
        assert_eq!(normalize(Some("DASH")).as_deref(), Some("dash"));
        for blank in [Some("   "), Some(""), None] {
            assert_eq!(normalize(blank), None);
        }
    }

    #[test]
    fn youtube_only_streams_are_kept_and_blank_ids_dropped() {
        let stream = one(json!({"ytId": "dQw4w9WgXcQ", "name": "YouTube"}));
        assert_eq!(stream.yt_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(stream.you_tube_id_to_resolve().as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(stream.name.as_deref(), Some("YouTube"));
        assert_eq!(stream.url, None);
        assert!(stream.is_selectable_for_playback(false));

        let parsed = parse(json!([{"ytId": "  dQw4w9WgXcQ "}, {"ytId": "   "}, {"ytId": ""}]));
        assert_eq!(parsed.iter().map(|s| s.yt_id.as_deref()).collect::<Vec<_>>(), [Some("dQw4w9WgXcQ")]);

        let stream = one(json!({"url": "https://example.invalid/video.mp4", "ytId": "dQw4w9WgXcQ"}));
        assert_eq!(stream.yt_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(stream.you_tube_id_to_resolve(), None);
        assert_eq!(stream.playable_direct_url().as_deref(), Some("https://example.invalid/video.mp4"));
    }
}
