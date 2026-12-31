//! Port of the Kotlin `AutoSyncReliabilityAndEdgeCasesTest`. Files are served by a range server on 127.0.0.1.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use parking_lot::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;
use crate::app::App;
use crate::audiosync::test_random::KotlinRandom;
use crate::player_settings::SubtitleSyncCue;
use crate::subsync_load::{
    AutoSyncSubtitleCueParser, AutoSyncSubtitleTextRetimer, AutoSyncTrackFlags, IndexedEmbeddedTimeline,
};

fn cue(start: i64, end: i64, text: impl Into<String>) -> SubtitleSyncCue {
    SubtitleSyncCue { start_time_ms: start, end_time_ms: end, text: text.into() }
}

fn shifted(cues: &[SubtitleSyncCue], delta: i64) -> Vec<SubtitleSyncCue> {
    cues.iter().map(|c| cue(c.start_time_ms + delta, c.end_time_ms + delta, c.text.clone())).collect()
}

fn scaled(cues: &[SubtitleSyncCue], scale: f64, intercept_ms: f64) -> Vec<SubtitleSyncCue> {
    cues.iter()
        .filter_map(|c| {
            let start = ((c.start_time_ms as f64 - intercept_ms) / scale + 0.5).floor() as i64;
            let end = ((c.end_time_ms as f64 - intercept_ms) / scale + 0.5).floor() as i64;
            (start >= 0).then(|| cue(start, end.max(start + 100), c.text.clone()))
        })
        .collect()
}

fn jittered(cues: &[SubtitleSyncCue], seed: i32) -> Vec<SubtitleSyncCue> {
    let mut rng = KotlinRandom::new(seed);
    let mut out: Vec<SubtitleSyncCue> = cues
        .iter()
        .map(|c| {
            let start = (c.start_time_ms + rng.int(-150, 151) as i64).max(0);
            let duration = (c.end_time_ms - c.start_time_ms + rng.int(-250, 251) as i64).max(600);
            cue(start, start + duration, c.text.clone())
        })
        .collect();
    out.sort_by_key(|c| c.start_time_ms);
    out
}

fn film(count: usize, start_ms: i64, step_min: i64, step_spread: i64, seed: i32) -> Vec<SubtitleSyncCue> {
    let mut rng = KotlinRandom::new(seed);
    let mut t = start_ms;
    (0..count)
        .map(|i| {
            let duration = 900 + rng.long(2_600);
            let out = cue(t, t + duration, format!("Dialogue line {i}"));
            t += duration + step_min + rng.long(step_spread) + if i % 17 == 0 { 6_000 } else { 0 };
            out
        })
        .collect()
}

/// Kotlin `realisticMovieCues(count, startMs, seed = seed)`.
fn movie(count: usize, start_ms: i64, seed: i32) -> Vec<SubtitleSyncCue> {
    film(count, start_ms, 1_800, 4_400, seed)
}

fn retime_with(
    reference: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
    allow_ambiguous: bool,
    estimated: &HashSet<i64>,
    prepared: Option<&PreparedActivity>,
) -> Option<AutoSyncTimelineRetimeResult> {
    AutoSyncTimelineRetimer::retime(
        reference, target, 1.0, 0.0, true, allow_ambiguous, estimated, prepared, None, None, None, true, None, None,
    )
    .unwrap()
}

fn retime(reference: &[SubtitleSyncCue], target: &[SubtitleSyncCue]) -> Option<AutoSyncTimelineRetimeResult> {
    retime_with(reference, target, false, &HashSet::new(), None)
}

fn locked(reference: &[SubtitleSyncCue], target: &[SubtitleSyncCue]) -> AutoSyncTimelineRetimeResult {
    let result = retime(reference, target).expect("a result");
    assert!(result.confident, "{:?}", result.reject_reason);
    result
}

fn srt(cues: &[SubtitleSyncCue]) -> String {
    let fmt = |ms: i64| {
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, (ms / 60_000) % 60, (ms / 1_000) % 60, ms % 1_000)
    };
    cues.iter()
        .enumerate()
        .map(|(i, c)| format!("{}\n{} --> {}\n{}\n\n", i + 1, fmt(c.start_time_ms), fmt(c.end_time_ms), c.text))
        .collect()
}

struct Track {
    number: u64,
    codec: &'static str,
    language: String,
    name: String,
    forced: bool,
    events: Vec<(i64, i64)>,
}

fn track(number: u64, codec: &'static str, language: &str, name: &str, events: Vec<(i64, i64)>) -> Track {
    Track { number, codec, language: language.into(), name: name.into(), forced: false, events }
}

fn events(cues: &[SubtitleSyncCue]) -> Vec<(i64, i64)> {
    cues.iter().map(|c| (c.start_time_ms, c.end_time_ms - c.start_time_ms)).collect()
}

struct MkvOptions {
    seek_head: bool,
    cluster_bytes: usize,
    positions_first: bool,
    sort_points: bool,
}

impl Default for MkvOptions {
    fn default() -> Self {
        Self { seek_head: true, cluster_bytes: 0, positions_first: false, sort_points: true }
    }
}

fn id_bytes(id: u64) -> Vec<u8> {
    let all = id.to_be_bytes();
    all[all.iter().position(|&b| b != 0).unwrap_or(7)..].to_vec()
}

fn vint_size(size: usize) -> Vec<u8> {
    let length = (1..=8).find(|len| (size as u64) < (1u64 << (7 * len)) - 1).unwrap();
    let mut out = (size as u64).to_be_bytes()[8 - length..].to_vec();
    out[0] |= 1 << (8 - length);
    out
}

