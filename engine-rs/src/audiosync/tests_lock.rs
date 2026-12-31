//! Ports of AudioSyncLockReliabilityTest, AudioSyncDiagnosticsTest, SpotSamplingTest and
//! SubtitleCandidatePoolTest.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::asr::{AsrSyncEngine, HeardWord, SpeechSegmenter, SpeechToText};
use super::audio_sync_platform::kround;
use super::audio_sync_tracker::{
    is_lockable, rival_rate, AudioSyncTracker, Outcome, SubtitleSyncModel, SubtitleSyncSegment, ACCEPT_SEPARATION,
};
use super::dialogue_spot_planner;
use super::silero_vad::{self, SileroVad};
use super::speech_analyzer::SpeechAnalyzer;
use super::speech_timeline::{SpeechTimeline, DEFAULT_JOIN_GAP_FRAMES, FRAME_DURATION_MS, FRAME_DURATION_US};
use super::subtitle_audio_aligner::{self, CANDIDATE_SCALES, DETECTOR_BIAS_MS};
use super::subtitle_candidate_pool::{language_key, SubtitleCandidatePool, Winner};
use super::subtitle_speech_track::{Cue, SubtitleSpeechTrack};
use super::test_random::KotlinRandom;

fn frames_of(ms: i64) -> i32 {
    (ms as f64 / FRAME_DURATION_MS) as i32
}

/// Dialogue-like cues: 0.8-4.5 s lines separated by 0.2-9 s gaps, from `from_ms` up to `to_ms`.
fn lines_between(random: &mut KotlinRandom, mut t: i64, to_ms: i64) -> Vec<Cue> {
    let mut cues = Vec::new();
    while t < to_ms {
        let length = 800 + random.long(3_700);
        cues.push((t, t + length, format!("line {}", cues.len())));
        let bound = if random.index(5) == 0 { 9_000 } else { 2_500 };
        t += length + 200 + random.long(bound);
    }
    cues
}

fn film_cues(seed: i32, duration_ms: i64) -> Vec<Cue> {
    let mut random = KotlinRandom::new(seed);
    let start = 5_000 + random.long(20_000);
    lines_between(&mut random, start, duration_ms - 60_000)
}

fn moved(cues: &[Cue], delta: i64) -> Vec<Cue> {
    cues.iter().map(|(a, b, t)| (a + delta, b + delta, t.clone())).collect()
}

fn track_of(cues: &[Cue]) -> Arc<SubtitleSpeechTrack> {
    Arc::new(SubtitleSpeechTrack::from_cues(cues))
}

/// Noisy detector output for speech that happens where `cues` land under `mapping`.
fn speech_under(cues: &[Cue], scale: f64, shift_ms: f64, seed: i32) -> SpeechTimeline {
    let mut random = KotlinRandom::new(seed);
    let last = cues.iter().map(|c| c.1).max().unwrap_or(0);
    let frames = ((last as f64 * scale + shift_ms + 30_000.0) / FRAME_DURATION_MS) as usize;
    let mut speaking = vec![false; frames];
    let at = |t: i64| {
        let frame = kround((t as f64 * scale + shift_ms + DETECTOR_BIAS_MS as f64) / FRAME_DURATION_MS);
        frame.clamp(0, frames as i64) as usize
    };
    for (start, stop, _) in cues {
        for f in at(*start)..at(*stop) {
            speaking[f] = true;
        }
    }
    let timeline = SpeechTimeline::new();
    for (f, speech) in speaking.iter().enumerate() {
        let p = if *speech {
            if random.float() < 0.25 {
                random.float() * 0.3
            } else {
                0.7 + random.float() * 0.3
            }
        } else if random.float() < 0.08 {
            0.4 + random.float() * 0.5
        } else {
            random.float() * 0.1
        };
        timeline.record(f as i32, p);
    }
    timeline
}

fn everything(timeline: &SpeechTimeline) -> Vec<f32> {
    let range = timeline.known_range().expect("known audio");
    timeline.snapshot(0, range.1 + 1)
}

fn copy_known(from: &[f32], to: &SpeechTimeline, first: usize, end: usize) {
    for frame in first..end.min(from.len()) {
        if !from[frame].is_nan() {
            to.record(frame as i32, from[frame]);
        }
    }
}

#[test]
fn separation_ignores_the_matchs_own_slope() {
    let mut random = KotlinRandom::new(51);
    let mut cues: Vec<Cue> = Vec::new();
    let mut t = 5_000;
    while t < 4 * 60_000 {
        let length = 4_000 + random.long(3_000);
        cues.push((t, t + length, format!("line {}", cues.len())));
        let bound = if random.index(8) == 0 { 3_000 } else { 300 };
        t += length + 100 + random.long(bound);
    }
    let timeline = speech_under(&cues, 1.0, -1_000.0, 52);
    let range = timeline.known_range().unwrap();
    let estimate = subtitle_audio_aligner::estimate_probabilities(
        timeline.snapshot(range.0, range.1 + 1),
        range.0,
        &SubtitleSpeechTrack::from_cues(&cues),
        &CANDIDATE_SCALES,
        -60_000.0,
        60_000.0,
        DETECTOR_BIAS_MS,
    )
    .expect("an estimate");
    assert!((estimate.shift_ms + 1_000.0).abs() < 80.0, "{estimate:?}");
    assert!(estimate.separation > estimate.prominence, "{estimate:?}");
    assert!(estimate.separation >= ACCEPT_SEPARATION, "{estimate:?}");
}

