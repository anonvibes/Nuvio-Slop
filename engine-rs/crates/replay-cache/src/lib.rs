//! Keeps the video the player has just downloaded, so that going back over it costs nothing.
//!
//! libmpv throws away its read-ahead when a subtitle track built into the file is switched, and asks the
//! server for the same stretch again: the picture stands still until it arrives. The player is handed an
//! address on this computer instead, and what was already downloaded is answered from memory. Like
//! Kodi's file cache, but nothing is read ahead of the player: the server is asked for bytes only when
//! the player wants them.
//!
//! Anything that is not a plain file with byte ranges (playlists, a server without ranges, a server that
//! cannot be reached from here) is sent back to the player with a redirect to the real address.

use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderName, Request, Response, StatusCode};
use axum::Router;
use bytes::Bytes;
use futures::stream::{BoxStream, StreamExt};
use parking_lot::Mutex;
use tokio::sync::oneshot;

/// Room for mpv's 150 MiB read-ahead plus the seconds behind the picture it re-reads, at 4K rates.
const CAPACITY: u64 = 384 * 1024 * 1024;
/// Separate stretches of the file kept at once: its start, the index at its end, and where it plays.
const MAX_STRETCHES: usize = 4;
const STALL_LIMIT: Duration = Duration::from_secs(30);
const RESUME_TRIES: u32 = 5;

type Upstream = BoxStream<'static, reqwest::Result<Bytes>>;

/// One contiguous stretch of the file, and the connection that can carry it further. The bytes and the
/// connection are locked apart: waiting for the server never holds up a read of what is already here.
struct Held {
    chunks: Mutex<VecDeque<(u64, Bytes)>>,
    upstream: tokio::sync::Mutex<Option<Upstream>>,
    start: AtomicU64,
    end: AtomicU64,
    used: AtomicU64,
}

#[derive(Clone)]
struct FileInfo {
    total: u64,
    content_type: Option<String>,
}

struct Shared {
    url: String,
    path: String,
    capacity: u64,
    client: reqwest::Client,
    info: Mutex<Option<FileInfo>>,
    held: Mutex<Vec<Arc<Held>>>,
    clock: AtomicU64,
    /// The player's own request headers, replayed when a broken download is resumed.
    headers: Mutex<HeaderMap>,
}

/// Serves one video to the player. Dropping it stops the server and frees the memory.
pub struct ReplayCache {
    local_url: String,
    stop: Option<oneshot::Sender<()>>,
}

impl Drop for ReplayCache {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

/// Only plain files from another computer: not playlists, local services or anything with demuxer options.
pub fn suits(url: &str, lavf_options: Option<&str>) -> bool {
    if lavf_options.is_some_and(|o| !o.trim().is_empty()) {
        return false;
    }
    let Ok(parsed) = url::Url::parse(url) else { return false };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    let loopback = host == "localhost"
        || host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    let youtube = ["youtube.com", "googlevideo.com", "youtu.be"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")));
    let path = parsed.path().to_ascii_lowercase();
    let playlist = [".m3u8", ".m3u", ".mpd", ".ism/manifest"].iter().any(|end| path.ends_with(end))
        || path.contains("nuvio-youtube-hls-");
    !loopback && !youtube && !playlist && !host.is_empty()
}

impl ReplayCache {
    /// None when the local server could not be started: the player then gets the real address.
    pub fn start(url: &str) -> Option<ReplayCache> {
        Self::with_capacity(url, CAPACITY)
    }

    /// The address to hand to the player.
    pub fn url(&self) -> &str {
        &self.local_url
    }

    fn with_capacity(url: &str, capacity: u64) -> Option<ReplayCache> {
        let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).ok()?;
        listener.set_nonblocking(true).ok()?;
        let port = listener.local_addr().ok()?.port();
        // The file name stays, for the player's title and format guess. The first part is a password.
        let name = url::Url::parse(url)
            .ok()
            .and_then(|u| u.path_segments().and_then(|mut s| s.next_back().map(str::to_string)))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "video".to_string());
        let path = format!("/{}/{name}", uuid::Uuid::new_v4().simple());
        let local_url = format!("http://127.0.0.1:{port}{path}");
        let shared = Arc::new(Shared {
            url: url.to_string(),
            path,
            capacity,
            client: reqwest::Client::builder().http1_only().connect_timeout(Duration::from_secs(15)).build().ok()?,
            info: Mutex::new(None),
            held: Mutex::new(Vec::new()),
            clock: AtomicU64::new(0),
            headers: Mutex::new(HeaderMap::new()),
        });
        let (stop, stopped) = oneshot::channel::<()>();
        // A runtime on its own thread: the player is created and disposed on plain threads, and dropping
        // a runtime inside another one panics.
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().ok()?;
        std::thread::Builder::new()
            .name("nuvio-replay-cache".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
                    let router = Router::new().fallback(serve).with_state(shared);
                    tokio::select! {
                        _ = async { axum::serve(listener, router).await } => {}
                        _ = stopped => {}
                    }
                });
                runtime.shutdown_background();
            })
            .ok()?;
        Some(ReplayCache { local_url, stop: Some(stop) })
    }
}

