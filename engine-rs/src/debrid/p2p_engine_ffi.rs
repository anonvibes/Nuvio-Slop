//! The C library `nuvio_engine` (Kotlin `com.nuvio.engine` in nuvio-engine-jvm, which used it
//! through JNA): struct layouts, event loop and command completion.
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::oneshot;

const STATUS_OK: i32 = 0;
const STATUS_NO_EVENT: i32 = 7;
const TORRENT_SOURCE_MAGNET: i32 = 0;

pub const EVENT_TORRENT_METADATA_READY: i32 = 2;
pub const EVENT_TORRENT_ERROR: i32 = 3;
pub const EVENT_STREAM_PREPARED: i32 = 4;
pub const EVENT_STREAM_STOPPED: i32 = 6;
pub const EVENT_DISK_CACHE_RECLAIMED: i32 = 7;

#[repr(C)]
pub struct NativeConfig {
    pub struct_size: i32,
    pub data_directory: *const c_char,
    pub cache_directory: *const c_char,
    pub memory_cache_capacity_bytes: i64,
    pub disk_cache_capacity_bytes: i64,
    pub listen_port: u16,
    pub reserved0: u16,
    pub upload_mode: i32,
    pub upload_limit_bytes_per_second: i64,
    pub stream_inactivity_timeout_ms: i32,
    pub reserved1: i32,
    pub warm_torrent_timeout_ms: i32,
    pub reserved2: i32,
    pub tls_ca_bundle_path: *const c_char,
    pub torrent_profile: i32,
    pub storage_mode: i32,
    pub memory_storage_capacity_bytes: i64,
}

#[repr(C)]
struct NativeTorrentRequest {
    struct_size: i32,
    magnet_uri: *const c_char,
    source_type: i32,
    reserved0: i32,
    torrent_data: *const u8,
    torrent_data_size: usize,
}

#[repr(C)]
struct NativeStreamRequest {
    struct_size: i32,
    torrent_id: *const c_char,
    file_index: i32,
    reserved0: i32,
    filename_hint: *const c_char,
}

