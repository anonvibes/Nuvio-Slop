//! Ports of AsrMatchingTest and AsrRateAndStepTest (recognition is faked; no speech model is loaded).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::asr::subtitle_bridge;
use super::asr::{AsrLock, AsrSyncEngine, BridgeFit, HeardWord, ReferenceSubtitle, SpeechToText, WordAnchorMatcher};
use super::asr::word_anchor_matcher::MAX_SHIFT_SEC;
use super::silero_vad::CHUNK_SAMPLES;
use super::speech_timeline::{SpeechTimeline, FRAME_DURATION_MS};
use super::subtitle_audio_aligner::DETECTOR_BIAS_MS;
use super::subtitle_speech_track::{Cue, SubtitleSpeechTrack};
use super::test_random::KotlinRandom;

struct Fake<F>(F);

impl<F: Fn(&[f32]) -> Vec<(f64, String)> + Send + Sync> SpeechToText for Fake<F> {
    fn transcribe(&self, samples: &[f32]) -> anyhow::Result<Vec<(f64, String)>> {
        Ok((self.0)(samples))
    }
}

fn recognizer(f: impl Fn(&[f32]) -> Vec<(f64, String)> + Send + Sync + 'static) -> Option<Arc<dyn SpeechToText>> {
    Some(Arc::new(Fake(f)))
}

type Locks = Arc<Mutex<Vec<AsrLock>>>;

fn engine_on(timeline: SpeechTimeline) -> (Arc<AsrSyncEngine>, Locks) {
    let locks: Locks = Arc::new(Mutex::new(Vec::new()));
    let seen = locks.clone();
    let engine = AsrSyncEngine::new(Arc::new(timeline), Box::new(move |lock| seen.lock().push(lock)), Arc::new(|_: &str| {}));
    (engine, locks)
}

