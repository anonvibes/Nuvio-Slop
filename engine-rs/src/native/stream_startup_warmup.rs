//! StreamStartupWarmup.kt: warms a direct stream before mpv opens it.
//!
//! mpv opens a remote file with several requests in a row: header, index at the end of the file, then the
//! resume position. Debrid storage servers answer the first request for a part of a file slowly and repeat
//! requests quickly. While the player is being prepared, this follows the add-on link's redirects to the
//! final download address and fetches those parts in parallel; mpv then opens the final address. Only the
//! address mpv opens changes. Any failure, timeout or unsupported source leaves playback as before.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

use crate::core::Core;

const RESOLVE_BUDGET: Duration = Duration::from_millis(5_000);
const WARM_FETCH_TIMEOUT: Duration = Duration::from_millis(20_000);
const ENTRY_LIFETIME: Duration = Duration::from_millis(120_000);
const MAX_REDIRECTS: usize = 8;
const MB: i64 = 1 << 20;
const HEAD_BYTES: i64 = 4 * MB;
const TAIL_BYTES: i64 = 4 * MB;
const RESUME_BEFORE_BYTES: i64 = 2 * MB;
const RESUME_AFTER_BYTES: i64 = 6 * MB;

/// The final address once known: None = still resolving, Some(None) = nothing to use.
#[derive(Default)]
struct Resolution {
    value: Mutex<Option<Option<String>>>,
    ready: Condvar,
}

impl Resolution {
    fn complete(&self, value: Option<String>) {
        let mut slot = self.value.lock();
        if slot.is_none() {
            *slot = Some(value);
            self.ready.notify_all();
        }
    }

    fn wait_until(&self, deadline: Instant) -> Option<String> {
        let mut slot = self.value.lock();
        while slot.is_none() {
            if self.ready.wait_until(&mut slot, deadline).timed_out() {
                break;
            }
        }
        slot.clone().flatten()
    }
}

struct Entry {
    source_url: String,
    started: Instant,
    budget: Duration,
    resolution: Arc<Resolution>,
    task: tokio::task::AbortHandle,
    consumed: bool,
}

static CURRENT: Mutex<Option<Entry>> = Mutex::new(None);

/// Starts warming `source_url`, replacing any warm-up still running for an earlier playback. Call inside
/// the tokio runtime.
pub fn start(core: Arc<Core>, source_url: &str, has_request_headers: bool, resume_fraction: Option<f64>) {
    cancel();
    // Streams that need custom headers keep their existing path untouched.
    let Some(url) = eligible_url(source_url).filter(|_| !has_request_headers) else {
        crate::core::log::line("DesktopDiagnostics", "stream_warmup_skipped reason=ineligible");
        return;
    };
    let started = Instant::now();
    let resolution = Arc::new(Resolution::default());
    let target = resolution.clone();
    let budget = resolve_budget();
    let task = tokio::spawn(async move {
        let resolved = resolve(&core, url, started, budget).await;
        target.complete(resolved.as_ref().map(|(url, _)| url.to_string()));
        let Some((url, size)) = resolved else {
            crate::core::log::line("DesktopDiagnostics", "stream_warmup_unresolved");
            return;
        };
        warm(&core, url, size, resume_fraction).await;
    });
    *CURRENT.lock() = Some(Entry {
        source_url: source_url.to_string(),
        started,
        budget,
        resolution,
        task: task.abort_handle(),
        consumed: false,
    });
}

/// The address mpv should open for `source_url`: the warmed final one if ready in time. Blocks for at most
/// the rest of the resolve budget, so call it from a blocking thread only.
pub fn source_for_player(source_url: &str) -> String {
    let found = {
        let mut current = CURRENT.lock();
        match current.as_mut() {
            Some(entry) if entry.source_url == source_url && !entry.consumed => {
                // Single use: a later reload of the same source goes through the add-on as before.
                entry.consumed = true;
                Some((entry.started, entry.budget, entry.resolution.clone()))
            }
            _ => None,
        }
    };
    let Some((started, budget, resolution)) = found else { return source_url.to_string() };
    if started.elapsed() > ENTRY_LIFETIME {
        return source_url.to_string();
    }
    match resolution.wait_until(started + budget) {
        Some(resolved) if resolved != source_url => {
            crate::core::log::line("DesktopDiagnostics", "stream_warmup_used");
            resolved
        }
        _ => source_url.to_string(),
    }
}

pub fn cancel() {
    let Some(previous) = CURRENT.lock().take() else { return };
    previous.task.abort();
    previous.resolution.complete(None);
}