fn synthetic_cues(seed: i32, duration_ms: i64) -> Vec<Cue> {
    let mut random = KotlinRandom::new(seed);
    let start = 5_000 + random.long(20_000);
    lines_between(&mut random, start, duration_ms)
}

#[test]
fn lock_from_far_spots_is_replaced_when_playback_hears_another_offset() {
    let cues = synthetic_cues(61, 30 * 60_000);
    let spot_speech = speech_under(&cues, 1.0, -20_000.0, 62);
    let play_speech = speech_under(&cues, 1.0, 1_200.0, 63);
    let mut tracker = AudioSyncTracker::new(track_of(&cues));
    let live = SpeechTimeline::new();

    // Look-ahead spots far from the playhead that support the wrong offset.
    let spots = everything(&spot_speech);
    for start in [12 * 60_000, 18 * 60_000, 24 * 60_000] {
        let first = frames_of(start) as usize;
        copy_known(&spots, &live, first, first + frames_of(60_000) as usize);
    }
    tracker.update(&live, 0);
    let early = tracker.model.clone().expect("spots should lock");
    assert_eq!(1, early.segments.len());
    assert!((early.segments[0].shift_ms + 20_000.0).abs() < 100.0, "spot lock {:?}", early.segments);

    // Playback from the start hears the other offset, which never agreed with the lock.
    let heard = everything(&play_speech);
    let mut copied = 0;
    let mut position = 0;
    while position <= 10 * 60_000 {
        let horizon = heard.len().min(frames_of(position + 60_000) as usize);
        copy_known(&heard, &live, copied, horizon);
        copied = copied.max(horizon);
        tracker.update(&live, position);
        position += 8_000;
    }
    let model = tracker.model.clone().expect("a model");
    assert_eq!(1, model.segments.len(), "segments {:?}", model.segments);
    let delay = model.delay_us_at(5 * 60_000_000) as f64 / 1_000.0;
    assert!((delay - 1_200.0).abs() < 100.0, "delay {delay}");
}

#[test]
fn rate_of_another_family_scoring_alike_waits_unless_line_starts_settle_it() {
    let cues = synthetic_cues(71, 30 * 60_000);
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let timeline = speech_under(&cues, 1.0, 1_200.0, 72);
    let segments = timeline.segments(0, frames_of(4 * 60_000), DEFAULT_JOIN_GAP_FRAMES, i32::MAX);
    let known: i32 = segments.iter().map(|s| s.known_frames()).sum();
    let mut speech =
        subtitle_audio_aligner::prepare(&segments, -60_000.0, 60_000.0, DETECTOR_BIAS_MS).expect("prepared");
    let unit = speech.estimate(&track, &[1.0], None, None).expect("unit");

    let rival = rival_rate(&mut speech, &track, &unit, &CANDIDATE_SCALES).expect("rival");
    assert!(rival.scale > 1.02 || rival.scale < 0.98, "rival {rival:?}");
    assert!(is_lockable(&unit, &segments, known, &track, Some(&rival)), "unit {unit:?} rival {rival:?}");
    let mut tied_pal = rival;
    tied_pal.peak = unit.peak;
    assert!(is_lockable(&unit, &segments, known, &track, Some(&tied_pal)));
    let mut tied_alike = unit;
    tied_alike.peak = unit.peak + 0.01;
    assert!(!is_lockable(&unit, &segments, known, &track, Some(&tied_alike)));
}

#[test]
fn timeline_counts_unique_audio_and_replaces_overlapping_speech_evidence() {
    let timeline = SpeechTimeline::new();
    timeline.record(100, 1.0);
    timeline.record(101, 0.0);
    timeline.record(100, 0.0);
    timeline.record(101, 1.0);
    let diagnostics = timeline.diagnostics();
    assert!((diagnostics.analysed_seconds - 0.064).abs() < 1e-9);
    assert!((diagnostics.speech_seconds - 0.032).abs() < 1e-9);
    assert_eq!(Some(3_264), diagnostics.last_media_ms);
    timeline.clear();
    assert_eq!(0.0, timeline.diagnostics().analysed_seconds);
    assert_eq!(0.0, timeline.diagnostics().speech_seconds);
    assert_eq!(None, timeline.diagnostics().last_media_ms);
}

