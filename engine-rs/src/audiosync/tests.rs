//! Ports of SyncModelTimeMappingTest, PlaylistCostTest, SpeechSegmenterTest and SpeechStartsTest.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;

use super::asr::{asr_tokens, SpeechSegmenter};
use super::audio_sync_tracker::{SubtitleSyncModel, SubtitleSyncSegment};
use super::mpv_spot_audio_sync_fallback::SyncModelTimeMapping;
use super::playlist_cost::{playlist_cost, PlaylistCost, PlaylistText};
use super::silero_vad::CHUNK_SAMPLES;
use super::speech_analyzer::ChunkListener;
use super::speech_timeline::{SpeechSegment, FRAME_DURATION_MS};
use super::subtitle_audio_aligner::{estimate, speech_starts, DETECTOR_BIAS_MS};
use super::subtitle_speech_track::SubtitleSpeechTrack;
use crate::subsync_auto::SubtitleTimeMapping;
use crate::subsync_load::AutoSyncSubtitleTextRetimer;

fn segment(from_media_ms: i64, shift_ms: f64) -> SubtitleSyncSegment {
    SubtitleSyncSegment { from_media_ms, scale: 1.0, shift_ms }
}

#[test]
fn sync_model_mapping_retimes_srt_and_hides_cut_lines() {
    let body = "1\n00:00:10,000 --> 00:00:12,000\nBefore the cut\n\n2\n00:00:20,000 --> 00:00:22,500\nAfter the cut";
    let model = SubtitleSyncModel::new(vec![segment(0, 2_000.0), segment(15_000, 5_000.0)]);
    let retimed = AutoSyncSubtitleTextRetimer::retime(body, &SyncModelTimeMapping::new(model)).expect("retimed");
    assert!(retimed.contains("00:00:12,000 --> 00:00:14,000"), "{retimed}");
    assert!(retimed.contains("00:00:25,000 --> 00:00:27,500"), "{retimed}");
    assert!(retimed.contains("Before the cut") && retimed.contains("After the cut"));

    let cut = SubtitleSyncModel::new(vec![segment(0, 0.0), segment(15_000, -10_000.0)]);
    let mapping = SyncModelTimeMapping::new(cut);
    assert_eq!(0, mapping.map_start_ms(20_000));
    assert_eq!(1, mapping.map_end_ms(21_000));
    assert_eq!(20_000, mapping.map_start_ms(30_000));
}

#[test]
fn tokens_merge_into_timed_words() {
    let tokens: Vec<String> = ["▁he", "llo", "▁wor", "ld"].iter().map(|t| t.to_string()).collect();
    let words = asr_tokens::merge(&tokens, &[0.1, 0.2, 0.5, 0.6]);
    assert_eq!(vec![(0.1, "hello".to_string()), (0.5, "world".to_string())], words);
}

const MASTER: &str = "#EXTM3U\n#EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=9000000,BANDWIDTH=8000000\nhigh/index.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\nlow/index.m3u8";
const START: &str = "https://example.com/v/start";

fn media(end: bool) -> String {
    let end = if end { "#EXT-X-ENDLIST\n" } else { "" };
    format!("#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6.0,\na.ts\n#EXTINF:6.0,\nb.ts\n{end}")
}

fn cost(pages: &[(&str, &str)], format: &str, sizes: &[(&str, i64)]) -> PlaylistCost {
    let pages: HashMap<_, _> = pages.iter().copied().collect();
    let sizes: HashMap<_, _> = sizes.iter().copied().collect();
    playlist_cost(
        START,
        format,
        &|url| pages.get(url).map(|body| PlaylistText { url: url.to_string(), body: body.to_string() }),
        &|url| sizes.get(url).copied(),
    )
}

#[test]
fn a_master_playlist_is_priced_by_its_lowest_variant() {
    let media = media(true);
    let known = cost(&[(START, MASTER), ("https://example.com/v/low/index.m3u8", &media)], "hls", &[]);
    assert_eq!(PlaylistCost::Known { bytes_per_ms: 100.0, overhead_bytes: 2_000_000, margin_ms: 14_000 }, known);
}

#[test]
fn a_playlist_without_bandwidth_is_priced_by_a_segment() {
    let media = media(true);
    let known = cost(&[(START, &media)], "hls", &[("https://example.com/v/b.ts", 1_200_000)]);
    assert!(matches!(known, PlaylistCost::Known { bytes_per_ms, .. } if bytes_per_ms == 200.0));
    assert!(matches!(cost(&[(START, &media)], "hls", &[]), PlaylistCost::Unusable(_)));
}

#[test]
fn live_streams_are_refused() {
    let media = media(false);
    assert!(matches!(cost(&[(START, &media)], "hls", &[]), PlaylistCost::Unusable(_)));
    let live = r#"<MPD type="dynamic"><AdaptationSet><Representation bandwidth="1000"/></AdaptationSet></MPD>"#;
    assert!(matches!(cost(&[(START, live)], "dash", &[]), PlaylistCost::Unusable(_)));
}