fn elem(id: u64, payload: &[u8]) -> Vec<u8> {
    [id_bytes(id), vint_size(payload.len()), payload.to_vec()].concat()
}

fn uint(id: u64, value: u64) -> Vec<u8> {
    elem(id, &id_bytes(value))
}

fn mkv(tracks: &[Track], options: MkvOptions) -> Vec<u8> {
    let ebml = elem(0x1A45DFA3, &elem(0x4282, b"matroska"));
    let info = elem(0x1549A966, &uint(0x2AD7B1, 1_000_000));
    let mut entries = Vec::new();
    for spec in tracks {
        let mut entry = [
            uint(0xD7, spec.number),
            uint(0x83, 17),
            elem(0x86, spec.codec.as_bytes()),
            elem(0x22B59C, spec.language.as_bytes()),
            elem(0x536E, spec.name.as_bytes()),
        ]
        .concat();
        if spec.forced {
            entry.extend(uint(0x55AA, 1));
        }
        entries.extend(elem(0xAE, &entry));
    }
    let tracks_element = elem(0x1654AE6B, &entries);
    let filler = if options.cluster_bytes > 0 {
        elem(0x1F43B675, &vec![0; options.cluster_bytes])
    } else {
        elem(0xEC, &[0; 1_024])
    };

    let mut points: Vec<(i64, u64, i64)> =
        tracks.iter().flat_map(|t| t.events.iter().map(move |e| (e.0, t.number, e.1))).collect();
    if options.sort_points {
        points.sort_by_key(|p| p.0);
    }
    let mut cues = Vec::new();
    for (time, number, duration) in points {
        let mut position = [uint(0xF7, number), uint(0xF1, 0)].concat();
        if duration > 0 {
            position.extend(uint(0xB2, duration as u64));
        }
        let position = elem(0xB7, &position);
        let time = uint(0xB3, time as u64);
        let point = if options.positions_first { [position, time].concat() } else { [time, position].concat() };
        cues.extend(elem(0xBB, &point));
    }
    let cues_element = elem(0x1C53BB6B, &cues);

    let mut body = Vec::new();
    if options.seek_head {
        let seek = |id: u64, position: usize| {
            elem(0x4DBB, &[elem(0x53AB, &id_bytes(id)), uint(0x53AC, position as u64)].concat())
        };
        let make = |i: usize, t: usize, c: usize| {
            elem(0x114D9B74, &[seek(0x1549A966, i), seek(0x1654AE6B, t), seek(0x1C53BB6B, c)].concat())
        };
        let mut head = make(0, 0, 0);
        for _ in 0..4 {
            let info_position = head.len();
            let tracks_position = info_position + info.len();
            head = make(info_position, tracks_position, tracks_position + tracks_element.len() + filler.len());
        }
        body.extend(head);
    }
    body.extend(info);
    body.extend(tracks_element);
    body.extend(filler);
    body.extend(cues_element);
    [ebml, elem(0x18538067, &body)].concat()
}