/// Waits until `done` or the time is up.
fn wait_for(limit: Duration, done: impl Fn() -> bool) {
    let deadline = Instant::now() + limit;
    while !done() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn track_of(cues: &[Cue]) -> Arc<SubtitleSpeechTrack> {
    Arc::new(SubtitleSpeechTrack::from_cues(cues))
}

fn align(target: &[Cue], reference: &[Cue]) -> Option<BridgeFit> {
    subtitle_bridge::align(&SubtitleSpeechTrack::from_cues(target), &SubtitleSpeechTrack::from_cues(reference))
}

/// Audio of one line: its number is carried in the samples so the fake recogniser knows it.
fn segment(tag: i32) -> Vec<f32> {
    vec![tag as f32; CHUNK_SAMPLES * 10]
}

fn frame_of(ms: i64) -> i32 {
    (ms as f64 / FRAME_DURATION_MS) as i32
}

fn vocabulary() -> Vec<String> {
    let syllables = ["ka", "lo", "mir", "den", "sa", "tor", "vel", "ni", "ra", "bex"];
    (0..600).map(|i| format!("{}{}{}", syllables[i % 10], syllables[(i / 10) % 10], syllables[(i / 100) % 10])).collect()
}

fn line_from(random: &mut KotlinRandom, words: &[String], t: &mut i64) -> Cue {
    let count = 3 + random.index(5);
    let text: Vec<&str> = (0..count).map(|_| words[random.index(words.len())].as_str()).collect();
    let length = 1_200 + random.long(2_500);
    let cue = (*t, *t + length, text.join(" "));
    *t += length + 500 + random.long(3_000);
    cue
}

fn script(seed: i32, lines: usize) -> Vec<Cue> {
    let mut random = KotlinRandom::new(seed);
    script_with(&mut random, lines)
}

fn script_with(random: &mut KotlinRandom, lines: usize) -> Vec<Cue> {
    let words = vocabulary();
    let mut t = 20_000;
    (0..lines).map(|_| line_from(random, &words, &mut t)).collect()
}

fn hear(cues: &[Cue], shift_sec: f64, random: &mut KotlinRandom, up_to: usize) -> Vec<HeardWord> {
    let mut out = Vec::new();
    for (line, (start, end, text)) in cues.iter().take(up_to).enumerate() {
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

fn retext(cues: &[Cue], text: &str) -> Vec<Cue> {
    cues.iter().map(|(a, b, _)| (*a, *b, text.to_string())).collect()
}

/// Words of line `index` of `media`, as (seconds from the segment start, word).
fn words_of(media: &[Cue], index: usize, jitter: Option<&Mutex<KotlinRandom>>, dropped: f32) -> Vec<(f64, String)> {
    let (start, end, text) = &media[index];
    let segment_start = frame_of(*start) as f64 * FRAME_DURATION_MS / 1_000.0;
    let words: Vec<&str> = text.split(' ').collect();
    let mut out = Vec::new();
    for (k, word) in words.iter().enumerate() {
        let mut t = (start + (end - start) * k as i64 / words.len() as i64) as f64 / 1_000.0;
        if let Some(random) = jitter {
            let mut random = random.lock();
            if dropped > 0.0 && random.float() < dropped {
                continue;
            }
            t += random.double(-0.1, 0.1);
        }
        out.push((t - segment_start, word.to_string()));
    }
    out
}

/// Clean speech exactly where `cues` are, up to `heard_ms`.
fn speech(cues: &[Cue], heard_ms: i64) -> SpeechTimeline {
    let timeline = SpeechTimeline::new();
    let last = cues.iter().map(|c| c.1).max().unwrap_or(0);
    let frames = frame_of((last + 30_000).min(heard_ms)) as usize;
    let mut speaking = vec![false; frames];
    for (a, b, _) in cues {
        let from = ((*a as f64 + DETECTOR_BIAS_MS) / FRAME_DURATION_MS) as usize;
        let to = ((*b as f64 + DETECTOR_BIAS_MS) / FRAME_DURATION_MS) as usize;
        for f in from..to.min(frames) {
            speaking[f] = true;
        }
    }
    for (f, speech) in speaking.iter().enumerate() {
        timeline.record(f as i32, if *speech { 0.9 } else { 0.05 });
    }
    timeline
}

#[test]
fn locks_within_a_few_lines() {
    let mut random = KotlinRandom::new(1);
    let cues = script_with(&mut random, 60);
    let matcher = WordAnchorMatcher::new(&cues);
    let fit = matcher.fit(&hear(&cues, 7.3, &mut random, 6)).expect("a fit");
    assert!(fit.is_confident(), "{fit:?}");
    assert!((fit.shift_sec - 7.3).abs() < 0.3, "shift {}", fit.shift_sec);
}

#[test]
fn votes_built_once_give_the_same_fits_as_the_words() {
    let mut random = KotlinRandom::new(5);
    let cues = script_with(&mut random, 400);
    let matcher = WordAnchorMatcher::new(&cues);
    let heard = hear(&cues, -4.1, &mut random, 400);
    let votes = matcher.votes(&heard);
    let fit = matcher.fit_votes(&votes, MAX_SHIFT_SEC).expect("a fit");
    assert!(fit.is_confident() && (fit.shift_sec + 4.1).abs() < 0.3, "{fit:?}");
    assert_eq!(matcher.fit(&heard), Some(fit));
    assert_eq!(matcher.local_fits(&heard, fit.scale), matcher.local_fits_votes(&votes, fit.scale));
    assert_eq!(matcher.fit_by_place(&heard, fit.scale), matcher.fit_by_place_votes(&votes, fit.scale));
}

#[test]
fn frame_rate_is_found_from_words_heard_late_in_the_film() {
    let mut random = KotlinRandom::new(11);
    let cues: Vec<Cue> = (0..900i64)
        .map(|line| {
            let start = 20_000 + line * 5_000;
            (start, start + 3_000, format!("word{line}a word{line}b word{line}c word{line}d"))
        })
        .collect();
    let scale = 23.976 / 25.0;
    let mut heard = Vec::new();
    for (line, (start, end, text)) in cues.iter().enumerate().filter(|(_, c)| (1_800_000..=2_400_000).contains(&c.0)) {
        let words: Vec<&str> = text.split(' ').collect();
        for (k, word) in words.iter().enumerate() {
            if random.float() < 0.3 {
                continue;
            }
            let sub = (start + (end - start) * k as i64 / words.len() as i64) as f64 / 1_000.0;
            heard.push(HeardWord::new(sub * scale + random.double(-0.15, 0.15), *word, line as i32));
        }
    }
    let fit = WordAnchorMatcher::new(&cues).fit(&heard).expect("a fit");
    assert!((fit.scale - scale).abs() < 1e-9, "{fit:?}");
    assert!(fit.is_confident(), "{fit:?}");
    assert!(fit.shift_sec.abs() < 0.3, "shift {}", fit.shift_sec);
}

#[test]
fn recognition_runs_ahead_of_expected_references_and_stops_when_useless() {
    let cues = script(12, 30);
    let recognised = Arc::new(AtomicUsize::new(0));
    let (engine, _) = engine_on(SpeechTimeline::new());
    let count = recognised.clone();
    engine.set_recognizer(recognizer(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        Vec::new()
    }));
    engine.start_session(track_of(&cues), Vec::new());
    let seen = || recognised.load(Ordering::SeqCst);
    engine.offer_segment(100, segment(100), false);
    pause(300);
    assert_eq!(0, seen(), "no reference and none expected: not recognised");
    engine.expect_references(60_000);
    wait_for(Duration::from_secs(5), || seen() >= 1);
    assert_eq!(1, seen(), "recognised without waiting for a reference");
    engine.add_reference(ReferenceSubtitle::new("en", &cues, None));
    engine.set_listening(false);
    engine.offer_segment(200, segment(200), false);
    pause(300);
    assert_eq!(1, seen(), "not listening: speech is not kept");
    engine.set_listening(true);
    engine.offer_segment(300, segment(300), false);
    wait_for(Duration::from_secs(5), || seen() >= 2);
    engine.release();
    assert_eq!(2, seen());
}

#[test]
fn words_heard_before_the_reference_arrives_lock_once_it_does() {
    let english = script(31, 250);
    let translation: Vec<Cue> = english.iter().map(|(a, b, _)| (a + 2_000, b + 2_000, "linie".to_string())).collect();
    let bridge = align(&translation, &english).expect("a bridge");
    let (engine, locks) = engine_on(speech(&english, i64::MAX));
    engine.start_session(track_of(&translation), Vec::new());
    engine.expect_references(60_000);
    let heard_lines: Vec<usize> = (0..english.len())
        .filter(|&i| (30..=150).contains(&(english[i].0 / 1_000)) || (500..=700).contains(&(english[i].0 / 1_000)))
        .collect();
    for &line in &heard_lines {
        engine.offer_segment(frame_of(english[line].0), segment(line as i32), true);
    }
    let recognised = Arc::new(AtomicUsize::new(0));
    let (count, media) = (recognised.clone(), english.clone());
    engine.set_recognizer(recognizer(move |samples| {
        count.fetch_add(1, Ordering::SeqCst);
        words_of(&media, samples[0] as usize, None, 0.0)
    }));
    wait_for(Duration::from_secs(30), || recognised.load(Ordering::SeqCst) >= heard_lines.len());
    assert_eq!(heard_lines.len(), recognised.load(Ordering::SeqCst), "all speech recognised before any reference");
    assert!(locks.lock().is_empty(), "nothing to match against yet");
    let heard = engine.heard_word_count();
    engine.add_reference(ReferenceSubtitle::new("en", &english, Some(bridge)));
    wait_for(Duration::from_secs(10), || locks.lock().iter().any(|l| l.is_final));
    engine.release();
    let locks = locks.lock().clone();
    let last = locks.iter().rev().find(|l| l.is_final).expect("no lock from words heard earlier");
    assert_eq!(heard_lines.len(), recognised.load(Ordering::SeqCst), "nothing recognised again");
    assert!(heard > 100, "words {heard}");
    assert!((last.segments[0].shift_ms + 2_000.0).abs() < 300.0, "{last:?}");
}

#[test]
fn recognition_stops_when_expected_references_never_arrive() {
    let recognised = Arc::new(AtomicUsize::new(0));
    let (engine, _) = engine_on(SpeechTimeline::new());
    let count = recognised.clone();
    engine.set_recognizer(recognizer(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        Vec::new()
    }));
    engine.start_session(track_of(&script(13, 30)), Vec::new());
    engine.expect_references(200);
    pause(400);
    engine.offer_segment(100, segment(100), false);
    pause(300);
    assert_eq!(0, recognised.load(Ordering::SeqCst), "recognised although no reference is coming");
    engine.expect_references(60_000);
    engine.expect_references(0);
    // The worker may have taken the queued stretch before the expectation was withdrawn.
    pause(300);
    let before = recognised.load(Ordering::SeqCst);
    assert!(before <= 1);
    engine.offer_segment(200, segment(200), false);
    pause(300);
    engine.release();
    assert_eq!(before, recognised.load(Ordering::SeqCst), "recognised after the expectation was withdrawn");
}

#[test]
fn unrelated_words_do_not_lock() {
    let matcher = WordAnchorMatcher::new(&script(2, 60));
    let heard: Vec<HeardWord> =
        (0..80).map(|i| HeardWord::new(30.0 + i as f64 * 2.5, format!("unrelated{}", i % 7), i / 3)).collect();
    let fit = matcher.fit(&heard);
    assert!(fit.map_or(true, |f| !f.is_confident()), "{fit:?}");
}

#[test]
fn bridges_translation_to_reference() {
    let english = script(3, 80);
    let translated: Vec<Cue> =
        english.iter().map(|(a, b, _)| (a - 4_200, b - 4_200, "linie tradusa aici".to_string())).collect();
    let bridge = align(&translated, &english).expect("a bridge");
    assert!((bridge.shift_sec - 4.2).abs() < 0.05, "{bridge:?}");
}

#[test]
fn bridge_rejects_unrelated_files() {
    assert!(align(&script(4, 80), &script(5, 80)).is_none());
}

#[test]
fn sampled_speech_is_recognised_first_across_places() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let (engine, _) = engine_on(SpeechTimeline::new());
    let cues = script(6, 30);
    engine.start_session(track_of(&cues), vec![ReferenceSubtitle::new("en", &cues, None)]);
    engine.on_playhead(0);
    for frame in [100, 200, 300] {
        engine.offer_segment(frame, segment(frame), false);
    }
    // Two segments sampled at one place (~30 min), one at another (~60 min).
    for frame in [56_000, 56_100, 112_000] {
        engine.offer_segment(frame, segment(frame), true);
    }
    let seen = order.clone();
    engine.set_recognizer(recognizer(move |samples| {
        seen.lock().push(samples[0] as i32);
        Vec::new()
    }));
    wait_for(Duration::from_secs(5), || order.lock().len() >= 6);
    engine.release();
    assert_eq!(vec![56_000, 112_000, 56_100, 100, 200, 300], *order.lock());
}