#[test]
fn a_dash_manifest_adds_the_lowest_quality_of_each_track() {
    let manifest = r#"<MPD type="static">
        <AdaptationSet><Representation bandwidth="4000000"/><Representation bandwidth="672000"/></AdaptationSet>
        <AdaptationSet><Representation id="a" bandwidth="128000"/></AdaptationSet>
    </MPD>"#;
    let known = cost(&[(START, manifest)], "dash", &[]);
    assert!(matches!(
        known,
        PlaylistCost::Known { bytes_per_ms, overhead_bytes: 3_000_000, .. } if bytes_per_ms == 100.0
    ));
}

fn feed(segmenter: &SpeechSegmenter, from: i32, count: i32, probability: f32) {
    let chunk = [0.0f32; CHUNK_SAMPLES];
    for frame in from..from + count {
        segmenter.on_chunk(frame, &chunk, probability);
    }
}

fn collecting() -> (SpeechSegmenter, Arc<Mutex<Vec<(i32, usize)>>>) {
    let segments = Arc::new(Mutex::new(Vec::new()));
    let seen = segments.clone();
    let segmenter = SpeechSegmenter::new(move |start, samples| seen.lock().push((start, samples.len() / CHUNK_SAMPLES)));
    (segmenter, segments)
}

#[test]
fn speech_cut_off_by_the_end_of_a_sampled_spot_is_kept() {
    let (segmenter, segments) = collecting();
    feed(&segmenter, 0, 5, 0.1);
    feed(&segmenter, 5, 40, 0.9);
    feed(&segmenter, 10_000, 5, 0.1);
    assert_eq!(vec![(2, 43)], *segments.lock());
}

#[test]
fn speech_running_when_sampling_ends_is_kept_and_too_little_is_not() {
    let (segmenter, segments) = collecting();
    feed(&segmenter, 0, 3, 0.1);
    feed(&segmenter, 3, 30, 0.9);
    segmenter.flush();
    feed(&segmenter, 500, 3, 0.1);
    feed(&segmenter, 503, 2, 0.9);
    segmenter.on_reset();
    segmenter.flush();
    assert_eq!(vec![0], segments.lock().iter().map(|s| s.0).collect::<Vec<_>>());
}

#[test]
fn speech_starts_mark_where_speech_rises() {
    let mut p: Vec<f32> = (0..40).map(|i| if (10..25).contains(&i) { 0.9 } else { 0.05 }).collect();
    p[35] = f32::NAN;
    let rises = speech_starts(&[SpeechSegment::new(100, p)]);
    assert_eq!(1, rises.len());
    assert_eq!(103, rises[0].from_frame);
    assert_eq!(34, rises[0].probabilities.len());
    let at = |frame: usize| rises[0].probabilities[frame - 3];
    assert!(at(10) > 0.8, "start {}", at(10));
    assert_eq!(0.0, at(17));
    assert_eq!(0.0, at(25));
    assert!(at(32).is_nan());
    assert!(at(35).is_nan());
}

#[test]
fn line_starts_are_short_intervals_around_each_start() {
    let track = SubtitleSpeechTrack::from_cues(&[
        (1_000, 3_000, "Hello".to_string()),
        (5_000, 6_500, "There".to_string()),
    ]);
    let starts = track.starts();
    assert_eq!(2, starts.size());
    assert_eq!(vec![920, 4_920], starts.starts_ms);
    assert_eq!(vec![1_080, 5_080], starts.ends_ms);
}

#[test]
fn line_starts_find_the_offset_where_dense_dialogue_overlap_is_ambiguous() {
    // A fixed pseudo-random sequence in place of Kotlin's Random(4).
    let mut seed = 4u64;
    let mut next = |bound: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((seed >> 33) % bound) as i64
    };
    let mut t = 20_000i64;
    let cues: Vec<(i64, i64, String)> = (0..120)
        .map(|_| {
            let length = 2_400 + next(400);
            let cue = (t, t + length, "line".to_string());
            t += length + 300 + next(900);
            cue
        })
        .collect();
    let true_shift_ms = 3_200.0;
    let frames = ((t + 10_000) as f64 / FRAME_DURATION_MS) as usize;
    let mut p = vec![0.05f32; frames];
    let bias = DETECTOR_BIAS_MS as f64;
    for (a, b, _) in &cues {
        let from = ((*a as f64 + true_shift_ms + bias) / FRAME_DURATION_MS) as usize;
        let to = ((*b as f64 + true_shift_ms + bias) / FRAME_DURATION_MS) as usize;
        for value in p.iter_mut().take(to.min(frames)).skip(from) {
            *value = 0.9;
        }
    }
    let segments = [SpeechSegment::new(0, p)];
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let starts = estimate(&speech_starts(&segments), track.starts(), &[1.0], -60_000.0, 60_000.0, DETECTOR_BIAS_MS)
        .expect("estimate");
    assert!((starts.shift_ms - true_shift_ms).abs() < 150.0, "starts {starts:?}");
    assert!(starts.separation > 0.2, "starts stand out: {starts:?}");
}
