//! DownloadsPlatformDownloader(.desktop).kt, DownloadsClock, DownloadsLiveStatusPlatform (a no-op on desktop).

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS};
use regex::Regex;
use tokio::sync::watch;
use tokio::task::AbortHandle;

use super::downloads_models::{DownloadItem, DownloadStatus};

const MAX_TRANSIENT_RETRIES: u32 = 10;
const STALL_TIMEOUT: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY_MS: u64 = 30_000;

/// What a running transfer reports back. Kotlin passes four lambdas.
pub trait DownloadCallbacks: Send + Sync {
    fn on_progress(&self, downloaded_bytes: i64, total_bytes: Option<i64>);
    fn on_success(&self, local_file_uri: String, total_bytes: Option<i64>);
    fn on_failure(&self, message: String);
}

/// Kotlin `DownloadsTaskHandle`.
pub struct DownloadsTaskHandle {
    cancelled: Arc<AtomicBool>,
    abort: AbortHandle,
}

impl DownloadsTaskHandle {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.abort.abort();
    }
}

/// Running transfers by destination file name. The receiver closes when the transfer has let go of the file.
type Workers = Mutex<HashMap<PathBuf, (u64, watch::Receiver<()>)>>;
static RUNNING: Lazy<Workers> = Lazy::new(Default::default);
static NEXT_WORKER: AtomicU64 = AtomicU64::new(0);

async fn finished(mut done: watch::Receiver<()>) {
    while done.changed().await.is_ok() {}
}

pub fn restore_item(item: &DownloadItem) -> DownloadItem {
    let mut item = item.clone();
    if item.status == DownloadStatus::Downloading {
        item.status = DownloadStatus::Paused;
        item.error_message = None;
    }
    item
}

/// Kotlin `DownloadsPlatformDownloader.start`. Must run inside the tokio runtime.
pub fn start(
    downloads_dir: PathBuf,
    source_url: String,
    source_headers: BTreeMap<String, String>,
    file_name: String,
    callbacks: Arc<dyn DownloadCallbacks>,
) -> DownloadsTaskHandle {
    let destination = downloads_dir.join(&file_name);
    let temp = downloads_dir.join(format!("{file_name}.part"));
    let cancelled = Arc::new(AtomicBool::new(false));
    let (done_tx, done_rx) = watch::channel(());
    let id = NEXT_WORKER.fetch_add(1, Ordering::SeqCst) + 1;
    // A paused transfer of the same file must let go of it before this one appends to it.
    let previous = RUNNING.lock().insert(destination.clone(), (id, done_rx)).map(|(_, rx)| rx);

    let flag = cancelled.clone();
    let task = tokio::spawn(async move {
        let _done = done_tx;
        let _entry = WorkerEntry { key: destination.clone(), id };
        if let Some(previous) = previous {
            finished(previous).await;
        }
        let live = || !flag.load(Ordering::SeqCst);
        let mut failed_without_progress = 0;
        loop {
            let before = file_len(&temp);
            let outcome = transfer(&source_url, &source_headers, &temp, &|bytes, total| {
                if live() {
                    callbacks.on_progress(bytes, total);
                }
            })
            .await;
            if !live() {
                return;
            }
            match outcome {
                Ok(total) => {
                    let _ = std::fs::remove_file(&destination);
                    if std::fs::rename(&temp, &destination).is_err() {
                        if let Err(error) = std::fs::copy(&temp, &destination) {
                            callbacks.on_failure(error.to_string());
                            return;
                        }
                        let _ = std::fs::remove_file(&temp);
                    }
                    let final_size = file_len(&destination);
                    callbacks.on_success(to_file_uri(&destination), total.or(Some(final_size)));
                    return;
                }
                Err(TransferError::Retry(message)) => {
                    if file_len(&temp) > before {
                        failed_without_progress = 0;
                    }
                    failed_without_progress += 1;
                    if failed_without_progress > MAX_TRANSIENT_RETRIES {
                        callbacks.on_failure(message);
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(retry_delay_ms(failed_without_progress))).await;
                }
                Err(TransferError::Fatal(message)) => {
                    callbacks.on_failure(message);
                    return;
                }
            }
        }
    });
    DownloadsTaskHandle { cancelled, abort: task.abort_handle() }
}

struct WorkerEntry {
    key: PathBuf,
    id: u64,
}

impl Drop for WorkerEntry {
    fn drop(&mut self) {
        let mut running = RUNNING.lock();
        if running.get(&self.key).is_some_and(|(id, _)| *id == self.id) {
            running.remove(&self.key);
        }
    }
}

/// 2s, 4s, 8s, 16s, then capped at 30s.
fn retry_delay_ms(failed_attempts: u32) -> u64 {
    (1_000u64 << failed_attempts.clamp(1, 5)).min(MAX_RETRY_DELAY_MS)
}

fn file_len(path: &Path) -> i64 {
    std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0)
}

/// Kotlin IOException (retried) against everything else.
enum TransferError {
    Retry(String),
    Fatal(String),
}

fn lost() -> TransferError {
    TransferError::Retry("Connection lost".to_string())
}