static LOGGER: OnceLock<fn(&str)> = OnceLock::new();

/// Where this package's log lines go. Until it is set they are dropped. No line carries an address.
pub fn set_logger(logger: fn(&str)) {
    let _ = LOGGER.set(logger);
}

fn note(message: &str) {
    if let Some(logger) = LOGGER.get() {
        logger(message);
    }
}

fn empty(status: StatusCode) -> Response<Body> {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = status;
    response
}

/// Steps aside: the player asks the real server itself and reports what goes wrong in its own words.
fn redirect(url: &str, why: &str) -> Response<Body> {
    note(&format!("stepping aside: {why}"));
    let mut response = empty(StatusCode::FOUND);
    match url.parse() {
        Ok(value) => {
            response.headers_mut().insert(header::LOCATION, value);
        }
        Err(_) => *response.status_mut() = StatusCode::BAD_GATEWAY,
    }
    response
}

/// `bytes=N-` or `bytes=N-M`. Other forms are not something the player sends.
fn parse_range(headers: &HeaderMap) -> Option<(u64, Option<u64>)> {
    let value = headers.get(header::RANGE)?.to_str().ok()?.trim().strip_prefix("bytes=")?;
    let (from, to) = value.split_once('-')?;
    let to = match to.trim() {
        "" => None,
        text => Some(text.parse().ok()?),
    };
    Some((from.trim().parse().ok()?, to))
}

fn forwarded(headers: &HeaderMap) -> HeaderMap {
    let skip: [HeaderName; 5] = [header::HOST, header::RANGE, header::CONNECTION, header::ACCEPT_ENCODING, header::CONTENT_LENGTH];
    let mut kept = HeaderMap::new();
    for (name, value) in headers {
        if !skip.contains(name) && name.as_str() != "icy-metadata" {
            kept.append(name.clone(), value.clone());
        }
    }
    kept
}

async fn request_from(shared: &Shared, from: u64) -> Option<reqwest::Response> {
    let headers = shared.headers.lock().clone();
    let request = shared
        .client
        .get(&shared.url)
        .headers(headers)
        .header(header::ACCEPT_ENCODING, "identity")
        .header(header::RANGE, format!("bytes={from}-"));
    // Only the wait for the reply is limited here, never the whole download.
    tokio::time::timeout(STALL_LIMIT, request.send()).await.ok()?.ok()
}

/// The total length, when the reply is the byte range that was asked for.
fn ranged_total(response: &reqwest::Response, from: u64) -> Option<u64> {
    if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return None;
    }
    let value = response.headers().get(header::CONTENT_RANGE)?.to_str().ok()?.strip_prefix("bytes ")?;
    let (range, total) = value.split_once('/')?;
    let (start, _) = range.split_once('-')?;
    if start.trim().parse::<u64>().ok()? != from {
        return None;
    }
    total.trim().parse().ok()
}

