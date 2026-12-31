//! features/trailer/*.kt: TrailerPlaybackResolver, InAppYouTubeExtractor, TrailerExtractionPlatform (desktop),
//! TrailerResolveGuard and HlsSlimMaster.
//! Diagnostics never carry URLs (the Kotlin printed them when NUVIO_TRAILER_DEBUG was on).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail};
use futures::stream::{FuturesUnordered, StreamExt};
use parking_lot::Mutex;
use regex::Regex;
use reqwest::dns::{Name, Resolve, Resolving};
use serde_json::{json, Map, Value};

use crate::core::Core;

const EXTRACTOR_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const PROBE_RACE_TIMEOUT: Duration = Duration::from_secs(4);
const PREFERRED_SEPARATE_CLIENT: &str = "visionos";
const WEB_PLAYABLE_MAX_HEIGHT: i32 = 1080;
const PLAYBACK_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
// A degraded source still plays, but is retried soon so quality recovers once YouTube relaxes.
const DEGRADED_CACHE_TTL: Duration = Duration::from_secs(2 * 60);
const MAX_CONCURRENT_WEB_EXTRACTIONS: usize = 2;
const FAILURE_TTL_MS: i64 = 3 * 60 * 1000;
const STRIKE_LIMIT: i32 = 3;
const COOLDOWN_MS: i64 = 90 * 1000;
const SLIM_MASTER_FILE_PREFIX: &str = "nuvio-youtube-hls-";
// Stream URLs inside expire after ~6 hours; a copy older than a day is never played again.
const SLIM_MASTER_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

const DEFAULT_ACCEPT_LANGUAGE: &str = "en-US,en;q=0.9";
const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
(KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36";

#[derive(Clone, Debug, PartialEq)]
pub struct TrailerPlaybackSource {
    pub video_url: String,
    pub audio_url: Option<String>,
}

/// The web-playable path only reaches the combined progressive stream when the adaptive streams were missing
/// or unreachable. Separate video and audio URLs mean the good path worked.
fn is_degraded_web_source(source: &TrailerPlaybackSource) -> bool {
    source.audio_url.as_deref().map_or(true, |u| u.trim().is_empty())
}

struct CachedSource {
    source: TrailerPlaybackSource,
    cached_at: Instant,
    ttl: Duration,
}

enum WebLookup {
    Cached(TrailerPlaybackSource),
    Skip,
    Miss,
}

pub struct TrailerPlaybackResolver {
    core: Arc<Core>,
    cache: Mutex<HashMap<String, CachedSource>>,
    web_guard: TrailerResolveGuard,
    web_permits: tokio::sync::Semaphore,
}
impl TrailerPlaybackResolver {
    pub fn new(core: Arc<Core>) -> Self {
        let origin = Instant::now();
        Self {
            core,
            cache: Mutex::default(),
            web_guard: TrailerResolveGuard::new(Box::new(move || origin.elapsed().as_millis() as i64)),
            web_permits: tokio::sync::Semaphore::new(MAX_CONCURRENT_WEB_EXTRACTIONS),
        }
    }

    fn extractor(&self) -> InAppYouTubeExtractor {
        InAppYouTubeExtractor::new(self.core.clone())
    }

    pub async fn resolve_from_you_tube_url(&self, youtube_url: &str) -> Option<TrailerPlaybackSource> {
        if youtube_url.trim().is_empty() {
            return None;
        }
        {
            let mut cache = self.cache.lock();
            cache.retain(|_, entry| entry.cached_at.elapsed() < PLAYBACK_CACHE_TTL);
            if let Some(cached) = cache.get(youtube_url) {
                diagnostic("cache hit");
                return Some(cached.source.clone());
            }
        }
        let source = self.extractor().extract_playback_source(youtube_url).await;
        if let Some(source) = &source {
            self.put(youtube_url.to_string(), source.clone(), PLAYBACK_CACHE_TTL);
        }
        source
    }

    fn put(&self, key: String, source: TrailerPlaybackSource, ttl: Duration) {
        self.cache.lock().insert(key, CachedSource { source, cached_at: Instant::now(), ttl });
    }

    fn web_lookup(&self, key: &str) -> WebLookup {
        let mut cache = self.cache.lock();
        cache.retain(|_, entry| entry.cached_at.elapsed() < entry.ttl);
        match cache.get(key) {
            Some(cached) => WebLookup::Cached(cached.source.clone()),
            None if self.web_guard.should_skip(key) => WebLookup::Skip,
            None => WebLookup::Miss,
        }
    }

    /// A source the desktop UI's `<video>` can play (no HLS/AV1). Cached separately.
    pub async fn resolve_web_playable_from_you_tube_url(&self, youtube_url: &str) -> Option<TrailerPlaybackSource> {
        if youtube_url.trim().is_empty() {
            return None;
        }
        let key = format!("web:{youtube_url}");
        // Cheap checks first, without taking a permit.
        match self.web_lookup(&key) {
            WebLookup::Cached(source) => return Some(source),
            WebLookup::Skip => return None,
            WebLookup::Miss => {}
        }
        // Only a couple of extractions run at once.
        let _permit = self.web_permits.acquire().await.ok()?;
        match self.web_lookup(&key) {
            WebLookup::Cached(source) => return Some(source),
            WebLookup::Skip => return None,
            WebLookup::Miss => {}
        }
        let source = self.extractor().extract_web_playable_source(youtube_url).await;
        match &source {
            None => self.web_guard.record_failure(&key),
            Some(found) if is_degraded_web_source(found) => {
                self.web_guard.record_degraded();
                self.put(key, found.clone(), DEGRADED_CACHE_TTL);
            }
            Some(found) => {
                self.web_guard.record_success();
                self.put(key, found.clone(), PLAYBACK_CACHE_TTL);
            }
        }
        source
    }

    pub async fn resolve_single_url_from_you_tube_url(&self, youtube_url: &str) -> Option<String> {
        if youtube_url.trim().is_empty() {
            return None;
        }
        self.extractor().extract_single_url(youtube_url).await
    }
}

#[derive(Default)]
struct GuardState {
    failed_at: HashMap<String, i64>,
    strikes: i32,
    cooldown_until: Option<i64>,
}

/// Keeps trailer extraction from hammering YouTube while someone browses many titles quickly: a title that
/// just failed is not retried for 3 minutes, and after 3 failed or degraded results in a row every title is
/// held for 90 seconds.
pub struct TrailerResolveGuard {
    now: Box<dyn Fn() -> i64 + Send + Sync>,
    state: Mutex<GuardState>,
}
impl TrailerResolveGuard {
    pub fn new(clock: Box<dyn Fn() -> i64 + Send + Sync>) -> Self {
        Self { now: clock, state: Mutex::default() }
    }

    pub fn should_skip(&self, key: &str) -> bool {
        let current = (self.now)();
        let mut state = self.state.lock();
        if state.cooldown_until.is_some_and(|until| current < until) {
            return true;
        }
        let Some(&failed) = state.failed_at.get(key) else { return false };
        if current - failed < FAILURE_TTL_MS {
            return true;
        }
        state.failed_at.remove(key);
        false
    }

    pub fn record_success(&self) {
        self.state.lock().strikes = 0;
    }

    pub fn record_failure(&self, key: &str) {
        let now = (self.now)();
        self.state.lock().failed_at.insert(key.to_string(), now);
        self.add_strike();
    }

    /// Extraction only produced a low quality fallback stream; this just counts toward the cooldown.
    pub fn record_degraded(&self) {
        self.add_strike();
    }

    fn add_strike(&self) {
        let now = (self.now)();
        let mut state = self.state.lock();
        state.strikes += 1;
        if state.strikes >= STRIKE_LIMIT {
            state.cooldown_until = Some(now + COOLDOWN_MS);
            state.strikes = 0;
        }
    }
}

// ---------------------------------------------------------------------------------------------- platform

fn diagnostics_enabled() -> bool {
    static ENABLED: LazyLock<bool> = LazyLock::new(|| {
        std::env::var("NUVIO_TRAILER_DEBUG")
            .map(|v| ["1", "true", "yes", "on"].contains(&v.trim().to_lowercase().as_str()))
            .unwrap_or(false)
    });
    *ENABLED
}

fn diagnostic(message: &str) {
    if diagnostics_enabled() {
        crate::core::log::line("TrailerDebug", message);
    }
}

/// YouTube binds stream URLs to the address that requested them and libmpv follows the Windows resolver,
/// which prefers IPv6 on dual-stack networks, so extraction resolves in the same order.
struct PlayerAlignedDns {
    inner: Arc<crate::core::network::dns::Ipv4FirstResolver>,
    ipv6_first: bool,
}

impl Resolve for PlayerAlignedDns {
    fn resolve(&self, name: Name) -> Resolving {
        let lookup = self.inner.resolve(name);
        let ipv6_first = self.ipv6_first;
        Box::pin(async move {
            let mut addresses: Vec<SocketAddr> = lookup.await?.collect();
            if ipv6_first {
                addresses.sort_by_key(|a| !a.is_ipv6());
            }
            let addresses: reqwest::dns::Addrs = Box::new(addresses.into_iter());
            Ok(addresses)
        })
    }
}

/// Connecting a UDP socket sends nothing; it only shows which source address the system would use.
fn has_global_ipv6_address() -> bool {
    static HAS: LazyLock<bool> = LazyLock::new(|| {
        let local = std::net::UdpSocket::bind("[::]:0").and_then(|socket| {
            socket.connect("[2001:4860:4860::8888]:53")?;
            socket.local_addr()
        });
        match local.map(|a| a.ip()) {
            Ok(IpAddr::V6(ip)) => {
                let first = ip.segments()[0];
                !ip.is_loopback() && !ip.is_unspecified() && (first & 0xffc0) != 0xfe80 && (first & 0xfe00) != 0xfc00
            }
            _ => false,
        }
    });
    *HAS
}

fn build_http_client(core: &Core) -> reqwest::Client {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let dns = PlayerAlignedDns {
        inner: core.dns_settings.resolver(),
        ipv6_first: cfg!(windows) && has_global_ipv6_address(),
    };
    reqwest::Client::builder()
        .connect_timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(20))
        .dns_resolver(Arc::new(dns))
        .use_rustls_tls()
        .build()
        .unwrap_or_else(|_| core.http.raw_following().clone())
}