/// Every lock published once twelve lines near the start are recognised.
fn locks_across_frame_rates(video_matches_english: bool, heard_ms: i64) -> Vec<AsrLock> {
    let rate = 25.0 / 23.976;
    let media = script(7, 160);
    let at25: Vec<Cue> =
        media.iter().map(|(a, b, t)| ((*a as f64 / rate) as i64, (*b as f64 / rate) as i64, t.clone())).collect();
    let english = if video_matches_english { media.clone() } else { at25.clone() };
    let translated = retext(if video_matches_english { &at25 } else { &media }, "linie tradusa");
    let bridge = align(&translated, &english).expect("a bridge");
    let (engine, locks) = engine_on(speech(&media, heard_ms));
    engine.start_session(track_of(&translated), vec![ReferenceSubtitle::new("en", &english, Some(bridge))]);
    for (line, (start, _, _)) in media.iter().take(12).enumerate() {
        engine.offer_segment(frame_of(*start), segment(line as i32), false);
    }
    let recognised = Arc::new(AtomicUsize::new(0));
    let (count, lines) = (recognised.clone(), media.clone());
    let random = Mutex::new(KotlinRandom::new(8));
    engine.set_recognizer(recognizer(move |samples| {
        count.fetch_add(1, Ordering::SeqCst);
        words_of(&lines, samples[0] as usize, Some(&random), 0.0)
    }));
    wait_for(Duration::from_secs(60), || recognised.load(Ordering::SeqCst) >= 12);
    wait_for(Duration::from_secs(2), || !locks.lock().is_empty());
    let mut settled = locks.lock().len();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        pause(1_000);
        let now = locks.lock().len();
        if now == settled || Instant::now() >= deadline {
            break;
        }
        settled = now;
    }
    engine.release();
    let out = locks.lock().clone();
    out
}

