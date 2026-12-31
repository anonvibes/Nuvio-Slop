//! Seek-bar thumbnails: SeekPreviewThumbnailer.kt. Hover-only: the stream is opened by the first request,
//! only the latest requested position is decoded, the connection closes after 20 s idle and on dispose,
//! and it gives up after a few failures without a first frame. Seekr pictures (seekr.rs) come first where the
//! user has a Seekr key.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use parking_lot::{Condvar, Mutex};

/// The native answers of seekThumbnailerFrame.
pub const UNAVAILABLE: i64 = -1;
pub const RETRY_LATER: i64 = -2;
const NONE: i64 = -1;

/// A headless decoder for one stream. `frame` blocks (thumbnailer thread only); `close` may run on any thread.
pub trait FrameSource: Send + Sync {
    /// Writes a JPEG to `output`; returns the frame position (ms), `UNAVAILABLE` or `RETRY_LATER`.
    fn frame(&self, position_ms: i64, output: &Path, timeout_ms: i64) -> i64;
    fn close(&self);
    /// A controls-page script that shows the picture for `position_ms` itself, when the source has one.
    /// Asked before `frame`.
    fn page_script(&self, _position_ms: i64) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone)]
pub struct Thumbnail {
    pub bucket_ms: i64,
    /// Empty when `script` shows the picture.
    pub jpeg: Vec<u8>,
    pub script: Option<String>,
}

impl Thumbnail {
    pub fn data_url(&self) -> String {
        format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&self.jpeg))
    }

    /// The script the controls page expects for a thumbnail.
    pub fn controls_script(&self) -> String {
        if let Some(script) = &self.script {
            return script.clone();
        }
        format!(
            "window.seekPreviewFrame&&window.seekPreviewFrame({{bucketMs:{},src:\"{}\"}})",
            self.bucket_ms,
            self.data_url()
        )
    }
}

pub const UNAVAILABLE_SCRIPT: &str = "window.seekPreviewUnavailable&&window.seekPreviewUnavailable()";

/// Local files and remote streams may have thumbnails; a loopback HTTP URL (torrent/Usenet engine) may not.
pub fn seek_preview_source_allowed(url: &str) -> bool {
    if url.trim().is_empty() {
        return false;
    }
    let Ok(parsed) = url::Url::parse(url.trim()) else { return true };
    let scheme = parsed.scheme().to_lowercase();
    if scheme != "http" && scheme != "https" {
        return true;
    }
    let Some(host) = parsed.host_str() else { return false };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_lowercase();
    !(host == "localhost" || host == "::1" || host == "0:0:0:0:0:0:0:1" || host.starts_with("127."))
}

pub type OpenSource = Box<dyn Fn() -> Option<Arc<dyn FrameSource>> + Send + Sync>;

struct Shared {
    wanted: AtomicI64,
    disposed: AtomicBool,
    wake: Mutex<bool>,
    condvar: Condvar,
    source: Mutex<Option<Arc<dyn FrameSource>>>,
}

pub struct SeekPreviewThumbnailer {
    shared: Arc<Shared>,
}

impl SeekPreviewThumbnailer {
    pub fn new(
        open_source: OpenSource,
        on_thumbnail: Box<dyn Fn(Thumbnail) + Send + Sync>,
        on_unavailable: Box<dyn Fn() + Send + Sync>,
        max_initial_failures: u32,
    ) -> Self {
        Self::with_timing(open_source, on_thumbnail, on_unavailable, Duration::from_secs(20), 15_000, max_initial_failures)
    }