fn default_headers() -> Vec<(&'static str, String)> {
    vec![("accept-language", DEFAULT_ACCEPT_LANGUAGE.to_string()), ("user-agent", DEFAULT_USER_AGENT.to_string())]
}

/// mpv demuxer options (`demuxer-lavf-o`) for a slim master written by the single-URL path, otherwise None.
/// FFmpeg lets a playlist opened from a local file open only local children, so the network protocols are added.
pub fn slim_master_lavf_options(source_url: &str) -> Option<String> {
    if !source_url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
        return None;
    }
    let name = source_url.rsplit('/').next().unwrap_or(source_url).to_lowercase();
    if !name.starts_with(SLIM_MASTER_FILE_PREFIX) || !name.ends_with(".m3u8") {
        return None;
    }
    let protocols = "file,http,https,tls,tcp,crypto,data";
    // %n% quoting keeps the commas inside one mpv key-value entry.
    Some(format!("protocol_whitelist=%{}%{protocols}", protocols.len()))
}

fn java_string_hash(value: &str) -> i32 {
    value.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c as i32))
}

/// What mpv opens for a YouTube stream given as a single URL: a slim copy of the HLS master in the cache
/// folder, as a `file:` URI. Falls back to `manifest_url` when the copy cannot be made.
fn single_url_manifest(core: &Core, manifest_url: &str, master_text: &str) -> String {
    let write = || -> Option<String> {
        let slim = slim_hls_master(master_text, manifest_url)?;
        let directory = core.storage.cache_dir().join("youtube-hls");
        std::fs::create_dir_all(&directory).ok()?;
        for entry in std::fs::read_dir(&directory).ok()?.flatten() {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|m| m.elapsed().ok())
                .is_some_and(|age| age > SLIM_MASTER_MAX_AGE);
            if old && entry.file_name().to_string_lossy().starts_with(SLIM_MASTER_FILE_PREFIX) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let file = directory.join(format!(
            "{SLIM_MASTER_FILE_PREFIX}{:x}-{}.m3u8",
            java_string_hash(manifest_url) as u32,
            crate::core::time::now_millis()
        ));
        std::fs::write(&file, slim).ok()?;
        let uri = url::Url::from_file_path(std::path::absolute(&file).ok()?).ok()?;
        Some(uri.as_str().replacen("file:///", "file:/", 1))
    };
    write().unwrap_or_else(|| manifest_url.to_string())
}

