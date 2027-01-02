//! Ports of AudioSyncLockReliabilityTest, AudioSyncDiagnosticsTest, SpotSamplingTest and
//! SubtitleCandidatePoolTest.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::asr::{AsrSyncEngine, HeardWord, SpeechSegmenter, SpeechToText};
use super::audio_sync_platform::kround;
use super::audio_sync_tracker::{
    is_lockable, joint_lock, prepare_joint_starts, rival_rate, AudioSyncTracker, Outcome, SubtitleSyncModel,
    SubtitleSyncSegment, ACCEPT_SEPARATION, MAX_ANALYSIS_FRAMES,
};
use super::dialogue_spot_planner;
use super::silero_vad::{self, SileroVad};
use super::speech_analyzer::SpeechAnalyzer;
use super::speech_timeline::{SpeechSegment, SpeechTimeline, DEFAULT_JOIN_GAP_FRAMES, FRAME_DURATION_MS};
use super::subtitle_audio_aligner::{self, JointMatch, JointStarts, PreparedSpeech, CANDIDATE_SCALES, DETECTOR_BIAS_MS};
use super::subtitle_candidate_pool::{agreement, language_key, SubtitleCandidatePool, Winner};
use super::subtitle_speech_track::{Cue, SubtitleSpeechTrack};
use super::tests_asr::{frame_of as frames_of, hear, script_with as script, track_of, vocabulary};
use crate::core::random::KotlinRandom;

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
    assert_eq!(2, timeline.known_frame_count());
    assert_eq!(vec![0.0, 1.0], timeline.snapshot(100, 102));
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
        for index in 0..(6 * rate as usize / frames) {
            let time_us = 240_000_000 + index as i64 * frames as i64 * 1_000_000 / rate as i64;
            analyzer.accept(&samples, rate, time_us);
        }
        assert_eq!(1, analyzer.starts, "{frames}-frame buffers at {rate} Hz");
        assert!(timeline.known_frame_count() > 178, "short PCM never got past warm-up at {rate} Hz");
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
    assert!(everything(&timeline).iter().any(|p| *p > 0.0));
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
    let words = sampled(hear(&english, 5.0, &mut random, english.len()));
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
    let words = sampled(hear(&english, 5.0, &mut random, english.len()));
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
    let words: Vec<HeardWord> = hear(&english, 5.0, &mut random, english.len())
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

// Tests of the speech-and-line-starts matching.

fn hear_range(from: &SpeechTimeline, to: &SpeechTimeline, first: i32, end: i32) {
    for (i, p) in from.snapshot(first, end).into_iter().enumerate() {
        if !p.is_nan() {
            to.record(first + i as i32, p);
        }
    }
}

fn all_of(timeline: &SpeechTimeline) -> Vec<SpeechSegment> {
    timeline.segments(0, i32::MAX, DEFAULT_JOIN_GAP_FRAMES, MAX_ANALYSIS_FRAMES)
}

fn full_search(segments: &[SpeechSegment]) -> PreparedSpeech {
    subtitle_audio_aligner::prepare(segments, -60_000.0, 60_000.0, DETECTOR_BIAS_MS).expect("speech")
}

fn scenes(audio: &SpeechTimeline) -> Vec<SpeechSegment> {
    [2_000, 63_000, 140_000].map(|first| SpeechSegment::new(first, audio.snapshot(first, first + 1_875))).to_vec()
}

#[test]
fn weak_distant_overlap_needs_speech_starts_even_when_the_halves_agree() {
    let cues = synthetic_cues(188, 8 * 60_000);
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let heard = all_of(&speech_under(&cues, 1.0, 40_000.0, 189));
    let mut estimate = full_search(&heard).estimate(&track, &CANDIDATE_SCALES, None, None).unwrap();
    estimate.peak = 0.50;
    let frames: i32 = heard.iter().map(SpeechSegment::known_frames).sum();
    assert!(is_lockable(&estimate, &heard, frames, &track, None));
    // Same normalised overlap and offsets, without the distinct speech attacks.
    let flat: Vec<SpeechSegment> = heard
        .iter()
        .map(|part| {
            SpeechSegment::new(part.from_frame, part.probabilities.iter().map(|p| 0.4 + 0.05 * p).collect())
        })
        .collect();
    assert!(!is_lockable(&estimate, &flat, frames, &track, None));
}

