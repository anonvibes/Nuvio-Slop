//! Port of LibmpvSpotReader.kt: decodes short spots of the stream's audio with a second libmpv.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use once_cell::sync::OnceCell;
use tokio::runtime::Handle;

use super::playlist_cost::{playlist_cost, PlaylistCost, PlaylistText};
use super::spot_audio_sync_engine::{AudioSyncSpotReader, AudioSyncSpotRequest, AudioSyncSpotResult, AudioSyncSpotSink};
use crate::core::Core;
use crate::native::ffi::c_string;

const SAMPLE_RATE: i64 = 16_000;
const BYTES_PER_SAMPLE: i64 = 4;
const CHUNK_SAMPLES: i64 = SAMPLE_RATE;
const READAHEAD_MS: i64 = 2_000;
const MAX_SEEK_MISS_MS: f64 = 30_000.0;
const MIN_SPEED_RATIO: f64 = 3.0;
const WAIT_SECONDS: f64 = 0.1;
const HTTP_TIMEOUT_MS: u64 = 15_000;
const MAX_PLAYLIST_BYTES: usize = 4_000_000;

const EVENT_SHUTDOWN: c_int = 1;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const EVENT_PLAYBACK_RESTART: c_int = 21;

type Handle_ = *mut c_void;

struct HeaderConfig {
    options: Vec<(&'static str, String)>,
    fields: Vec<String>,
}

/// Splits a stream's headers into mpv's own options and extra header lines, dropping malformed ones.
fn header_config<'a>(headers: impl Iterator<Item = (&'a str, &'a str)>) -> HeaderConfig {
    let (mut user_agent, mut referrer) = (None, None);
    let mut fields = Vec::new();
    for (name, value) in headers {
        let (name, value) = (name.trim(), value.trim());
        let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
        let control = |c: char| (c < ' ' && c != '\t') || c == '\u{7f}';
        if name.is_empty() || !name.chars().all(token) || value.is_empty() || value.chars().any(control) {
            continue;
        }
        if name.eq_ignore_ascii_case("User-Agent") {
            user_agent = Some(value.to_string());
        } else if name.eq_ignore_ascii_case("Referer") {
            referrer = Some(value.to_string());
        } else {
            fields.push(format!("{name}: {value}"));
        }
    }
    let options = [("user-agent", user_agent), ("referrer", referrer)]
        .into_iter()
        .filter_map(|(name, value)| value.map(|v| (name, v)))
        .collect();
    HeaderConfig { options, fields }
}

/// mpv's option setter cannot append to a list, and a comma-joined list mangles values: each header line is
/// appended verbatim by command before the file is loaded. Header values are never logged.
fn load_with_headers(fields: &[String], url: &str, run: impl Fn(&[&str]) -> c_int) -> bool {
    for field in fields {
        let status = run(&["change-list", "http-header-fields", "append", field]);
        if status < 0 {
            crate::core::log::line("NuvioAudioSync", &format!("libmpv header append failed: status={status}"));
            return false;
        }
    }
    let status = run(&["loadfile", url]);
    if status < 0 {
        crate::core::log::line("NuvioAudioSync", &format!("libmpv loadfile failed: status={status}"));
    }
    status >= 0
}

struct LibMpv {
    create: unsafe extern "C" fn() -> Handle_,
    initialize: unsafe extern "C" fn(Handle_) -> c_int,
    set_option_string: unsafe extern "C" fn(Handle_, *const c_char, *const c_char) -> c_int,
    command: unsafe extern "C" fn(Handle_, *const *const c_char) -> c_int,
    set_property_string: unsafe extern "C" fn(Handle_, *const c_char, *const c_char) -> c_int,
    /// The returned mpv_event starts with its int event_id.
    wait_event: unsafe extern "C" fn(Handle_, f64) -> *const c_int,
    get_property_string: unsafe extern "C" fn(Handle_, *const c_char) -> *mut c_char,
    free: unsafe extern "C" fn(*mut c_void),
    terminate_destroy: unsafe extern "C" fn(Handle_),
    _library: libloading::Library,
}