// -------------------------------------------------------------------------------------------- extractor

struct YouTubeClient {
    key: &'static str,
    id: &'static str,
    version: &'static str,
    user_agent: &'static str,
    priority: i32,
}

const CLIENTS: [YouTubeClient; 3] = [
    YouTubeClient {
        key: "visionos",
        id: "101",
        version: "1.02",
        user_agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
        priority: 0,
    },
    YouTubeClient {
        key: "android",
        id: "3",
        version: "20.10.35",
        user_agent: "com.google.android.youtube/20.10.35 (Linux; U; Android 14; en_US) gzip",
        priority: 1,
    },
    YouTubeClient {
        key: "ios",
        id: "5",
        version: "20.10.1",
        user_agent: "com.google.ios.youtube/20.10.1 (iPhone16,2; U; CPU iOS 17_4 like Mac OS X)",
        priority: 2,
    },
];

fn client_context(key: &str) -> Value {
    match key {
        "visionos" => json!({
            "clientName": "VISIONOS", "clientVersion": "1.02", "deviceMake": "Apple",
            "deviceModel": "RealityDevice17,1", "osName": "visionOS", "osVersion": "26.5.23O471",
            "hl": "en", "gl": "US"
        }),
        "android" => json!({
            "clientName": "ANDROID", "clientVersion": "20.10.35", "osName": "Android", "osVersion": "14",
            "platform": "MOBILE", "androidSdkVersion": 34, "hl": "en", "gl": "US"
        }),
        _ => json!({
            "clientName": "IOS", "clientVersion": "20.10.1", "deviceModel": "iPhone16,2", "osName": "iPhone",
            "osVersion": "17.4.0.21E219", "platform": "MOBILE", "hl": "en", "gl": "US"
        }),
    }
}

#[derive(Clone)]
struct StreamCandidate {
    client: &'static str,
    priority: i32,
    url: String,
    score: f64,
    bitrate: i64,
    mime_type: String,
    has_n: bool,
    height: i32,
    ext: &'static str,
    /// False only for an alternate-language dub track.
    is_default_audio_track: bool,
}

struct ManifestCandidate {
    manifest_url: String,
    height: i32,
    bandwidth: i64,
    master_text: String,
}

/// Kotlin `selectSingleUrlManifest`: the master playlist, never the variant picked for separate playback.
fn select_single_url_manifest(best_manifest: Option<&ManifestCandidate>) -> Option<&ManifestCandidate> {
    best_manifest.filter(|m| !m.manifest_url.trim().is_empty())
}

struct RequestResponse {
    ok: bool,
    status: u16,
    body: String,
}

fn string_value(object: &Value, key: &str) -> Option<String> {
    match object.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Object(_) | Value::Array(_) => None,
        other => Some(other.to_string()),
    }
}

fn number_value(object: &Value, key: &str) -> Option<f64> {
    string_value(object, key)?.trim_matches('"').parse().ok()
}

fn list_objects<'a>(object: &'a Map<String, Value>, key: &str) -> impl Iterator<Item = &'a Value> {
    object.get(key).and_then(Value::as_array).into_iter().flatten().filter(|v| v.is_object())
}

struct ParsedUrl {
    host: String,
    path_segments: Vec<String>,
    query: HashMap<String, Vec<String>>,
}

fn parse_url(input: &str) -> Option<ParsedUrl> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let without_fragment = normalized.split('#').next().unwrap_or(&normalized);
    let without_scheme = without_fragment.split_once("://").map_or(without_fragment, |(_, rest)| rest);
    let host = without_scheme.split('/').next().unwrap_or("").split('?').next().unwrap_or("").to_lowercase();
    if host.trim().is_empty() {
        return None;
    }
    let path_and_query = without_scheme.strip_prefix(host.as_str()).unwrap_or(without_scheme);
    let before_query = path_and_query.split('?').next().unwrap_or("");
    let path = if path_and_query.starts_with('/') {
        before_query.to_string()
    } else if path_and_query.starts_with('?') || path_and_query.trim().is_empty() {
        "/".to_string()
    } else {
        format!("/{before_query}")
    };
    let mut query: HashMap<String, Vec<String>> = HashMap::new();
    for pair in without_fragment.split_once('?').map_or("", |(_, q)| q).split('&').filter(|p| !p.trim().is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = key.trim();
        if !key.is_empty() {
            query.entry(key.to_string()).or_default().push(value.to_string());
        }
    }
    let path_segments =
        path.trim_matches('/').split('/').filter(|s| !s.trim().is_empty()).map(str::to_string).collect();
    Some(ParsedUrl { host, path_segments, query })
}

