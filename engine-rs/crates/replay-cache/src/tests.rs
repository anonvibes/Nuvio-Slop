use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::*;

const SIZE: usize = 600_000;

fn file() -> Vec<u8> {
    (0..SIZE).map(|i| (i % 251) as u8).collect()
}

/// A server that records the offsets asked of it. `/drop` breaks off its first reply half way.
async fn server() -> (String, Arc<Mutex<Vec<u64>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let drops = Arc::new(AtomicUsize::new(0));
    let handler = move |request: Request<Body>| {
        let (log, drops) = (log.clone(), drops.clone());
        async move {
            let path = request.uri().path().to_string();
            if path == "/forbidden" {
                return empty(StatusCode::FORBIDDEN);
            }
            if path == "/whole" {
                return Response::new(Body::from(file()));
            }
            let (from, _) = parse_range(request.headers()).unwrap_or((0, None));
            log.lock().push(from);
            let mut body = file()[from as usize..].to_vec();
            let length = body.len();
            if path == "/drop" && drops.fetch_add(1, Ordering::SeqCst) == 0 {
                body.truncate(length / 2);
            }
            let stream = futures::stream::iter(body.chunks(7_000).map(|c| Ok::<_, std::io::Error>(Bytes::copy_from_slice(c))).collect::<Vec<_>>());
            Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {from}-{}/{SIZE}", SIZE - 1))
                .body(Body::from_stream(stream))
                .unwrap()
        }
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, Router::new().fallback(handler)).await });
    (format!("http://{address}"), asked)
}

async fn get(url: &str, from: u64, length: usize) -> Vec<u8> {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let response = client.get(url).header(header::RANGE, format!("bytes={from}-")).send().await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    let mut stream = response.bytes_stream();
    let mut got = Vec::new();
    while got.len() < length {
        let Some(chunk) = stream.next().await else { break };
        got.extend_from_slice(&chunk.unwrap());
    }
    got.truncate(length);
    got
}

#[test]
fn only_plain_remote_files_are_held() {
    assert!(suits("https://cdn.example/a/Movie.mkv?token=1", None));
    assert!(suits("http://192.168.1.5:32400/library/file", None));
    assert!(!suits("https://cdn.example/live/index.m3u8", None));
    assert!(!suits("https://cdn.example/manifest.mpd?x=1", None));
    assert!(!suits("http://127.0.0.1:9/video.mkv", None));
    assert!(!suits("http://[::1]/video.mkv", None));
    assert!(!suits("https://rr1.googlevideo.com/videoplayback", None));
    assert!(!suits("file:///c:/video.mkv", None));
    assert!(!suits("https://cdn.example/a.mp4", Some("decryption_key=00")));
}

#[tokio::test]
async fn what_was_downloaded_is_not_asked_for_again() {
    let (base, asked) = server().await;
    let cache = ReplayCache::start(&format!("{base}/movie.mkv")).unwrap();
    assert!(cache.url().ends_with("/movie.mkv"));
    assert_eq!(get(cache.url(), 0, 300_000).await, &file()[..300_000]);
    assert_eq!(get(cache.url(), 100_000, 400_000).await, &file()[100_000..500_000]);
    assert_eq!(*asked.lock(), vec![0]);
}

#[tokio::test]
async fn a_jump_ahead_and_a_trimmed_stretch_go_to_the_server() {
    let (base, asked) = server().await;
    let cache = ReplayCache::with_capacity(&format!("{base}/movie.mkv"), 100_000).unwrap();
    assert_eq!(get(cache.url(), 0, 300_000).await, &file()[..300_000]);
    assert_eq!(get(cache.url(), 500_000, 100_000).await, &file()[500_000..]);
    // The start has been trimmed away by now.
    assert_eq!(get(cache.url(), 0, 10_000).await, &file()[..10_000]);
    assert_eq!(*asked.lock(), vec![0, 500_000, 0]);
}

#[tokio::test]
async fn a_dropped_download_is_resumed() {
    let (base, asked) = server().await;
    let cache = ReplayCache::start(&format!("{base}/drop")).unwrap();
    assert_eq!(get(cache.url(), 0, SIZE).await, file());
    assert_eq!(asked.lock().len(), 2);
}

