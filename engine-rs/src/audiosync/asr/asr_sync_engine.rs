//! Port of AsrSyncEngine.kt. Layer 2 of the audio sync: recognises English words in the dialogue
//! and pins subtitles to them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;

use parking_lot::{Condvar, Mutex};

use crate::audiosync::audio_sync_platform::{audio_sync_nano_time, kround, start_audio_sync_thread};
use crate::audiosync::audio_sync_tracker::{self as tracker, SubtitleSyncSegment};
use crate::audiosync::silero_vad::CHUNK_SAMPLES;
use crate::audiosync::speech_timeline::{SpeechTimeline, DEFAULT_JOIN_GAP_FRAMES, FRAME_DURATION_MS};
use crate::audiosync::subtitle_audio_aligner::{self as aligner, Estimate, CANDIDATE_SCALES, DETECTOR_BIAS_MS};
use crate::audiosync::subtitle_speech_track::{Cue, SubtitleSpeechTrack};

use super::subtitle_bridge::{self, BridgeFit};
use super::word_anchor_matcher::{AnchorFit, HeardWord, Votes, WordAnchorMatcher};

/// Speech recogniser returning (seconds from segment start, word) pairs.
pub trait SpeechToText: Send + Sync {
    fn transcribe(&self, samples: &[f32]) -> anyhow::Result<Vec<(f64, String)>>;
}

const LOCAL_STEP_SEC: f64 = 5.0;

/// A same-language (English) subtitle the heard words can be matched against.
pub struct ReferenceSubtitle {
    pub key: String,
    /// How the target subtitle maps onto this one; None when the reference is the target itself.
    pub bridge: Option<BridgeFit>,
    pub matcher: WordAnchorMatcher,
    track: SubtitleSpeechTrack,
    local_shifts: Mutex<HashMap<(u64, i64), Option<f64>>>,
}

impl ReferenceSubtitle {
    pub fn new(key: impl Into<String>, cues: &[Cue], bridge: Option<BridgeFit>) -> Self {
        Self {
            key: key.into(),
            bridge,
            matcher: WordAnchorMatcher::new(cues),
            track: SubtitleSpeechTrack::from_cues(cues),
            local_shifts: Mutex::new(HashMap::new()),
        }
    }

    /// The bridge shift around `reference_sec`, falling back to the whole-file one.
    pub fn bridge_shift_sec_at(&self, target: &SubtitleSpeechTrack, reference_sec: f64) -> f64 {
        let Some(bridge) = self.bridge.as_ref() else { return 0.0 };
        let step = kround(reference_sec / LOCAL_STEP_SEC);
        let local = *self.local_shifts.lock().entry((target.id, step)).or_insert_with(|| {
            subtitle_bridge::local_shift_sec(target, &self.track, bridge, step as f64 * LOCAL_STEP_SEC)
        });
        local.unwrap_or(bridge.shift_sec)
    }
}

/// Target subtitle mapping found from recognised words.
#[derive(Clone, Debug, PartialEq)]
pub struct AsrLock {
    pub scale: f64,
    pub shift_ms: f64,
    pub reference_key: String,
    /// False while the frame rate is still assumed; an update may follow.
    pub is_final: bool,
    /// The full mapping, in media order.
    pub segments: Vec<SubtitleSyncSegment>,
}