fn is_video_id(value: &str) -> bool {
    value.len() == 11 && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn extract_video_id(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if is_video_id(trimmed) {
        return Some(trimmed.to_string());
    }
    let parsed = parse_url(trimmed)?;
    if parsed.host.ends_with("youtu.be") {
        if let Some(id) = parsed.path_segments.first().filter(|id| is_video_id(id)) {
            return Some(id.clone());
        }
    }
    if let Some(id) = parsed.query.get("v").and_then(|v| v.first()).filter(|id| is_video_id(id)) {
        return Some(id.clone());
    }
    if let [first, second, ..] = parsed.path_segments.as_slice() {
        if ["embed", "shorts", "live"].contains(&first.as_str()) && is_video_id(second) {
            return Some(second.clone());
        }
    }
    None
}

fn parse_quality_label(label: Option<String>) -> Option<i32> {
    static QUALITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([0-9]{2,4})p").expect("regex"));
    let label = label.filter(|l| !l.trim().is_empty())?;
    QUALITY.captures(&label)?[1].parse().ok()
}

fn has_n_param(url: &str) -> bool {
    parse_url(url)
        .and_then(|p| p.query.get("n").and_then(|v| v.first()).map(|v| !v.trim().is_empty()))
        .unwrap_or(false)
}

fn video_candidate(format: &Value, client: &YouTubeClient, url: String, mime_type: String) -> StreamCandidate {
    let height = number_value(format, "height")
        .or_else(|| parse_quality_label(string_value(format, "qualityLabel")).map(f64::from))
        .unwrap_or(0.0) as i32;
    let fps = number_value(format, "fps").unwrap_or(0.0) as i32;
    let bitrate = number_value(format, "bitrate").or_else(|| number_value(format, "averageBitrate")).unwrap_or(0.0);
    StreamCandidate {
        client: client.key,
        priority: client.priority,
        has_n: has_n_param(&url),
        url,
        score: f64::from(height) * 1_000_000_000.0 + f64::from(fps) * 1_000_000.0 + bitrate,
        bitrate: bitrate as i64,
        ext: if mime_type.contains("webm") { "webm" } else { "mp4" },
        mime_type,
        height,
        is_default_audio_track: true,
    }
}

fn container_preference(ext: &str) -> i32 {
    match ext {
        "mp4" | "m4a" => 0,
        "webm" => 1,
        _ => 2,
    }
}

fn sort_candidates(mut items: Vec<&StreamCandidate>) -> Vec<&StreamCandidate> {
    items.sort_by(|a, b| {
        (!a.is_default_audio_track)
            .cmp(&!b.is_default_audio_track)
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| a.has_n.cmp(&b.has_n))
            .then_with(|| container_preference(a.ext).cmp(&container_preference(b.ext)))
            .then_with(|| a.priority.cmp(&b.priority))
    });
    items
}

fn pick_best_for_client<'a>(items: &[&'a StreamCandidate], client_key: &str) -> Option<&'a StreamCandidate> {
    let same: Vec<&StreamCandidate> = items.iter().copied().filter(|c| c.client == client_key).collect();
    let pool = if same.is_empty() { items.to_vec() } else { same };
    sort_candidates(pool).first().copied()
}

/// fullCommonMain InAppYouTubeExtractor.kt + TrailerExtractionPlatform.desktop.kt.
pub struct InAppYouTubeExtractor {
    core: Arc<Core>,
    http: reqwest::Client,
    /// Overridden by tests only.
    pub base_url: String,
}
impl InAppYouTubeExtractor {
    pub fn new(core: Arc<Core>) -> Self {
        let http = build_http_client(&core);
        Self { core, http, base_url: "https://www.youtube.com".to_string() }
    }

    pub async fn extract_playback_source(&self, youtube_url: &str) -> Option<TrailerPlaybackSource> {
        self.extract(youtube_url, false, false).await
    }

    pub async fn extract_single_url(&self, youtube_url: &str) -> Option<String> {
        self.extract(youtube_url, true, false).await.map(|s| s.video_url)
    }

    /// Sources a Chromium `<video>` element can play: no HLS manifests and no AV1; H.264 video up to 1080p plus
    /// AAC audio, falling back to the combined progressive stream.
    pub async fn extract_web_playable_source(&self, youtube_url: &str) -> Option<TrailerPlaybackSource> {
        self.extract(youtube_url, false, true).await
    }

    async fn extract(&self, youtube_url: &str, single_url: bool, web_playable: bool) -> Option<TrailerPlaybackSource> {
        if youtube_url.trim().is_empty() {
            diagnostic("blocked stage=input reason=blank_url");
            return None;
        }
        let work = self.extract_internal(youtube_url, single_url, web_playable);
        match tokio::time::timeout(EXTRACTOR_TIMEOUT, work).await {
            Ok(Ok(source)) => source,
            Ok(Err(_)) => {
                crate::core::log::line("InAppYouTubeExtractor", "Trailer extractor failed");
                None
            }
            Err(_) => {
                crate::core::log::line("InAppYouTubeExtractor", "Trailer extractor timed out");
                None
            }
        }
    }

    async fn request(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: Option<String>,
    ) -> anyhow::Result<RequestResponse> {
        let mut request = match body {
            Some(body) => self.http.post(url).body(body),
            None => self.http.get(url),
        };
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        // Errors are rebuilt without the URL, which carries the API key.
        let response = request.timeout(REQUEST_TIMEOUT).send().await.map_err(|e| anyhow!(e.without_url()))?;
        let status = response.status();
        let body = response.text().await.map_err(|e| anyhow!(e.without_url()))?;
        Ok(RequestResponse { ok: status.is_success(), status: status.as_u16(), body })
    }

    async fn player_response(
        &self,
        api_key: &str,
        video_id: &str,
        client: &YouTubeClient,
        visitor_data: Option<&str>,
    ) -> anyhow::Result<Value> {
        let key: String = url::form_urlencoded::byte_serialize(api_key.as_bytes()).collect();
        let endpoint = format!("{}/youtubei/v1/player?key={key}", self.base_url);
        let mut headers: Vec<(&str, String)> = vec![
            ("accept-language", DEFAULT_ACCEPT_LANGUAGE.to_string()),
            ("content-type", "application/json".to_string()),
            ("origin", "https://www.youtube.com".to_string()),
            ("x-youtube-client-name", client.id.to_string()),
            ("x-youtube-client-version", client.version.to_string()),
            ("user-agent", client.user_agent.to_string()),
        ];
        if let Some(visitor) = visitor_data.filter(|v| !v.trim().is_empty()) {
            headers.push(("x-goog-visitor-id", visitor.to_string()));
        }
        let payload = json!({
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true,
            "context": { "client": client_context(client.key) },
            "playbackContext": { "contentPlaybackContext": { "html5Preference": "HTML5_PREF_WANTS" } },
        });
        let response = self.request(&endpoint, &headers, Some(payload.to_string())).await?;
        if !response.ok {
            bail!("player API {} failed ({})", client.key, response.status);
        }
        Ok(serde_json::from_str(&response.body)?)
    }

