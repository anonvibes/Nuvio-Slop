//! Port of the Kotlin StreamStartupWarmupTest.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

thread_local! {
    pub(super) static ALLOW_LOOPBACK: Cell<bool> = const { Cell::new(false) };
    pub(super) static BUDGET: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// There is one warm-up at a time in the whole process.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

const FILE_SIZE: i64 = 64 * MB;

#[derive(Default)]
struct Served {
    ranges: Mutex<Vec<String>>,
    body_bytes: AtomicU64,
    no_range_done: AtomicUsize,
}

async fn send_body(socket: &mut TcpStream, length: i64, sent_total: &AtomicU64) {
    let chunk = vec![0u8; 64 * 1024];
    let mut left = length;
    while left > 0 {
        let n = left.min(chunk.len() as i64) as usize;
        if socket.write_all(&chunk[..n]).await.is_err() {
            return;
        }
        sent_total.fetch_add(n as u64, Ordering::SeqCst);
        left -= n as i64;
    }
}

async fn answer(mut socket: TcpStream, base: String, served: Arc<Served>) {
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match socket.read(&mut buffer).await {
            Ok(n) if n > 0 => request.extend_from_slice(&buffer[..n]),
            _ => return,
        }
    }
    let request = String::from_utf8_lossy(&request).into_owned();
    let path = request.split_whitespace().nth(1).unwrap_or("").split('?').next().unwrap_or("").to_string();
    let range = request
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("range"))
        .map(|(_, value)| value.trim().to_string())
        .unwrap_or_default();
    let redirect = |status: &str, to: &str| {
        format!("HTTP/1.1 {status}\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    };
    match path.as_str() {
        "/addon/resolve" => {
            let _ = socket.write_all(redirect("302 Found", "/hop2").as_bytes()).await;
        }
        "/hop2" => {
            let to = format!("{base}/cdn/file.mkv?token=abc");
            let _ = socket.write_all(redirect("307 Temporary Redirect", &to).as_bytes()).await;
        }
        "/cdn/file.mkv" => {
            served.ranges.lock().push(range.clone());
            let Some((from, to)) = range.strip_prefix("bytes=").and_then(|r| r.split_once('-')) else { return };
            let (Ok(from), Ok(to)) = (from.parse::<i64>(), to.parse::<i64>()) else { return };
            let length = to - from + 1;
            let head = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{to}/{FILE_SIZE}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            if socket.write_all(head.as_bytes()).await.is_ok() {
                send_body(&mut socket, length, &served.body_bytes).await;
            }
        }
        "/slow" => tokio::time::sleep(Duration::from_secs(10)).await,
        "/norange" => {
            // Ignores Range and would send the whole (large) body.
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {FILE_SIZE}\r\nConnection: close\r\n\r\n");
            if socket.write_all(head.as_bytes()).await.is_ok() {
                send_body(&mut socket, FILE_SIZE, &served.body_bytes).await;
            }
            served.no_range_done.fetch_add(1, Ordering::SeqCst);
        }
        _ => {}
    }
}

async fn server() -> (String, Arc<Served>) {
    ALLOW_LOOPBACK.with(|c| c.set(true));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = Arc::new(Served::default());
    let (url, state) = (base.clone(), served.clone());
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(answer(socket, url.clone(), state.clone()));
        }
    });
    (base, served)
}

async fn player_source(source: &str) -> String {
    let source = source.to_string();
    tokio::task::spawn_blocking(move || source_for_player(&source)).await.unwrap()
}

async fn until(done: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("timed out");
}

#[tokio::test]
async fn follows_redirects_and_hands_the_player_the_final_url() {
    let _one = ONE_AT_A_TIME.lock();
    let (base, _served) = server().await;
    let source = format!("{base}/addon/resolve");
    start(Core::for_tests(None), &source, false, None);
    assert_eq!(player_source(&source).await, format!("{base}/cdn/file.mkv?token=abc"));
    cancel();
}

#[tokio::test]
async fn warms_start_end_and_resume_area_in_parallel() {
    let _one = ONE_AT_A_TIME.lock();
    let (base, served) = server().await;
    let source = format!("{base}/addon/resolve");
    start(Core::for_tests(None), &source, false, Some(0.5));
    player_source(&source).await;
    // The one-byte resolve request, then the three warm-up parts.
    until(|| served.ranges.lock().len() == 4).await;
    let half = FILE_SIZE / 2;
    let ranges = served.ranges.lock().clone();
    for expected in [
        format!("bytes=0-{}", 4 * MB - 1),
        format!("bytes={}-{}", FILE_SIZE - 4 * MB, FILE_SIZE - 1),
        format!("bytes={}-{}", half - 2 * MB, half + 6 * MB - 1),
    ] {
        assert!(ranges.contains(&expected), "warm ranges were {ranges:?}");
    }
    cancel();
}