#[test]
fn speech_summary_matches_quantized_timeline_with_repeated_writes() {
    let timeline = SpeechTimeline::new();
    for frame in 0..500 {
        timeline.record(frame, (frame % 100) as f32 / 100.0);
    }
    for frame in 0..500 {
        timeline.record(frame, (frame % 17) as f32 / 17.0);
    }
    let expected = timeline.snapshot(0, 500).iter().map(|p| *p as f64).sum::<f64>() * 0.032;
    assert!((timeline.diagnostics().speech_seconds - expected).abs() < 1e-6);
}

fn regular_track(start_ms: i64) -> Arc<SubtitleSpeechTrack> {
    let cues: Vec<Cue> = (0..30)
        .map(|i| (start_ms + i * 3_000, start_ms + i * 3_000 + 1_500, "A line of spoken dialogue".to_string()))
        .collect();
    track_of(&cues)
}

#[test]
fn tracker_explains_missing_and_insufficient_audio() {
    let mut tracker = AudioSyncTracker::new(regular_track(0));
    let timeline = SpeechTimeline::new();
    assert!(matches!(tracker.update(&timeline, 0), Outcome::NotEnoughEvidence));
    assert_eq!("Waiting for analysed audio", tracker.waiting_reason);
    for frame in 0..100 {
        timeline.record(frame, 0.5);
    }
    assert!(matches!(tracker.update(&timeline, 3_000), Outcome::NotEnoughEvidence));
    assert!(tracker.waiting_reason.starts_with("Collecting audio"), "{}", tracker.waiting_reason);
}

#[test]
fn tracker_explains_flat_detector_output_and_no_subtitle_overlap() {
    for probability in [0.0f32, 0.5, 1.0] {
        let mut tracker = AudioSyncTracker::new(regular_track(0));
        let timeline = SpeechTimeline::new();
        for frame in 0..800 {
            timeline.record(frame, probability);
        }
        assert!(matches!(tracker.update(&timeline, 25_000), Outcome::NotEnoughEvidence));
        assert!(tracker.waiting_reason.starts_with("Speech activity is too constant"), "{}", tracker.waiting_reason);
        assert!(tracker.last_estimate.is_none());
    }

    let mut tracker = AudioSyncTracker::new(regular_track(600_000));
    let timeline = SpeechTimeline::new();
    for frame in 0..800 {
        timeline.record(frame, if frame % 41 < 17 { 0.9 } else { 0.1 });
    }
    assert!(matches!(tracker.update(&timeline, 25_000), Outcome::NotEnoughEvidence));
    assert!(tracker.waiting_reason.starts_with("No usable subtitle overlap"), "{}", tracker.waiting_reason);
}

const FILM_MS: i64 = 100 * 60_000;

struct Counting(Arc<AtomicUsize>);

impl SpeechToText for Counting {
    fn transcribe(&self, _samples: &[f32]) -> anyhow::Result<Vec<(f64, String)>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }
}

fn analyzer(timeline: Arc<SpeechTimeline>) -> SpeechAnalyzer {
    SpeechAnalyzer::new(SileroVad::new(silero_vad::load_bundled_weights().expect("weights")), timeline)
}

#[test]
fn short_playback_buffers_build_evidence_when_capture_has_none() {
    for (rate, frames) in [(48_000i32, 960usize), (16_000, 320), (48_000, 320)] {
        let timeline = Arc::new(SpeechTimeline::new());
        let mut analyzer = analyzer(timeline.clone());
        let samples = vec![0.0f32; frames];
        let duration_us = frames as i64 * 1_000_000 / rate as i64;
        for index in 0..(6 * rate as usize / frames) {
            let time_us = 240_000_000 + index as i64 * frames as i64 * 1_000_000 / rate as i64;
            if timeline.needs_analysis(time_us, duration_us) {
                analyzer.accept(&samples, rate, time_us);
            }
        }
        assert_eq!(1, analyzer.starts, "{frames}-frame buffers at {rate} Hz");
        assert!(timeline.diagnostics().analysed_seconds > 5.7, "short PCM never got past warm-up at {rate} Hz");
        let known = timeline.known_range().unwrap();
        assert!(!timeline.needs_analysis(known.0 as i64 * FRAME_DURATION_US, 20_000));
        assert!(timeline.needs_analysis(known.1 as i64 * FRAME_DURATION_US, 40_000));
    }
}