#[tokio::test]
async fn errors_pass_through_and_unranged_servers_are_left_to_the_player() {
    let (base, _) = server().await;
    let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let forbidden = ReplayCache::start(&format!("{base}/forbidden")).unwrap();
    assert_eq!(client.get(forbidden.url()).send().await.unwrap().status(), 403);
    let whole = ReplayCache::start(&format!("{base}/whole")).unwrap();
    let response = client.get(whole.url()).send().await.unwrap();
    assert_eq!(response.status(), 302);
    assert_eq!(response.headers()[header::LOCATION], format!("{base}/whole"));
    assert_eq!(client.get(whole.url().replace("/whole", "/other")).send().await.unwrap().status(), 404);
}

/// For trying the player by hand: `NUVIO_REPLAY_URL=... cargo test --lib replay_cache -- --ignored --nocapture`.
#[test]
#[ignore = "serves until stopped"]
fn serve_for_a_manual_trial() {
    let url = std::env::var("NUVIO_REPLAY_URL").expect("NUVIO_REPLAY_URL");
    let cache = ReplayCache::start(&url).unwrap();
    println!("LOCAL {}", cache.url());
    std::thread::sleep(Duration::from_secs(150));
}

/// A server whose first reply sends `first` bytes and then nothing more, ever.
async fn stalling_server(first: usize) -> String {
    let handler = move |request: Request<Body>| async move {
        let (from, _) = parse_range(request.headers()).unwrap_or((0, None));
        let start = from as usize;
        let head = Bytes::from(file()[start..(start + first).min(SIZE)].to_vec());
        let stream = futures::stream::iter([Ok::<_, std::io::Error>(head)]).chain(futures::stream::pending());
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {from}-{}/{SIZE}", SIZE - 1))
            .body(Body::from_stream(stream))
            .unwrap()
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, Router::new().fallback(handler)).await });
    format!("http://{address}")
}

#[tokio::test]
async fn waiting_for_the_server_does_not_hold_up_what_is_in_memory() {
    let base = stalling_server(100_000).await;
    let cache = ReplayCache::start(&format!("{base}/movie.mkv")).unwrap();
    let url = cache.url().to_string();
    // This reply gets the first part and then waits on the server.
    let waiting = tokio::spawn(async move { get(&url, 0, SIZE).await });
    assert_eq!(get(cache.url(), 0, 100_000).await, &file()[..100_000]);
    let again = tokio::time::timeout(Duration::from_secs(5), get(cache.url(), 50_000, 50_000)).await;
    assert_eq!(again.expect("held bytes were blocked"), &file()[50_000..100_000]);
    waiting.abort();
}

/// A stretch holding `pieces` pieces of 10 kB from `at`.
fn stretch(at: u64, pieces: u64, used: u64) -> Arc<Held> {
    let chunks = (0..pieces).map(|i| (at + i * 10_000, Bytes::from(vec![0u8; 10_000]))).collect();
    Arc::new(Held {
        chunks: Mutex::new(chunks),
        upstream: tokio::sync::Mutex::new(None),
        start: AtomicU64::new(at),
        end: AtomicU64::new(at + pieces * 10_000),
        used: AtomicU64::new(used),
    })
}

// Driven directly: over a real connection the buffers read ahead by amounts a test cannot fix.
#[test]
fn a_small_read_elsewhere_costs_only_as_much_as_it_takes() {
    let shared = Shared {
        url: String::new(),
        path: String::new(),
        capacity: 100_000,
        client: reqwest::Client::new(),
        info: Mutex::new(None),
        held: Mutex::new(Vec::new()),
        clock: AtomicU64::new(0),
        headers: Mutex::new(HeaderMap::new()),
    };
    let playing = stretch(0, 10, 1);
    let index = stretch(5_000_000, 2, 2);
    shared.held.lock().extend([playing.clone(), index.clone()]);
    trim(&shared, &index);
    assert_eq!(index.len(), 20_000);
    assert_eq!(playing.len(), 80_000);
    // The oldest bytes went, not the newest.
    assert_eq!(playing.start.load(Ordering::SeqCst), 20_000);
    assert_eq!(in_memory(&playing, 20_000).unwrap().unwrap().len(), 10_000);
    assert!(in_memory(&playing, 10_000).is_err());
}