/// About 8 minutes of speech at 16 kHz.
const MAX_QUEUED_SAMPLES: usize = 16_000 * 60 * 8;
const BEHIND_GRACE_FRAMES: i32 = 94; // 3 s
const SPREAD_PRIORITY: i64 = -2_000_000;
const SPREAD_RADIUS_FRAMES: i32 = 2_813; // 90 s
const FINE_TUNE_MAX_FRAMES: i32 = (10.0 * 60.0 * 1_000.0 / FRAME_DURATION_MS) as i32;
const FINE_TUNE_WINDOW_MS: f64 = 3_000.0;
const FINE_TUNE_MAX_MOVE_MS: f64 = 1_200.0;
const FINE_TUNE_MIN_CUES: i32 = 5;
const FINE_TUNE_FREE_MOVE_MS: f64 = 500.0;
const FINE_TUNE_MIN_PROMINENCE: f64 = 0.05;
const FINAL_SPAN_SEC: f64 = 180.0;
const OTHER_RATE_MARGIN: f64 = 0.04;
const EARLY_RATE_VETO_MARGIN: f64 = OTHER_RATE_MARGIN;
const BRIDGE_STRETCH_MIN: f64 = 0.002;
const FINAL_MOVE_REPEAT_MS: f64 = 500.0;
const BRIDGE_AGREE_MS: f64 = 600.0;
const SAME_BRIDGE_SEC: f64 = 0.1;
const NEAR_RATE: f64 = 24_000.0 / 23_976.0;
const NEIGHBOUR_RATE_MARGIN: f64 = 0.005;
const STRETCH_MIN_PROMINENCE: f64 = 0.16;
const STRETCH_RECHECK_FRAMES: i32 = (30.0 * 1_000.0 / FRAME_DURATION_MS) as i32;
const STRETCH_MIN_KNOWN_FRAMES: i32 = (5.0 * 60.0 * 1_000.0 / FRAME_DURATION_MS) as i32;
const UPDATE_MIN_MS: f64 = 150.0;
const SETTLED_UPDATE_MIN_MS: f64 = 300.0;
const STEP_TOLERANCE_MS: f64 = 600.0;
const MIN_PART_SEGMENTS: i32 = 4;
const PART_CONTEXT_SEC: f64 = 150.0;
const SPREAD_MIN_SPAN_SEC: f64 = 180.0;
const CHANGE_POINT_TOLERANCE_MS: i64 = 5_000;
const MAINTAIN_AHEAD_FRAMES: i32 = 5_625;

/// (scale, coarse shift, fine-tuned estimate).
type Mapping = (f64, f64, Option<Estimate>);

#[derive(Clone)]
struct Segment {
    start_frame: i32,
    samples: Arc<Vec<f32>>,
    /// Sampled away from the playhead, recognised first.
    spread: bool,
}

impl Segment {
    fn end_frame(&self) -> i32 {
        self.start_frame + (self.samples.len() / CHUNK_SAMPLES) as i32
    }
}

struct ChosenRate {
    situation: String,
    words: usize,
    rate: f64,
}

#[derive(Default)]
struct State {
    queue: Vec<Segment>,
    queued_samples: usize,
    expecting_until_nanos: i64,
    /// Recognised stretches as [start, end) frames.
    covered: Vec<(i32, i32)>,
    heard: Vec<HeardWord>,
    segment_counter: i32,
    target: Option<Arc<SubtitleSpeechTrack>>,
    references: Vec<Arc<ReferenceSubtitle>>,
    /// A final lock was reported.
    locked: bool,
    /// Last reported lock, to report only real changes.
    provisional: Option<AsrLock>,
    /// A different final mapping seen once.
    pending_move: Option<AsrLock>,
    stt: Option<Arc<dyn SpeechToText>>,
    released: bool,
    worker_started: bool,
    /// False while recognition cannot help.
    listening: bool,
    woken: bool,
}

type OnLock = Box<dyn Fn(AsrLock) + Send + Sync>;
type Log = Arc<dyn Fn(&str) + Send + Sync>;

pub struct AsrSyncEngine {
    timeline: Arc<SpeechTimeline>,
    on_lock: OnLock,
    log: Log,
    state: Mutex<State>,
    wakeup: Condvar,
    playhead_frame: AtomicI32,
    chosen_rate: Mutex<Option<ChosenRate>>,
}

fn overlap(a: (i32, i32), b: (i32, i32)) -> i64 {
    (a.1.min(b.1) - a.0.max(b.0)).max(0) as i64
}

fn same_mapping(a: &AsrLock, b: &AsrLock, tolerance_ms: f64) -> bool {
    a.segments.len() == b.segments.len()
        && a.segments.iter().zip(&b.segments).all(|(x, y)| {
            x.scale == y.scale
                && (x.shift_ms - y.shift_ms).abs() < tolerance_ms
                && (x.from_media_ms - y.from_media_ms).abs() < CHANGE_POINT_TOLERANCE_MS
        })
}

/// Whether a fine-tune estimate may move the word-based offset.
fn is_trusted_move(estimate: &Estimate, coarse_shift_ms: f64) -> bool {
    (estimate.shift_ms - coarse_shift_ms).abs() <= FINE_TUNE_FREE_MOVE_MS
        || estimate.prominence >= FINE_TUNE_MIN_PROMINENCE
}