#[test]
fn sparse_dialogue_confirms_after_more_scenes_arrive() {
    let starts = [0, 40_000, 95_000, 130_000];
    let mut random = KotlinRandom::new(185);
    let mut cues: Vec<Cue> = Vec::new();
    for frame in starts {
        for line in 0..5 {
            let t = frame as i64 * 32 + 3_000 + line * 10_000 + random.long(4_000);
            cues.push((t, t + 2_500, format!("line {line}")));
        }
    }
    let full = speech_under(&cues, 1.0, 2_000.0, 186);
    let heard = SpeechTimeline::new();
    let mut tracker = AudioSyncTracker::new(track_of(&cues));
    let pool = pool_for(&synthetic_cues(187, 90 * 60_000), None);
    assert!(pool.add_candidate("matching", &cues));
    for frame in &starts[..3] {
        hear_range(&full, &heard, *frame, frame + 1_875);
    }
    let Outcome::Locked(model, estimate) = tracker.update(&heard, 0) else { panic!("no sparse match") };
    assert_eq!(Some(estimate), tracker.last_estimate);
    assert_eq!(1.0, estimate.scale);
    assert!((estimate.shift_ms - 2_000.0).abs() < 150.0);
    let winner = pool.update(&heard, None, 0).expect("a winner");
    assert_eq!("matching", winner.key);
    assert_eq!(model.segments, winner.model.segments);
}

#[test]
fn speech_and_line_starts_recover_rate_and_delay_across_distant_scenes() {
    let cues = synthetic_cues(180, 90 * 60_000);
    let (scale, shift) = (25.0 / 23.976, -14_200.0);
    let segments = scenes(&speech_under(&cues, scale, shift, 181));
    let mut speech = full_search(&segments);
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let mut shared = prepare_joint_starts(&segments).unwrap();
    let fit = joint_lock(&mut speech, &mut shared, &track).expect("a joint lock");
    assert_eq!(scale, fit.scale);
    assert!((fit.shift_ms - shift).abs() < 120.0, "{fit:?}");
    let other = SubtitleSpeechTrack::from_cues(&synthetic_cues(182, 90 * 60_000));
    assert!(joint_lock(&mut speech, &mut shared, &other).is_none());
    assert_eq!(fit.shift_ms, joint_lock(&mut speech, &mut shared, &track).unwrap().shift_ms);
    let early = &segments[..2];
    // Two scenes are too little audio for this search.
    assert!(prepare_joint_starts(early).is_none());
}

#[test]
fn joint_search_leaves_small_drift_with_large_offsets_to_the_ordinary_tracker() {
    let cues = synthetic_cues(180, 90 * 60_000);
    let scale = 23.976 / 24.0;
    let segments = scenes(&speech_under(&cues, scale, 20_000.0, 181));
    let mut speech = full_search(&segments);
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let mut starts = prepare_joint_starts(&segments).unwrap();
    assert_eq!(scale, speech.joint_match(&track, &mut starts, false).unwrap().scale);
    assert!(joint_lock(&mut speech, &mut starts, &track).is_none());
}

#[test]
fn a_match_confined_to_one_scene_cannot_confirm_the_whole_file() {
    let cues = synthetic_cues(183, 30 * 60_000);
    let audio = speech_under(&cues, 1.0, 4_000.0, 184);
    let segments =
        vec![SpeechSegment::new(0, audio.snapshot(0, 4_000)), SpeechSegment::new(40_000, vec![0.0; 1_000])];
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let mut starts = prepare_joint_starts(&segments).unwrap();
    assert!(joint_lock(&mut full_search(&segments), &mut starts, &track).is_none());
}

#[test]
fn repeated_dialogue_with_several_equally_good_offsets_does_not_confirm() {
    let cues: Vec<Cue> = (0..1_000).map(|i| (i * 4_000, i * 4_000 + 1_600, "repeat".to_string())).collect();
    let segments = [5_000, 41_000, 85_000]
        .map(|first| {
            let p = (0..1_875).map(|i| if (6..=55).contains(&(i % 125)) { 1.0 } else { 0.0 }).collect();
            SpeechSegment::new(first, p)
        })
        .to_vec();
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let mut starts = prepare_joint_starts(&segments).unwrap();
    assert!(joint_lock(&mut full_search(&segments), &mut starts, &track).is_none());
}

#[test]
fn batched_scales_match_direct_scoring_across_gaps() {
    let cues = synthetic_cues(91, 5 * 60_000);
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let audio = speech_under(&cues, 1.0, 700.0, 92);
    for gap_count in [0, 1, 7, 8, 15] {
        let mut p = audio.snapshot(0, 6_000);
        for i in 0..gap_count {
            p[100 + i * 350..130 + i * 350].fill(f32::NAN);
        }
        let segments = [SpeechSegment::new(0, p)];
        let mut wide = full_search(&segments);
        let mut narrow =
            subtitle_audio_aligner::prepare(&segments, -2_000.0, 2_000.0, DETECTOR_BIAS_MS).unwrap();
        let expected = narrow.estimate(&track, &CANDIDATE_SCALES, None, None).unwrap();
        let actual = wide.estimate(&track, &CANDIDATE_SCALES, Some(-2_000.0), Some(2_000.0)).unwrap();
        assert_eq!(expected.scale, actual.scale);
        assert!((expected.shift_ms - actual.shift_ms).abs() < 1e-6);
        assert!((expected.peak - actual.peak).abs() < 1e-9);
        assert!((expected.separation - actual.separation).abs() < 1e-9);
    }
}