#[test]
fn english_reference_at_another_frame_rate_does_not_skew_the_lock() {
    let lock = locks_across_frame_rates(false, i64::MAX).pop().expect("no lock");
    assert!((lock.scale - 1.0).abs() <= 0.002, "{lock:?}");
    assert!(lock.shift_ms.abs() < 150.0, "{lock:?}");
    assert!(!lock.is_final, "a rate chosen from a few lines stays open: {lock:?}");
}

#[test]
fn translation_at_another_frame_rate_is_corrected() {
    let lock = locks_across_frame_rates(true, i64::MAX).pop().expect("no lock");
    assert!((lock.scale - 25.0 / 23.976).abs() <= 0.002, "{lock:?}");
}

#[test]
fn little_heard_audio_never_stretches() {
    let locks = locks_across_frame_rates(true, 70_000);
    assert!(locks.iter().all(|l| l.scale == 1.0), "stretched on little evidence: {locks:?}");
    assert!(locks.is_empty(), "guessed a rate on little evidence: {locks:?}");
}

/// Every lock the engine publishes once the lines of `media` within `heard_sec` are recognised.
fn locks_from_heard_words(
    media: &[Cue],
    target: &[Cue],
    references: Vec<ReferenceSubtitle>,
    heard_sec: &[(i64, i64)],
    timeline: SpeechTimeline,
    seed: i32,
) -> Vec<AsrLock> {
    let (engine, locks) = engine_on(timeline);
    engine.start_session(track_of(target), references);
    let heard_lines: Vec<usize> = (0..media.len())
        .filter(|&i| heard_sec.iter().any(|(a, b)| (*a..=*b).contains(&(media[i].0 / 1_000))))
        .collect();
    for &line in &heard_lines {
        engine.offer_segment(frame_of(media[line].0), segment(line as i32), true);
    }
    let recognised = Arc::new(AtomicUsize::new(0));
    let (count, lines) = (recognised.clone(), media.to_vec());
    let random = Mutex::new(KotlinRandom::new(seed));
    engine.set_recognizer(recognizer(move |samples| {
        count.fetch_add(1, Ordering::SeqCst);
        words_of(&lines, samples[0] as usize, Some(&random), 0.0)
    }));
    wait_for(Duration::from_secs(60), || recognised.load(Ordering::SeqCst) >= heard_lines.len());
    pause(1_500);
    engine.release();
    let out = locks.lock().clone();
    out
}