#[test]
fn sampled_pcm_still_builds_speech_activity_with_recognition_disabled() {
    let timeline = Arc::new(SpeechTimeline::new());
    let engine = AsrSyncEngine::new(
        timeline.clone(),
        Box::new(|_| panic!("recognition must remain idle")),
        Arc::new(|_: &str| {}),
    );
    engine.set_listening(false);
    let recognised = Arc::new(AtomicUsize::new(0));
    engine.set_recognizer(Some(Arc::new(Counting(recognised.clone()))));
    let offered = engine.clone();
    let segmenter =
        Arc::new(SpeechSegmenter::new(move |frame, samples| offered.offer_segment(frame, samples, true)));
    let mut analyzer = analyzer(timeline.clone());
    analyzer.chunk_listener = Some(segmenter.clone());
    let mut random = KotlinRandom::new(721);
    // Two disconnected sampled spots, neither at the playhead. Each must warm up its VAD.
    for start_us in [60_000_000i64, 420_000_000] {
        for index in 0..100 {
            let samples: Vec<f32> = (0..silero_vad::CHUNK_SAMPLES).map(|_| random.float() * 0.4 - 0.2).collect();
            analyzer.accept(&samples, silero_vad::SAMPLE_RATE, start_us + index * silero_vad::CHUNK_DURATION_US);
        }
        segmenter.flush();
    }
    assert_eq!(2, analyzer.starts);
    assert_eq!(192, timeline.known_frame_count());
    assert_eq!(2, timeline.segments(0, i32::MAX, DEFAULT_JOIN_GAP_FRAMES, i32::MAX).len());
    assert!((timeline.diagnostics().analysed_seconds - 6.144).abs() < 1e-9);
    assert!(timeline.diagnostics().speech_seconds > 0.0);
    assert_eq!(0, engine.heard_word_count());
    assert_eq!(0, recognised.load(Ordering::SeqCst));
    engine.release();
}

fn overlap(a: i64, b: i64, from: i64, to: i64) -> i64 {
    (b.min(to) - a.max(from)).max(0)
}

#[test]
fn spots_land_on_dialogue_even_with_off_timing() {
    let spoken: Vec<Cue> = [12i64, 31, 47, 66, 83]
        .iter()
        .flat_map(|m| {
            let scene = m * 60_000;
            lines_between(&mut KotlinRandom::from_long(scene), scene, scene + 90_000)
        })
        .collect();
    let late = SubtitleSpeechTrack::from_cues(&moved(&spoken, 8_000));
    let spots = dialogue_spot_planner::plan(&[&late], FILM_MS, 4, 30_000, 0);
    assert_eq!(4, spots.len());
    for spot in &spots {
        let speech: i64 = spoken.iter().map(|c| overlap(c.0, c.1, *spot, spot + 30_000)).sum();
        assert!(speech > 10_000, "spot at {}s has only {}s of dialogue", spot / 1_000, speech / 1_000);
    }
    assert!((spots[0] - spots[1]).abs() > 20 * 60_000, "spots {spots:?}");
}

#[test]
fn spot_openings_find_speech_when_the_subtitle_is_off() {
    let spoken: Vec<Cue> = (0..4i64)
        .flat_map(|part| {
            let base = (8 + part * 22) * 60_000;
            let mut cues = lines_between(&mut KotlinRandom::from_long(70 + part), base, base + 25_000);
            cues.extend(lines_between(
                &mut KotlinRandom::from_long(80 + part),
                base + 9 * 60_000,
                base + 12 * 60_000,
            ));
            cues
        })
        .collect();
    let early = SubtitleSpeechTrack::from_cues(&moved(&spoken, -15_000));
    let spots = dialogue_spot_planner::plan(&[&early], FILM_MS, 4, 30_000, 0);
    assert_eq!(4, spots.len());
    for spot in &spots {
        let speech: i64 = spoken.iter().map(|c| overlap(c.0, c.1, *spot, spot + 8_000)).sum();
        assert!(speech > 4_000, "spot at {}s opens with only {}s of dialogue", spot / 1_000, speech / 1_000);
    }
}

#[test]
fn spots_are_evenly_spread_without_subtitles() {
    let mut spots = dialogue_spot_planner::plan(&[], FILM_MS, 4, 30_000, 5 * 60_000);
    assert_eq!(4, spots.len());
    assert!(spots.iter().all(|s| *s >= 5 * 60_000 && *s <= FILM_MS - 6 * 60_000), "spots {spots:?}");
    spots.sort();
    assert!(spots.windows(2).all(|w| w[1] - w[0] > 15 * 60_000), "spots {spots:?}");
}

#[test]
fn scattered_spots_lock_quickly_and_catch_frame_rate() {
    let spoken = lines_between(&mut KotlinRandom::new(40), 20_000, FILM_MS - 5 * 60_000);
    // Subtitle made for 25 fps, video at 23.976 fps, plus a 1.2 s offset.
    let truth = SubtitleSyncSegment { from_media_ms: 0, scale: 25.0 / 23.976, shift_ms: -1_200.0 };
    let (scale, shift) = (25.0 / 23.976, -1_200.0);
    let subtitle: Vec<Cue> = spoken
        .iter()
        .map(|(a, b, t)| {
            (((*a as f64 - shift) / scale) as i64, ((*b as f64 - shift) / scale) as i64, t.clone())
        })
        .collect();
    let track = track_of(&subtitle);
    let all = speech_under(&spoken, 1.0, 0.0, 41).snapshot(0, frames_of(FILM_MS));
    let live = SpeechTimeline::new();
    let spots = dialogue_spot_planner::plan(&[&*track], FILM_MS, 4, 30_000, 90_000);
    let mut known = vec![(0, 90_000)];
    known.extend(spots.iter().map(|s| (*s, s + 30_000)));
    for (from, to) in &known {
        copy_known(&all, &live, frames_of(*from) as usize, frames_of(*to) as usize);
    }
    let mut tracker = AudioSyncTracker::new(track.clone());
    tracker.update(&live, 10_000);
    let model = tracker.model.clone().expect("a lock");
    assert_eq!(1, model.segments.len());
    assert!((model.segments[0].scale - scale).abs() < 1e-9);
    let delay = model.delay_us_at(3_000_000_000) as f64 / 1_000.0;
    let expected = SubtitleSyncModel::new(vec![truth]).delay_us_at(3_000_000_000) as f64 / 1_000.0;
    assert!((delay - expected).abs() < 80.0, "delay {delay} vs {expected}");
}

