//! AutoSyncPlatform.kt + AutoSyncPlatform.desktop.kt.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

use once_cell::sync::Lazy;

static AUTO_SYNC_CLOCK_ORIGIN: Lazy<Instant> = Lazy::new(Instant::now);

/// Milliseconds since an arbitrary process-wide origin (monotonic).
pub fn auto_sync_elapsed_realtime_ms() -> i64 {
    AUTO_SYNC_CLOCK_ORIGIN.elapsed().as_millis() as i64
}

/// Nanoseconds since an arbitrary process-wide origin (monotonic).
pub fn auto_sync_nano_time() -> i64 {
    AUTO_SYNC_CLOCK_ORIGIN.elapsed().as_nanos() as i64
}

/// Media3-compatible track flag values.
pub struct AutoSyncTrackFlags;

impl AutoSyncTrackFlags {
    pub const SELECTION_FLAG_FORCED: i32 = 2;
    pub const ROLE_FLAG_COMMENTARY: i32 = 8;
    pub const ROLE_FLAG_SUBTITLE: i32 = 128;
    pub const ROLE_FLAG_DESCRIBES_VIDEO: i32 = 512;
    pub const ROLE_FLAG_DESCRIBES_MUSIC_AND_SOUND: i32 = 1024;
    pub const ROLE_FLAG_TRANSCRIBES_DIALOG: i32 = 4096;
}

/// Small access-ordered LRU map. Not thread-safe: callers hold their own lock.
pub struct AutoSyncLruCache<K, V> {
    max_entries: usize,
    /// Oldest first.
    map: Vec<(K, V)>,
}

impl<K: Eq + Hash + Clone, V: Clone> AutoSyncLruCache<K, V> {
    pub fn new(max_entries: usize) -> Self {
        Self { max_entries, map: Vec::new() }
    }
    pub fn get(&mut self, key: &K) -> Option<V> {
        let index = self.map.iter().position(|(k, _)| k == key)?;
        let entry = self.map.remove(index);
        let value = entry.1.clone();
        self.map.push(entry);
        Some(value)
    }
    pub fn set(&mut self, key: K, value: V) {
        self.remove(&key);
        self.map.push((key, value));
        while self.map.len() > self.max_entries {
            self.map.remove(0);
        }
    }
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let index = self.map.iter().position(|(k, _)| k == key)?;
        Some(self.map.remove(index).1)
    }
}

/// `MutableMap.putIfAbsent`: returns the previous value, or None after inserting.
pub fn auto_sync_put_if_absent<K: Eq + Hash, V: Clone>(map: &mut HashMap<K, V>, key: K, value: V) -> Option<V> {
    if let Some(existing) = map.get(&key) {
        return Some(existing.clone());
    }
    map.insert(key, value);
    None
}

/// Which HTTP client a request uses; container indexes have a dedicated client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoSyncHttpClientKind {
    /// Range requests into the video container: short timeouts, follows redirects.
    ContainerIndex,
    /// Subtitle file downloads: Nuvio's shared addon client.
    Subtitle,
}

/// Streaming response body. `read` returns the number of bytes read, or -1 at the end.
#[async_trait::async_trait]
pub trait AutoSyncHttpBody: Send {
    async fn read(&mut self, buffer: &mut [u8], offset: usize, length: usize) -> anyhow::Result<i32>;
}

pub struct AutoSyncHttpResponse {
    pub status: i32,
    pub status_text: String,
    pub final_url: String,
    /// Header names in lower case; repeated headers joined with ",".
    pub headers: HashMap<String, String>,
    pub body: Box<dyn AutoSyncHttpBody>,
}

impl AutoSyncHttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_lowercase()).map(|s| s.as_str())
    }
}

fn client_builder() -> reqwest::ClientBuilder {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    // OkHttp: follows up to 20 redirects, only offers gzip, names itself in User-Agent.
    reqwest::Client::builder()
        .use_rustls_tls()
        .redirect(reqwest::redirect::Policy::limited(20))
        .referer(false)
        .brotli(false)
        .deflate(false)
        .user_agent("okhttp/5.3.2")
}

/// Dedicated client for container index range requests, kept apart from the shared pool.
static CONTAINER_INDEX_CLIENT: Lazy<Option<reqwest::Client>> = Lazy::new(|| {
    client_builder()
        .connect_timeout(Duration::from_secs(3))
        .read_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(5))
        .build()
        .ok()
});

/// Kotlin `desktopHttpClient` settings.
static SUBTITLE_CLIENT: Lazy<Option<reqwest::Client>> = Lazy::new(|| {
    client_builder()
        .connect_timeout(Duration::from_secs(60))
        .read_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(60))
        .build()
        .ok()
});

struct ReqwestBody {
    response: reqwest::Response,
    pending: bytes::Bytes,
}

#[async_trait::async_trait]
impl AutoSyncHttpBody for ReqwestBody {
    async fn read(&mut self, buffer: &mut [u8], offset: usize, length: usize) -> anyhow::Result<i32> {
        if length == 0 {
            return Ok(0);
        }
        while self.pending.is_empty() {
            // reqwest's message can contain the URL; drop it.
            match self.response.chunk().await.map_err(|e| e.without_url())? {
                Some(chunk) => self.pending = chunk,
                None => return Ok(-1),
            }
        }
        let count = length.min(self.pending.len());
        let chunk = self.pending.split_to(count);
        buffer[offset..offset + count].copy_from_slice(&chunk);
        Ok(count as i32)
    }
}