impl LibMpv {
    fn load(path: &Path) -> Result<Self, libloading::Error> {
        // SAFETY: the symbols are libmpv's public client API with these C signatures, and the
        // library stays loaded as long as the function pointers (it is kept in the struct).
        unsafe {
            let library = libloading::Library::new(path)?;
            Ok(Self {
                create: *library.get(b"mpv_create\0")?,
                initialize: *library.get(b"mpv_initialize\0")?,
                set_option_string: *library.get(b"mpv_set_option_string\0")?,
                command: *library.get(b"mpv_command\0")?,
                set_property_string: *library.get(b"mpv_set_property_string\0")?,
                wait_event: *library.get(b"mpv_wait_event\0")?,
                get_property_string: *library.get(b"mpv_get_property_string\0")?,
                free: *library.get(b"mpv_free\0")?,
                terminate_destroy: *library.get(b"mpv_terminate_destroy\0")?,
                _library: library,
            })
        }
    }
}

/// One mpv instance, destroyed on drop.
struct Player<'a> {
    mpv: &'a LibMpv,
    handle: Handle_,
}

impl Drop for Player<'_> {
    fn drop(&mut self) {
        // SAFETY: the handle came from mpv_create and is destroyed exactly once.
        unsafe { (self.mpv.terminate_destroy)(self.handle) }
    }
}

impl Player<'_> {
    fn set_option(&self, name: &str, value: &str) {
        let (name, value) = (c_string(name), c_string(value));
        // SAFETY: valid handle and NUL-terminated strings that outlive the call.
        unsafe { (self.mpv.set_option_string)(self.handle, name.as_ptr(), value.as_ptr()) };
    }

    fn set_property(&self, name: &str, value: &str) {
        let (name, value) = (c_string(name), c_string(value));
        // SAFETY: as above.
        unsafe { (self.mpv.set_property_string)(self.handle, name.as_ptr(), value.as_ptr()) };
    }

    fn property(&self, name: &str) -> Option<String> {
        let name = c_string(name);
        // SAFETY: valid handle; a non-null result is a NUL-terminated string freed with mpv_free.
        unsafe {
            let value = (self.mpv.get_property_string)(self.handle, name.as_ptr());
            if value.is_null() {
                return None;
            }
            let text = CStr::from_ptr(value).to_string_lossy().into_owned();
            (self.mpv.free)(value as *mut c_void);
            Some(text)
        }
    }

    fn wait_event(&self) -> c_int {
        // SAFETY: mpv_wait_event always returns a valid event pointer.
        unsafe { *(self.mpv.wait_event)(self.handle, WAIT_SECONDS) }
    }
}

struct Spot {
    decoded_ms: i64,
    failure: Option<String>,
    length_ms: i64,
}

impl Spot {
    fn failed(failure: Option<&str>) -> Self {
        Spot { decoded_ms: 0, failure: failure.map(str::to_string), length_ms: 0 }
    }
}

struct SpotLength {
    ms: i64,
    failure: Option<&'static str>,
}

pub struct LibmpvSpotReader {
    core: Arc<Core>,
    runtime: Handle,
    mpv: OnceCell<Option<LibMpv>>,
}

fn seconds(ms: i64) -> String {
    format!("{:.3}", ms as f64 / 1_000.0)
}

fn pcm_samples(pcm: &Path) -> i64 {
    std::fs::metadata(pcm).map(|m| m.len() as i64 / BYTES_PER_SAMPLE).unwrap_or(0)
}

impl LibmpvSpotReader {
    pub fn new(core: Arc<Core>, runtime: Handle) -> Self {
        Self { core, runtime, mpv: OnceCell::new() }
    }