#[test]
fn stretches_match_one_array_exactly() {
    let spoken = lines_between(&mut KotlinRandom::new(50), 20_000, 30 * 60_000);
    let track = SubtitleSpeechTrack::from_cues(&moved(&spoken, -2_000));
    let frames = frames_of(25 * 60_000);
    let whole = speech_under(&spoken, 1.0, 0.0, 51).snapshot(0, frames);
    let holed = SpeechTimeline::new();
    let hole_from = frames / 3;
    let hole_to = hole_from + frames_of(5 * 60_000);
    for f in 0..frames {
        if !(hole_from..hole_to).contains(&f) {
            holed.record(f, whole[f as usize]);
        }
    }
    let segments = holed.segments(0, i32::MAX, DEFAULT_JOIN_GAP_FRAMES, i32::MAX);
    assert_eq!(2, segments.len());
    let single = subtitle_audio_aligner::estimate_probabilities(
        holed.snapshot(0, frames),
        0,
        &track,
        &CANDIDATE_SCALES,
        -60_000.0,
        60_000.0,
        DETECTOR_BIAS_MS,
    )
    .unwrap();
    let split = subtitle_audio_aligner::estimate(
        &segments, &track, &CANDIDATE_SCALES, -60_000.0, 60_000.0, DETECTOR_BIAS_MS,
    )
    .unwrap();
    assert_eq!(single.scale, split.scale);
    assert!((single.shift_ms - split.shift_ms).abs() < 1e-6);
    assert!((single.peak - split.peak).abs() < 1e-9);
    assert!(split.cue_count < single.cue_count, "{} vs {}", split.cue_count, single.cue_count);
}

#[test]
fn correlation_matches_direct_computation_with_and_without_gaps() {
    let spoken = lines_between(&mut KotlinRandom::new(60), 5_000, 90_000);
    let track = SubtitleSpeechTrack::from_cues(&moved(&spoken, -1_300));
    let base = speech_under(&spoken, 1.0, 0.0, 61).snapshot(0, 2_500);
    let mut with_gaps = base.clone();
    for f in 900..960 {
        with_gaps[f] = f32::NAN;
    }
    for probabilities in [base, with_gaps] {
        let from_frame = 40;
        let slice = probabilities[from_frame as usize..].to_vec();
        let estimate = subtitle_audio_aligner::estimate_probabilities(
            slice.clone(), from_frame, &track, &[1.0], -10_000.0, 10_000.0, DETECTOR_BIAS_MS,
        )
        .unwrap();
        // Direct masked Pearson correlation per lag.
        let frame_ms = FRAME_DURATION_MS as i64;
        let min_lag = kround(-10_000.0 + DETECTOR_BIAS_MS as f64).div_euclid(frame_ms) as i32;
        let max_lag = kround(10_000.0 + DETECTOR_BIAS_MS as f64).div_euclid(frame_ms) as i32 + 1;
        let known: Vec<usize> = (0..slice.len()).filter(|i| !slice[*i].is_nan()).collect();
        let mean = known.iter().map(|i| slice[*i] as f64).sum::<f64>() / known.len() as f64;
        let norm = known.iter().map(|i| (slice[*i] as f64 - mean).powi(2)).sum::<f64>().sqrt();
        let mut best = f64::NEG_INFINITY;
        for lag in min_lag..=max_lag {
            let g = track.render(from_frame - lag, from_frame - lag + slice.len() as i32, 1.0);
            let (mut c1, mut cm, mut cm2) = (0.0, 0.0, 0.0);
            for &i in &known {
                c1 += (slice[i] as f64 - mean) * g[i];
                cm += g[i];
                cm2 += g[i] * g[i];
            }
            let variance = cm2 - cm * cm / known.len() as f64;
            if variance > 1e-6 * known.len() as f64 && cm > 0.5 {
                best = f64::max(best, c1 / (norm * variance.sqrt()));
            }
        }
        assert!((best - estimate.peak).abs() < 1e-9, "{best} vs {}", estimate.peak);
        assert!((estimate.shift_ms - 1_300.0).abs() < 64.0, "shift {}", estimate.shift_ms);
    }
}