#[test]
fn fallback_keeps_raw_scores_and_uses_the_current_files_line_starts() {
    let mut random = KotlinRandom::new(523);
    let cues: Vec<Cue> = (0..80)
        .map(|i| {
            let start = i * 2_500 + random.long(800);
            (start, start + 600 + random.long(900), "dialogue".to_string())
        })
        .collect();
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let other = SubtitleSpeechTrack::from_cues(&moved(&cues, 10_000));
    let shift = 1_500.0;
    let mut samples = vec![0.02f32; (205_000.0 / FRAME_DURATION_MS) as usize];
    for (start, end) in track.starts_ms.iter().zip(&track.ends_ms) {
        let from = ((*start as f64 + shift + DETECTOR_BIAS_MS) / FRAME_DURATION_MS) as usize;
        let to = from + ((end - start) as f64 / FRAME_DURATION_MS) as usize;
        samples[from..to].fill(0.9);
    }
    let segments = [SpeechSegment::new(0, samples)];
    let mut speech = full_search(&segments);
    let rises = subtitle_audio_aligner::smooth_starts(&segments);
    let prepared = full_search(&rises);
    let mut starts = JointStarts { rises, prepared };
    let raw = speech.joint_match(&track, &mut starts, false).unwrap();
    let first = speech.joint_match(&track, &mut starts, true).unwrap();
    let second = speech.joint_match(&other, &mut starts, true).unwrap();
    assert!((first.shift_ms - shift).abs() < 150.0);
    assert!((second.shift_ms - (shift - 10_000.0)).abs() < 150.0);
    let again = speech.joint_match(&track, &mut starts, false).unwrap();
    assert_eq!(format!("{raw:?}"), format!("{again:?}"));
}

#[test]
fn projected_coverage_merges_overlapping_lines_and_accounts_for_rate_and_offset() {
    let lines: [(i64, i64); 4] = [(0, 3_000), (2_000, 4_000), (40_000, 43_000), (90_000, 91_000)];
    let cues = |map: &dyn Fn(i64) -> i64| -> Vec<Cue> {
        lines.iter().map(|(a, b)| (map(*a), map(*b), "a".to_string())).collect()
    };
    let target = SubtitleSpeechTrack::from_cues(&cues(&|t| t));
    let translated = SubtitleSpeechTrack::from_cues(&cues(&|t| (t + 5_000) * 24 / 25));
    let original = JointMatch {
        scale: 1.0,
        shift_ms: 0.0,
        overlap: 0.0,
        onset: 0.0,
        margin: 0.0,
        family_margin: 0.0,
        overlap_loss: 0.0,
        onset_loss: 0.0,
    };
    let corrected = JointMatch { scale: 25.0 / 24.0, shift_ms: -5_000.0, ..original };
    assert!((agreement(&target, &original, &translated, &corrected) - 1.0).abs() < 1e-8);
    assert!(agreement(&target, &original, &translated, &original) < 0.2);
    // Cues of 20 s and more are dropped, so a solid hour of dialogue is many short lines.
    let continuous: Vec<Cue> = (0..10).map(|i| (i * 10_000, (i + 1) * 10_000, "a".to_string())).collect();
    let continuous = SubtitleSpeechTrack::from_cues(&continuous);
    assert_eq!(0.0, agreement(&target, &original, &continuous, &original));
    let empty = SubtitleSpeechTrack::from_cues(&[]);
    assert_eq!(0.0, agreement(&target, &original, &empty, &original));
}

#[test]
fn sparse_dialogue_needs_consistent_starts_before_confirming_a_pal_conversion() {
    let (scale, shift) = (25.0 / 23.976, 1_600.0);
    let scene_starts: [i64; 3] = [60_000, 590_000, 1_410_000];
    let mut random = KotlinRandom::new(5231);
    let mut cues: Vec<Cue> = Vec::new();
    for scene in scene_starts {
        for i in 0..4 {
            let start = scene + i * 10_000 + random.long(5_000);
            cues.push((start, start + 1_500 + random.long(1_500), "line".to_string()));
        }
    }
    let speech = speech_under(&cues, scale, shift, 5232);
    let mut tracker = AudioSyncTracker::new(track_of(&cues));
    let heard = SpeechTimeline::new();
    for scene in scene_starts {
        let first = ((scene as f64 * scale - 5_000.0) / FRAME_DURATION_MS) as i32;
        hear_range(&speech, &heard, first, first + (60_000.0 / FRAME_DURATION_MS) as i32);
        tracker.update(&heard, 0);
        if scene != scene_starts[2] {
            assert!(tracker.model.is_none());
        }
    }
    let segment = tracker.model.as_ref().expect("a lock").segments[0];
    assert_eq!(scale, segment.scale);
    assert!((segment.shift_ms - shift).abs() < 150.0);
}