    fn library(&self) -> Option<&LibMpv> {
        self.mpv
            .get_or_init(|| {
                let mut candidates: Vec<PathBuf> = Vec::new();
                if let Ok(bridge) = self.core.app().native.library() {
                    candidates.push(bridge.directory.join("libmpv-2.dll"));
                }
                candidates.push(PathBuf::from("libmpv-2.dll"));
                let loaded = candidates.iter().find_map(|path| LibMpv::load(path).ok());
                if loaded.is_none() {
                    crate::core::log::line("NuvioAudioSync", "libmpv is not available for audio sampling");
                }
                loaded
            })
            .as_ref()
    }

    fn read_spot(
        &self,
        mpv: &LibMpv,
        request: &AudioSyncSpotRequest,
        spot_start_ms: i64,
        pcm: &Path,
        sink: &dyn AudioSyncSpotSink,
        length_for: &mut dyn FnMut(&str, f64) -> SpotLength,
    ) -> Spot {
        // SAFETY: mpv_create has no preconditions.
        let handle = unsafe { (mpv.create)() };
        if handle.is_null() {
            return Spot::failed(Some("audio decoder unavailable"));
        }
        let player = Player { mpv, handle };
        let pcm_path = pcm.to_string_lossy();
        let readahead = (READAHEAD_MS / 1_000).to_string();
        let rate = SAMPLE_RATE.to_string();
        let start = seconds(spot_start_ms);
        let end = seconds(spot_start_ms + request.spot_ms);
        let options: [(&str, &str); 23] = [
            ("config", "no"),
            ("terminal", "no"),
            // "no" lets mpv quit before the load command reaches it.
            ("idle", "once"),
            // Loaded paused, so the length can be chosen before any audio is decoded.
            ("pause", "yes"),
            // Only the audio is wanted: the smallest variant of an adaptive stream.
            ("hls-bitrate", "min"),
            ("vid", "no"),
            ("sid", "no"),
            ("ytdl", "no"),
            ("load-scripts", "no"),
            ("audio-display", "no"),
            ("input-default-bindings", "no"),
            ("cache", "no"),
            ("demuxer-readahead-secs", &readahead),
            ("network-timeout", "20"),
            ("hr-seek", "yes"),
            ("ao", "pcm"),
            ("ao-pcm-file", &pcm_path),
            ("ao-pcm-waveheader", "no"),
            ("audio-format", "float"),
            ("audio-samplerate", &rate),
            ("audio-channels", "mono"),
            ("start", &start),
            ("end", &end),
        ];
        for (name, value) in options {
            player.set_option(name, value);
        }
        if let Some(language) = request.audio_language.as_deref().filter(|l| !l.trim().is_empty()) {
            player.set_option("alang", language);
        }
        let headers = header_config(request.headers.iter().map(|(n, v)| (n.as_str(), v.as_str())));
        for (name, value) in &headers.options {
            player.set_option(name, value);
        }
        // SAFETY: valid handle.
        if unsafe { (mpv.initialize)(handle) } < 0 {
            return Spot::failed(Some("audio decoder unavailable"));
        }
        let run = |args: &[&str]| {
            let owned: Vec<_> = args.iter().map(|a| c_string(a)).collect();
            let mut command: Vec<_> = owned.iter().map(|a| a.as_ptr()).collect();
            command.push(std::ptr::null());
            // SAFETY: a NULL-terminated array of NUL-terminated strings, alive for the call.
            unsafe { (mpv.command)(handle, command.as_ptr()) }
        };
        if !load_with_headers(&headers.fields, &request.url, run) {
            return Spot::failed(Some("audio decoder unavailable"));
        }
        let mut length_ms = request.spot_ms;
        let mut started = false;
        loop {
            if sink.is_cancelled() {
                return Spot::failed(None);
            }
            match player.wait_event() {
                EVENT_FILE_LOADED => {
                    if player.property("seekable").as_deref() == Some("no") {
                        return Spot::failed(Some("stream cannot seek"));
                    }
                    let size: i64 = player.property("file-size").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let duration_ms = player
                        .property("duration")
                        .and_then(|v| v.parse::<f64>().ok())
                        .map_or(0.0, |d| d * 1_000.0);
                    let length = length_for(
                        &player.property("file-format").unwrap_or_default(),
                        if size > 0 && duration_ms > 0.0 { size as f64 / duration_ms } else { 0.0 },
                    );
                    if length.ms <= 0 {
                        return Spot::failed(length.failure);
                    }
                    length_ms = length.ms;
                    player.set_property("end", &seconds(spot_start_ms + length_ms));
                    player.set_property("pause", "no");
                }
                EVENT_PLAYBACK_RESTART => {
                    if !started {
                        started = true;
                        let position_ms =
                            player.property("time-pos").and_then(|v| v.parse::<f64>().ok()).map(|p| p * 1_000.0);
                        if position_ms.is_some_and(|p| (p - spot_start_ms as f64).abs() > MAX_SEEK_MISS_MS) {
                            return Spot::failed(Some("stream cannot seek"));
                        }
                    }
                }
                EVENT_END_FILE | EVENT_SHUTDOWN => break,
                _ => {}
            }
            // mpv stops at the end set above; this only guards against it reading on.
            if started && pcm_samples(pcm) >= (length_ms + 2_000) * SAMPLE_RATE / 1_000 {
                break;
            }
        }
        let decoded_ms = pcm_samples(pcm) * 1_000 / SAMPLE_RATE;
        Spot { decoded_ms: decoded_ms.min(length_ms), failure: None, length_ms }
    }