async fn serve(State(shared): State<Arc<Shared>>, request: Request<Body>) -> Response<Body> {
    if request.uri().path() != shared.path {
        return empty(StatusCode::NOT_FOUND);
    }
    let range = parse_range(request.headers());
    let (from, to) = range.unwrap_or((0, None));
    *shared.headers.lock() = forwarded(request.headers());

    let known = shared.info.lock().clone();
    let held = shared
        .held
        .lock()
        .iter()
        .filter(|h| h.start.load(Ordering::Acquire) <= from && from <= h.end.load(Ordering::Acquire))
        .max_by_key(|h| h.end.load(Ordering::Acquire))
        .cloned();

    let (info, held) = match (known, held) {
        (Some(info), Some(held)) => {
            note(&format!("from={from} held={}", held.end.load(Ordering::Acquire) - from));
            (info, held)
        }
        (known, _) => {
            if known.as_ref().is_some_and(|i| from >= i.total) {
                return empty(StatusCode::RANGE_NOT_SATISFIABLE);
            }
            let response = match request_from(&shared, from).await {
                Some(response) => response,
                None => return redirect(&shared.url, "the server could not be reached from here"),
            };
            let status = response.status();
            if status.is_client_error() || status.is_server_error() {
                note(&format!("from={from} server answered {}", status.as_u16()));
                return empty(StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY));
            }
            let content_type = response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(str::to_string);
            if content_type.as_deref().is_some_and(|t| {
                let t = t.to_ascii_lowercase();
                t.contains("mpegurl") || t.contains("dash+xml")
            }) {
                return redirect(&shared.url, "a playlist");
            }
            let Some(total) = ranged_total(&response, from) else {
                return redirect(&shared.url, "no byte ranges");
            };
            note(&format!("from={from} downloading total={total}"));
            let info = FileInfo { total, content_type };
            *shared.info.lock() = Some(info.clone());
            let held = Arc::new(Held {
                chunks: Mutex::new(VecDeque::new()),
                upstream: tokio::sync::Mutex::new(Some(response.bytes_stream().boxed())),
                start: AtomicU64::new(from),
                end: AtomicU64::new(from),
                used: AtomicU64::new(shared.clock.fetch_add(1, Ordering::AcqRel)),
            });
            let mut all = shared.held.lock();
            all.push(held.clone());
            while all.len() > MAX_STRETCHES {
                drop_smallest(&mut all, &held);
            }
            drop(all);
            (info, held)
        }
    };
    held.used.store(shared.clock.fetch_add(1, Ordering::AcqRel), Ordering::Release);

    let last = to.unwrap_or(u64::MAX).min(info.total.saturating_sub(1));
    if from > last {
        return empty(StatusCode::RANGE_NOT_SATISFIABLE);
    }
    let total = info.total;
    let state = (shared.clone(), held, from);
    let body = futures::stream::unfold(state, move |(shared, held, position)| async move {
        if position > last {
            return None;
        }
        match next_piece(&shared, &held, position, total).await {
            Ok(mut piece) => {
                piece.truncate((last - position + 1).min(piece.len() as u64) as usize);
                let next = position + piece.len() as u64;
                Some((Ok(piece), (shared, held, next)))
            }
            // Ends the reply short; the player reconnects and asks again.
            Err(why) => {
                note(&format!("reply cut short at {position}: {why}"));
                Some((Err(std::io::Error::other(why)), (shared, held, u64::MAX)))
            }
        }
    });

    let mut response = Response::new(Body::from_stream(body));
    let headers = response.headers_mut();
    headers.insert(header::ACCEPT_RANGES, header::HeaderValue::from_static("bytes"));
    headers.insert(header::CONTENT_LENGTH, header::HeaderValue::from(last - from + 1));
    if let Some(value) = info.content_type.and_then(|t| t.parse().ok()) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if range.is_some() {
        if let Ok(value) = format!("bytes {from}-{last}/{total}").parse() {
            headers.insert(header::CONTENT_RANGE, value);
        }
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    response
}

/// A new request beyond the limit pushes out the stretch with the least in it, never the playing one.
fn drop_smallest(all: &mut Vec<Arc<Held>>, keep: &Arc<Held>) {
    let smallest = all
        .iter()
        .enumerate()
        .filter(|(_, h)| !Arc::ptr_eq(h, keep))
        .min_by_key(|(_, h)| (h.len(), h.used.load(Ordering::Acquire)))
        .map(|(index, _)| index);
    if let Some(index) = smallest {
        all.remove(index);
    }
}