const DURATION_MS: i64 = 20 * 60_000;

fn pool_for(cues: &[Cue], duration_ms: Option<i64>) -> SubtitleCandidatePool {
    let pool = SubtitleCandidatePool::new(track_of(cues), Arc::new(|_: &str| {}));
    if let Some(duration) = duration_ms {
        pool.media_duration_ms.store(duration, Ordering::SeqCst);
    }
    pool
}

fn delay_at_ten_minutes(winner: &Winner) -> f64 {
    winner.model.delay_us_at(600_000_000) as f64 / 1_000.0
}

#[test]
fn uncertain_early_speech_keeps_all_candidates_and_later_dialogue_can_recover() {
    let spoken = film_cues(950, DURATION_MS);
    let pool = pool_for(&film_cues(951, DURATION_MS), Some(DURATION_MS));
    for i in 0..11 {
        pool.add_candidate(&format!("decoy{i}"), &film_cues(960 + i, DURATION_MS));
    }
    pool.add_candidate("good", &moved(&spoken, -3_000));

    let mut random = KotlinRandom::new(980);
    let live = SpeechTimeline::new();
    for frame in 0..frames_of(4 * 60_000) {
        live.record(frame, random.float());
    }
    for pass in 0..6i64 {
        live.record(0, random.float());
        assert!(pool.update(&live, None, pass * 10_000).is_none());
    }
    assert_eq!("testing 12", pool.summary(), "uncertain VAD must not prune");

    let full = speech_under(&spoken, 1.0, 0.0, 981);
    let end = full.known_range().unwrap().1 + 1;
    let from = frames_of(9 * 60_000);
    for (index, probability) in full.snapshot(from, end).into_iter().enumerate() {
        live.record(from + index as i32, probability);
    }
    let mut winner = None;
    for pass in 0..3i64 {
        live.record(0, random.float());
        winner = pool.update(&live, None, 60_000 + pass * 10_000);
        if winner.is_some() {
            break;
        }
    }
    assert_eq!("good", winner.expect("the correct file must remain available").key);
}

#[test]
fn spot_only_scores_later_batches_when_timeline_version_stops_changing() {
    let spoken = film_cues(990, DURATION_MS);
    let speech = speech_under(&spoken, 1.0, 0.0, 991);
    let pool = pool_for(&film_cues(992, DURATION_MS), Some(DURATION_MS));
    for i in 0..6 {
        pool.add_candidate(&format!("decoy{i}"), &film_cues(1000 + i, DURATION_MS));
    }
    pool.add_candidate("goodInBatch2", &moved(&spoken, -3_000));

    assert!(pool.has_pending_work(speech.version(), 0));
    assert!(pool.update(&speech, None, 0).is_none());
    assert!(pool.has_pending_work(speech.version(), 0));
    let winner = pool.update(&speech, None, 10_000).expect("winner in batch 2");
    assert_eq!("goodInBatch2", winner.key);
    assert!(!pool.has_pending_work(speech.version(), 0));
    let delay = delay_at_ten_minutes(&winner);
    assert!((delay - 3_000.0).abs() < 80.0, "delay {delay}");

    let unmatched = pool_for(&film_cues(1020, DURATION_MS), Some(DURATION_MS));
    for i in 0..6 {
        unmatched.add_candidate(&format!("miss{i}"), &film_cues(1030 + i, DURATION_MS));
    }
    assert!(unmatched.has_pending_work(speech.version(), 0));
    assert!(unmatched.update(&speech, None, 0).is_none());
    assert!(unmatched.has_pending_work(speech.version(), 0));
    assert!(unmatched.update(&speech, None, 10_000).is_none());
    assert!(!unmatched.has_pending_work(speech.version(), 0));
}

/// Plays `full` back with a 60 s look-ahead, updating every 10 s, while the chosen subtitle's
/// tracker (when given) has not locked.
fn replay(
    pool: &SubtitleCandidatePool,
    full: &SpeechTimeline,
    mut tracker: Option<&mut AudioSyncTracker>,
) -> Option<(Winner, i64)> {
    let all = everything(full);
    let live = SpeechTimeline::new();
    let mut copied = 0;
    let end_ms = (all.len() as f64 * FRAME_DURATION_MS) as i64;
    let mut position = 0;
    while position <= end_ms {
        let horizon = all.len().min(frames_of(position + 60_000) as usize);
        copy_known(&all, &live, copied, horizon);
        copied = copied.max(horizon);
        if let Some(tracker) = tracker.as_mut() {
            tracker.update(&live, position);
            if tracker.model.is_some() {
                return None;
            }
        }
        if let Some(winner) = pool.update(&live, None, position) {
            return Some((winner, position));
        }
        position += 10_000;
    }
    None
}