    fn cost_of(&self, request: &AudioSyncSpotRequest, format: &str) -> PlaylistCost {
        playlist_cost(
            &request.url,
            format,
            &|url| self.fetch_playlist(url, request),
            &|url| self.fetch_size(url, request),
        )
    }

    fn get(&self, url: &str, request: &AudioSyncSpotRequest) -> Option<reqwest::RequestBuilder> {
        let lower = url.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            return None;
        }
        let mut builder =
            self.core.http.raw_following().get(url).timeout(Duration::from_millis(HTTP_TIMEOUT_MS * 2));
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        Some(builder)
    }

    fn fetch_playlist(&self, url: &str, request: &AudioSyncSpotRequest) -> Option<PlaylistText> {
        let builder = self.get(url, request)?;
        self.runtime.block_on(async move {
            let mut response = builder.send().await.ok()?;
            if !response.status().is_success() {
                return None;
            }
            let final_url = response.url().to_string();
            let mut body = Vec::new();
            while body.len() < MAX_PLAYLIST_BYTES {
                match response.chunk().await.ok()? {
                    Some(chunk) => body.extend_from_slice(&chunk),
                    None => break,
                }
            }
            body.truncate(MAX_PLAYLIST_BYTES);
            Some(PlaylistText { url: final_url, body: String::from_utf8_lossy(&body).into_owned() })
        })
    }

    fn fetch_size(&self, url: &str, request: &AudioSyncSpotRequest) -> Option<i64> {
        let builder = self.get(url, request)?.header("Range", "bytes=0-0");
        self.runtime.block_on(async move {
            let response = builder.send().await.ok()?;
            match response.status().as_u16() {
                206 => response
                    .headers()
                    .get("Content-Range")?
                    .to_str()
                    .ok()?
                    .rsplit('/')
                    .next()?
                    .parse()
                    .ok(),
                200 => response
                    .headers()
                    .get("Content-Length")?
                    .to_str()
                    .ok()?
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n > 0),
                _ => None,
            }
        })
    }
}