/// The piece at `position` if it is in memory. An error when it was there once and has been let go.
fn in_memory(held: &Held, position: u64) -> Result<Option<Bytes>, &'static str> {
    let chunks = held.chunks.lock();
    if position < held.start.load(Ordering::Acquire) {
        return Err("no longer held");
    }
    if position >= held.end.load(Ordering::Acquire) {
        return Ok(None);
    }
    let index = chunks.partition_point(|(at, _)| *at <= position).checked_sub(1).ok_or("no longer held")?;
    let (at, chunk) = &chunks[index];
    Ok(Some(chunk.slice((position - at) as usize..)))
}

/// The bytes at `position`: from memory, or else one more piece from the server.
async fn next_piece(shared: &Shared, held: &Arc<Held>, position: u64, total: u64) -> Result<Bytes, &'static str> {
    if let Some(piece) = in_memory(held, position)? {
        return Ok(piece);
    }
    let mut upstream = held.upstream.lock().await;
    let mut tries = 0;
    loop {
        // Another reply may have fetched it while this one waited its turn.
        if let Some(piece) = in_memory(held, position)? {
            return Ok(piece);
        }
        let end = held.end.load(Ordering::Acquire);
        if upstream.is_none() {
            if tries >= RESUME_TRIES {
                return Err("the server stopped sending");
            }
            if tries > 0 {
                tokio::time::sleep(Duration::from_millis(500 << (tries - 1))).await;
            }
            tries += 1;
            note(&format!("resuming download at {end}"));
            match request_from(shared, end).await {
                Some(response) if ranged_total(&response, end) == Some(total) => {
                    *upstream = Some(response.bytes_stream().boxed());
                }
                _ => continue,
            }
        }
        let Some(stream) = upstream.as_mut() else { continue };
        match tokio::time::timeout(STALL_LIMIT, stream.next()).await {
            Ok(Some(Ok(chunk))) if !chunk.is_empty() => {
                {
                    let mut chunks = held.chunks.lock();
                    held.end.store(end + chunk.len() as u64, Ordering::Release);
                    chunks.push_back((end, chunk.clone()));
                }
                trim(shared, held);
                // Handed over directly, so that it cannot be trimmed away before it is sent.
                if position == end {
                    return Ok(chunk);
                }
            }
            Ok(Some(Ok(_))) => {}
            // Dropped, stalled or ended early: ask again from where it stopped.
            _ => *upstream = None,
        }
    }
}

/// Lets go of exactly what is over the capacity, oldest bytes first: from the stretches used longest
/// ago, and only then from the one being filled.
fn trim(shared: &Shared, filling: &Arc<Held>) {
    let mut all = shared.held.lock();
    let mut over = all.iter().map(|h| h.len()).sum::<u64>().saturating_sub(shared.capacity);
    while over > 0 {
        let victim = all
            .iter()
            .filter(|h| !Arc::ptr_eq(h, filling) && h.len() > 0)
            .min_by_key(|h| h.used.load(Ordering::Acquire))
            .unwrap_or(filling)
            .clone();
        let freed = victim.let_go(over);
        if freed == 0 {
            break;
        }
        over = over.saturating_sub(freed);
        if victim.len() == 0 && !Arc::ptr_eq(&victim, filling) {
            all.retain(|h| !Arc::ptr_eq(h, &victim));
        }
    }
}

impl Held {
    fn len(&self) -> u64 {
        self.end.load(Ordering::Acquire) - self.start.load(Ordering::Acquire)
    }

    /// Drops whole pieces from the front until at least `bytes` are free. Says how much was freed.
    fn let_go(&self, bytes: u64) -> u64 {
        let mut chunks = self.chunks.lock();
        let mut freed = 0;
        while freed < bytes {
            let Some((_, chunk)) = chunks.pop_front() else { break };
            freed += chunk.len() as u64;
        }
        self.start.fetch_add(freed, Ordering::AcqRel);
        freed
    }
}

#[cfg(test)]
mod tests;