fn dense_cues(seed: i32, duration_ms: i64) -> Vec<Cue> {
    let mut random = KotlinRandom::new(seed);
    let mut cues = Vec::new();
    let mut t = 5_000;
    while t < duration_ms {
        let length = 4_000 + random.long(3_000);
        cues.push((t, t + length, format!("line {}", cues.len())));
        let bound = if random.index(8) == 0 { 3_000 } else { 300 };
        t += length + 100 + random.long(bound);
    }
    cues
}

fn frames_in(ms: i64) -> i32 {
    (ms as f64 / FRAME_DURATION_MS) as i32
}

#[test]
fn a_silent_opening_with_spotted_dialogue_restores_separation_and_locks() {
    let shift = 8_500.0;
    let cues: Vec<Cue> = dense_cues(801, 75 * 60_000).into_iter().filter(|c| c.0 >= 5 * 60_000).collect();
    let speech = speech_under(&cues, 1.0, shift, 802);
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let heard = SpeechTimeline::new();
    for f in 0..frames_in(90_000) {
        heard.record(f, 0.02);
    }
    for start in [15 * 60_000, 40 * 60_000, 65 * 60_000] {
        hear_range(&speech, &heard, frames_in(start), frames_in(start) + frames_in(30_000));
    }
    let segments = all_of(&heard);
    let global = full_search(&segments).estimate(&track, &CANDIDATE_SCALES, None, None).unwrap();
    let within = subtitle_audio_aligner::prepare_centered(&segments, -60_000.0, 60_000.0, DETECTOR_BIAS_MS, true)
        .unwrap()
        .estimate(&track, &CANDIDATE_SCALES, None, None)
        .unwrap();
    assert!(within.separation > global.separation, "{within:?} {global:?}");
    let mut tracker = AudioSyncTracker::new(track_of(&cues));
    tracker.update(&heard, 90_000);
    let segment = tracker.model.as_ref().expect("a lock").segments[0];
    assert_eq!(1.0, segment.scale);
    assert!((segment.shift_ms - shift).abs() < 150.0, "{segment:?}");
}

#[test]
fn one_speech_rich_stretch_cannot_confirm_itself() {
    let cues: Vec<Cue> = synthetic_cues(901, 30 * 60_000)
        .into_iter()
        .filter(|c| (10 * 60_000..=25 * 60_000).contains(&c.0))
        .collect();
    let speech = speech_under(&cues, 1.0, 3_200.0, 902);
    let track = SubtitleSpeechTrack::from_cues(&cues);
    let heard = SpeechTimeline::new();
    for f in 0..frames_in(90_000) {
        heard.record(f, 0.01);
    }
    for silent in [5 * 60_000, 25 * 60_000] {
        for i in 0..frames_in(30_000) {
            heard.record(frames_in(silent) + i, 0.01);
        }
    }
    let active = frames_in(15 * 60_000);
    hear_range(&speech, &heard, active, active + frames_in(30_000));
    let segments = all_of(&heard);
    let known: i32 = segments.iter().map(SpeechSegment::known_frames).sum();
    let estimate = full_search(&segments).estimate(&track, &[1.0], None, None).unwrap();
    assert!(!is_lockable(&estimate, &segments, known, &track, None));
}

#[test]
fn refining_does_not_jump_more_than_a_second_onto_an_adjacent_line() {
    let cues = synthetic_cues(951, 10 * 60_000);
    let frames = frames_in(3 * 60_000);
    let live = SpeechTimeline::new();
    hear_range(&speech_under(&cues, 1.0, 0.0, 952), &live, 0, frames);
    let mut tracker = AudioSyncTracker::new(track_of(&cues));
    tracker.update(&live, 3 * 60_000);
    let segment = tracker.model.as_ref().expect("a first lock").segments[0];
    assert!(segment.shift_ms.abs() < 120.0);
    let shifted = SpeechTimeline::new();
    hear_range(&speech_under(&cues, 1.0, 1_250.0, 953), &shifted, 0, frames);
    let outcome = tracker.update(&shifted, 3 * 60_000);
    assert!(!matches!(outcome, Outcome::Refined(..)), "{outcome:?}");
}