/// Serves the files with range support; returns the base URL and the number of requests seen.
async fn serve(files: Vec<(&'static str, Vec<u8>)>) -> (String, Arc<Mutex<usize>>) {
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
                    (Some(data), Some((start, _))) if start >= data.len() => ("416 Range", String::new(), &[]),
                    (Some(data), Some((start, end))) => {
                        let end = end.unwrap_or(data.len() - 1).min(data.len() - 1);
                        let header = format!("Content-Range: bytes {start}-{end}/{}\r\n", data.len());
                        ("206 Partial Content", header, &data[start..=end])
                    }
                    (Some(data), None) => ("200 OK", String::new(), &data[..]),
                };
                let head =
                    format!("HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(body).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    (base, count)
}

async fn index(app: &Arc<App>, url: &str) -> IndexedEmbeddedTimeline {
    app.subsync_load.embedded_subtitle_timeline_loader.load(url, &HashMap::new()).await.expect("an index")
}

async fn find(
    app: &Arc<App>,
    video: &str,
    subtitle: &str,
    alternatives: Vec<AutoSyncSubtitleCandidate>,
) -> AutoSyncResolvedTimeline {
    app.subsync_auto
        .automatic_subtitle_sync
        .find_timeline_retime(video, subtitle, &HashMap::new(), Some("en"), alternatives, None, None, &HashMap::new())
        .await
        .expect("a resolved timeline")
}

/// Kotlin `serveMkvAndSrt` followed by one search: the found intercept must be within `tolerance`.
async fn search(video: Vec<u8>, subtitle: String, expected_ms: f64, tolerance: f64) -> AutoSyncResolvedTimeline {
    let app = crate::testing::test_app(None);
    let (base, _) = serve(vec![("/video.mkv", video), ("/external.srt", subtitle.into_bytes())]).await;
    let resolved = find(&app, &format!("{base}/video.mkv"), &format!("{base}/external.srt"), Vec::new()).await;
    assert!(resolved.timeline.confident);
    let got = resolved.timeline.alignment_intercept_ms;
    assert!((got - expected_ms).abs() <= tolerance, "intercept {got}, expected {expected_ms}");
    resolved
}

#[test]
fn activity_timeline_word_boundary_bit_operations_are_exact() {
    for count in [18, 36, 60] {
        let base = film(count, 40_000, 2_400, 3_800, 7);
        for shift in [-32_500i64, -32_000, -31_500, -500, 0, 500, 31_500, 32_000, 32_500] {
            let result = locked(&base, &shifted(&base, -shift));
            assert!((result.alignment_intercept_ms - shift as f64).abs() <= 200.0, "count={count} shift={shift}");
        }
    }
}

#[test]
fn all_fps_drift_ratios_and_custom_span_ratio_are_accurately_discovered() {
    let reference = film(350, 30_000, 1_400, 3_800, 7);
    let ratios =
        [25.0 / 23.976, 23.976 / 25.0, 25.0 / 24.0, 24.0 / 25.0, 24.0 / 23.976, 23.976 / 24.0, 1.015];
    for scale in ratios {
        let result = locked(&reference, &scaled(&reference, scale, 7_500.0));
        assert!((result.alignment_scale - scale).abs() <= 0.002, "scale {scale} got {}", result.alignment_scale);
        let group = &result.groups[result.groups.len() / 2];
        let error = (result.cues[group.target_start_index as usize].start_time_ms
            - reference[group.reference_start_index as usize].start_time_ms)
            .abs();
        assert!(error <= 300, "mid-film error for {scale}: {error}ms");
    }
}

#[test]
fn large_constant_offsets_and_partial_cd1_cd2_are_accurate() {
    let reference = film(300, 200_000, 1_400, 3_800, 7);
    for shift in [-165_000i64, -95_400, 0, 88_200, 165_000] {
        let result = locked(&reference, &shifted(&reference, -shift));
        assert_eq!("delay-only-validated", result.alignment_source);
        assert!((result.alignment_intercept_ms - shift as f64).abs() <= 200.0);
        assert_eq!(
            result.alignment_intercept_ms.round() as i64,
            result.cues[0].start_time_ms - result.cues[0].original_start_time_ms
        );
    }

    let long = film(450, 30_000, 1_400, 3_800, 7);
    let first = locked(&long, &shifted(&long[..180], 5_000));
    assert!((first.alignment_intercept_ms + 5_000.0).abs() <= 300.0);
    let delta = long[270].start_time_ms - 3_000;
    let second = locked(&long, &shifted(&long[270..], -delta));
    assert!((second.alignment_intercept_ms - delta as f64).abs() <= 300.0);
}

#[test]
fn activity_rejected_unrelated_timeline_confirms_no_fit_without_running_dp() {
    let reference = film(250, 30_000, 1_400, 3_800, 1);
    let unrelated = film(240, 30_000, 1_400, 3_800, 999);
    let timings = Mutex::new(None);
    let observer = |t: AutoSyncRetimePhaseTimings| *timings.lock() = Some(t);
    let result = AutoSyncTimelineRetimer::retime(
        &reference, &unrelated, 1.0, 0.0, true, false, &HashSet::new(), None, None, None, None, true, None,
        Some(&observer),
    )
    .unwrap()
    .expect("a result");
    assert!(!result.confident);
    assert!(AutoSyncNoFitTracker::confirms_no_fit(Some(&result), false));
    let timings = timings.lock().clone().expect("timings");
    assert_eq!("activity-rejected", timings.path);
    assert_eq!(0, timings.dp_ms);
}

#[test]
fn reference_consistency_finds_outliers_at_every_position() {
    let base = film(250, 30_000, 1_400, 3_800, 7);
    let reference = |key: String, cues: Vec<SubtitleSyncCue>| auto_sync_reference_consistency::Reference {
        key,
        activity: Arc::new(AutoSyncTimelineRetimer::prepare_unit_activity(&cues).unwrap()),
        cue_count: cues.len() as i32,
    };
    let good: Vec<_> = (0..5).map(|i| reference(format!("good-{i}"), jittered(&base, 10 + i))).collect();
    let bad_a = reference("bad-a".into(), shifted(&base, 7_000));
    let bad_b = reference("bad-b".into(), shifted(&base, 19_000));
    let outliers = |list: Vec<auto_sync_reference_consistency::Reference>| {
        let mut keys: Vec<String> =
            AutoSyncReferenceConsistency::find_outliers(&list, None).unwrap().into_iter().collect();
        keys.sort();
        keys
    };
    let with_bad_at = |index: usize| {
        let mut list = good.clone();
        list.insert(index, bad_a.clone());
        list
    };
    assert_eq!(vec!["bad-a"], outliers(with_bad_at(0)));
    assert_eq!(vec!["bad-a"], outliers(with_bad_at(2)));
    assert_eq!(vec!["bad-a"], outliers(with_bad_at(5)));
    assert_eq!(
        vec!["bad-a", "bad-b"],
        outliers(vec![bad_a.clone(), good[0].clone(), bad_b, good[1].clone(), good[2].clone()])
    );
    assert!(outliers(good).is_empty());
}

#[test]
fn parser_handles_tricky_srt_vtt_ass_and_entity_edge_cases() {
    let tricky = concat!(
        "\u{FEFF}",
        "1\r\n00:00:01,5 --> 00:00:03,45\r\n<i>Hello</i>  \t  &amp;  &lt;b&gt;world&lt;/b&gt;  \r\n  a < b &nbsp; &quot;quoted&quot; \r\n   \r\n",
        "00:00:05,123456 --> 00:00:07,000\r\n<font color=\"#fff\">No index line</font>\r\n\r\n",
        "3\r\n00:00:08,000 --> 00:00:09,000\r\n<i>   </i>\r\n\r\n",
        "4\r\n00:00:10,000 --> 00:00:11,000 --> 00:00:12,000\r\nMalformed\r\n",
    );
    let parse = |text: &str, url: &str| AutoSyncSubtitleCueParser::parse(text, Some(url), None).unwrap();
    let times = |c: &SubtitleSyncCue| (c.start_time_ms, c.end_time_ms);
    let cues = parse(tricky, "https://host/test.srt");
    assert_eq!(2, cues.len());
    assert_eq!((1_500, 3_450), times(&cues[0]));
    assert_eq!("Hello & <b>world</b>\na < b \"quoted\"", cues[0].text);
    assert_eq!((5_123, 7_000), times(&cues[1]));
    assert_eq!("No index line", cues[1].text);

    let malformed = [
        "1",
        "00:00:01,000 --> 00:00:03,000",
        "First line without trailing blank",
        "2",
        "00:00:04,500 --> 00:00:06,200\tX1:10 X2:200",
        "Second cue right after first",
        "00:00:08,000 --> 00:00:10,000\talign:middle",
        "Third cue missing both blank line and index",
        "4",
        "00:00:12,000 --> 00:00:14,000",
        "Line with a number on its own:",
        "42",
        "still part of cue 4!",
    ]
    .join("\n");
    let cues = parse(&malformed, "https://host/broken.srt");
    assert_eq!(4, cues.len());
    assert_eq!((4_500, 6_200), times(&cues[1]));
    assert_eq!((8_000, 10_000), times(&cues[2]));
    assert_eq!("Line with a number on its own:\n42\nstill part of cue 4!", cues[3].text);

    let vtt = [
        "WEBVTT - Test File",
        "",
        "STYLE",
        "::cue { color: white; }",
        "",
        "NOTE",
        "Ignore this comment",
        "",
        "cue-1",
        "00:10.500 --> 00:12.750 align:start line:90%",
        "First <00:11.000><c.yellow>word</c> here",
        "",
        "01:02:03.040 --> 01:02:05.000",
        "Second line",
    ]
    .join("\n");
    let cues = parse(&vtt, "https://host/sub.vtt");
    assert_eq!(2, cues.len());
    assert_eq!((10_500, 12_750), times(&cues[0]));
    assert_eq!("First word here", cues[0].text);
    assert_eq!((3_723_040, 3_725_000), times(&cues[1]));

    assert!(!AutoSyncSubtitleCueParser::has_ass_events_header("1\n00:00:01,000 --> 00:00:02,000\nLook at [Events] now\n"));
    assert!(AutoSyncSubtitleCueParser::has_ass_events_header("[Script Info]\n  [events] \t\nDialogue: ..."));
}

#[test]
fn ass_typeset_tag_scanner_and_swapped_column_text_retimer_are_exact() {
    let matching = [
        r"{\pos(10,20)}Sign", r"{\pos (10,20)}Sign", r"{\move(0,0,10,10)}Anim", r"{\org(100,100)}Rot",
        r"{\clip(0,0,10,10)}Clip", r"{\iclip(0,0,10,10)}IClip", r"{\t(0,100,\alpha&HFF&)}Fade",
        r"{\p1}m 0 0 l 10 10", r"{\k40}ka", r"{\kf25}ra", r"{\Ko10}o", r"{\frz-15}tilted", r"{\fr10}rot",
        r"{\fax0.5}shear", r"{\fay-0.2}shear",
    ];
    let other = [
        "Plain dialogue line", r"{\i1}Italic{\i0}", r"{\b1\an8}Top bold", r"{\fad(200,200)}Soft fade",
        r"{\p0}Reset drawing", r"{\fnArial\fs40}Styled", r"Line with \N and \h",
    ];
    for text in matching {
        assert!(AutoSyncAssDialogueFilter::has_typeset_tag(text), "{text}");
    }
    for text in other {
        assert!(!AutoSyncAssDialogueFilter::has_typeset_tag(text), "{text}");
    }

    let body = "[Events]\r\nFormat: Layer, End, Start, Style, Text\r\nDialogue: 0, 0:00:03.00, 0:00:01.00, Default, Hello, world\r\n";
    let timeline = AutoSyncTimelineRetimeResult {
        cues: vec![AutoSyncRetimedCue {
            original_start_time_ms: 1_000,
            original_end_time_ms: 3_000,
            start_time_ms: 2_500,
            end_time_ms: 4_500,
        }],
        groups: Vec::new(),
        target_coverage: 1.0,
        reference_coverage: 1.0,
        skipped_target_cues: 0,
        skipped_reference_cues: 0,
        longest_target_skip_run: 0,
        average_group_cost: 0.0,
        one_to_one_groups: 1,
        one_to_two_groups: 0,
        two_to_one_groups: 0,
        one_to_three_groups: 0,
        three_to_one_groups: 0,
        two_to_two_groups: 0,
        confident: true,
        alignment_source: "provided".into(),
        alignment_scale: 1.0,
        alignment_intercept_ms: 1_500.0,
        activity_score: 0.0,
        activity_margin: 0.0,
        coverage_segments_passed: 0,
        simple_group_ratio: 0.0,
        localized_mismatch_ignored: false,
        median_group_residual_ms: 0.0,
        reject_reason: None,
    };
    assert_eq!(
        Some("[Events]\nFormat: Layer, End, Start, Style, Text\nDialogue: 0, 0:00:04.50, 0:00:02.50, Default, Hello, world\n".to_string()),
        AutoSyncSubtitleTextRetimer::retime_timeline(body, &timeline)
    );
}

#[tokio::test]
async fn mkv_tail_scan_reuses_tail_bytes_and_handles_out_of_order_cue_fields() {
    let cues = film(80, 30_000, 1_400, 3_800, 7);
    let mut list = cues.clone();
    list.push(cues[5].clone());
    list.reverse();
    let video = mkv(
        &[track(3, "S_TEXT/UTF8", "eng", "English", events(&list))],
        MkvOptions { seek_head: false, cluster_bytes: 600 * 1024, positions_first: true, sort_points: false },
    );
    let app = crate::testing::test_app(None);
    let (base, requests) = serve(vec![("/tail-scan.mkv", video)]).await;
    let loaded = index(&app, &format!("{base}/tail-scan.mkv")).await;
    assert_eq!(1, loaded.tracks.len());
    assert_eq!(
        cues.iter().map(|c| c.start_time_ms).collect::<Vec<_>>(),
        loaded.tracks[0].cues.iter().map(|c| c.start_time_ms).collect::<Vec<_>>()
    );
    assert_eq!(2, *requests.lock());
}

#[tokio::test]
async fn startup_search_finds_fps_drift_and_rejects_mistimed_reference_outlier() {
    let base_cues = film(260, 30_000, 1_400, 3_800, 7);
    let good = jittered(&base_cues, 40);
    let mut specs = vec![
        track(3, "S_TEXT/UTF8", "eng", "Mistimed EN", events(&shifted(&base_cues, 9_500))),
        track(4, "S_TEXT/UTF8", "l0", "Dup 0", events(&good)),
    ];
    for i in 0..5 {
        let cues = if i == 0 { good.clone() } else { jittered(&base_cues, 40 + i) };
        specs.push(track(i as u64 + 5, "S_TEXT/UTF8", &format!("l{i}"), &format!("Track {i}"), events(&cues)));
    }
    let video = mkv(&specs, MkvOptions { cluster_bytes: 600 * 1024, ..Default::default() });
    let scale = 25.0 / 23.976;
    let wrong_paths: [&'static str; 4] = ["/wrong-0.srt", "/wrong-1.srt", "/wrong-2.srt", "/wrong-3.srt"];
    let mut files = vec![("/outlier.mkv", video), ("/fps.srt", srt(&scaled(&base_cues, scale, 0.0)).into_bytes())];
    for (i, path) in wrong_paths.iter().enumerate() {
        files.push((*path, srt(&movie(250, 15_000, 600 + i as i32)).into_bytes()));
    }
    let app = crate::testing::test_app(None);
    let (base, _) = serve(files).await;
    let candidate = |path: &str, name: &str| AutoSyncSubtitleCandidate {
        url: format!("{base}{path}"),
        language: "en".into(),
        name: Some(name.into()),
        headers: HashMap::new(),
    };
    let mut alternatives: Vec<_> = wrong_paths.iter().map(|p| candidate(p, "Wrong")).collect();
    alternatives.push(candidate("/fps.srt", "Good FPS"));
    let resolved =
        find(&app, &format!("{base}/outlier.mkv"), &format!("{base}/wrong-0.srt"), alternatives).await;
    assert_eq!(format!("{base}/fps.srt"), resolved.subtitle_url);
    assert!(resolved.timeline.confident);
    assert!((resolved.timeline.alignment_scale - scale).abs() <= 0.002);
    assert!(resolved.timeline.alignment_intercept_ms.abs() <= 600.0, "synced to the mistimed outlier");
}

#[tokio::test]
async fn pgs_anomalies_and_single_frame_durations_pair_without_phase_inversion() {
    let dialogue = movie(300, 15_000, 101);
    let mut pgs = Vec::new();
    for (i, c) in dialogue.iter().enumerate() {
        let back_to_back = i % 12 == 5
            && i + 1 < dialogue.len()
            && (1_000..=5_500).contains(&(dialogue[i + 1].start_time_ms - c.start_time_ms));
        pgs.push((c.start_time_ms, 0));
        if i % 20 == 9 && c.end_time_ms - c.start_time_ms >= 1_200 {
            pgs.push((c.start_time_ms + 80, 0));
        }
        if !back_to_back {
            pgs.push((c.end_time_ms, 0));
        }
    }
    let video = mkv(&[track(3, "S_HDMV/PGS", "eng", "English PGS", pgs)], MkvOptions::default());
    let app = crate::testing::test_app(None);
    let (base, _) = serve(vec![("/pgs.mkv", video.clone())]).await;
    let loaded = index(&app, &format!("{base}/pgs.mkv")).await;
    let cues = &loaded.tracks[0].cues;
    let matched = dialogue[dialogue.len() - 50..]
        .iter()
        .filter(|e| cues.iter().any(|c| (c.start_time_ms - e.start_time_ms).abs() <= 150))
        .count();
    assert!(matched >= 42, "PGS phase inverted: {matched}/50");
    search(video, srt(&shifted(&dialogue, -3_420)), 3_420.0, 50.0).await;

    let dialogue = movie(220, 20_000, 202);
    let pgs: Vec<(i64, i64)> =
        dialogue.iter().flat_map(|c| [(c.start_time_ms, 41), (c.end_time_ms, 41)]).collect();
    let video = mkv(&[track(3, "S_HDMV/PGS", "eng", "English PGS", pgs)], MkvOptions::default());
    let (base, _) = serve(vec![("/pgs-41.mkv", video.clone())]).await;
    let loaded = index(&app, &format!("{base}/pgs-41.mkv")).await;
    let cues = &loaded.tracks[0].cues;
    assert_eq!(dialogue.len(), cues.len());
    assert!(cues[10].end_time_ms - cues[10].start_time_ms >= 800);
    search(video, srt(&shifted(&dialogue, 2_185)), -2_185.0, 30.0).await;
}

#[tokio::test]
async fn forced_pgs_and_unflagged_forced_tracks_lock_forced_externals() {
    let full = movie(1_200, 15_000, 303);
    let forced: Vec<_> = (0..35).map(|i| full[i * 33 + 10].clone()).collect();
    let mut forced_track = track(
        4,
        "S_HDMV/PGS",
        "eng",
        "English Forced",
        forced.iter().flat_map(|c| [(c.start_time_ms, 0), (c.end_time_ms, 0)]).collect(),
    );
    forced_track.forced = true;
    let video = mkv(&[track(3, "S_TEXT/UTF8", "eng", "English Full", events(&full)), forced_track], MkvOptions::default());
    let app = crate::testing::test_app(None);
    let (base, _) = serve(vec![("/forced.mkv", video.clone())]).await;
    let loaded = index(&app, &format!("{base}/forced.mkv")).await;
    let found = loaded
        .tracks
        .iter()
        .find(|t| (t.selection_flags & AutoSyncTrackFlags::SELECTION_FLAG_FORCED) != 0)
        .expect("forced track");
    assert_eq!(forced.len(), found.cues.len());
    search(video, srt(&shifted(&forced, -4_320)), 4_320.0, 30.0).await;

    let full = movie(1_100, 18_000, 404);
    let unflagged: Vec<_> = (0..40).map(|i| full[i * 26 + 5].clone()).collect();
    let video = mkv(
        &[
            track(3, "S_TEXT/UTF8", "eng", "English", events(&full)),
            track(4, "S_TEXT/UTF8", "eng", "English 2", events(&unflagged)),
        ],
        MkvOptions::default(),
    );
    search(video, srt(&shifted(&unflagged, 6_150)), -6_150.0, 30.0).await;
}

#[test]
fn forced_external_locks_against_full_dialogue_with_no_false_positives() {
    let full = movie(1_500, 25_000, 505);

    let forced: Vec<_> = (0..32).map(|i| full[i * 45 + 12].clone()).collect();
    let delayed = locked(&full, &shifted(&forced, -12_480));
    assert!((delayed.alignment_intercept_ms - 12_480.0).abs() <= 35.0);

    let clustered: Vec<SubtitleSyncCue> =
        [15, 22, 31, 45, 58, 70, 450, 462, 478, 495, 510, 525, 950, 968, 985, 1_360, 1_390, 1_420]
            .iter()
            .map(|&i: &usize| full[i].clone())
            .collect();
    let sparse = locked(&full, &shifted(&clustered, -19_640));
    assert_eq!("sparse-target-delay", sparse.alignment_source);
    assert!((sparse.alignment_intercept_ms - 19_640.0).abs() <= 35.0);

    let scale = 25.0 / 23.976;
    let fps = locked(&full, &scaled(&clustered, scale, 3_200.0));
    assert_eq!("sparse-target-affine", fps.alignment_source);
    assert!((fps.alignment_scale - scale).abs() <= 0.0005);
    let mid = clustered.len() / 2;
    assert!((fps.cues[mid].start_time_ms - clustered[mid].start_time_ms).abs() <= 50);

    let few: Vec<_> = (0..12).map(|i| full[i * 120 + 20].clone()).collect();
    let small = locked(&full, &shifted(&few, -8_750));
    assert!((small.alignment_intercept_ms - 8_750.0).abs() <= 35.0);

    let dense = movie(1_800, 10_000, 606);
    let activity = AutoSyncTimelineRetimer::prepare_unit_activity(&dense).unwrap();
    let span = dense[dense.len() - 1].start_time_ms - dense[0].start_time_ms;
    let sizes = [8usize, 10, 12, 16, 25, 45, 80];
    let mut false_positives = 0;
    for trial in 0..100 {
        let mut rng = KotlinRandom::new(7_000 + trial);
        let mut starts: Vec<i64> = (0..sizes[trial as usize % sizes.len()]).map(|_| 10_000 + rng.long(span)).collect();
        starts.sort();
        let mut previous_end = 0;
        let random: Vec<SubtitleSyncCue> = starts
            .into_iter()
            .map(|raw| {
                let start = raw.max(previous_end + 500);
                previous_end = start + 1_000 + rng.long(2_500);
                cue(start, previous_end, format!("Unrelated {trial}"))
            })
            .collect();
        let result = retime_with(&dense, &random, false, &HashSet::new(), Some(&activity));
        if result.is_some_and(|r| r.confident) {
            false_positives += 1;
        }
    }
    assert_eq!(0, false_positives);
}

#[tokio::test]
async fn low_dialogue_film_below_two_cues_per_minute_locks_end_to_end() {
    let quiet = film(110, 60_000, 30_000, 45_000, 707);
    let density = quiet.len() as f64 / ((quiet[quiet.len() - 1].end_time_ms - quiet[0].start_time_ms) as f64 / 60_000.0);
    assert!((0.5..=1.95).contains(&density), "{density}");
    let video = mkv(&[track(3, "S_TEXT/UTF8", "eng", "English", events(&quiet))], MkvOptions::default());
    search(video, srt(&shifted(&quiet, -5_640)), 5_640.0, 30.0).await;
}

#[tokio::test]
async fn external_sdh_subtitle_locks_and_keeps_all_sdh_cues() {
    let dialogue = movie(400, 20_000, 808);
    let shift = 2_875i64;
    let samples = ["[door slams]", "(sighing heavily)", "♪ dramatic music playing ♪", "- [coughing]\n- [panting]", "♫ ♪"];
    let mut external = Vec::new();
    for (i, c) in dialogue.iter().enumerate() {
        let text = if i % 15 == 0 { format!("(whispering) {}", c.text) } else { c.text.clone() };
        external.push(cue(c.start_time_ms - shift, c.end_time_ms - shift, text));
        if i % 5 == 0 || i % 5 == 2 {
            let gap = c.end_time_ms + 300;
            let next = dialogue.get(i + 1).map_or(c.end_time_ms + 3_000, |n| n.start_time_ms);
            if next - gap >= 900 {
                external.push(cue(gap - shift, gap + 700 - shift, samples[i % samples.len()]));
            }
        }
    }
    assert_eq!(dialogue.len(), AutoSyncSdhCueFilter::dialogue_cues(&external).len());

    let body = srt(&external);
    let clean = mkv(&[track(3, "S_TEXT/UTF8", "eng", "English", events(&dialogue))], MkvOptions::default());
    let resolved = search(clean, body.clone(), shift as f64, 30.0).await;
    let retimed = AutoSyncSubtitleTextRetimer::retime_timeline(
        resolved.subtitle_body.as_deref().expect("body"),
        &resolved.timeline,
    )
    .expect("retimed");
    assert!(retimed.contains("[door slams]") && retimed.contains("♪ dramatic music playing ♪"));
    assert_eq!(external.len(), AutoSyncSubtitleCueParser::parse(&retimed, Some("file.srt"), None).unwrap().len());

    let sdh_events = external.iter().map(|c| (c.start_time_ms + shift, c.end_time_ms - c.start_time_ms)).collect();
    let sdh = mkv(&[track(3, "S_TEXT/UTF8", "eng", "English SDH", sdh_events)], MkvOptions::default());
    search(sdh, body, shift as f64, 30.0).await;
}

#[test]
fn unbracketed_extra_cues_and_large_reference_gaps_lock_accurately() {
    let reference = movie(230, 45_000, 909);
    let shift = 1_750i64;
    let mut target: Vec<SubtitleSyncCue> =
        (0..40).map(|i| cue(2_000 + i * 950, 2_700 + i * 950, format!("Previously line {i}"))).collect();
    for (i, c) in reference.iter().enumerate() {
        target.push(cue(c.start_time_ms - shift, c.end_time_ms - shift, c.text.clone()));
        if i % 9 == 4 && i + 1 < reference.len() && reference[i + 1].start_time_ms - (c.end_time_ms + 250) >= 900 {
            target.push(cue(c.end_time_ms + 250 - shift, c.end_time_ms + 900 - shift, "Unbracketed sign"));
        }
    }
    let extra = locked(&reference, &AutoSyncTimelineRetimer::normalize_external_timeline(target));
    assert!(extra.target_coverage < 0.90 && extra.reference_coverage >= 0.90);
    assert!((extra.alignment_intercept_ms - shift as f64).abs() <= 40.0);

    let full = movie(400, 20_000, 1010);
    let mut kept = full[..130].to_vec();
    kept.extend_from_slice(&full[270..]);
    let delayed = locked(&full, &shifted(&kept, -5_430));
    assert!((delayed.alignment_intercept_ms - 5_430.0).abs() <= 30.0);

    let scale = 25.0 / 23.976;
    let fps = locked(&full, &scaled(&kept, scale, 2_000.0));
    assert!((fps.alignment_scale - scale).abs() <= 0.001);
    assert!((fps.cues[135].start_time_ms - kept[135].start_time_ms).abs() <= 100);
}

#[test]
fn sub_100ms_precision_missing_duration_24fps_drift_and_affine_refine() {
    let base = movie(300, 20_000, 1111);
    let estimated: Vec<SubtitleSyncCue> = base
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let next = base.get(i + 1).map_or(c.start_time_ms + 4_000, |n| n.start_time_ms);
            cue(c.start_time_ms, next.min(c.start_time_ms + 4_000).max(c.start_time_ms + 100), "")
        })
        .collect();
    let starts: HashSet<i64> = estimated.iter().map(|c| c.start_time_ms).collect();
    for shift in [47i64, 1_247, -3_863] {
        let result = retime_with(&estimated, &shifted(&base, -shift), false, &starts, None).expect("a result");
        assert!(result.confident);
        assert_eq!("delay-only-validated", result.alignment_source);
        assert!((result.alignment_intercept_ms - shift as f64).abs() <= 15.0);
    }

    let long = film(1_500, 20_000, 2_400, 4_800, 1212);
    let fps24 = 24.0 / 23.976;
    let target = scaled(&long, fps24, 1_500.0);
    for sdh in [false, true] {
        let result = retime_with(&long, &target, sdh, &HashSet::new(), None).expect("a result");
        assert!(result.confident);
        assert_eq!("activity-correlation", result.alignment_source);
        assert!((result.alignment_scale - fps24).abs() <= 0.0003);
        assert!((result.cues.last().unwrap().start_time_ms - long.last().unwrap().start_time_ms).abs() <= 100);
    }

    let core = movie(400, 90_000, 1313);
    let mut credits = core.clone();
    for i in 0..20 {
        let start = core.last().unwrap().end_time_ms + 5_000 + i * 2_800;
        credits.push(cue(start, start + 1_500, format!("Credit {i}")));
    }
    let mut intro: Vec<SubtitleSyncCue> =
        (0..20).map(|i| cue(2_000 + i * 2_500, 3_200 + i * 2_500, format!("Intro {i}"))).collect();
    intro.extend(scaled(&core, 1.0038, 4_500.0));
    let affine = locked(&credits, &intro);
    assert!((affine.alignment_scale - 1.0038).abs() <= 0.0006);
    assert!((affine.cues[20 + core.len() / 2].start_time_ms - core[core.len() / 2].start_time_ms).abs() <= 150);
}

