//! Port of the Kotlin `AutoSyncHttpIndexTest`, against a range server on 127.0.0.1.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::EmbeddedSubtitleTimelineLoader;
use crate::core::Core;
use crate::subsync_load::AutoSyncSubtitleHttp;

const MKV: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/autosync/video_srt.mkv"));
const MP4: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/autosync/video_tx3g.mp4"));
const MOV: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/autosync/video_tx3g.mov"));

#[derive(Default, Clone, Copy)]
pub(crate) struct Behaviour {
    max_chunk: Option<usize>,
    fail_from: Option<usize>,
}

/// Serves the files with range support; returns the base URL and the number of requests seen.
pub(crate) async fn serve(files: Vec<(&'static str, Vec<u8>)>, behaviour: Behaviour) -> (String, Arc<Mutex<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let files: Arc<HashMap<&'static str, Vec<u8>>> = Arc::new(files.into_iter().collect());
    let count = Arc::new(Mutex::new(0usize));
    let seen = count.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let files = files.clone();
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buffer = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&buffer[..n]),
                    }
                }
                *seen.lock() += 1;
                let text = String::from_utf8_lossy(&request).to_string();
                let path = text.split_whitespace().nth(1).unwrap_or("").to_string();
                let range = text.to_lowercase().lines().find_map(|l| l.strip_prefix("range: bytes=").map(str::to_string)).and_then(|r| {
                    let (a, b) = r.trim().split_once('-')?;
                    Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()))
                });
                let data = files.get(path.as_str());
                let (status, extra, body): (&str, String, &[u8]) = match (data, range) {
                    (None, _) => ("404 Not Found", String::new(), &[]),
                    (Some(_), Some((start, _))) if behaviour.fail_from.is_some_and(|f| start >= f) => {
                        ("500 Error", String::new(), &[])
                    }
                    (Some(data), Some((start, _))) if start >= data.len() => ("416 Range", String::new(), &[]),
                    (Some(data), Some((start, end))) => {
                        let mut end = end.unwrap_or(data.len() - 1).min(data.len() - 1);
                        if let Some(max) = behaviour.max_chunk {
                            end = end.min(start + max - 1);
                        }
                        let header = format!("Content-Range: bytes {start}-{end}/{}\r\n", data.len());
                        ("206 Partial Content", header, &data[start..=end])
                    }
                    (Some(data), None) => ("200 OK", String::new(), &data[..]),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(body).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    (base, count)
}

async fn load(data: Vec<u8>, behaviour: Behaviour) -> Option<super::IndexedEmbeddedTimeline> {
    let (base, _) = serve(vec![("/file", data)], behaviour).await;
    EmbeddedSubtitleTimelineLoader::new(Core::for_tests(None)).load(&format!("{base}/file"), &HashMap::new()).await
}

#[tokio::test]
async fn matroska_cue_index_loads_over_range_requests() {
    let timeline = load(MKV.to_vec(), Behaviour::default()).await.unwrap();
    assert_eq!(timeline.tracks.len(), 1);
    let track = &timeline.tracks[0];
    assert_eq!(track.language.as_deref(), Some("pl"));
    assert_eq!(track.cues.len(), 40);
    assert_eq!(track.cues[0].start_time_ms, 4_000);
    assert!(track.cues.windows(2).all(|w| w[0].start_time_ms < w[1].start_time_ms));
}

#[tokio::test]
async fn mp4_sample_tables_match_the_mkv_timing() {
    let mkv = load(MKV.to_vec(), Behaviour::default()).await.unwrap();
    let mp4 = load(MP4.to_vec(), Behaviour::default()).await.unwrap();
    assert_eq!(mp4.source, "mp4-sample-table");
    let starts = |t: &super::IndexedEmbeddedTimeline| t.tracks[0].cues.iter().map(|c| c.start_time_ms).collect::<Vec<_>>();
    assert_eq!(starts(&mkv), starts(&mp4));
}