fn disk(error: std::io::Error) -> TransferError {
    TransferError::Retry(error.to_string())
}

fn client() -> Result<reqwest::Client, TransferError> {
    static CLIENT: Lazy<Option<reqwest::Client>> = Lazy::new(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(60))
            .user_agent("Java-http-client/21")
            .referer(false)
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .build()
            .ok()
    });
    CLIENT.clone().ok_or_else(|| TransferError::Fatal("Download failed".to_string()))
}

async fn send(url: &str, headers: &BTreeMap<String, String>, range_start: Option<i64>) -> Result<reqwest::Response, TransferError> {
    let mut request = client()?.get(encode_illegal_url_characters(url));
    for (key, value) in headers {
        if !key.trim().is_empty() && !value.trim().is_empty() {
            request = request.header(key, value);
        }
    }
    if let Some(start) = range_start.filter(|s| *s > 0) {
        request = request.header("Range", format!("bytes={start}-"));
    }
    match tokio::time::timeout(REQUEST_TIMEOUT, request.send()).await {
        Err(_) => Err(TransferError::Retry("request timed out".to_string())),
        Ok(Err(error)) if error.is_builder() => Err(TransferError::Fatal("Download failed".to_string())),
        // The URL can carry a key, so it is never part of the message.
        Ok(Err(error)) => Err(TransferError::Retry(error.without_url().to_string())),
        Ok(Ok(response)) => Ok(response),
    }
}

struct ContentRange {
    start: i64,
    end: i64,
    total: Option<i64>,
}

fn header<'a>(response: &'a reqwest::Response, name: &str) -> Option<&'a str> {
    response.headers().get(name).and_then(|v| v.to_str().ok())
}

fn content_range(value: Option<&str>) -> Option<ContentRange> {
    static PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^bytes ([0-9]+)-([0-9]+)/([0-9]+|\*)$").expect("fixed pattern"));
    let captures = PATTERN.captures(value?.trim())?;
    let start: i64 = captures[1].parse().ok()?;
    let end: i64 = captures[2].parse().ok()?;
    let total = if &captures[3] == "*" { None } else { Some(captures[3].parse::<i64>().ok()?) };
    if end < start || total.is_some_and(|t| end >= t) {
        return None;
    }
    Some(ContentRange { start, end, total })
}

fn content_range_total(value: Option<&str>) -> Option<i64> {
    let (_, total) = value?.trim().rsplit_once('/')?;
    total.trim().parse::<i64>().ok().filter(|t| *t > 0)
}

fn resolve_total_bytes(starting: i64, partial: bool, range: Option<&str>, content_length: Option<i64>) -> Option<i64> {
    if let Some(total) = content_range_total(range) {
        return Some(total);
    }
    let length = content_length.filter(|l| *l > 0)?;
    Some(if partial && starting > 0 { starting + length } else { length })
}

/// Downloads into `temp`, resuming from its current length when possible. Returns the total size if known.
async fn transfer(
    url: &str,
    headers: &BTreeMap<String, String>,
    temp: &Path,
    on_progress: &(dyn Fn(i64, Option<i64>) + Send + Sync),
) -> Result<Option<i64>, TransferError> {
    if let Some(parent) = temp.parent() {
        std::fs::create_dir_all(parent).map_err(disk)?;
    }
    let mut resume_from = file_len(temp);
    let mut response = send(url, headers, Some(resume_from)).await?;
    let status = response.status().as_u16();
    if resume_from > 0
        && (status == 416
            || (status == 206 && content_range(header(&response, "Content-Range")).map(|r| r.start) != Some(resume_from)))
    {
        resume_from = 0;
        response = send(url, headers, None).await?;
    }

    let status = response.status().as_u16();
    let fresh_range_end = if status == 206 && resume_from == 0 {
        match content_range(header(&response, "Content-Range")) {
            Some(range) if range.start == 0 && range.total.is_some() => Some(range.end + 1),
            _ => return Err(TransferError::Fatal("Download server returned an unusable byte range for a full request".into())),
        }
    } else {
        None
    };
    if !(200..300).contains(&status) {
        let message = format!("Download failed with HTTP {status}");
        return Err(if status == 408 || status == 429 || (500..600).contains(&status) {
            TransferError::Retry(message)
        } else {
            TransferError::Fatal(message)
        });
    }

    let partial = status == 206 && resume_from > 0;
    let starting = if partial { resume_from } else { 0 };
    if !partial {
        let _ = std::fs::remove_file(temp);
    }
    let total = resolve_total_bytes(
        starting,
        partial,
        header(&response, "Content-Range"),
        header(&response, "Content-Length").and_then(|l| l.parse().ok()),
    );

    let mut output = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(partial)
        .truncate(!partial)
        .open(temp)
        .map_err(disk)?;
    let downloaded = copy_download(response.bytes_stream(), &mut output, starting, total, on_progress, fresh_range_end).await?;

    // A server that ends the stream early would otherwise leave a truncated file marked as completed.
    if let Some(total) = total.filter(|t| downloaded < *t) {
        return Err(TransferError::Retry(format!("Connection closed after {downloaded} of {total} bytes")));
    }
    Ok(total)
}