impl AsrSyncEngine {
    pub fn new(timeline: Arc<SpeechTimeline>, on_lock: OnLock, log: Log) -> Arc<Self> {
        Arc::new(Self {
            timeline,
            on_lock,
            log,
            state: Mutex::new(State { listening: true, ..State::default() }),
            wakeup: Condvar::new(),
            playhead_frame: AtomicI32::new(0),
            chosen_rate: Mutex::new(None),
        })
    }

    /// Heard words so far; exposed for diagnostics.
    pub fn heard_word_count(&self) -> usize {
        self.state.lock().heard.len()
    }

    /// Snapshot of every word heard so far, in time order.
    pub fn heard_words(&self) -> Vec<HeardWord> {
        self.state.lock().heard.clone()
    }

    fn wake(&self, state: &mut State) {
        state.woken = true;
        self.wakeup.notify_all();
    }

    pub fn set_recognizer(&self, recognizer: Option<Arc<dyn SpeechToText>>) {
        let mut state = self.state.lock();
        state.stt = recognizer;
        self.wake(&mut state);
    }

    /// Whether speech is worth keeping for recognition.
    pub fn set_listening(&self, on: bool) {
        let mut state = self.state.lock();
        if state.listening == on {
            return;
        }
        state.listening = on;
        if !on {
            state.queue.clear();
            state.queued_samples = 0;
        }
        self.wake(&mut state);
    }

    pub fn on_playhead(&self, position_ms: i64) {
        self.playhead_frame.store((position_ms as f64 / FRAME_DURATION_MS) as i32, Ordering::SeqCst);
    }

    /// Queues a speech segment for recognition.
    pub fn offer_segment(self: &Arc<Self>, start_frame: i32, samples: Vec<f32>, spread: bool) {
        let segment = Segment { start_frame, samples: Arc::new(samples), spread };
        let mut state = self.state.lock();
        if state.released || !state.listening {
            return;
        }
        let range = (segment.start_frame, segment.end_frame());
        // The look-ahead and live paths can deliver the same stretch; skip what is mostly known.
        let known: i64 = state.covered.iter().map(|&c| overlap(c, range)).sum::<i64>()
            + state.queue.iter().map(|s| overlap((s.start_frame, s.end_frame()), range)).sum::<i64>();
        if known * 2 > (range.1 - range.0).max(0) as i64 {
            return;
        }
        let size = segment.samples.len();
        while state.queued_samples + size > MAX_QUEUED_SAMPLES && !state.queue.is_empty() {
            let mut worst = 0;
            for i in 1..state.queue.len() {
                if self.segment_priority(&state.queue[i]) > self.segment_priority(&state.queue[worst]) {
                    worst = i;
                }
            }
            let dropped = state.queue.remove(worst);
            state.queued_samples -= dropped.samples.len();
        }
        state.queue.push(segment);
        state.queued_samples += size;
        if !state.worker_started {
            state.worker_started = true;
            let engine = self.clone();
            start_audio_sync_thread("NuvioAsrSync", move || engine.run_worker());
        }
        self.wake(&mut state);
    }

    /// Starts matching for a new target subtitle; previously heard words are kept.
    pub fn start_session(&self, target: Arc<SubtitleSpeechTrack>, references: Vec<ReferenceSubtitle>) {
        {
            let mut state = self.state.lock();
            state.target = Some(target);
            state.references = references.into_iter().map(Arc::new).collect();
            state.expecting_until_nanos = 0;
            state.locked = false;
            state.provisional = None;
            state.pending_move = None;
            self.wake(&mut state);
        }
        self.evaluate();
    }

    /// References for the current session should arrive within `for_ms`.
    pub fn expect_references(&self, for_ms: i64) {
        let mut state = self.state.lock();
        state.expecting_until_nanos =
            if for_ms > 0 { audio_sync_nano_time() + for_ms * 1_000_000 } else { 0 };
        self.wake(&mut state);
    }

    /// Adds a reference that finished downloading after the session started.
    pub fn add_reference(&self, reference: ReferenceSubtitle) {
        {
            let mut state = self.state.lock();
            if state.references.iter().any(|r| r.key == reference.key) {
                return;
            }
            state.references.push(Arc::new(reference));
            self.wake(&mut state);
        }
        self.evaluate();
    }

    pub fn stop_session(&self) {
        let mut state = self.state.lock();
        state.target = None;
        state.references = Vec::new();
        state.expecting_until_nanos = 0;
        state.locked = false;
        state.provisional = None;
        state.pending_move = None;
        // Pending audio is only useful to a running session.
        state.queue.clear();
        state.queued_samples = 0;
    }