#[test]
fn finds_the_file_that_fits_when_the_chosen_one_never_will() {
    let spoken = film_cues(500, DURATION_MS);
    let speech = speech_under(&spoken, 1.0, 0.0, 501);
    let chosen = film_cues(502, DURATION_MS);
    let pool = pool_for(&chosen, Some(DURATION_MS));
    for i in 0..4 {
        pool.add_candidate(&format!("decoy{i}"), &film_cues(510 + i, DURATION_MS));
    }
    assert!(!pool.add_candidate("copy", &chosen), "a copy of the chosen file is not tested again");
    pool.add_candidate("short", &film_cues(520, 8 * 60_000));
    pool.add_candidate("good", &moved(&spoken, -3_000));

    let (winner, at_ms) = replay(&pool, &speech, None).expect("no candidate found");
    assert_eq!("good", winner.key);
    let delay = delay_at_ten_minutes(&winner);
    assert!((delay - 3_000.0).abs() < 80.0, "delay {delay}");
    assert!(at_ms <= 5 * 60_000, "took until {}s", at_ms / 1_000);
    assert!(pool.summary().contains("ruled out"), "{}", pool.summary());
}

#[test]
fn stays_quiet_when_the_chosen_file_fits() {
    let spoken = film_cues(600, DURATION_MS);
    let speech = speech_under(&spoken, 1.0, 1_500.0, 601);
    let pool = pool_for(&spoken, Some(DURATION_MS));
    for i in 0..3 {
        pool.add_candidate(&format!("decoy{i}"), &film_cues(610 + i, DURATION_MS));
    }
    pool.add_candidate("alsoGood", &moved(&spoken, 700));
    let mut tracker = AudioSyncTracker::new(track_of(&spoken));
    assert!(replay(&pool, &speech, Some(&mut tracker)).is_none());
    assert!(tracker.model.is_some(), "the chosen subtitle locks on its own");
}

#[test]
fn never_picks_an_unrelated_file() {
    for seed in 0..3 {
        let speech = speech_under(&film_cues(700 + seed, DURATION_MS), 1.0, 0.0, 710 + seed);
        let pool = pool_for(&film_cues(720 + seed, DURATION_MS), Some(DURATION_MS));
        for i in 0..8 {
            pool.add_candidate(&format!("decoy{i}"), &film_cues(730 + seed * 10 + i, DURATION_MS));
        }
        assert!(replay(&pool, &speech, None).is_none(), "false switch with seed {seed}");
    }
}

fn vocabulary() -> Vec<String> {
    let syllables = ["ka", "lo", "mir", "den", "sa", "tor", "vel", "ni", "ra", "bex"];
    (0..600).map(|i| format!("{}{}{}", syllables[i % 10], syllables[(i / 10) % 10], syllables[(i / 100) % 10])).collect()
}

fn script(random: &mut KotlinRandom, lines: usize) -> Vec<Cue> {
    let words = vocabulary();
    let mut t = 20_000;
    (0..lines)
        .map(|_| {
            let count = 3 + random.index(5);
            let text: Vec<&str> = (0..count).map(|_| words[random.index(words.len())].as_str()).collect();
            let length = 1_200 + random.long(2_500);
            let cue = (t, t + length, text.join(" "));
            t += length + 500 + random.long(3_000);
            cue
        })
        .collect()
}

fn hear(cues: &[Cue], shift_sec: f64, random: &mut KotlinRandom) -> Vec<HeardWord> {
    let mut out = Vec::new();
    for (line, (start, end, text)) in cues.iter().enumerate() {
        let words: Vec<&str> = text.split(' ').collect();
        for (k, word) in words.iter().enumerate() {
            if random.float() < 0.3 {
                continue;
            }
            let t = (start + (end - start) * k as i64 / words.len() as i64) as f64 / 1_000.0
                + shift_sec
                + random.double(-0.15, 0.15);
            out.push(HeardWord::new(t, *word, line as i32));
        }
    }
    out
}

fn with_text(cues: &[Cue], delta: i64, text: &str) -> Vec<Cue> {
    cues.iter().map(|(a, b, _)| (a + delta, b + delta, text.to_string())).collect()
}

/// Lines heard at sampled places several minutes apart, so the reference's rate is known.
fn sampled(words: Vec<HeardWord>) -> Vec<HeardWord> {
    words.into_iter().filter(|w| w.segment < 6 || (40..=45).contains(&w.segment) || w.segment >= 84).collect()
}

#[test]
fn recognised_words_settle_a_translated_file_at_once() {
    let mut random = KotlinRandom::new(800);
    let english = script(&mut random, 90);
    let words = sampled(hear(&english, 5.0, &mut random));
    let chosen = with_text(&script(&mut KotlinRandom::new(801), 90), 0, "linie");
    let pool = pool_for(&chosen, None);
    pool.add_reference("english", &english);
    for i in 0..3 {
        let decoy = with_text(&script(&mut KotlinRandom::new(810 + i), 90), 0, "linie");
        pool.add_candidate(&format!("decoy{i}"), &decoy);
    }
    pool.add_candidate("good", &with_text(&english, -4_200, "linie tradusa"));

    let winner = pool.update(&SpeechTimeline::new(), Some(&words), 0).expect("a winner");
    assert_eq!("good", winner.key);
    let shift = winner.model.segments[0].shift_ms;
    assert!((shift - 9_200.0).abs() < 80.0, "shift {shift}");
}