#[tokio::test]
async fn plays_from_the_start_only_resolve_and_fetch_nothing() {
    let _one = ONE_AT_A_TIME.lock();
    let (base, served) = server().await;
    let source = format!("{base}/addon/resolve");
    start(Core::for_tests(None), &source, false, None);
    assert_eq!(player_source(&source).await, format!("{base}/cdn/file.mkv?token=abc"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*served.ranges.lock(), ["bytes=0-0"]);
    cancel();
}

#[tokio::test]
async fn the_warmed_url_is_used_only_once() {
    let _one = ONE_AT_A_TIME.lock();
    let (base, _served) = server().await;
    let source = format!("{base}/addon/resolve");
    start(Core::for_tests(None), &source, false, None);
    assert_eq!(player_source(&source).await, format!("{base}/cdn/file.mkv?token=abc"));
    assert_eq!(player_source(&source).await, source);
    cancel();
}

#[tokio::test]
async fn a_slow_resolve_falls_back_to_the_original_url_within_the_budget() {
    let _one = ONE_AT_A_TIME.lock();
    let (base, _served) = server().await;
    BUDGET.with(|c| c.set(Some(Duration::from_millis(300))));
    let source = format!("{base}/slow");
    start(Core::for_tests(None), &source, false, None);
    let started = Instant::now();
    assert_eq!(player_source(&source).await, source);
    assert!(started.elapsed() < Duration::from_secs(2), "player waited past the budget");
    cancel();
}

#[tokio::test]
async fn other_sources_and_header_streams_are_left_untouched() {
    let _one = ONE_AT_A_TIME.lock();
    let (base, _served) = server().await;
    let source = format!("{base}/addon/resolve");
    start(Core::for_tests(None), &source, true, None);
    assert_eq!(player_source(&source).await, source);
    start(Core::for_tests(None), &source, false, None);
    let other = format!("{base}/other");
    assert_eq!(player_source(&other).await, other);
    cancel();
}

#[tokio::test]
async fn loopback_and_non_http_sources_are_not_warmed_by_default() {
    let _one = ONE_AT_A_TIME.lock();
    let (base, served) = server().await;
    ALLOW_LOOPBACK.with(|c| c.set(false));
    let source = format!("{base}/addon/resolve");
    start(Core::for_tests(None), &source, false, None);
    assert_eq!(player_source(&source).await, source);
    let file = "file:///C:/video.mkv";
    start(Core::for_tests(None), file, false, None);
    assert_eq!(player_source(file).await, file);
    assert!(served.ranges.lock().is_empty());
}

#[tokio::test]
async fn a_server_ignoring_ranges_is_not_downloaded_in_full() {
    let _one = ONE_AT_A_TIME.lock();
    let (base, served) = server().await;
    let source = format!("{base}/norange");
    start(Core::for_tests(None), &source, false, Some(0.3));
    player_source(&source).await;
    // The resolve request and the three warm-up parts, all given up by the app.
    until(|| served.no_range_done.load(Ordering::SeqCst) == 4).await;
    // Head 4 MB + tail 4 MB + resume 8 MB, plus socket buffering; never the 64 MB file.
    let bytes = served.body_bytes.load(Ordering::SeqCst);
    assert!(bytes < 40 * MB as u64, "served {bytes} bytes");
    cancel();
}

#[tokio::test]
async fn cancel_stops_a_pending_warm_up() {
    let _one = ONE_AT_A_TIME.lock();
    let (base, _served) = server().await;
    let source = format!("{base}/slow");
    start(Core::for_tests(None), &source, false, None);
    cancel();
    assert_eq!(player_source(&source).await, source);
}

#[test]
fn warm_ranges_stay_inside_small_files_and_skip_covered_resume_areas() {
    assert_eq!(warm_ranges(MB, 0.5), [(0, MB - 1)]);
    assert_eq!(
        warm_ranges(10 * MB, 0.05),
        [(0, 4 * MB - 1), (6 * MB, 10 * MB - 1), (0, 6 * MB + MB / 2 - 1)]
    );
    assert_eq!(warm_ranges(10 * MB, 0.95).len(), 2);
    assert!(warm_ranges(0, 0.5).is_empty());
}

#[test]
fn loopback_local_and_credential_links_are_not_warmed() {
    for link in [
        "http://127.0.0.1:8080/addon/resolve",
        "http://localhost/a",
        "http://[::1]/a",
        "file:///C:/video.mkv",
        "https://user:pass@example.invalid/a",
    ] {
        assert!(eligible_url(link).is_none(), "{link}");
    }
    assert!(eligible_url("https://example.invalid/a").is_some());
}