#[test]
fn wide_recap_offsets_and_wide_fps_drift_lock_via_two_tier_fallback() {
    let reference = film(600, 450_000, 2_000, 3_500, 1414);
    let positive = locked(&reference, &shifted(&reference, -360_000));
    assert!((positive.alignment_intercept_ms - 360_000.0).abs() <= 30.0);

    let no_lead = film(600, 15_000, 2_000, 3_500, 1415);
    let mut target: Vec<SubtitleSyncCue> =
        (0..45).map(|i| cue(5_000 + i * 8_500, 7_200 + i * 8_500, format!("Recap {i}"))).collect();
    target.extend(shifted(&no_lead, 420_000));
    let negative = locked(&no_lead, &target);
    assert!((negative.alignment_intercept_ms + 420_000.0).abs() <= 40.0);

    let fps_reference = film(500, 420_000, 2_000, 3_500, 1818);
    let scale = 25.0 / 23.976;
    let fps = locked(&fps_reference, &scaled(&fps_reference, scale, 360_000.0));
    assert!((fps.alignment_scale - scale).abs() <= 0.001);
    assert!((fps.alignment_intercept_ms - 360_000.0).abs() <= 400.0);
}

#[test]
fn gates_reject_mid_film_cuts_unrelated_and_periodic_cadences() {
    let confident = |reference: &[SubtitleSyncCue], target: &[SubtitleSyncCue]| {
        retime(reference, target).is_some_and(|r| r.confident)
    };
    let reference = movie(500, 30_000, 1616);
    let cut: Vec<SubtitleSyncCue> = reference
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let s = if i < 250 { 2_000 } else { 14_000 };
            cue(c.start_time_ms - s, c.end_time_ms - s, c.text.clone())
        })
        .collect();
    assert!(!confident(&reference, &cut));
    assert!(!confident(&reference, &movie(480, 30_000, 9999)));

    let periodic: Vec<SubtitleSyncCue> =
        (0..120).map(|i| cue(20_000 + i * 5_000, 22_000 + i * 5_000, format!("Line {i}"))).collect();
    assert!(!confident(&periodic, &shifted(&periodic, 10_000)));
    assert!(!confident(&periodic, &shifted(&periodic[10..110], 10_000)));
}