const THREE_PLACES: [(i64, i64); 3] = [(30, 150), (500, 700), (900, 1_000)];

#[test]
fn scene_added_by_the_release_becomes_a_step() {
    let subtitle = script(9, 250);
    let media: Vec<Cue> = subtitle
        .iter()
        .map(|(a, b, t)| {
            let shift = if *a < 300_000 { 1_500 } else { 3_900 };
            (a + shift, b + shift, t.clone())
        })
        .collect();
    let target = retext(&subtitle, "linie");
    let bridge = align(&target, &subtitle).expect("a bridge");
    let references = vec![ReferenceSubtitle::new("en", &subtitle, Some(bridge))];
    let lock = locks_from_heard_words(&media, &target, references, &THREE_PLACES, speech(&media, i64::MAX), 10)
        .pop()
        .expect("no lock");
    assert!(lock.is_final, "{lock:?}");
    assert_eq!(2, lock.segments.len(), "{lock:?}");
    let (before, after) = (&lock.segments[0], &lock.segments[1]);
    assert!((before.shift_ms - 1_500.0).abs() < 150.0, "before {before:?}");
    assert!((after.shift_ms - 3_900.0).abs() < 150.0, "after {after:?}");
    assert!((after.from_media_ms - 301_500).abs() < 20_000, "step at {}", after.from_media_ms);
    assert!((before.scale - 1.0).abs() < 1e-9);
}

#[test]
fn translation_with_a_scene_the_reference_lacks_becomes_a_step() {
    let english = script(11, 250);
    let translation: Vec<Cue> = english
        .iter()
        .map(|(a, b, _)| {
            let extra = if *a < 300_000 { 0 } else { 30_000 };
            (a + extra, b + extra, "linie".to_string())
        })
        .collect();
    let bridge = align(&translation, &english).expect("a bridge");
    let references = vec![ReferenceSubtitle::new("en", &english, Some(bridge))];
    let lock =
        locks_from_heard_words(&english, &translation, references, &THREE_PLACES, speech(&english, i64::MAX), 13)
            .pop()
            .expect("no lock");
    assert!(lock.is_final, "{lock:?}");
    assert_eq!(2, lock.segments.len(), "{lock:?}");
    let (before, after) = (&lock.segments[0], &lock.segments[1]);
    assert!(before.shift_ms.abs() < 150.0, "before {before:?}");
    assert!((after.shift_ms + 30_000.0).abs() < 150.0, "after {after:?}");
    assert!((after.from_media_ms - 300_000).abs() < 20_000, "step at {}", after.from_media_ms);
}