#[repr(C)]
struct NativeEvent {
    struct_size: i32,
    type_: i32,
    sequence: i64,
    request_id: i64,
    dropped_events: i64,
    torrent_id: [u8; 65],
    message: [u8; 256],
    file_index: i32,
    reserved0: i32,
    file_size: i64,
    stream_id: [u8; 65],
    stream_url: [u8; 512],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeStreamStats {
    pub struct_size: i32,
    pub file_index: i32,
    pub file_size: i64,
    pub contiguous_ready_bytes: i64,
    pub verified_file_bytes: i64,
    pub delivered_bytes: i64,
    pub active_demands: i32,
    pub scheduled_pieces: i32,
    pub blocking_pieces: i32,
    pub primary_blocking_piece: i32,
    pub secondary_blocking_piece: i32,
    pub last_ready_piece: i32,
    pub primary_demand_start: i64,
    pub primary_demand_end: i64,
    pub secondary_demand_start: i64,
    pub secondary_demand_end: i64,
    pub schedule_revision: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeStats {
    pub struct_size: i32,
    pub active_torrents: i32,
    pub active_streams: i32,
    pub active_http_requests: i32,
    pub connected_peers: i32,
    pub connected_seeds: i32,
    pub pending_piece_reads: i32,
    pub reserved0: i32,
    pub download_rate: i64,
    pub upload_rate: i64,
    pub total_payload_download: i64,
    pub total_payload_upload: i64,
    pub memory_cache_capacity: i64,
    pub memory_cache_used: i64,
    pub memory_cache_hits: i64,
    pub memory_cache_misses: i64,
    pub memory_cache_evictions: i64,
    pub memory_cache_entries: i64,
    pub warm_torrents: i32,
    pub quiesced_torrents: i32,
    pub disk_cache_capacity: i64,
    pub disk_cache_used: i64,
    pub disk_cache_protected: i64,
    pub disk_cache_evictions: i64,
    pub disk_cache_reclaimed: i64,
    pub disk_cache_over_budget: u8,
    pub reserved1: [u8; 7],
    /// known_peers .. reserved2: peer and event counters the app does not read.
    pub peer_counters: [i32; 19],
    /// tracker_peers_returned .. torrent_finished_events.
    pub event_counters: [i64; 10],
}

type InitFn<T> = unsafe extern "C" fn(*mut T, i32);
type SubmitFn<T> = unsafe extern "C" fn(*mut c_void, T, *mut i64) -> i32;

struct Library {
    status_message: unsafe extern "C" fn(i32) -> *const c_char,
    config_init: InitFn<NativeConfig>,
    torrent_request_init: InitFn<NativeTorrentRequest>,
    event_init: InitFn<NativeEvent>,
    stream_request_init: InitFn<NativeStreamRequest>,
    stats_init: InitFn<NativeStats>,
    stream_stats_init: InitFn<NativeStreamStats>,
    create: unsafe extern "C" fn(*const NativeConfig, *mut *mut c_void) -> i32,
    destroy: unsafe extern "C" fn(*mut c_void),
    add_torrent: SubmitFn<*const NativeTorrentRequest>,
    poll_event: unsafe extern "C" fn(*mut c_void, *mut NativeEvent) -> i32,
    prepare_stream: SubmitFn<*const NativeStreamRequest>,
    stop_stream: SubmitFn<*const c_char>,
    reclaim_disk_cache: SubmitFn<i64>,
    get_stats: unsafe extern "C" fn(*mut c_void, *mut NativeStats) -> i32,
    get_stream_stats: unsafe extern "C" fn(*mut c_void, *const c_char, *mut NativeStreamStats) -> i32,
    _library: libloading::Library,
}

/// Kotlin `NuvioEngineRuntime`.
#[derive(Clone)]
pub struct EngineRuntime(Arc<Library>);

impl EngineRuntime {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        // SAFETY: the bundled engine library; the signatures are those of its C API.
        unsafe {
            let library = libloading::Library::new(path)?;
            macro_rules! symbol {
                ($name:literal) => {
                    *library.get(concat!("nuvio_engine_", $name, "\0").as_bytes())?
                };
            }
            Ok(Self(Arc::new(Library {
                status_message: symbol!("status_message"),
                config_init: symbol!("config_init_sized"),
                torrent_request_init: symbol!("torrent_request_init_sized"),
                event_init: symbol!("event_init_sized"),
                stream_request_init: symbol!("stream_request_init_sized"),
                stats_init: symbol!("stats_init_sized"),
                stream_stats_init: symbol!("stream_stats_init_sized"),
                create: symbol!("create"),
                destroy: symbol!("destroy"),
                add_torrent: symbol!("add_torrent"),
                poll_event: symbol!("poll_event"),
                prepare_stream: symbol!("prepare_stream"),
                stop_stream: symbol!("stop_stream"),
                reclaim_disk_cache: symbol!("reclaim_disk_cache"),
                get_stats: symbol!("get_stats"),
                get_stream_stats: symbol!("get_stream_stats"),
                _library: library,
            })))
        }
    }

    pub fn default_config(&self) -> NativeConfig {
        // SAFETY: an all-zero config is valid; the library then fills in its defaults.
        unsafe {
            let mut config: NativeConfig = std::mem::zeroed();
            (self.0.config_init)(&mut config, std::mem::size_of::<NativeConfig>() as i32);
            config
        }
    }

    fn check(&self, status: i32) -> anyhow::Result<()> {
        if status == STATUS_OK {
            return Ok(());
        }
        // SAFETY: status_message returns a static string or null.
        let message = unsafe {
            let pointer = (self.0.status_message)(status);
            (!pointer.is_null()).then(|| CStr::from_ptr(pointer).to_string_lossy().into_owned())
        };
        anyhow::bail!("{}", message.unwrap_or_else(|| format!("Nuvio Engine status {status}")))
    }
}

#[derive(Clone, Debug, Default)]
pub struct EngineEvent {
    pub type_: i32,
    pub request_id: i64,
    pub dropped_events: i64,
    pub torrent_id: Option<String>,
    pub message: Option<String>,
    /// Decoded like Kotlin's EngineEvent; Kotlin never reads it either.
    #[allow(dead_code)]
    pub file_index: Option<i32>,
    pub stream_id: Option<String>,
    pub stream_url: Option<String>,
}

fn decode(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    (end > 0).then(|| String::from_utf8_lossy(&bytes[..end]).into_owned())
}

type Pending = oneshot::Sender<Result<EngineEvent, String>>;

struct Native {
    handle: *mut c_void,
    pending: HashMap<i64, (i32, Pending)>,
}

// SAFETY: the handle is only used while the mutex around `Native` is held.
unsafe impl Send for Native {}

/// Kotlin `NuvioEngine`.
pub struct Engine {
    runtime: EngineRuntime,
    native: Mutex<Native>,
    closed: AtomicBool,
    stats: Mutex<NativeStats>,
}

impl Engine {
    /// `on_event` and `on_stats` run on the engine's event thread.
    pub fn create(
        runtime: &EngineRuntime,
        config: &NativeConfig,
        on_event: impl Fn(&Arc<Engine>, &EngineEvent) + Send + 'static,
        on_stats: impl Fn(&Arc<Engine>, &NativeStats) + Send + 'static,
    ) -> anyhow::Result<Arc<Self>> {
        let mut handle = std::ptr::null_mut();
        // SAFETY: `config` and its strings live for the call.
        runtime.check(unsafe { (runtime.0.create)(config, &mut handle) })?;
        // SAFETY: plain numbers only.
        let stats: NativeStats = unsafe { std::mem::zeroed() };
        let engine = Arc::new(Self {
            runtime: runtime.clone(),
            native: Mutex::new(Native { handle, pending: HashMap::new() }),
            closed: AtomicBool::new(false),
            stats: Mutex::new(stats),
        });
        let thread = engine.clone();
        std::thread::Builder::new()
            .name("nuvio-engine-events".to_string())
            .spawn(move || thread.event_loop(on_event, on_stats))?;
        Ok(engine)
    }