    pub fn release(&self) {
        let mut state = self.state.lock();
        state.released = true;
        state.queue.clear();
        self.wake(&mut state);
    }

    fn segment_priority(&self, segment: &Segment) -> i64 {
        if segment.spread {
            return SPREAD_PRIORITY;
        }
        let distance = segment.start_frame - self.playhead_frame.load(Ordering::SeqCst);
        // Upcoming speech first (nearest first), then the most recent past speech.
        if distance >= -BEHIND_GRACE_FRAMES { distance as i64 } else { 1_000_000 - distance as i64 }
    }

    /// The next segment to recognise. The queue must not be empty.
    fn next_segment(&self, state: &mut State) -> Segment {
        let mut head = 0;
        for i in 1..state.queue.len() {
            if self.segment_priority(&state.queue[i]) < self.segment_priority(&state.queue[head]) {
                head = i;
            }
        }
        if !state.queue[head].spread {
            return state.queue.remove(head);
        }
        let around = |segment: &Segment| {
            state
                .covered
                .iter()
                .filter(|c| (c.0 - segment.start_frame).abs() <= SPREAD_RADIUS_FRAMES)
                .count()
        };
        let next = state
            .queue
            .iter()
            .enumerate()
            .filter(|(_, s)| s.spread)
            .min_by_key(|(_, s)| (around(s), s.start_frame))
            .map(|(i, _)| i)
            .unwrap_or(head);
        state.queue.remove(next)
    }

    fn near_playhead(&self, segment: &Segment) -> bool {
        let distance = segment.start_frame - self.playhead_frame.load(Ordering::SeqCst);
        distance >= -BEHIND_GRACE_FRAMES && distance <= MAINTAIN_AHEAD_FRAMES
    }

    fn run_worker(self: Arc<Self>) {
        loop {
            let (segment, recognizer, locked) = {
                let mut state = self.state.lock();
                if state.released {
                    return;
                }
                let expecting =
                    state.expecting_until_nanos != 0 && audio_sync_nano_time() < state.expecting_until_nanos;
                // No reference to match words against: recognising is wasted work, unless one is
                // still downloading.
                let ready = !state.queue.is_empty()
                    && state.target.is_some()
                    && !(state.references.is_empty() && !expecting);
                match state.stt.clone().filter(|_| ready) {
                    None => {
                        if !state.woken {
                            self.wakeup.wait(&mut state);
                        }
                        state.woken = false;
                        continue;
                    }
                    Some(recognizer) => {
                        let segment = self.next_segment(&mut state);
                        state.queued_samples -= segment.samples.len();
                        (segment, recognizer, state.locked)
                    }
                }
            };
            // Once synced, keep listening just ahead of the playhead.
            if locked && !segment.spread && !self.near_playhead(&segment) {
                continue;
            }
            let words = recognizer.transcribe(&segment.samples).unwrap_or_else(|error| {
                (self.log)(&format!("recognition failed: {error}"));
                Vec::new()
            });
            let start_sec = segment.start_frame as f64 * FRAME_DURATION_MS / 1_000.0;
            {
                let mut state = self.state.lock();
                state.covered.push((segment.start_frame, segment.end_frame()));
                let id = state.segment_counter;
                state.segment_counter += 1;
                for (offset_sec, text) in words {
                    state.heard.push(HeardWord::new(start_sec + offset_sec, text, id));
                }
                state.heard.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            }
            self.evaluate();
        }
    }