#[tokio::test]
async fn ass_fansub_with_fonts_karaoke_signs_and_sdh_keeps_sign_timing() {
    let dialogue = movie(260, 25_000, 1717);
    let shift = 3_125i64;
    let time = |ms: i64| {
        let cs = (ms + 5) / 10;
        format!("{}:{:02}:{:02}.{:02}", cs / 360_000, (cs / 6_000) % 60, (cs / 100) % 60, cs % 100)
    };
    let mut lines: Vec<String> = vec![
        "[Script Info]\nScriptType: v4.00+\n".into(),
        "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, Alignment".into(),
        "Style: Default,Arial,48,2\nStyle: OP Karaoke,Arial,40,8\nStyle: Signs,Arial,40,5\n".into(),
        "[Fonts]\nfontname: custom_0.ttf".into(),
    ];
    for i in 0..1_500 {
        lines.push(if i % 50 == 0 { format!("[ABC123UUENCODEDFONTDATA{i}]") } else { format!("M9TATFONTDATA{i}") });
    }
    lines.push("\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text".into());
    let event = |start: i64, end: i64, style: &str, text: &str| {
        format!("Dialogue: 0,{},{},{style},,0,0,0,,{text}", time(start), time(end))
    };
    for i in 0..60 {
        let start = 1_000 + i * 250;
        lines.push(event(start, start + 240, "OP Karaoke", &format!(r"{{\k24}}sy{i}")));
    }
    for (i, c) in dialogue.iter().enumerate() {
        let start = c.start_time_ms - shift;
        let end = c.end_time_ms - shift;
        let text = if i == 5 { r"Path C:\pos(1,2) in spoken text".to_string() } else { c.text.clone() };
        lines.push(event(start, end, "Default", &text));
        if i == 10 {
            lines.push(event(start + 300, start + 2_300, "Signs", r"{\POS(320,40)}Station Sign"));
            lines.push(event(start + 150, start + 300, "OP Karaoke", r"{\k15}la"));
            lines.push(event(start + 300, start + 450, "OP Karaoke", r"{\k15}ti"));
        }
        if i % 6 == 0 && i + 1 < dialogue.len() && (dialogue[i + 1].start_time_ms - shift) - (end + 250) >= 900 {
            lines.push(event(end + 250, end + 900, "Default", "[door slams]"));
        }
    }
    let body = lines.join("\n") + "\n";
    let video = mkv(&[track(3, "S_TEXT/ASS", "eng", "English ASS", events(&dialogue))], MkvOptions::default());
    let app = crate::testing::test_app(None);
    let (base, _) = serve(vec![("/anime.mkv", video), ("/fansub.ass", body.into_bytes())]).await;
    let resolved = find(&app, &format!("{base}/anime.mkv"), &format!("{base}/fansub.ass"), Vec::new()).await;
    assert!(resolved.timeline.confident);
    assert!((resolved.timeline.alignment_intercept_ms - shift as f64).abs() <= 25.0);

    let retimed = AutoSyncSubtitleTextRetimer::retime_timeline(
        resolved.subtitle_body.as_deref().expect("body"),
        &resolved.timeline,
    )
    .expect("retimed");
    assert!(retimed.contains("[ABC123UUENCODEDFONTDATA0]"));
    assert!(retimed.contains(r"C:\pos(1,2)"));
    let start_of = |marker: &str| -> i64 {
        let line = retimed.lines().find(|l| l.contains(marker)).expect("line");
        let stamp = line.split_once("Dialogue:").unwrap().1.split(',').nth(1).unwrap().trim().to_string();
        let p: Vec<i64> = stamp.split([':', '.']).map(|v| v.parse().unwrap()).collect();
        (p[0] * 3600 + p[1] * 60 + p[2]) * 1000 + p[3] * 10
    };
    let tenth = dialogue[10].start_time_ms;
    assert!((start_of("Station Sign") - (tenth + 300)).abs() <= 30);
    assert!((start_of(r"{\k15}la") - (tenth + 150)).abs() <= 30);
    assert!((start_of(r"{\k15}ti") - (tenth + 300)).abs() <= 30);
}