/// Sends a GET with exactly `headers` and runs `block` while the response is open.
/// `timeout_ms` bounds the whole call, body included; None keeps the client's own timeouts.
/// Dropping the returned future cancels the network call.
pub async fn auto_sync_http_get<T, F, Fut>(
    _core: &crate::core::Core,
    url: &str,
    headers: &HashMap<String, String>,
    kind: AutoSyncHttpClientKind,
    timeout_ms: Option<i64>,
    block: F,
) -> anyhow::Result<T>
where
    F: FnOnce(AutoSyncHttpResponse) -> Fut + Send,
    Fut: std::future::Future<Output = anyhow::Result<T>> + Send,
{
    let client = match kind {
        AutoSyncHttpClientKind::ContainerIndex => CONTAINER_INDEX_CLIENT.as_ref(),
        AutoSyncHttpClientKind::Subtitle => SUBTITLE_CLIENT.as_ref(),
    };
    let client = client.ok_or_else(|| anyhow::Error::new(std::io::Error::other("http client unavailable")))?;

    // A bad header is not a network error (Kotlin: IllegalArgumentException).
    let mut header_map = reqwest::header::HeaderMap::new();
    for (name, value) in headers {
        let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())?;
        let value = reqwest::header::HeaderValue::from_bytes(value.as_bytes())?;
        header_map.insert(name, value);
    }
    let mut request = client.get(url).headers(header_map);
    if let Some(timeout) = timeout_ms {
        request = request.timeout(Duration::from_millis(timeout.max(1) as u64));
    }
    let response = request.send().await.map_err(|e| e.without_url())?;

    let mut response_headers: HashMap<String, String> = HashMap::new();
    for name in response.headers().keys() {
        let joined = response
            .headers()
            .get_all(name)
            .iter()
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
            .collect::<Vec<_>>()
            .join(",");
        response_headers.insert(name.as_str().to_lowercase(), joined);
    }
    let status = response.status();
    let wrapped = AutoSyncHttpResponse {
        status: i32::from(status.as_u16()),
        status_text: status.canonical_reason().unwrap_or("").to_string(),
        final_url: response.url().to_string(),
        headers: response_headers,
        body: Box::new(ReqwestBody { response, pending: bytes::Bytes::new() }),
    };
    block(wrapped).await
}

fn encoding_for(charset_name: &str) -> Option<&'static encoding_rs::Encoding> {
    encoding_rs::Encoding::for_label(charset_name.as_bytes())
}

/// True when this platform can decode text in the charset with IANA name `charset_name`.
pub fn auto_sync_is_charset_supported(charset_name: &str) -> bool {
    charset_name.eq_ignore_ascii_case("ISO-8859-1") || encoding_for(charset_name).is_some()
}

/// Java's EUC-KR (KS X 1001) and Big5 accept fewer byte pairs than the web versions.
fn double_byte_in_java_range(bytes: &[u8], name: &str) -> bool {
    let euc_kr = name.eq_ignore_ascii_case("EUC-KR");
    if !euc_kr && !name.eq_ignore_ascii_case("Big5") {
        return true;
    }
    let mut i = 0;
    while i < bytes.len() {
        let lead = bytes[i];
        if lead < 0x80 {
            i += 1;
            continue;
        }
        let Some(&trail) = bytes.get(i + 1) else { return false };
        if euc_kr {
            if !(0xA1..=0xFE).contains(&lead) || !(0xA1..=0xFE).contains(&trail) {
                return false;
            }
        } else if !(0xA1..=0xF9).contains(&lead) {
            return false;
        }
        i += 2;
    }
    true
}

/// Decodes `length` bytes from `offset` in `charset_name`. With `strict`, malformed input returns None.
pub fn auto_sync_decode_bytes(bytes: &[u8], offset: usize, length: usize, charset_name: &str, strict: bool) -> Option<String> {
    let slice = bytes.get(offset..offset.checked_add(length)?)?;
    if charset_name.eq_ignore_ascii_case("ISO-8859-1") {
        return Some(slice.iter().map(|&b| b as char).collect());
    }
    let encoding = encoding_for(charset_name)?;
    // Java leaves the unassigned 0x80..0x9F bytes of the Windows code pages unmapped.
    let windows_page = encoding.name().starts_with("windows-");
    let is_hole = |c: char| windows_page && ('\u{80}'..='\u{9F}').contains(&c);
    if strict {
        if !double_byte_in_java_range(slice, charset_name) {
            return None;
        }
        let text = encoding.decode_without_bom_handling_and_without_replacement(slice)?;
        if text.chars().any(is_hole) {
            return None;
        }
        Some(text.into_owned())
    } else {
        let (text, _) = encoding.decode_without_bom_handling(slice);
        Some(text.chars().map(|c| if is_hole(c) { '\u{FFFD}' } else { c }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_cache_evicts_the_least_recently_used_entry() {
        let mut cache: AutoSyncLruCache<&str, i32> = AutoSyncLruCache::new(2);
        cache.set("a", 1);
        cache.set("b", 2);
        assert_eq!(cache.get(&"a"), Some(1));
        cache.set("c", 3);
        assert_eq!(cache.get(&"b"), None);
        assert_eq!(cache.get(&"a"), Some(1));
        assert_eq!(cache.get(&"c"), Some(3));
        assert_eq!(cache.remove(&"c"), Some(3));
        assert_eq!(cache.get(&"c"), None);
    }

    #[test]
    fn put_if_absent_keeps_the_first_value() {
        let mut map: HashMap<i64, i64> = HashMap::new();
        assert_eq!(auto_sync_put_if_absent(&mut map, 1, 10), None);
        assert_eq!(auto_sync_put_if_absent(&mut map, 1, 20), Some(10));
        assert_eq!(map[&1], 10);
    }
}