    fn evaluate(&self) {
        let (words, references, target) = {
            let state = self.state.lock();
            let Some(target) = state.target.clone() else { return };
            (state.heard.clone(), state.references.clone(), target)
        };
        if words.is_empty() {
            return;
        }
        let mut best: Option<(&Arc<ReferenceSubtitle>, AnchorFit, Vec<AnchorFit>, Votes)> = None;
        let mut confident: Vec<(&Arc<ReferenceSubtitle>, AnchorFit)> = Vec::new();
        for reference in &references {
            // Built once: the fit, the regions and the place count all start from them.
            let votes = reference.matcher.votes(&words);
            let Some(fit) =
                reference.matcher.fit_votes(&votes, super::word_anchor_matcher::MAX_SHIFT_SEC)
            else {
                continue;
            };
            let locals = reference.matcher.local_fits_votes(&votes, fit.scale);
            // A scene the release adds splits the words into two strong clusters; regions that are
            // each confident explain it.
            let explains_steps = locals.len() >= 2
                && locals.iter().map(|l| l.segments).sum::<i32>() >= 2 * MIN_PART_SEGMENTS;
            if !fit.is_confident() && !explains_steps {
                continue;
            }
            confident.push((reference, fit));
            if best.as_ref().map_or(true, |b| fit.score > b.1.score) {
                best = Some((reference, fit, locals, votes));
            }
        }
        let Some((reference, fit, best_locals, best_votes)) = best else { return };
        let bridge = reference.bridge;
        // Words over a short stretch pin where the reference is, not its frame rate.
        let local_span_sec = match (best_locals.first(), best_locals.last()) {
            (Some(first), Some(last)) if best_locals.len() >= 3 => last.anchor_sec - first.anchor_sec,
            _ => 0.0,
        };
        let rate_known = fit.span_sec >= FINAL_SPAN_SEC || fit.scale != 1.0 || local_span_sec >= FINAL_SPAN_SEC;
        let (scale, coarse_shift_ms, fine) = if rate_known {
            // Compose target -> reference -> media.
            let scale = fit.scale * bridge.map_or(1.0, |b| b.scale);
            let coarse = (fit.scale * bridge.map_or(0.0, |b| b.shift_sec) + fit.shift_sec) * 1_000.0;
            let chosen = (scale, coarse, self.fine_tune(&target, scale, coarse, 0, i32::MAX));
            if fit.scale != 1.0 { self.neighbouring_rate(&target, &fit, bridge, chosen) } else { chosen }
        } else {
            // None: another frame rate fits the speech as well.
            match self.most_likely_rate(&target, &words, &fit, bridge) {
                Some(mapping) => mapping,
                None => return,
            }
        };
        let trusted_fine = fine.filter(|f| is_trusted_move(f, coarse_shift_ms));
        let shift_ms = trusted_fine.map_or(coarse_shift_ms, |f| f.shift_ms);
        let segments = self
            .piecewise(&target, &best_votes, &best_locals, reference, &fit, scale, shift_ms)
            .unwrap_or_else(|| vec![SubtitleSyncSegment { from_media_ms: 0, scale, shift_ms }]);
        // Through a bridge, a move needs corroboration by the speech timing or a second bridge.
        let corroborated = bridge.is_none()
            || trusted_fine.is_some()
            || confident.iter().any(|(other, other_fit)| {
                agrees_through_own_bridge(other, other_fit, reference, scale, coarse_shift_ms, &words)
            });
        let locked = self.state.lock().locked;
        if !corroborated && locked {
            (self.log)(&format!(
                "words={} reference={} bridge={bridge:?}: move not corroborated, kept",
                words.len(),
                reference.key
            ));
            return;
        }
        let Some(first_shift) = segments.first().map(|s| s.shift_ms) else { return };
        let result = AsrLock {
            scale,
            shift_ms: first_shift,
            reference_key: reference.key.clone(),
            is_final: (rate_known || locked) && corroborated,
            segments,
        };
        {
            let mut state = self.state.lock();
            if !state.target.as_ref().is_some_and(|t| Arc::ptr_eq(t, &target)) {
                return;
            }
            if let Some(previous) = state.provisional.clone() {
                let tolerance = if previous.is_final { SETTLED_UPDATE_MIN_MS } else { UPDATE_MIN_MS };
                if previous.is_final == result.is_final && same_mapping(&previous, &result, tolerance) {
                    state.pending_move = None;
                    return;
                }
                if previous.is_final && result.is_final {
                    let again = state
                        .pending_move
                        .as_ref()
                        .is_some_and(|p| same_mapping(p, &result, FINAL_MOVE_REPEAT_MS));
                    if !again {
                        state.pending_move = Some(result);
                        return;
                    }
                }
            }
            state.pending_move = None;
            if result.is_final {
                state.locked = true;
            }
            state.provisional = Some(result.clone());
        }
        (self.log)(&format!(
            "words={} reference={} fit={fit:?} bridge={bridge:?} coarse={}ms fine={:?} rateKnown={rate_known}",
            words.len(),
            reference.key,
            coarse_shift_ms as i64,
            fine.map(|f| f.shift_ms as i64)
        ));
        (self.on_lock)(result);
    }