fn emit(pcm: &Path, spot_start_ms: i64, length_ms: i64, sink: &dyn AudioSyncSpotSink) -> std::io::Result<bool> {
    let decoded = pcm_samples(pcm);
    // On HLS the output opens with a scrap of audio from the start of the segment, before the spot.
    let excess = (decoded - length_ms * SAMPLE_RATE / 1_000).clamp(0, SAMPLE_RATE);
    let total = decoded - excess;
    if total <= 0 {
        return Ok(false);
    }
    let mut file = std::fs::File::open(pcm)?;
    let mut bytes = vec![0u8; (CHUNK_SAMPLES * BYTES_PER_SAMPLE) as usize];
    let mut offset = 0i64;
    file.seek(SeekFrom::Start((excess * BYTES_PER_SAMPLE) as u64))?;
    while offset < total {
        if sink.is_cancelled() {
            return Ok(false);
        }
        let count = CHUNK_SAMPLES.min(total - offset);
        let chunk = &mut bytes[..(count * BYTES_PER_SAMPLE) as usize];
        file.read_exact(chunk)?;
        let samples: Vec<f32> =
            chunk.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let time_us = spot_start_ms * 1_000 + offset * 1_000_000 / SAMPLE_RATE;
        sink.on_pcm(&samples, SAMPLE_RATE as i32, time_us);
        offset += count;
    }
    Ok(true)
}

impl AudioSyncSpotReader for LibmpvSpotReader {
    fn is_unmetered(&self) -> bool {
        true
    }

    /// Blocking: call from a blocking thread.
    fn read(&self, request: &AudioSyncSpotRequest, sink: &dyn AudioSyncSpotSink) -> AudioSyncSpotResult {
        let none = |failure: &str| AudioSyncSpotResult { sampled: 0, bytes: 0, failure: Some(failure.to_string()) };
        let Some(mpv) = self.library() else { return none("audio decoder unavailable") };
        let directory = self.core.storage.cache_dir().join("audiosync");
        let _ = std::fs::create_dir_all(&directory);
        let started_at = Instant::now();
        let mut bytes = 0i64;
        let mut sampled = 0usize;
        let mut failure: Option<String> = None;
        let mut bytes_per_ms = 0.0f64;
        let mut overhead_bytes = 0i64;
        let mut margin_ms = READAHEAD_MS;
        let hls: OnceCell<PlaylistCost> = OnceCell::new();
        let dash: OnceCell<PlaylistCost> = OnceCell::new();
        for (index, &spot_start_ms) in request.spots_ms.iter().enumerate() {
            if sink.is_cancelled() || bytes >= request.max_bytes {
                break;
            }
            let share = (request.target_bytes - bytes).max(0) / (request.spots_ms.len() - index) as i64;
            let elapsed_ms = started_at.elapsed().as_nanos() as f64 / 1_000_000.0;
            let fast = bytes_per_ms <= 0.0
                || elapsed_ms <= 0.0
                || bytes as f64 / elapsed_ms >= MIN_SPEED_RATIO * bytes_per_ms;
            let pcm = match tempfile::Builder::new().prefix("spot").suffix(".pcm").tempfile_in(&directory) {
                Ok(file) => file.into_temp_path(),
                Err(error) => {
                    failure = Some(error.to_string());
                    break;
                }
            };
            let mut too_large = false;
            let mut length_for = |format: &str, file_bytes_per_ms: f64| -> SpotLength {
                let cost = match format {
                    "hls" => Some(hls.get_or_init(|| self.cost_of(request, "hls"))),
                    "dash" => Some(dash.get_or_init(|| self.cost_of(request, "dash"))),
                    _ => None,
                };
                if let Some(&PlaylistCost::Unusable(reason)) = cost {
                    return SpotLength { ms: 0, failure: Some(reason) };
                }
                let known = match cost {
                    Some(&PlaylistCost::Known { bytes_per_ms, overhead_bytes, margin_ms }) => {
                        Some((bytes_per_ms, overhead_bytes, margin_ms))
                    }
                    _ => None,
                };
                bytes_per_ms = known.map_or(file_bytes_per_ms, |k| k.0);
                overhead_bytes = known.map_or(0, |k| k.1);
                margin_ms = known.map_or(READAHEAD_MS, |k| k.2);
                let rate = bytes_per_ms;
                if rate <= 0.0 {
                    return SpotLength { ms: request.spot_ms, failure: None };
                }
                let remaining = request.max_bytes - bytes;
                let budget_ms = ((share.min(remaining) - overhead_bytes) as f64 / rate) as i64 - margin_ms;
                // A playlist is fetched in whole segments, so even its shortest spot must fit the limit.
                let shortest_fits = known.is_none()
                    || (request.min_spot_ms + margin_ms) as f64 * rate + overhead_bytes as f64 <= remaining as f64;
                let length = if budget_ms >= request.spot_ms {
                    request.spot_ms
                } else if budget_ms >= request.min_spot_ms {
                    budget_ms
                } else if fast && shortest_fits {
                    request.min_spot_ms
                } else {
                    0
                };
                too_large = length == 0;
                SpotLength { ms: length, failure: None }
            };
            let spot = self.read_spot(mpv, request, spot_start_ms, &pcm, sink, &mut length_for);
            if too_large && sampled == 0 {
                failure = Some("this stream needs too much data to sample".to_string());
            }
            if spot.failure.is_some() {
                failure = spot.failure;
                break;
            }
            if spot.decoded_ms <= 0 {
                continue;
            }
            if bytes_per_ms > 0.0 {
                bytes += ((spot.decoded_ms + margin_ms) as f64 * bytes_per_ms) as i64 + overhead_bytes;
            }
            match emit(&pcm, spot_start_ms, spot.length_ms, sink) {
                Ok(true) => {
                    sampled += 1;
                    sink.on_spot_end();
                }
                Ok(false) => {}
                Err(error) => {
                    failure = Some(error.to_string());
                    break;
                }
            }
        }
        AudioSyncSpotResult { sampled, bytes, failure }
    }
}