#[test]
fn chosen_file_that_fits_the_recognised_reference_is_synced_directly() {
    let mut random = KotlinRandom::new(820);
    let english = script(&mut random, 90);
    let words = sampled(hear(&english, 5.0, &mut random));
    let chosen = with_text(&english, -4_200, "linie tradusa");
    let pool = pool_for(&chosen, None);
    pool.add_reference("english", &english);
    for i in 0..3 {
        let decoy = with_text(&script(&mut KotlinRandom::new(830 + i), 90), 0, "linie");
        pool.add_candidate(&format!("decoy{i}"), &decoy);
    }
    let winner = pool.update(&SpeechTimeline::new(), Some(&words), 0).expect("a winner");
    assert!(winner.chosen, "the chosen subtitle itself fits");
    let shift = winner.model.segments[0].shift_ms;
    assert!((shift - 9_200.0).abs() < 80.0, "shift {shift}");
    assert!(pool.finished());
}

#[test]
fn chosen_file_is_never_stretched_by_a_tenth_of_a_percent() {
    let mut random = KotlinRandom::new(840);
    let words_list = vocabulary();
    let mut t = 20_000;
    let english: Vec<Cue> = (0..560)
        .map(|_| {
            let count = 2 + random.index(3);
            let text: Vec<&str> = (0..count).map(|_| words_list[random.index(words_list.len())].as_str()).collect();
            let length = 800 + random.long(700);
            let cue = (t, t + length, text.join(" "));
            t += length + 300 + random.long(700);
            cue
        })
        .collect();
    let words: Vec<HeardWord> = hear(&english, 5.0, &mut random)
        .into_iter()
        .filter(|w| w.segment < 20 || (270..=300).contains(&w.segment) || w.segment >= 540)
        .collect();
    let chosen: Vec<Cue> = english
        .iter()
        .map(|(a, b, _)| {
            ((*a as f64 / 1.001) as i64 - 4_200, (*b as f64 / 1.001) as i64 - 4_200, "linie".to_string())
        })
        .collect();
    let pool = pool_for(&chosen, None);
    pool.add_reference("english", &english);
    pool.add_candidate("decoy", &with_text(&script(&mut KotlinRandom::new(850), 400), 0, "linie"));
    if let Some(winner) = pool.update(&SpeechTimeline::new(), Some(&words), 0) {
        assert_eq!(1, winner.model.segments.len());
        assert_eq!(1.0, winner.model.segments[0].scale, "{:?}", winner.model.segments);
    }
}

#[test]
fn regional_variants_that_are_separate_translations_get_their_own_key() {
    let expected: [(&str, &[&str]); 6] = [
        ("por-BR", &["pt-BR", "pt_br", "PT-BR", "pob", "pb", "por-BR", "Portuguese (Brazil)",
            "Portuguese (Brazilian)", "Portuguese - Brazil", "Portuguese (BR)"]),
        ("por", &["pt", "pt-PT", "pt_PT", "por", "Portuguese", "Portuguese (Portugal)", "Portuguese (European)"]),
        ("spa-419", &["es-419", "es_419", "es-MX", "es-LA", "spl", "ea", "Spanish (Latin America)",
            "Spanish (LA)", "Spanish (Latino)"]),
        ("spa", &["es", "es-ES", "spa", "spn", "sp", "Spanish", "Spanish (Spain)", "Spanish (EU)"]),
        ("zho-Hant", &["zh-Hant", "zh-TW", "zh-HK", "zh-Hant-TW", "zht", "chi-tw", "Chinese (Traditional)",
            "Chinese (Taiwan)", "Chinese (Hong Kong)"]),
        ("zho", &["zh", "zh-Hans", "zh-CN", "zh-Hans-HK", "chi", "zho", "zhs", "chi-cn", "Chinese",
            "Chinese (Simplified)"]),
    ];
    for (key, labels) in expected {
        for label in labels {
            assert_eq!(Some(key), language_key(Some(*label)).as_deref(), "{label}");
        }
    }
}

#[test]
fn other_regions_still_share_the_language() {
    let expected: [(&str, &[&str]); 4] = [
        ("eng", &["en", "en-US", "en-GB", "eng", "English", "English (SDH)"]),
        ("fra", &["fr", "fr-CA", "fre", "fra", "French"]),
        ("ron", &["ro", "rum", "Romanian"]),
        ("deu", &["de", "de-AT", "ger", "German"]),
    ];
    for (key, labels) in expected {
        for label in labels {
            assert_eq!(Some(key), language_key(Some(*label)).as_deref(), "{label}");
        }
    }
    assert_eq!(None, language_key(None));
    assert_eq!(None, language_key(Some("  ")));
}