    /// Maps each part of the film with its own offset when they clearly differ.
    #[allow(clippy::too_many_arguments)]
    fn piecewise(
        &self,
        track: &SubtitleSpeechTrack,
        votes: &Votes,
        confident_locals: &[AnchorFit],
        reference: &ReferenceSubtitle,
        fit: &AnchorFit,
        scale: f64,
        shift_ms: f64,
    ) -> Option<Vec<SubtitleSyncSegment>> {
        if confident_locals.is_empty() {
            return None;
        }
        let bridge_scale = reference.bridge.map_or(1.0, |b| b.scale);
        // Target -> media shift a fit implies at the chosen scale, through its anchor.
        let implied = |local: &AnchorFit| -> f64 {
            let reference_sec = (local.anchor_sec - local.shift_sec) / local.scale;
            let target_sec = (reference_sec - reference.bridge_shift_sec_at(track, reference_sec)) / bridge_scale;
            (local.anchor_sec - scale * target_sec) * 1_000.0
        };
        // Agreement between far-apart places is a part of its own.
        let spread = reference.matcher.fit_by_place_votes(votes, fit.scale).filter(|spread| {
            let shift = implied(spread);
            spread.segments >= MIN_PART_SEGMENTS
                && spread.span_sec >= SPREAD_MIN_SPAN_SEC
                && !confident_locals.iter().any(|l| {
                    l.anchor_sec >= spread.first_sec
                        && l.anchor_sec <= spread.last_sec
                        && (implied(l) - shift).abs() > STEP_TOLERANCE_MS
                })
        });
        struct Local {
            fit: AnchorFit,
            shift_ms: f64,
            /// Where its words begin and end.
            start_sec: f64,
            end_sec: f64,
        }
        let region = |f: &AnchorFit| Local {
            fit: *f,
            shift_ms: implied(f),
            start_sec: f.anchor_sec,
            end_sec: f.anchor_sec,
        };
        let locals: Vec<Local> = match spread {
            None => confident_locals.iter().map(region).collect(),
            Some(spread) => {
                let mut locals: Vec<Local> = confident_locals
                    .iter()
                    .filter(|l| !(l.anchor_sec >= spread.first_sec && l.anchor_sec <= spread.last_sec))
                    .map(region)
                    .collect();
                locals.push(Local {
                    fit: spread,
                    shift_ms: implied(&spread),
                    start_sec: spread.first_sec,
                    end_sec: spread.last_sec,
                });
                locals.sort_by(|a, b| a.fit.anchor_sec.total_cmp(&b.fit.anchor_sec));
                locals
            }
        };

        struct Part<'a> {
            fits: Vec<&'a Local>,
            shift_ms: f64,
        }
        let mut parts: Vec<Part> = Vec::new();
        for local in &locals {
            match parts.last_mut() {
                Some(last) if (last.shift_ms - local.shift_ms).abs() <= STEP_TOLERANCE_MS => {
                    last.fits.push(local);
                    last.shift_ms = last.fits.iter().map(|f| f.shift_ms * f.fit.score).sum::<f64>()
                        / last.fits.iter().map(|f| f.fit.score).sum::<f64>();
                }
                _ => parts.push(Part { fits: vec![local], shift_ms: local.shift_ms }),
            }
        }
        // A step needs solid evidence on both sides; stray regions are ignored.
        parts.retain(|p| p.fits.iter().map(|f| f.fit.segments).sum::<i32>() >= MIN_PART_SEGMENTS);
        if parts.is_empty() {
            return None;
        }
        if parts.len() == 1 && (parts[0].shift_ms - shift_ms).abs() <= STEP_TOLERANCE_MS {
            return None;
        }
        let frame_ms = FRAME_DURATION_MS;
        let start_sec = |p: &Part| p.fits[0].start_sec;
        let end_sec = |p: &Part| p.fits[p.fits.len() - 1].end_sec;
        let tuned: Vec<f64> = parts
            .iter()
            .map(|part| {
                let from = (((start_sec(part) - PART_CONTEXT_SEC) * 1_000.0 / frame_ms) as i32).max(0);
                let to = ((end_sec(part) + PART_CONTEXT_SEC) * 1_000.0 / frame_ms) as i32;
                self.fine_tune(track, scale, part.shift_ms, from, to)
                    .filter(|f| is_trusted_move(f, part.shift_ms))
                    .map_or(part.shift_ms, |f| f.shift_ms)
            })
            .collect();
        let mut segments = vec![SubtitleSyncSegment { from_media_ms: 0, scale, shift_ms: tuned[0] }];
        for i in 1..parts.len() {
            let last = segments[segments.len() - 1];
            if (tuned[i] - last.shift_ms).abs() <= STEP_TOLERANCE_MS {
                continue;
            }
            let after_ms = end_sec(&parts[i - 1]) * 1_000.0;
            let before_ms = start_sec(&parts[i]) * 1_000.0;
            let split = tracker::change_point(
                &self.timeline,
                track,
                (after_ms / frame_ms) as i32,
                (before_ms / frame_ms) as i32,
                scale,
                last.shift_ms,
                tuned[i],
            )
            .unwrap_or(((after_ms + before_ms) / 2.0) as i64);
            segments.push(SubtitleSyncSegment {
                from_media_ms: split.max(last.from_media_ms + 1),
                scale,
                shift_ms: tuned[i],
            });
        }
        (segments.len() >= 2 || (segments[0].shift_ms - shift_ms).abs() > STEP_TOLERANCE_MS).then_some(segments)
    }

    /// While the reference's frame rate is unknown, the target keeps its own rate; another common
    /// ratio is used only when the detected speech clearly confirms it.
    fn most_likely_rate(
        &self,
        track: &SubtitleSpeechTrack,
        words: &[HeardWord],
        fit: &AnchorFit,
        bridge: Option<BridgeFit>,
    ) -> Option<Mapping> {
        let anchor_ms = fit.anchor_sec * 1_000.0;
        let reference_at_anchor_ms = anchor_ms - fit.shift_sec * 1_000.0;
        let bridge_scale = bridge.map_or(1.0, |b| b.scale);
        // Target -> media mapping when the reference runs at `rate` relative to the video.
        let hypothesis = |rate: f64| -> Mapping {
            let reference_shift_ms = anchor_ms - rate * reference_at_anchor_ms;
            let scale = rate * bridge_scale;
            let coarse = rate * bridge.map_or(0.0, |b| b.shift_sec) * 1_000.0 + reference_shift_ms;
            (scale, coarse, self.fine_tune(track, scale, coarse, 0, i32::MAX))
        };

        let unstretched = hypothesis(1.0 / bridge_scale);
        let known_frames: i32 = self
            .timeline
            .segments(0, i32::MAX, DEFAULT_JOIN_GAP_FRAMES, FINE_TUNE_MAX_FRAMES)
            .iter()
            .map(|s| s.known_frames())
            .sum();
        if known_frames < STRETCH_MIN_KNOWN_FRAMES {
            // Too little audio to choose a rate, so the plain one is assumed.
            let unstretched_peak = unstretched.2.map(|e| e.peak);
            let rival = CANDIDATE_SCALES
                .iter()
                .map(|&r| hypothesis(r))
                .filter(|m| (m.0 - unstretched.0).abs() > 1e-9)
                .filter_map(|m| m.2)
                .filter(|e| !e.at_search_edge)
                .map(|e| e.peak)
                .fold(None, |best: Option<f64>, p| Some(best.map_or(p, |b| b.max(p))));
            let bridge_stretches = bridge.is_some() && (bridge_scale - 1.0).abs() > BRIDGE_STRETCH_MIN;
            return if bridge_stretches {
                // Publish only when the speech clearly prefers the plain rate for this file.
                match (unstretched_peak, rival) {
                    (Some(u), Some(r)) if u >= r + EARLY_RATE_VETO_MARGIN => Some(unstretched),
                    _ => None,
                }
            } else {
                match (unstretched_peak, rival) {
                    (Some(u), Some(r)) if r >= u + EARLY_RATE_VETO_MARGIN => None,
                    _ => Some(unstretched),
                }
            };
        }
        // Trying every ratio is the expensive part: keep the last choice until clearly more is in.
        let situation = format!(
            "{}|{:?}|{}",
            track.id,
            bridge.map(|b| b.shift_sec),
            known_frames / STRETCH_RECHECK_FRAMES
        );
        let last_rate = self
            .chosen_rate
            .lock()
            .as_ref()
            .filter(|last| last.situation == situation && words.len() < last.words * 5 / 4)
            .map(|last| last.rate);
        if let Some(rate) = last_rate {
            return Some(hypothesis(rate));
        }
        let mut best = unstretched;
        let mut best_peak = unstretched.2.map_or(f64::NEG_INFINITY, |e| e.peak + OTHER_RATE_MARGIN);
        for &rate in &CANDIDATE_SCALES {
            let candidate = hypothesis(rate);
            if (candidate.0 - 1.0).abs() < 1e-9 {
                continue;
            }
            let Some(fine) = candidate.2 else { continue };
            if fine.at_search_edge || fine.prominence < STRETCH_MIN_PROMINENCE {
                continue;
            }
            if fine.peak > best_peak {
                best_peak = fine.peak;
                best = candidate;
            }
        }
        *self.chosen_rate.lock() =
            Some(ChosenRate { situation, words: words.len(), rate: best.0 / bridge_scale });
        Some(best)
    }

    /// The rates 0.1% either side of the words' choice are compared on the speech timeline.
    fn neighbouring_rate(
        &self,
        track: &SubtitleSpeechTrack,
        fit: &AnchorFit,
        bridge: Option<BridgeFit>,
        chosen: Mapping,
    ) -> Mapping {
        let Some(chosen_peak) = chosen.2.map(|e| e.peak) else { return chosen };
        let anchor_ms = fit.anchor_sec * 1_000.0;
        let reference_at_anchor_ms = (fit.anchor_sec - fit.shift_sec) / fit.scale * 1_000.0;
        let mut best = chosen;
        let mut best_peak = chosen_peak + NEIGHBOUR_RATE_MARGIN;
        for rate in [fit.scale * NEAR_RATE, fit.scale / NEAR_RATE] {
            let reference_shift_ms = anchor_ms - rate * reference_at_anchor_ms;
            let scale = rate * bridge.map_or(1.0, |b| b.scale);
            let coarse = rate * bridge.map_or(0.0, |b| b.shift_sec) * 1_000.0 + reference_shift_ms;
            let Some(fine) = self.fine_tune(track, scale, coarse, 0, i32::MAX) else { continue };
            if fine.at_search_edge || fine.peak < best_peak {
                continue;
            }
            best = (scale, coarse, Some(fine));
            best_peak = fine.peak;
        }
        best
    }

    /// The speech timeline pins the edges, within a narrow window around the word-based offset.
    fn fine_tune(
        &self,
        track: &SubtitleSpeechTrack,
        scale: f64,
        coarse_shift_ms: f64,
        from_frame: i32,
        to_frame: i32,
    ) -> Option<Estimate> {
        let segments =
            self.timeline.segments(from_frame, to_frame, DEFAULT_JOIN_GAP_FRAMES, FINE_TUNE_MAX_FRAMES);
        if segments.is_empty() {
            return None;
        }
        let estimate = aligner::estimate(
            &segments,
            track,
            &[scale],
            coarse_shift_ms - FINE_TUNE_WINDOW_MS,
            coarse_shift_ms + FINE_TUNE_WINDOW_MS,
            DETECTOR_BIAS_MS,
        )?;
        if estimate.at_search_edge || estimate.cue_count < FINE_TUNE_MIN_CUES {
            return None;
        }
        if (estimate.shift_ms - coarse_shift_ms).abs() > FINE_TUNE_MAX_MOVE_MS {
            return None;
        }
        Some(estimate)
    }
}