/// Kotlin `copyDesktopDownload`: progress once a second, and a silent connection ends after the stall timeout.
async fn copy_download<S, B, E>(
    mut input: S,
    output: &mut std::fs::File,
    starting: i64,
    total: Option<i64>,
    on_progress: &(dyn Fn(i64, Option<i64>) + Send + Sync),
    end_exclusive: Option<i64>,
) -> Result<i64, TransferError>
where
    S: futures::Stream<Item = Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
{
    let mut transferred = starting;
    let mut reported = starting;
    let mut last_report = Instant::now();
    on_progress(transferred, total);
    loop {
        let chunk = match tokio::time::timeout(STALL_TIMEOUT, input.next()).await {
            Err(_) | Ok(Some(Err(_))) => return Err(lost()),
            Ok(None) => break,
            Ok(Some(Ok(chunk))) => chunk,
        };
        let bytes = chunk.as_ref();
        if end_exclusive.is_some_and(|end| bytes.len() as i64 > end - transferred) {
            return Err(TransferError::Retry("Download server returned more bytes than its Content-Range".into()));
        }
        output.write_all(bytes).map_err(disk)?;
        transferred += bytes.len() as i64;
        if last_report.elapsed() >= PROGRESS_INTERVAL {
            on_progress(transferred, total);
            reported = transferred;
            last_report = Instant::now();
        }
    }
    if transferred != reported {
        on_progress(transferred, total);
    }
    Ok(transferred)
}

/// ExternalPlayerPlatform.desktop.kt `encodeIllegalUrlCharacters`.
pub(crate) fn encode_illegal_url_characters(url: &str) -> String {
    let Some(scheme) = url.find("://") else { return url.to_string() };
    let Some(path) = url[scheme + 3..].find(['/', '?', '#']).map(|p| p + scheme + 3) else { return url.to_string() };
    let mut out = url[..path].to_string();
    for c in url[path..].chars() {
        if matches!(c, ' ' | '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}') {
            out.push_str(&format!("%{:02X}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

// ---- files ----

const FILE_URI: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'#')
    .add(b'?')
    .add(b'[')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// Java `File.toURI().toString()`: `file:/C:/...` (non-ASCII is percent-encoded here, which reads back the same).
pub fn to_file_uri(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('\\', "/");
    if !text.starts_with('/') {
        text.insert(0, '/');
    }
    if path.is_dir() && !text.ends_with('/') {
        text.push('/');
    }
    format!("file:{}", utf8_percent_encode(&text, FILE_URI))
}

/// Kotlin `String.toLocalFileOrNull()`.
pub fn to_local_file(value: &str) -> Option<PathBuf> {
    let Some(rest) = value.strip_prefix("file:") else { return Some(PathBuf::from(value)) };
    let rest = rest.strip_prefix("//").filter(|r| r.starts_with('/')).unwrap_or(rest);
    if !rest.starts_with('/') || rest.starts_with("//") {
        return None;
    }
    let decoded = percent_decode_str(rest).decode_utf8().ok()?.into_owned();
    let bytes = decoded.as_bytes();
    if cfg!(windows) && bytes.len() >= 3 && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return Some(PathBuf::from(&decoded[1..]));
    }
    Some(PathBuf::from(decoded))
}

pub fn remove_file(local_file_uri: Option<&str>) -> bool {
    local_file_uri
        .filter(|u| !u.trim().is_empty())
        .and_then(to_local_file)
        .is_some_and(|f| std::fs::remove_file(f).is_ok())
}

pub fn remove_partial_file(downloads_dir: &Path, file_name: &str) -> bool {
    let temp = downloads_dir.join(format!("{file_name}.part"));
    // Windows will not delete a file that is still open, so wait for a cancelled download to let go of it.
    let worker = RUNNING.lock().get(&downloads_dir.join(file_name)).map(|(_, rx)| rx.clone());
    if let (Some(done), Ok(runtime)) = (worker, tokio::runtime::Handle::try_current()) {
        runtime.spawn(async move {
            finished(done).await;
            let _ = std::fs::remove_file(temp);
        });
        return true;
    }
    !temp.exists() || std::fs::remove_file(temp).is_ok()
}

pub fn resolve_local_file_uri(downloads_dir: &Path, local_file_uri: Option<&str>, file_name: &str) -> Option<String> {
    if let Some(file) = local_file_uri.and_then(to_local_file).filter(|f| f.exists()) {
        return Some(to_file_uri(&file));
    }
    let name = Some(file_name.trim().to_string()).filter(|n| !n.is_empty()).or_else(|| {
        local_file_uri.and_then(to_local_file).and_then(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()))
    })?;
    Some(downloads_dir.join(name)).filter(|f| f.exists()).map(|f| to_file_uri(&f))
}

pub fn open_downloads_directory(downloads_dir: &Path) -> bool {
    if std::fs::create_dir_all(downloads_dir).is_err() {
        return false;
    }
    let command = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(command).arg(downloads_dir).spawn().is_ok()
}
