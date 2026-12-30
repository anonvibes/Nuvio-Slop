//! AutoSyncPlatform.kt + AutoSyncPlatform.desktop.kt.

use std::collections::HashMap;
use std::hash::Hash;

/// Milliseconds since an arbitrary process-wide origin (monotonic).
pub fn auto_sync_elapsed_realtime_ms() -> i64 {
    todo!()
}

/// Nanoseconds since an arbitrary process-wide origin (monotonic).
pub fn auto_sync_nano_time() -> i64 {
    todo!()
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
    #[allow(dead_code)]
    max_entries: usize,
    #[allow(dead_code)]
    map: Vec<(K, V)>,
}

impl<K: Eq + Hash + Clone, V: Clone> AutoSyncLruCache<K, V> {
    pub fn new(max_entries: usize) -> Self {
        Self { max_entries, map: Vec::new() }
    }
    pub fn get(&mut self, _key: &K) -> Option<V> {
        todo!()
    }
    pub fn set(&mut self, _key: K, _value: V) {
        todo!()
    }
    pub fn remove(&mut self, _key: &K) -> Option<V> {
        todo!()
    }
}

/// `MutableMap.putIfAbsent`: returns the previous value, or None after inserting.
pub fn auto_sync_put_if_absent<K: Eq + Hash, V: Clone>(_map: &mut HashMap<K, V>, _key: K, _value: V) -> Option<V> {
    todo!()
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

/// Sends a GET with exactly `headers` and runs `block` while the response is open.
/// `timeout_ms` bounds the whole call, body included; None keeps the client's own timeouts.
pub async fn auto_sync_http_get<T, F, Fut>(
    _core: &crate::core::Core,
    _url: &str,
    _headers: &HashMap<String, String>,
    _kind: AutoSyncHttpClientKind,
    _timeout_ms: Option<i64>,
    _block: F,
) -> anyhow::Result<T>
where
    F: FnOnce(AutoSyncHttpResponse) -> Fut + Send,
    Fut: std::future::Future<Output = anyhow::Result<T>> + Send,
{
    todo!()
}

/// True when this platform can decode text in the charset with IANA name `charset_name`.
pub fn auto_sync_is_charset_supported(_charset_name: &str) -> bool {
    todo!()
}

/// Decodes `length` bytes from `offset` in `charset_name`. With `strict`, malformed input returns None.
pub fn auto_sync_decode_bytes(_bytes: &[u8], _offset: usize, _length: usize, _charset_name: &str, _strict: bool) -> Option<String> {
    todo!()
}