/// Whether another reference, bridged on its own, maps the target where the chosen one does.
fn agrees_through_own_bridge(
    other: &Arc<ReferenceSubtitle>,
    other_fit: &AnchorFit,
    chosen: &Arc<ReferenceSubtitle>,
    scale: f64,
    shift_ms: f64,
    words: &[HeardWord],
) -> bool {
    if Arc::ptr_eq(other, chosen) {
        return false;
    }
    let (Some(other_bridge), Some(chosen_bridge)) = (other.bridge, chosen.bridge) else { return false };
    if other_bridge.scale == chosen_bridge.scale
        && (other_bridge.shift_sec - chosen_bridge.shift_sec).abs() < SAME_BRIDGE_SEC
    {
        return false;
    }
    let other_scale = other_fit.scale * other_bridge.scale;
    let other_shift_ms = (other_fit.scale * other_bridge.shift_sec + other_fit.shift_sec) * 1_000.0;
    let (Some(first), Some(last)) = (words.first(), words.last()) else { return false };
    [first.time_sec, last.time_sec].iter().all(|media_sec| {
        let target_ms = (media_sec * 1_000.0 - shift_ms) / scale;
        (target_ms * other_scale + other_shift_ms - media_sec * 1_000.0).abs() <= BRIDGE_AGREE_MS
    })
}