/// Tests serve from this computer and shorten the wait; the app never does either.
#[cfg(not(test))]
fn loopback_allowed() -> bool {
    false
}

#[cfg(not(test))]
fn resolve_budget() -> Duration {
    RESOLVE_BUDGET
}

#[cfg(test)]
fn loopback_allowed() -> bool {
    tests::ALLOW_LOOPBACK.with(std::cell::Cell::get)
}

#[cfg(test)]
fn resolve_budget() -> Duration {
    tests::BUDGET.with(std::cell::Cell::get).unwrap_or(RESOLVE_BUDGET)
}

fn eligible_url(value: &str) -> Option<url::Url> {
    let url = url::Url::parse(value).ok()?;
    let host = url.host_str()?.to_lowercase();
    let host = host.trim_matches(['[', ']']);
    let loopback = host == "localhost"
        || host.ends_with(".localhost")
        || host == "::1"
        || host.starts_with("127.")
        || host == "0.0.0.0";
    let web = matches!(url.scheme(), "http" | "https");
    (web && (!loopback || loopback_allowed()) && url.username().is_empty() && url.password().is_none()).then_some(url)
}

/// Follows redirects with a one-byte range request; returns the final address and the file size.
async fn resolve(core: &Core, start: url::Url, started: Instant, budget: Duration) -> Option<(url::Url, Option<i64>)> {
    let mut url = start;
    for _ in 0..=MAX_REDIRECTS {
        let remaining = budget.checked_sub(started.elapsed()).filter(|d| !d.is_zero())?;
        let response = core
            .http
            .raw()
            .get(url.as_str())
            .header("Range", "bytes=0-0")
            .timeout(remaining)
            .send()
            .await
            .ok()?;
        let status = response.status().as_u16();
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        match status {
            301 | 302 | 303 | 307 | 308 => {
                let next = url.join(&header("location")?).ok()?;
                if !matches!(next.scheme(), "http" | "https") || next.host_str().is_none() {
                    return None;
                }
                url = next;
            }
            200 | 206 => {
                let size = match header("content-range") {
                    Some(range) => range.rsplit_once('/').and_then(|(_, total)| total.trim().parse().ok()),
                    None if status == 200 => header("content-length").and_then(|v| v.parse().ok()),
                    None => None,
                };
                return Some((url, size));
            }
            _ => return None,
        }
    }
    None
}

async fn warm(core: &Core, url: url::Url, size: Option<i64>, resume_fraction: Option<f64>) {
    // From the start mpv reads the head itself straight away: parallel fetches would only compete with it.
    let Some(fraction) = resume_fraction.filter(|f| *f > 0.0 && *f < 1.0) else { return };
    let Some(size) = size else { return };
    let fetches = warm_ranges(size, fraction).into_iter().map(|(first, last)| {
        let request = core
            .http
            .raw()
            .get(url.as_str())
            .header("Range", format!("bytes={first}-{last}"))
            .timeout(WARM_FETCH_TIMEOUT);
        async move {
            let Ok(mut response) = request.send().await else { return };
            // Read at most the requested length even if the server ignores the range.
            let mut remaining = last - first + 1;
            while remaining > 0 {
                match response.chunk().await {
                    Ok(Some(chunk)) => remaining -= chunk.len() as i64,
                    _ => break,
                }
            }
        }
    });
    futures::future::join_all(fetches).await;
}

/// Start of the file, its end (where Matroska/MP4 indexes usually live) and the estimated resume area, as
/// inclusive (first, last) byte pairs.
pub fn warm_ranges(size_bytes: i64, resume_fraction: f64) -> Vec<(i64, i64)> {
    if size_bytes <= 0 {
        return Vec::new();
    }
    let last = size_bytes - 1;
    let mut ranges = vec![(0, (HEAD_BYTES - 1).min(last))];
    if size_bytes > HEAD_BYTES {
        ranges.push((HEAD_BYTES.max(size_bytes - TAIL_BYTES), last));
    }
    let offset = (size_bytes as f64 * resume_fraction) as i64;
    let from = (offset - RESUME_BEFORE_BYTES).clamp(0, last);
    let to = (offset + RESUME_AFTER_BYTES - 1).clamp(from, last);
    if !ranges.iter().any(|&(first, end)| from >= first && to <= end) {
        ranges.push((from, to));
    }
    ranges
}

#[cfg(test)]
#[path = "stream_startup_warmup_tests.rs"]
mod tests;