#[cfg(test)]
mod header_tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn dedicated_options_and_custom_fields_are_separated_verbatim() {
        let config = header_config(
            [
                ("user-agent", "Nuvio/1.0"),
                ("REFERER", "https://ref.example.invalid/watch"),
                ("Authorization", "Bearer token-123"),
                ("Cookie", r"a=1, b=2; c=d\e"),
            ]
            .into_iter(),
        );
        let options: Vec<_> = config.options.iter().map(|(n, v)| (*n, v.as_str())).collect();
        assert_eq!(options, [("user-agent", "Nuvio/1.0"), ("referrer", "https://ref.example.invalid/watch")]);
        assert_eq!(config.fields, ["Authorization: Bearer token-123", r"Cookie: a=1, b=2; c=d\e"]);
    }

    #[test]
    fn invalid_or_injected_headers_are_skipped() {
        let config = header_config(
            [
                ("  User-Agent  ", "  First  "),
                ("user-agent", "Second"),
                ("", "no name"),
                ("X-Empty", "   "),
                ("Bad:Name", "v"),
                ("Bad Name", "v"),
                ("X-Café", "v"),
                ("X-CrLf", "good\r\nX-Injected: evil"),
                ("X-Del", "a\u{7f}b"),
                ("X-Plex_Token.1", "  ok\tval  "),
                ("X-Utf8", "café"),
            ]
            .into_iter(),
        );
        assert_eq!(config.options, [("user-agent", "Second".to_string())]);
        assert_eq!(config.fields, ["X-Plex_Token.1: ok\tval", "X-Utf8: café"]);
    }

    #[test]
    fn headers_are_appended_before_loading_and_a_failure_stops_the_load() {
        let fields = ["A: 1".to_string(), "B: 2".to_string()];
        let commands = RefCell::new(Vec::new());
        let record = |status: c_int| {
            let commands = &commands;
            move |args: &[&str]| {
                commands.borrow_mut().push(args.join("|"));
                status
            }
        };
        assert!(load_with_headers(&fields, "u", record(0)));
        assert_eq!(
            commands.take(),
            ["change-list|http-header-fields|append|A: 1", "change-list|http-header-fields|append|B: 2", "loadfile|u"]
        );
        assert!(!load_with_headers(&fields, "u", record(-1)));
        assert_eq!(commands.take(), ["change-list|http-header-fields|append|A: 1"]);
        assert!(!load_with_headers(&[], "u", record(-1)));
    }
}