    /// The best variant of a master playlist: by height, then bandwidth, then width.
    async fn parse_hls_manifest(&self, manifest_url: &str) -> anyhow::Result<Option<ManifestCandidate>> {
        let response = self.request(manifest_url, &default_headers(), None).await?;
        if !response.ok {
            bail!("Failed to fetch HLS manifest ({})", response.status);
        }
        let lines: Vec<&str> = response.body.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let mut best: Option<(i32, i64, i32)> = None;
        for (index, line) in lines.iter().enumerate() {
            if !line.starts_with("#EXT-X-STREAM-INF:") {
                continue;
            }
            let attributes = hls_attributes(line);
            if lines.get(index + 1).map_or(true, |next| next.starts_with('#')) {
                continue;
            }
            let resolution: Vec<&str> = attributes.get("RESOLUTION").map_or("", String::as_str).split('x').collect();
            let (width, height) = match resolution.as_slice() {
                [w, h] => (w.parse().unwrap_or(0), h.parse().unwrap_or(0)),
                _ => (0, 0),
            };
            let bandwidth: i64 = attributes.get("BANDWIDTH").and_then(|v| v.parse().ok()).unwrap_or(0);
            if best.map_or(true, |b| (height, bandwidth, width) > b) {
                best = Some((height, bandwidth, width));
            }
        }
        Ok(best.map(|(height, bandwidth, _)| ManifestCandidate {
            manifest_url: manifest_url.to_string(),
            height,
            bandwidth,
            master_text: response.body.clone(),
        }))
    }