#[test]
fn translation_offset_where_the_words_are_heard_wins() {
    let english = script(12, 250);
    let translation: Vec<Cue> = english
        .iter()
        .map(|(a, b, _)| {
            let extra = if *a < 780_000 { 0 } else { 30_000 };
            (a + extra, b + extra, "linie".to_string())
        })
        .collect();
    let bridge = align(&translation, &english).expect("a bridge");
    assert!(bridge.shift_sec.abs() < 1.0, "{bridge:?}");
    let references = vec![ReferenceSubtitle::new("en", &english, Some(bridge))];
    let lock =
        locks_from_heard_words(&english, &translation, references, &[(830, 1_050)], speech(&english, i64::MAX), 13)
            .pop()
            .expect("no lock");
    let delay = lock.segments.last().unwrap().shift_ms;
    assert!((delay + 30_000.0).abs() < 150.0, "{lock:?}");
}

#[test]
fn ambiguous_bridge_is_not_confirmed_without_corroboration() {
    let english = script(21, 250);
    let translation = retext(&english, "linie");
    let wrong = BridgeFit { scale: 1.0, shift_sec: 2.0, peak: 0.6, prominence: 0.2 };
    let references = vec![ReferenceSubtitle::new("en", &english, Some(wrong))];
    let locks = locks_from_heard_words(
        &english, &translation, references, &[(30, 150), (500, 700)], SpeechTimeline::new(), 23,
    );
    assert!(!locks.is_empty(), "no estimate at all");
    assert!(locks.iter().all(|l| !l.is_final), "confirmed through an uncorroborated bridge: {locks:?}");
}

#[test]
fn bridges_of_two_references_that_agree_confirm() {
    let english = script(22, 250);
    let later: Vec<Cue> = english.iter().map(|(a, b, t)| (a + 5_000, b + 5_000, t.clone())).collect();
    let translation = retext(&english, "linie");
    let references = [&english, &later]
        .iter()
        .enumerate()
        .map(|(index, cues)| {
            let bridge = align(&translation, cues).expect("a bridge");
            ReferenceSubtitle::new(format!("en{index}"), cues, Some(bridge))
        })
        .collect();
    let locks = locks_from_heard_words(
        &english, &translation, references, &[(30, 150), (500, 700)], SpeechTimeline::new(), 23,
    );
    let last = locks.iter().rev().find(|l| l.is_final).expect("not confirmed");
    assert!(last.segments[0].shift_ms.abs() < 300.0, "{last:?}");
}

// AsrRateAndStepTest: words heard densely around the playhead plus a few sampled spots.

fn long_script(seed: i32, until_ms: i64) -> Vec<Cue> {
    let syllables = ["ka", "lo", "mi", "ra", "te", "su", "no", "vi", "pe", "do"];
    let words: Vec<String> = (0..1_000)
        .map(|i| format!("{}{}{}", syllables[i % 10], syllables[(i / 10) % 10], syllables[(i / 100) % 10]))
        .collect();
    let mut random = KotlinRandom::new(seed);
    let mut t = 20_000;
    let mut out = Vec::new();
    while t < until_ms {
        out.push(line_from(&mut random, &words, &mut t));
    }
    out
}

/// Short sampled spots, as on a high-bitrate stream: only a few lines each.
const SPOTS: [(i64, i64); 4] = [(770, 778), (2_190, 2_198), (2_610, 2_618), (3_590, 3_598)];