    fn event_loop(
        self: Arc<Self>,
        on_event: impl Fn(&Arc<Engine>, &EngineEvent),
        on_stats: impl Fn(&Arc<Engine>, &NativeStats),
    ) {
        let mut sampled: Option<Instant> = None;
        while !self.closed.load(Ordering::SeqCst) {
            if sampled.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
                sampled = Some(Instant::now());
                if let Some(stats) = self.sample_stats() {
                    on_stats(&self, &stats);
                }
            }
            match self.poll() {
                Some(event) => on_event(&self, &event),
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    /// Takes one event and completes the command waiting for it.
    fn poll(&self) -> Option<EngineEvent> {
        let library = &self.runtime.0;
        let mut native = self.native.lock();
        if native.handle.is_null() {
            return None;
        }
        // SAFETY: the event is initialised by the library before use.
        let (status, raw) = unsafe {
            let mut raw: NativeEvent = std::mem::zeroed();
            (library.event_init)(&mut raw, std::mem::size_of::<NativeEvent>() as i32);
            ((library.poll_event)(native.handle, &mut raw), raw)
        };
        if status == STATUS_NO_EVENT || status != STATUS_OK {
            return None;
        }
        let event = EngineEvent {
            type_: raw.type_,
            request_id: raw.request_id,
            dropped_events: raw.dropped_events,
            torrent_id: decode(&raw.torrent_id),
            message: decode(&raw.message),
            file_index: (raw.file_index >= 0).then_some(raw.file_index),
            stream_id: decode(&raw.stream_id),
            stream_url: decode(&raw.stream_url),
        };
        if event.dropped_events > 0 {
            for (_, (_, sender)) in native.pending.drain() {
                let _ = sender.send(Err("Nuvio Engine events were dropped".to_string()));
            }
        }
        let expected = native.pending.get(&event.request_id).map(|(type_, _)| *type_);
        if let Some(expected) = expected {
            if event.type_ == EVENT_TORRENT_ERROR || event.type_ == expected {
                if let Some((_, sender)) = native.pending.remove(&event.request_id) {
                    let _ = sender.send(if event.type_ == EVENT_TORRENT_ERROR {
                        Err(event.message.clone().unwrap_or_else(|| "torrent operation failed".to_string()))
                    } else {
                        Ok(event.clone())
                    });
                }
            }
        }
        Some(event)
    }

    fn sample_stats(&self) -> Option<NativeStats> {
        let library = &self.runtime.0;
        let native = self.native.lock();
        if native.handle.is_null() {
            return None;
        }
        // SAFETY: the struct is initialised by the library before it is filled.
        let stats = unsafe {
            let mut stats: NativeStats = std::mem::zeroed();
            (library.stats_init)(&mut stats, std::mem::size_of::<NativeStats>() as i32);
            if (library.get_stats)(native.handle, &mut stats) != STATUS_OK {
                return None;
            }
            stats
        };
        *self.stats.lock() = stats;
        Some(stats)
    }

    pub fn stats(&self) -> NativeStats {
        *self.stats.lock()
    }

    pub fn stream_stats(&self, stream_id: &str) -> anyhow::Result<NativeStreamStats> {
        let id = CString::new(stream_id)?;
        let library = &self.runtime.0;
        let native = self.native.lock();
        anyhow::ensure!(!native.handle.is_null(), "NuvioEngine is closed");
        // SAFETY: the struct is initialised by the library before it is filled.
        unsafe {
            let mut stats: NativeStreamStats = std::mem::zeroed();
            (library.stream_stats_init)(&mut stats, std::mem::size_of::<NativeStreamStats>() as i32);
            self.runtime.check((library.get_stream_stats)(native.handle, id.as_ptr(), &mut stats))?;
            Ok(stats)
        }
    }

    /// Submits a command and waits for its `expected` event.
    async fn command(&self, expected: i32, submit: impl FnOnce(&Library, *mut c_void, *mut i64) -> i32) -> anyhow::Result<EngineEvent> {
        let receiver = {
            // Held across submit and registration, so the event cannot be read in between.
            let mut native = self.native.lock();
            anyhow::ensure!(!native.handle.is_null(), "NuvioEngine is closed");
            let mut request_id = 0i64;
            self.runtime.check(submit(&self.runtime.0, native.handle, &mut request_id))?;
            let (sender, receiver) = oneshot::channel();
            native.pending.insert(request_id, (expected, sender));
            receiver
        };
        match receiver.await {
            Ok(result) => result.map_err(anyhow::Error::msg),
            Err(_) => anyhow::bail!("NuvioEngine is closed"),
        }
    }

    /// Returns the torrent id once its metadata is ready.
    pub async fn add_magnet(&self, magnet: &str) -> anyhow::Result<String> {
        let magnet = CString::new(magnet)?;
        let event = self
            .command(EVENT_TORRENT_METADATA_READY, |library, handle, id| {
                // SAFETY: the request and its string live for the call.
                unsafe {
                    let mut request: NativeTorrentRequest = std::mem::zeroed();
                    (library.torrent_request_init)(&mut request, std::mem::size_of::<NativeTorrentRequest>() as i32);
                    request.source_type = TORRENT_SOURCE_MAGNET;
                    request.magnet_uri = magnet.as_ptr();
                    (library.add_torrent)(handle, &request, id)
                }
            })
            .await?;
        event.torrent_id.ok_or_else(|| anyhow::anyhow!("Nuvio Engine returned no torrent id"))
    }

    /// Returns (stream id, stream url).
    pub async fn prepare_stream(&self, torrent_id: &str, file_index: Option<i32>, filename_hint: Option<&str>) -> anyhow::Result<(String, String)> {
        let torrent_id = CString::new(torrent_id)?;
        let filename_hint = filename_hint.map(CString::new).transpose()?;
        let event = self
            .command(EVENT_STREAM_PREPARED, |library, handle, id| {
                // SAFETY: the request and its strings live for the call.
                unsafe {
                    let mut request: NativeStreamRequest = std::mem::zeroed();
                    (library.stream_request_init)(&mut request, std::mem::size_of::<NativeStreamRequest>() as i32);
                    request.torrent_id = torrent_id.as_ptr();
                    if let Some(index) = file_index {
                        request.file_index = index;
                    }
                    if let Some(hint) = filename_hint.as_ref() {
                        request.filename_hint = hint.as_ptr();
                    }
                    (library.prepare_stream)(handle, &request, id)
                }
            })
            .await?;
        event.stream_id.zip(event.stream_url).ok_or_else(|| anyhow::anyhow!("Nuvio Engine returned no stream"))
    }

    pub async fn stop_stream(&self, stream_id: &str) -> anyhow::Result<()> {
        let stream_id = CString::new(stream_id)?;
        // SAFETY: the string lives for the call.
        self.command(EVENT_STREAM_STOPPED, |library, handle, id| unsafe {
            (library.stop_stream)(handle, stream_id.as_ptr(), id)
        })
        .await
        .map(|_| ())
    }

    pub async fn reclaim_disk_cache(&self, target_bytes: i64) -> anyhow::Result<()> {
        // SAFETY: plain values.
        self.command(EVENT_DISK_CACHE_RECLAIMED, |library, handle, id| unsafe {
            (library.reclaim_disk_cache)(handle, target_bytes, id)
        })
        .await
        .map(|_| ())
    }

    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let mut native = self.native.lock();
        if native.handle.is_null() {
            return;
        }
        for (_, (_, sender)) in native.pending.drain() {
            let _ = sender.send(Err("NuvioEngine is closed".to_string()));
        }
        // SAFETY: nothing else uses the handle: the lock is held and it is cleared here.
        unsafe { (self.runtime.0.destroy)(native.handle) };
        native.handle = std::ptr::null_mut();
    }
}