    async fn extract_internal(
        &self,
        youtube_url: &str,
        single_url: bool,
        web_playable: bool,
    ) -> anyhow::Result<Option<TrailerPlaybackSource>> {
        static API_KEY: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#""INNERTUBE_API_KEY":"([^"]+)""#).expect("regex"));
        static VISITOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""VISITOR_DATA":"([^"]+)""#).expect("regex"));

        let Some(video_id) = extract_video_id(youtube_url) else {
            diagnostic("blocked stage=input reason=invalid_youtube_url");
            return Ok(None);
        };
        let watch_url = format!("{}/watch?v={video_id}&hl=en", self.base_url);
        let watch = self.request(&watch_url, &default_headers(), None).await?;
        if !watch.ok {
            bail!("Failed to fetch watch page ({})", watch.status);
        }
        let api_key = API_KEY
            .captures(&watch.body)
            .map(|c| c[1].to_string())
            .ok_or_else(|| anyhow!("Unable to extract INNERTUBE_API_KEY"))?;
        let visitor = VISITOR.captures(&watch.body).map(|c| c[1].to_string());

        let mut progressive: Vec<StreamCandidate> = Vec::new();
        let mut adaptive_video: Vec<StreamCandidate> = Vec::new();
        let mut adaptive_audio: Vec<StreamCandidate> = Vec::new();
        let mut manifest_urls: Vec<String> = Vec::new();

        for client in &CLIENTS {
            let Ok(response) = self.player_response(&api_key, &video_id, client, visitor.as_deref()).await else {
                diagnostic(&format!("blocked stage=client client={}", client.key));
                continue;
            };
            let Some(data) = response.get("streamingData").and_then(Value::as_object) else {
                diagnostic(&format!("blocked stage=client client={} message=missing streamingData", client.key));
                continue;
            };
            if let Some(manifest) = data.get("hlsManifestUrl").and_then(Value::as_str).filter(|u| !u.trim().is_empty())
            {
                manifest_urls.push(manifest.to_string());
            }
            for format in list_objects(data, "formats") {
                let Some(url) = string_value(format, "url") else { continue };
                let mime = string_value(format, "mimeType").unwrap_or_default();
                if !mime.contains("video/") && !mime.trim().is_empty() {
                    continue;
                }
                progressive.push(video_candidate(format, client, url, mime));
            }
            for format in list_objects(data, "adaptiveFormats") {
                let Some(url) = string_value(format, "url") else { continue };
                let mime = string_value(format, "mimeType").unwrap_or_default();
                if mime.contains("video/") {
                    adaptive_video.push(video_candidate(format, client, url, mime));
                } else if mime.contains("audio/") {
                    let bitrate = number_value(format, "bitrate")
                        .or_else(|| number_value(format, "averageBitrate"))
                        .unwrap_or(0.0);
                    let sample_rate = number_value(format, "audioSampleRate").unwrap_or(0.0);
                    // Multi-language uploads expose each dub separately; formats without audioTrack are the only audio.
                    let is_default = format
                        .get("audioTrack")
                        .filter(|t| t.is_object())
                        .and_then(|t| string_value(t, "audioIsDefault"))
                        .and_then(|v| v.parse::<bool>().ok())
                        .unwrap_or(true);
                    adaptive_audio.push(StreamCandidate {
                        client: client.key,
                        priority: client.priority,
                        has_n: has_n_param(&url),
                        url,
                        score: bitrate * 1_000_000.0 + sample_rate,
                        bitrate: bitrate as i64,
                        ext: if mime.contains("webm") { "webm" } else { "m4a" },
                        mime_type: mime,
                        height: 0,
                        is_default_audio_track: is_default,
                    });
                }
            }
        }

        if manifest_urls.is_empty() && progressive.is_empty() && adaptive_video.is_empty() && adaptive_audio.is_empty()
        {
            diagnostic("blocked stage=candidates reason=no_streams");
            return Ok(None);
        }

        let mut best_manifest: Option<ManifestCandidate> = None;
        // The screens play separate tracks or one file, never HLS, so do not wait for those playlists.
        if !web_playable {
            for manifest_url in &manifest_urls {
                match self.parse_hls_manifest(manifest_url).await {
                    Ok(Some(candidate)) => {
                        if best_manifest
                            .as_ref()
                            .map_or(true, |b| (candidate.height, candidate.bandwidth) > (b.height, b.bandwidth))
                        {
                            best_manifest = Some(candidate);
                        }
                    }
                    Ok(None) => {}
                    Err(_) => diagnostic("blocked stage=hls"),
                }
            }
        }

        let best_progressive = sort_candidates(progressive.iter().collect()).first().copied();
        if web_playable {
            let mut videos: Vec<&StreamCandidate> = adaptive_video
                .iter()
                .filter(|c| {
                    c.ext == "mp4" && c.mime_type.contains("avc1") && (1..=WEB_PLAYABLE_MAX_HEIGHT).contains(&c.height)
                })
                .collect();
            videos.sort_by(|a, b| b.height.cmp(&a.height).then_with(|| b.bitrate.cmp(&a.bitrate)));
            let audio = sort_candidates(adaptive_audio.iter().filter(|c| c.ext == "m4a").collect()).first().copied();
            return Ok(self.build_playback_source(None, best_progressive, videos.first().copied(), audio).await);
        }
        if single_url {
            if let Some(manifest) = select_single_url_manifest(best_manifest.as_ref()) {
                let playable = single_url_manifest(&self.core, &manifest.manifest_url, &manifest.master_text);
                return Ok(Some(TrailerPlaybackSource { video_url: playable, audio_url: None }));
            }
            return Ok(self.build_playback_source(None, best_progressive, None, None).await);
        }
        let videos: Vec<&StreamCandidate> =
            adaptive_video.iter().filter(|c| cfg!(windows) || c.ext == "mp4").collect();
        let audios: Vec<&StreamCandidate> =
            adaptive_audio.iter().filter(|c| cfg!(windows) || c.ext == "m4a").collect();
        let video = pick_best_for_client(&videos, PREFERRED_SEPARATE_CLIENT);
        let audio = pick_best_for_client(&audios, PREFERRED_SEPARATE_CLIENT);
        Ok(self.build_playback_source(best_manifest.as_ref(), best_progressive, video, audio).await)
    }

    async fn build_playback_source(
        &self,
        manifest: Option<&ManifestCandidate>,
        progressive: Option<&StreamCandidate>,
        video: Option<&StreamCandidate>,
        audio: Option<&StreamCandidate>,
    ) -> Option<TrailerPlaybackSource> {
        let combined_manifest = manifest.filter(|m| progressive.map_or(true, |p| m.height > p.height));
        let prefer_manifest =
            manifest.is_some_and(|m| video.map_or(true, |v| m.height >= v.height && !cfg!(windows)));
        let combined_url = match combined_manifest {
            Some(m) => Some(m.manifest_url.as_str()),
            None => progressive.map(|p| p.url.as_str()),
        };

        let separated_video = match video {
            Some(v) if !prefer_manifest => self.resolve_reachable(&v.url).await,
            _ => None,
        };
        let separated_audio = match audio {
            Some(a) if separated_video.as_deref().is_some_and(|u| !u.trim().is_empty()) => {
                self.resolve_reachable(&a.url).await
            }
            _ => None,
        };
        let use_separated = separated_video.is_some() && separated_audio.is_some();
        let combined = match combined_url {
            Some(url) if !use_separated => self.resolve_reachable(url).await,
            _ => None,
        };
        let video_url = if use_separated { separated_video } else { combined.or(separated_video) };
        let Some(video_url) = video_url else {
            diagnostic("blocked stage=source reason=no_reachable_video");
            return None;
        };
        Some(TrailerPlaybackSource { video_url, audio_url: separated_audio.filter(|_| use_separated) })
    }

    async fn resolve_reachable(&self, url: &str) -> Option<String> {
        if !url.contains("googlevideo.com") {
            return Some(url.to_string());
        }
        let parsed = url::Url::parse(url).ok()?;
        let host = parsed.host_str()?.to_string();
        let servers: Vec<String> = parsed
            .query_pairs()
            .find(|(k, _)| k == "mn")
            .map(|(_, v)| v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect())
            .unwrap_or_default();

        static PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^rr[0-9]+---").expect("regex"));
        static SERVER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"sn-[a-z0-9]+-[a-z0-9]+").expect("regex"));
        let mut candidates = vec![url.to_string()];
        for (index, server) in servers.iter().enumerate() {
            let prefix = format!("rr{}---", index + 1);
            let renamed = PREFIX.replace(&host, regex::NoExpand(&prefix));
            let alternate = SERVER.replace(&renamed, regex::NoExpand(server)).into_owned();
            if alternate != host {
                let mut other = parsed.clone();
                if other.set_host(Some(&alternate)).is_ok() {
                    candidates.push(other.to_string());
                }
            }
        }
        let mut seen = HashSet::new();
        candidates.retain(|c| seen.insert(c.clone()));

        if candidates.len() == 1 {
            return self.is_url_reachable(url).await.then(|| url.to_string());
        }
        let mut probes: FuturesUnordered<_> = candidates
            .into_iter()
            .map(|candidate| async move { self.is_url_reachable(&candidate).await.then_some(candidate) })
            .collect();
        tokio::time::timeout(PROBE_RACE_TIMEOUT, async {
            while let Some(result) = probes.next().await {
                if result.is_some() {
                    return result;
                }
            }
            // Kotlin waits out the whole window when every probe fails; returning early changes nothing.
            None
        })
        .await
        .ok()
        .flatten()
    }

    async fn is_url_reachable(&self, url: &str) -> bool {
        let size: Option<i64> = url::Url::parse(url)
            .ok()
            .and_then(|u| u.query_pairs().find(|(k, _)| k == "clen").and_then(|(_, v)| v.parse().ok()))
            .filter(|s| *s > 0);
        let mut ranges = match size {
            Some(size) => vec![(0, 65_535.min(size - 1)), ((size - 65_536).max(0), size - 1)],
            None => vec![(0, 0)],
        };
        ranges.dedup();
        for (start, end) in ranges {
            let request = self
                .http
                .get(url)
                .header("accept-language", DEFAULT_ACCEPT_LANGUAGE)
                .header("user-agent", DEFAULT_USER_AGENT)
                .header("Range", format!("bytes={start}-{end}"));
            let Ok(Ok(response)) = tokio::time::timeout(PROBE_TIMEOUT, request.send()).await else { return false };
            let code = response.status().as_u16();
            if !(code == 206 || (size.is_none() && start == 0 && (200..300).contains(&code))) {
                return false;
            }
        }
        true
    }
}