fn last_lock(
    cues: &[Cue],
    to_media: impl Fn(f64) -> f64,
    near: (i64, i64),
    spots: &[(i64, i64)],
    seed: i32,
) -> AsrLock {
    let media: Vec<Cue> = cues
        .iter()
        .map(|(a, b, t)| {
            let at = |ms: i64| (to_media(ms as f64 / 1_000.0) * 1_000.0) as i64;
            (at(*a), at(*b), t.clone())
        })
        .collect();
    let (engine, locks) = engine_on(speech(&media, i64::MAX));
    engine.start_session(track_of(cues), vec![ReferenceSubtitle::new("en", cues, None)]);
    let offer = |range: (i64, i64), spread: bool| {
        let mut count = 0;
        for (line, cue) in media.iter().enumerate() {
            if (range.0..=range.1).contains(&(cue.0 / 1_000)) {
                engine.offer_segment(frame_of(cue.0), segment(line as i32), spread);
                count += 1;
            }
        }
        count
    };
    let mut expected: usize = spots.iter().map(|s| offer(*s, true)).sum();
    expected += offer(near, false);
    let recognised = Arc::new(AtomicUsize::new(0));
    let (count, lines) = (recognised.clone(), media.clone());
    let random = Mutex::new(KotlinRandom::new(seed));
    engine.on_playhead(near.0 * 1_000);
    engine.set_recognizer(recognizer(move |samples| {
        count.fetch_add(1, Ordering::SeqCst);
        words_of(&lines, samples[0] as usize, Some(&random), 0.3)
    }));
    wait_for(Duration::from_secs(60), || recognised.load(Ordering::SeqCst) >= expected);
    pause(1_500);
    engine.release();
    let last = locks.lock().last().cloned();
    last.expect("a lock")
}

/// Every given subtitle time is shown within a second of where it belongs.
fn assert_placed_right(lock: &AsrLock, to_media: impl Fn(f64) -> f64, sub_secs: &[f64]) {
    for &sub in sub_secs {
        let mut shown = f64::NAN;
        for segment in &lock.segments {
            let t = sub * segment.scale + segment.shift_ms / 1_000.0;
            if t * 1_000.0 >= segment.from_media_ms as f64 {
                shown = t;
            }
        }
        if shown.is_nan() {
            shown = sub * lock.segments[0].scale + lock.segments[0].shift_ms / 1_000.0;
        }
        let error = shown - to_media(sub);
        assert!(error.abs() < 1.0, "line at {sub}s shown {error:.1}s off; lock {lock:?}");
    }
}

fn stepped(s: f64) -> f64 {
    if s < 200.0 {
        0.95904 * s - 3.3
    } else {
        0.95904 * s + 13.8
    }
}

#[test]
fn rate_with_a_step_near_the_start_is_placed_right_everywhere() {
    let lock = last_lock(&long_script(21, 5_100_000), stepped, (0, 120), &SPOTS, 3);
    assert_placed_right(&lock, stepped, &[60.0, 90.0, 800.0, 1_500.0, 2_300.0, 3_700.0, 4_500.0]);
}

#[test]
fn rate_with_a_step_is_found_from_a_short_opening_too() {
    let lock = last_lock(&long_script(25, 5_100_000), stepped, (0, 70), &SPOTS, 7);
    assert_placed_right(&lock, stepped, &[800.0, 1_500.0, 2_300.0, 3_700.0, 4_500.0]);
}

#[test]
fn plain_rate_is_placed_right_everywhere() {
    let to_media = |s: f64| 0.95904 * s + 5.0;
    let lock = last_lock(&long_script(22, 5_100_000), to_media, (0, 120), &SPOTS, 4);
    assert_placed_right(&lock, to_media, &[60.0, 800.0, 2_300.0, 3_700.0, 4_500.0]);
}

#[test]
fn normal_rate_with_many_words_near_the_start_stays_normal() {
    let to_media = |s: f64| s - 2.5;
    let lock = last_lock(&long_script(23, 5_100_000), to_media, (0, 120), &SPOTS, 5);
    assert_placed_right(&lock, to_media, &[60.0, 800.0, 2_300.0, 3_700.0, 4_500.0]);
}

#[test]
fn step_without_rate_is_placed_right() {
    let to_media = |s: f64| if s < 1_800.0 { s + 1.0 } else { s + 25.0 };
    let spots = [(770, 800), (2_190, 2_220), (2_610, 2_640), (3_590, 3_620)];
    let lock = last_lock(&long_script(24, 5_100_000), to_media, (0, 120), &spots, 6);
    assert_placed_right(&lock, to_media, &[60.0, 800.0, 2_300.0, 3_700.0]);
}