    pub fn with_timing(
        open_source: OpenSource,
        on_thumbnail: Box<dyn Fn(Thumbnail) + Send + Sync>,
        on_unavailable: Box<dyn Fn() + Send + Sync>,
        idle_release: Duration,
        frame_timeout_ms: i64,
        max_initial_failures: u32,
    ) -> Self {
        let shared = Arc::new(Shared {
            wanted: AtomicI64::new(NONE),
            disposed: AtomicBool::new(false),
            wake: Mutex::new(false),
            condvar: Condvar::new(),
            source: Mutex::new(None),
        });
        let worker = shared.clone();
        let _ = std::thread::Builder::new().name("nuvio-seek-thumbnails".into()).spawn(move || {
            let mut work_directory: Option<tempfile::TempDir> = None;
            let mut has_succeeded = false;
            let mut failures = 0u32;
            let mut release_at: Option<Instant> = None;
            loop {
                {
                    let mut woken = worker.wake.lock();
                    while !*woken && !worker.disposed.load(Ordering::Acquire) {
                        match release_at {
                            Some(deadline) => {
                                if worker.condvar.wait_until(&mut woken, deadline).timed_out() {
                                    break;
                                }
                            }
                            None => worker.condvar.wait(&mut woken),
                        }
                    }
                    *woken = false;
                }
                if worker.disposed.load(Ordering::Acquire) {
                    break;
                }
                if release_at.map(|d| Instant::now() >= d).unwrap_or(false) {
                    release_at = None;
                    close_source(&worker);
                }
                let position = worker.wanted.swap(NONE, Ordering::AcqRel);
                if position == NONE {
                    continue;
                }
                let active = {
                    let existing = worker.source.lock().clone();
                    match existing {
                        Some(active) => Some(active),
                        None => {
                            let opened = open_source();
                            if let Some(opened) = &opened {
                                *worker.source.lock() = Some(opened.clone());
                            }
                            opened
                        }
                    }
                };
                let Some(active) = active else {
                    crate::core::log::line("NativePlayer", &format!("seek thumbnails unavailable: could not open the stream"));
                    on_unavailable();
                    break;
                };
                if worker.disposed.load(Ordering::Acquire) {
                    break;
                }
                if work_directory.is_none() {
                    work_directory = tempfile::Builder::new().prefix("nuvio-seek-thumbs").tempdir().ok();
                }
                let Some(directory) = work_directory.as_ref() else { break };
                if let Some(script) = active.page_script(position) {
                    if worker.disposed.load(Ordering::Acquire) {
                        break;
                    }
                    has_succeeded = true;
                    release_at = Some(Instant::now() + idle_release);
                    on_thumbnail(Thumbnail { bucket_ms: position, jpeg: Vec::new(), script: Some(script) });
                    continue;
                }
                let output = directory.path().join("frame.jpg");
                let result = active.frame(position, &output, frame_timeout_ms);
                let jpeg = if result >= 0 { std::fs::read(&output).ok() } else { None };
                let _ = std::fs::remove_file(&output);
                if worker.disposed.load(Ordering::Acquire) {
                    break;
                }
                release_at = Some(Instant::now() + idle_release);
                match jpeg.filter(|bytes| !bytes.is_empty()) {
                    Some(jpeg) => {
                        has_succeeded = true;
                        on_thumbnail(Thumbnail { bucket_ms: position, jpeg, script: None });
                    }
                    None => {
                        if result != RETRY_LATER && !has_succeeded {
                            failures += 1;
                            if failures >= max_initial_failures {
                                crate::core::log::line("NativePlayer", &format!("seek thumbnails unavailable: no frame after {failures} attempts"));
                                close_source(&worker);
                                on_unavailable();
                                break;
                            }
                        }
                    }
                }
            }
            close_source(&worker);
        });
        Self { shared }
    }

    pub fn request(&self, position_ms: i64) {
        if self.shared.disposed.load(Ordering::Acquire) {
            return;
        }
        self.shared.wanted.store(position_ms.max(0), Ordering::Release);
        *self.shared.wake.lock() = true;
        self.shared.condvar.notify_one();
    }

    /// The pointer left the timeline: drop a position that has not started decoding.
    pub fn cancel_request(&self) {
        self.shared.wanted.store(NONE, Ordering::Release);
    }

    /// Never blocks: a grab in flight is closed on its own thread.
    pub fn dispose(&self) {
        if self.shared.disposed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.shared.wanted.store(NONE, Ordering::Release);
        if let Some(active) = self.shared.source.lock().take() {
            let _ = std::thread::Builder::new().name("nuvio-seek-thumbnails-close".into()).spawn(move || active.close());
        }
        *self.shared.wake.lock() = true;
        self.shared.condvar.notify_all();
    }
}

impl Drop for SeekPreviewThumbnailer {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn close_source(shared: &Shared) {
    if let Some(active) = shared.source.lock().take() {
        active.close();
    }
}

/// The bridge's second mpv (seek_thumbnailer.h).
#[cfg(windows)]
pub struct NativeFrameSource {
    library: Arc<super::ffi::Library>,
    handle: AtomicI64,
}

#[cfg(windows)]
impl NativeFrameSource {
    /// None when the bridge cannot open `url` for thumbnails.
    pub fn open(library: Arc<super::ffi::Library>, url: &str, header_lines: &[String]) -> Option<Self> {
        let url = super::ffi::c_string(url);
        let headers = super::ffi::CStringArray::new(header_lines);
        let handle = unsafe { (library.fns.seek_thumbnailer_create)(url.as_ptr(), headers.as_ptr(), headers.len()) };
        (handle != 0).then(|| Self { library, handle: AtomicI64::new(handle) })
    }
}

#[cfg(windows)]
impl FrameSource for NativeFrameSource {
    fn frame(&self, position_ms: i64, output: &Path, timeout_ms: i64) -> i64 {
        let current = self.handle.load(Ordering::Acquire);
        if current == 0 {
            return RETRY_LATER;
        }
        let path = super::ffi::c_string(&output.to_string_lossy());
        let result = unsafe { (self.library.fns.seek_thumbnailer_frame)(current, position_ms, path.as_ptr(), timeout_ms) };
        // Closed mid-grab: -1/-2 then say nothing about the stream.
        if self.handle.load(Ordering::Acquire) == 0 && result < 0 {
            RETRY_LATER
        } else {
            result
        }
    }

    fn close(&self) {
        let current = self.handle.swap(0, Ordering::AcqRel);
        if current != 0 {
            unsafe { (self.library.fns.seek_thumbnailer_destroy)(current) };
        }
    }
}

#[cfg(windows)]
impl Drop for NativeFrameSource {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_streams_get_no_thumbnails() {
        assert!(!seek_preview_source_allowed("http://127.0.0.1:8080/stream"));
        assert!(seek_preview_source_allowed("https://cdn.example/video.mkv"));
        assert!(seek_preview_source_allowed("C:/Videos/a.mkv"));
        assert!(!seek_preview_source_allowed(""));
    }
}