// ------------------------------------------------------------------------------------- HlsSlimMaster.kt

/// A copy of an HLS master playlist that lists only the variant a player would pick anyway (highest BANDWIDTH,
/// height breaks a tie) with that variant's audio group; other renditions kept, every URI made absolute.
/// None when the master lists no variant.
pub fn slim_hls_master(master_text: &str, master_url: &str) -> Option<String> {
    let lines: Vec<&str> = master_text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();

    let mut chosen: Option<(usize, i64, i32)> = None;
    for (index, line) in lines.iter().enumerate() {
        if !line.starts_with("#EXT-X-STREAM-INF:") || lines.get(index + 1).map_or(true, |u| u.starts_with('#')) {
            continue;
        }
        let attributes = hls_attributes(line);
        let bandwidth: i64 = attributes.get("BANDWIDTH").and_then(|v| v.parse().ok()).unwrap_or(0);
        let height: i32 = attributes
            .get("RESOLUTION")
            .and_then(|r| r.split_once('x'))
            .and_then(|(_, h)| h.parse().ok())
            .unwrap_or(0);
        if chosen.map_or(true, |(_, b, h)| (bandwidth, height) > (b, h)) {
            chosen = Some((index, bandwidth, height));
        }
    }
    let chosen = chosen?.0;

    let audio_group = hls_attributes(lines[chosen]).remove("AUDIO");
    let mut out = String::new();
    let mut push = |line: &str| {
        out.push_str(line);
        out.push('\n');
    };
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if line.starts_with("#EXT-X-STREAM-INF:") {
            // A variant line is followed by its URI line; both go, unless it is the chosen one.
            if index == chosen {
                push(line);
                push(&absolute_hls_uri(master_url, lines[index + 1]));
            }
            index += 2;
            continue;
        }
        if line.starts_with("#EXT-X-I-FRAME-STREAM-INF:") {
        } else if line.starts_with("#EXT-X-MEDIA:") {
            let attributes = hls_attributes(line);
            let other_audio_group = attributes.get("TYPE").is_some_and(|t| t == "AUDIO")
                && audio_group.is_some()
                && attributes.get("GROUP-ID") != audio_group.as_ref();
            if !other_audio_group {
                push(&absolute_media_uri(master_url, line));
            }
        } else if line.starts_with('#') {
            push(line);
        }
        index += 1;
    }
    Some(out)
}

pub fn hls_attributes(line: &str) -> BTreeMap<String, String> {
    static ATTRIBUTE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"([A-Z0-9-]+)=("[^"]*"|[^,]*)"#).expect("regex"));
    let rest = line.split_once(':').map_or(line, |(_, rest)| rest);
    ATTRIBUTE
        .captures_iter(rest)
        .map(|c| {
            let value = &c[2];
            let unquoted = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
            (c[1].to_string(), unquoted.to_string())
        })
        .collect()
}