#[tokio::test]
async fn quicktime_text_track_reports_no_index() {
    assert_eq!(load(MOV.to_vec(), Behaviour::default()).await, None);
}

#[tokio::test]
async fn subtitle_download_decodes_legacy_charset_and_truncates() {
    let text = "1\n00:00:01,000 --> 00:00:02,000\nZażółć gęślą jaźń\n";
    let (bytes, _, _) = encoding_rs::WINDOWS_1250.encode(text);
    let (base, _) = serve(vec![("/file", bytes.into_owned())], Behaviour::default()).await;
    let url = format!("{base}/file");
    let http = AutoSyncSubtitleHttp::new(Core::for_tests(None));
    let headers = HashMap::from([("Accept-Encoding".to_string(), "gzip".to_string())]);

    let full = http.get(&url, &headers, 1_000_000, Some("pol")).await.unwrap();
    assert_eq!((full.status, full.body.as_str()), (200, text));

    let cut = http.get(&url, &HashMap::new(), 10, Some("pol")).await.unwrap();
    assert_eq!(cut.body, format!("{}\n...[truncated]", text.chars().take(10).collect::<String>()));
}

fn vint_size(size: usize) -> Vec<u8> {
    let length = (1..=8).find(|len| size as u64 <= (1u64 << (7 * len)) - 2).unwrap();
    let mut out = (size as u64).to_be_bytes()[8 - length..].to_vec();
    out[0] |= 1 << (8 - length);
    out
}

pub(crate) fn id_bytes(id: u64) -> Vec<u8> {
    let all = id.to_be_bytes();
    all[all.iter().position(|&b| b != 0).unwrap_or(7)..].to_vec()
}

pub(crate) fn elem(id: u64, payload: &[u8]) -> Vec<u8> {
    [id_bytes(id), vint_size(payload.len()), payload.to_vec()].concat()
}

pub(crate) fn uint(id: u64, value: u64) -> Vec<u8> {
    elem(id, &id_bytes(value))
}

struct Mkv {
    prefix_void: usize,
    tracks: usize,
    private_size: usize,
    starts: Vec<u64>,
    empty_zero: bool,
    pad_cues: usize,
    trailing: usize,
}

impl Default for Mkv {
    fn default() -> Self {
        Mkv { prefix_void: 0, tracks: 1, private_size: 64, starts: Vec::new(), empty_zero: false, pad_cues: 0, trailing: 0 }
    }
}