fn absolute_media_uri(master_url: &str, line: &str) -> String {
    static URI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"URI="([^"]*)""#).expect("regex"));
    URI.replace_all(line, |c: &regex::Captures| format!("URI=\"{}\"", absolute_hls_uri(master_url, &c[1])))
        .into_owned()
}

pub fn absolute_hls_uri(master_url: &str, uri: &str) -> String {
    if uri.starts_with("http://") || uri.starts_with("https://") {
        return uri.to_string();
    }
    if uri.starts_with('/') {
        let (scheme, rest) = master_url.split_once("://").unwrap_or(("https", ""));
        let host = rest.split('/').next().unwrap_or("");
        return format!("{scheme}://{host}{uri}");
    }
    let without_query = master_url.split('?').next().unwrap_or(master_url);
    let base = without_query.rsplit_once('/').map_or(without_query, |(base, _)| base);
    format!("{base}/{uri}")
}

/// Kotlin `HlsSlimMasterTest` and `TrailerResolveGuardTest`.
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::Arc;

    const MASTER_URL: &str = "https://video.invalid/api/manifest/hls_variant/id/abc/file/index.m3u8";

    #[test]
    fn slim_master_keeps_the_best_variant_its_audio_and_all_subtitles() {
        let master = [
            "#EXTM3U",
            "#EXT-X-INDEPENDENT-SEGMENTS",
            "#EXT-X-MEDIA:URI=\"https://video.invalid/a233.m3u8\",TYPE=AUDIO,GROUP-ID=\"233\",NAME=\"Default\"",
            "#EXT-X-MEDIA:URI=\"https://video.invalid/a234.m3u8\",TYPE=AUDIO,GROUP-ID=\"234\",NAME=\"Default\"",
            "#EXT-X-MEDIA:URI=\"https://subs.invalid/en\",TYPE=SUBTITLES,GROUP-ID=\"vtt\",LANGUAGE=\"en\",NAME=\"English\"",
            "#EXT-X-MEDIA:URI=\"https://subs.invalid/hi\",TYPE=SUBTITLES,GROUP-ID=\"vtt\",LANGUAGE=\"hi\",NAME=\"Hindi\"",
            "#EXT-X-STREAM-INF:BANDWIDTH=316961,RESOLUTION=426x240,AUDIO=\"233\",SUBTITLES=\"vtt\"",
            "https://video.invalid/v240.m3u8",
            "#EXT-X-STREAM-INF:BANDWIDTH=19032781,RESOLUTION=3840x2160,AUDIO=\"234\",SUBTITLES=\"vtt\"",
            "https://video.invalid/v2160.m3u8",
            "#EXT-X-STREAM-INF:BANDWIDTH=3174494,RESOLUTION=1920x1080,AUDIO=\"234\",SUBTITLES=\"vtt\"",
            "https://video.invalid/v1080.m3u8",
        ]
        .join("\n");
        let slim = slim_hls_master(&master, MASTER_URL).expect("slim");
        let lines: Vec<&str> = slim.lines().filter(|l| !l.is_empty()).collect();
        assert_eq!(lines.iter().filter(|l| l.starts_with("https://")).copied().collect::<Vec<_>>(), ["https://video.invalid/v2160.m3u8"]);
        assert_eq!(lines.iter().filter(|l| l.starts_with("#EXT-X-STREAM-INF:")).count(), 1);
        let audio: Vec<_> = lines.iter().filter(|l| l.contains("TYPE=AUDIO")).collect();
        assert_eq!(audio.len(), 1);
        assert!(audio[0].contains("GROUP-ID=\"234\""));
        assert_eq!(lines.iter().filter(|l| l.contains("TYPE=SUBTITLES")).count(), 2);
        assert_eq!(&lines[..2], ["#EXTM3U", "#EXT-X-INDEPENDENT-SEGMENTS"]);
    }

    #[test]
    fn slim_master_ties_relative_uris_and_media_playlists() {
        let tied = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000,RESOLUTION=1280x720\nhttps://h/720.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1000,RESOLUTION=1920x1080\nhttps://h/1080.m3u8";
        let slim = slim_hls_master(tied, MASTER_URL).expect("tie");
        assert!(slim.contains("https://h/1080.m3u8") && !slim.contains("https://h/720.m3u8"));

        let relative = "#EXTM3U\n#EXT-X-MEDIA:URI=\"audio/a.m3u8\",TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"x\"\n#EXT-X-STREAM-INF:BANDWIDTH=1000,AUDIO=\"a\"\nvideo/v.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=500,AUDIO=\"a\"\n/root/low.m3u8";
        let slim = slim_hls_master(relative, "https://cdn.invalid/path/master.m3u8?token=1").expect("relative");
        assert!(slim.contains("URI=\"https://cdn.invalid/path/audio/a.m3u8\""));
        assert!(slim.lines().any(|l| l == "https://cdn.invalid/path/video/v.m3u8"));
        assert!(!slim.contains("low.m3u8"));

        let media = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:5.0,\nhttps://h/seg1.ts";
        assert!(slim_hls_master(media, MASTER_URL).is_none());
    }

    #[test]
    fn only_slim_master_files_get_the_network_whitelist() {
        assert_eq!(
            slim_master_lavf_options("file:/C:/x/youtube-hls/nuvio-youtube-hls-326953ec-1796711837141.m3u8").as_deref(),
            Some("protocol_whitelist=%35%file,http,https,tls,tcp,crypto,data")
        );
        assert_eq!(slim_master_lavf_options("file:/C:/Downloads/movie.m3u8"), None);
        assert_eq!(slim_master_lavf_options("file:/C:/Downloads/nuvio-youtube-hls-1.mkv"), None);
        assert_eq!(slim_master_lavf_options("https://h/nuvio-youtube-hls-1.m3u8"), None);
    }

    fn guard() -> (Arc<AtomicI64>, TrailerResolveGuard) {
        let clock = Arc::new(AtomicI64::new(0));
        let read = clock.clone();
        (clock, TrailerResolveGuard::new(Box::new(move || read.load(Ordering::SeqCst))))
    }

    #[test]
    fn a_failed_title_is_skipped_until_its_failure_expires() {
        let (clock, guard) = guard();
        assert!(!guard.should_skip("a"));
        guard.record_failure("a");
        assert!(guard.should_skip("a"));
        assert!(!guard.should_skip("b"));
        clock.store(FAILURE_TTL_MS, Ordering::SeqCst);
        assert!(!guard.should_skip("a"));
    }

    #[test]
    fn repeated_failures_hold_every_title_and_success_resets_them() {
        let (clock, guard) = self::guard();
        guard.record_failure("a");
        guard.record_degraded();
        assert!(!guard.should_skip("fresh"));
        guard.record_failure("b");
        assert!(guard.should_skip("fresh"));
        clock.store(COOLDOWN_MS - 1, Ordering::SeqCst);
        assert!(guard.should_skip("fresh"));
        clock.store(COOLDOWN_MS, Ordering::SeqCst);
        assert!(!guard.should_skip("fresh"));

        let (_, other) = self::guard();
        other.record_failure("a");
        other.record_failure("b");
        other.record_success();
        other.record_failure("c");
        assert!(!other.should_skip("fresh"));
    }

    #[test]
    fn only_a_stream_without_separate_audio_is_degraded() {
        let combined = TrailerPlaybackSource { video_url: "https://v/360.mp4".into(), audio_url: None };
        assert!(is_degraded_web_source(&combined));
        let split = TrailerPlaybackSource { video_url: "https://v/1080.mp4".into(), audio_url: Some("https://v/a.m4a".into()) };
        assert!(!is_degraded_web_source(&split));
    }
}

/// InAppYouTubeExtractorSingleUrlTest.kt
#[cfg(test)]
mod single_url_tests {
    use super::*;
    use crate::testing::{test_app, FakeServer, Recorded};

    fn manifest(url: &str) -> ManifestCandidate {
        ManifestCandidate { manifest_url: url.to_string(), height: 1080, bandwidth: 4_000_000, master_text: String::new() }
    }

    #[test]
    fn single_url_mode_uses_the_master_playlist() {
        let master = manifest("https://manifest.invalid/api/manifest/hls_variant/index.m3u8");
        let picked = select_single_url_manifest(Some(&master)).expect("manifest");
        assert_eq!(picked.manifest_url, master.manifest_url);
    }

    #[test]
    fn single_url_mode_has_no_manifest_when_there_is_none_or_it_is_blank() {
        assert!(select_single_url_manifest(None).is_none());
        assert!(select_single_url_manifest(Some(&manifest("  "))).is_none());
    }

    #[tokio::test]
    async fn blank_input_resolves_to_nothing_without_a_network_call() {
        let server = FakeServer::start(|_: &Recorded| (200, serde_json::Value::Null)).await;
        let app = test_app(None);
        let mut extractor = InAppYouTubeExtractor::new(app.core.clone());
        extractor.base_url = server.url.clone();
        assert_eq!(extractor.extract_single_url("").await, None);
        assert_eq!(extractor.extract_single_url("   ").await, None);
        assert_eq!(TrailerPlaybackResolver::new(app.core.clone()).resolve_single_url_from_you_tube_url("").await, None);
        assert!(server.requests().is_empty());
    }
}