fn synthetic(spec: Mkv) -> Vec<u8> {
    let info = elem(0x1549A966, &uint(0x2AD7B1, 1_000_000));
    let mut entries = elem(0xAE, &[uint(0xD7, 1), uint(0x83, 1), elem(0x86, b"V_MPEG4/ISO/AVC")].concat());
    let private = format!("[Script Info]\n{}", "A".repeat(spec.private_size));
    for i in 0..spec.tracks {
        entries.extend(elem(
            0xAE,
            &[
                uint(0xD7, 2 + i as u64),
                uint(0x83, 17),
                elem(0x86, b"S_TEXT/ASS"),
                elem(0x22B59C, b"eng"),
                elem(0x63A2, private.as_bytes()),
            ]
            .concat(),
        ));
    }
    let tracks = elem(0x1654AE6B, &entries);

    let mut points = Vec::new();
    for &start in &spec.starts {
        let time = if start == 0 && spec.empty_zero { elem(0xB3, &[]) } else { uint(0xB3, start) };
        let position = elem(0xB7, &[uint(0xF7, 2), uint(0xF1, 1024), uint(0xB2, 2_000)].concat());
        points.extend(elem(0xBB, &[time, position].concat()));
    }
    let mut video_time = 0;
    while points.len() < spec.pad_cues {
        let time = if video_time == 0 { elem(0xB3, &[0]) } else { uint(0xB3, video_time) };
        let position = elem(0xB7, &[uint(0xF7, 1), uint(0xF1, 1024)].concat());
        points.extend(elem(0xBB, &[time, position].concat()));
        video_time += 200;
    }
    let cues = elem(0x1C53BB6B, &points);
    let void = if spec.prefix_void > 0 { elem(0xEC, &vec![0; spec.prefix_void]) } else { Vec::new() };
    let cluster = elem(0x1F43B675, &[elem(0xE7, &[0]), vec![0; 16 * 1024]].concat());
    let trailing = if spec.trailing > 0 { elem(0x1941A469, &vec![0; spec.trailing]) } else { Vec::new() };

    let slot = 300;
    let info_position = (slot + void.len()) as u64;
    let tracks_position = info_position + info.len() as u64;
    let cues_position = tracks_position + (tracks.len() + cluster.len()) as u64;
    let seek = |id: u64, position: u64| elem(0x4DBB, &[elem(0x53AB, &id_bytes(id)), uint(0x53AC, position)].concat());
    let seek_head = elem(
        0x114D9B74,
        &[seek(0x1549A966, info_position), seek(0x1654AE6B, tracks_position), seek(0x1C53BB6B, cues_position)].concat(),
    );
    let pad_total = slot - seek_head.len();
    let pad_payload = pad_total - 3;
    let mut pad = vec![0u8; pad_total];
    pad[0] = 0xEC;
    pad[1] = 0x40 | ((pad_payload >> 8) & 0x3F) as u8;
    pad[2] = (pad_payload & 0xFF) as u8;

    let header = elem(0x1A45DFA3, &[uint(0x4286, 1), elem(0x4282, b"matroska")].concat());
    let segment = elem(0x18538067, &[seek_head, pad, void, info, tracks, cluster, cues, trailing].concat());
    [header, segment].concat()
}

#[tokio::test]
async fn failed_tracks_fetch_is_not_reported_as_no_subtitle_tracks() {
    let data = synthetic(Mkv {
        prefix_void: 600 * 1024,
        private_size: 2_000,
        starts: (0..20).map(|i| 10_000 + i * 5_000).collect(),
        ..Mkv::default()
    });
    assert_eq!(load(data, Behaviour { fail_from: Some(512_000), ..Default::default() }).await, None);
}

#[tokio::test]
async fn chunk_capped_server_loads_large_tracks_and_cues() {
    let starts: Vec<u64> = (0..40).map(|i| 5_000 + i * 3_000).collect();
    let data = synthetic(Mkv {
        prefix_void: 600 * 1024,
        tracks: 8,
        private_size: 3_500,
        starts: starts.clone(),
        pad_cues: 180 * 1024,
        trailing: 2_500 * 1024,
        ..Mkv::default()
    });
    let loaded = load(data, Behaviour { max_chunk: Some(32 * 1024), ..Default::default() }).await.unwrap();
    assert_eq!(loaded.source, "matroska-cues");
    assert!(!loaded.no_subtitle_tracks);
    assert_eq!(loaded.tracks[0].cues.len(), starts.len());
}

#[tokio::test]
async fn zero_byte_cue_time_is_zero_ms() {
    let starts: Vec<u64> = (0..15).map(|i| i * 5_000).collect();
    let data = synthetic(Mkv { starts: starts.clone(), empty_zero: true, ..Mkv::default() });
    let loaded = load(data, Behaviour::default()).await.unwrap();
    assert_eq!(loaded.tracks[0].cues.len(), starts.len());
    assert_eq!(loaded.tracks[0].cues[0].start_time_ms, 0);
}

#[test]
fn legacy_matroska_ass_codec_ids_are_ass() {
    for id in ["S_TEXT/ASS", "S_TEXT/SSA", "S_ASS", "S_SSA", "s_ass"] {
        assert!(EmbeddedSubtitleTimelineLoader::is_matroska_ass_codec(Some(id)), "{id}");
    }
    assert!(!EmbeddedSubtitleTimelineLoader::is_matroska_ass_codec(Some("S_TEXT/UTF8")));
    assert!(!EmbeddedSubtitleTimelineLoader::is_matroska_ass_codec(None));
}
