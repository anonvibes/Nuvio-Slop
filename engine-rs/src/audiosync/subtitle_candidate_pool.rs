//! Port of SubtitleCandidatePool.kt: the other subtitles in the chosen subtitle's language, tested
//! against the same audio evidence.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;

use super::asr::{AnchorFit, HeardWord, WordAnchorMatcher};
use super::audio_sync_platform::{audio_sync_iso3_language, kround};
use super::audio_sync_tracker::{self as tracker, SubtitleSyncModel};
use super::speech_timeline::{SpeechTimeline, DEFAULT_JOIN_GAP_FRAMES, FRAME_DURATION_MS};
use super::subtitle_audio_aligner::{self as aligner, Estimate, CANDIDATE_SCALES, DETECTOR_BIAS_MS};
use super::subtitle_speech_track::{Cue, SubtitleSpeechTrack};

const MIN_CUES: usize = 20;
const UPDATE_INTERVAL_MS: i64 = 8_000;
const FRAMES_PER_SECOND: f64 = 1_000.0 / FRAME_DURATION_MS;
const MIN_SCORING_FRAMES: i32 = (60.0 * FRAMES_PER_SECOND) as i32;
/// Known audio candidates are scored on.
const WINDOW_FRAMES: i32 = (10.0 * 60.0 * FRAMES_PER_SECOND) as i32;
/// Candidates scored per call.
const BATCH_SIZE: usize = 4;
/// A file for this video covers at least this share of it.
const MIN_LENGTH_COVERAGE: f64 = 0.5;
const PINNED_WINDOW_MS: f64 = 20.0 * 60_000.0;
const RATE_SPAN_SEC: f64 = 180.0;
const PINNED_MIN_PEAK: f64 = 0.35;
const PINNED_MIN_PROMINENCE: f64 = 0.15;
const MIN_PINNED_STRETCH: f64 = 0.01;

/// `chosen`: the mapping is for the chosen subtitle itself (it fits; no switch needed).
#[derive(Clone, Debug)]
pub struct Winner {
    pub key: String,
    pub model: SubtitleSyncModel,
    pub method: &'static str,
    pub chosen: bool,
}

#[derive(Clone)]
struct Candidate {
    key: String,
    track: Arc<SubtitleSpeechTrack>,
    /// Frame-rate ratios that fit the video's length; None until the length is known.
    scales: Option<Vec<f64>>,
}

struct Reference {
    key: String,
    track: SubtitleSpeechTrack,
    matcher: WordAnchorMatcher,
}

#[derive(Default)]
struct State {
    active: Vec<Candidate>,
    references: Vec<Arc<Reference>>,
    fingerprints: HashSet<i64>,
    arrived: usize,
    ruled_out: usize,
    dirty: bool,
    last_update_at_ms: Option<i64>,
    last_version: i64,
    last_word_count: i64,
    last_pin: Option<String>,
    cursor: usize,
    scored_in_pass: usize,
}

type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// `add_candidate` and `add_reference` may be called from any thread; `update` from one thread.
pub struct SubtitleCandidatePool {
    target: Arc<SubtitleSpeechTrack>,
    log: Log,
    state: Mutex<State>,
    /// The chosen subtitle already fits; nothing left to do.
    finished: AtomicBool,
    pub media_duration_ms: AtomicI64,
}

impl SubtitleCandidatePool {
    pub fn new(target: Arc<SubtitleSpeechTrack>, log: Log) -> Self {
        let state = State {
            fingerprints: HashSet::from([fingerprint(&target)]),
            last_version: -1,
            last_word_count: -1,
            ..State::default()
        };
        Self { target, log, state: Mutex::new(state), finished: AtomicBool::new(false), media_duration_ms: AtomicI64::new(0) }
    }

    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::SeqCst)
    }

    /// Short progress line, e.g. "testing 4 · 7 ruled out".
    pub fn summary(&self) -> String {
        let state = self.state.lock();
        if state.arrived == 0 {
            String::new()
        } else if state.active.is_empty() {
            format!("none of {} fit the audio", state.arrived)
        } else if state.ruled_out > 0 {
            format!("testing {} · {} ruled out", state.active.len(), state.ruled_out)
        } else {
            format!("testing {}", state.active.len())
        }
    }

    /// Adds an alternative subtitle file; false when it was a copy or obviously unusable.
    pub fn add_candidate(&self, key: &str, cues: &[Cue]) -> bool {
        let track = SubtitleSpeechTrack::from_cues(cues);
        let mut state = self.state.lock();
        if self.finished() {
            return false;
        }
        state.arrived += 1;
        let accepted = track.size() >= MIN_CUES && state.fingerprints.insert(fingerprint(&track));
        if !accepted {
            state.ruled_out += 1;
            return false;
        }
        state.active.push(Candidate { key: key.to_string(), track: Arc::new(track), scales: None });
        state.dirty = true;
        true
    }

    /// Adds an English subtitle that recognised words can be matched against.
    pub fn add_reference(&self, key: &str, cues: &[Cue]) {
        let reference = Reference {
            key: key.to_string(),
            track: SubtitleSpeechTrack::from_cues(cues),
            matcher: WordAnchorMatcher::new(cues),
        };
        if reference.matcher.is_empty() {
            return;
        }
        let mut state = self.state.lock();
        if state.references.iter().all(|r| r.key != key) {
            state.references.push(Arc::new(reference));
            state.dirty = true;
        }
    }

    fn pending(state: &State, timeline_version: i64, word_count: usize) -> bool {
        !state.active.is_empty()
            && (timeline_version != state.last_version
                || word_count as i64 != state.last_word_count
                || state.dirty
                || state.scored_in_pass < state.active.len())
    }

    /// True when `update` still has candidates or new evidence to score.
    pub fn has_pending_work(&self, timeline_version: i64, word_count: usize) -> bool {
        !self.finished() && Self::pending(&self.state.lock(), timeline_version, word_count)
    }

    /// Scores the candidates on the evidence so far.
    pub fn update(&self, timeline: &SpeechTimeline, words: Option<&[HeardWord]>, now_ms: i64) -> Option<Winner> {
        if self.finished() {
            return None;
        }
        let version = timeline.version();
        let word_count = words.map_or(0, <[HeardWord]>::len);
        if !self.has_pending_work(version, word_count) {
            return None;
        }
        let (candidates, new_words, was_dirty) = {
            let mut state = self.state.lock();
            if state.last_update_at_ms.is_some_and(|at| now_ms - at < UPDATE_INTERVAL_MS) {
                return None;
            }
            self.apply_shape_check(&mut state);
            let list = state.active.clone();
            if list.is_empty() {
                return None;
            }
            let version_changed = version != state.last_version;
            let new_words = word_count as i64 != state.last_word_count;
            let was_dirty = state.dirty;
            state.dirty = false;
            state.last_version = version;
            state.last_word_count = word_count as i64;
            if version_changed || was_dirty {
                state.scored_in_pass = 0;
            }
            state.last_update_at_ms = Some(now_ms);
            (list, new_words, was_dirty)
        };
        if new_words || was_dirty {
            if let Some(words) = words.filter(|w| !w.is_empty()) {
                if let Some(winner) = self.from_recognition(words, &candidates) {
                    return Some(winner);
                }
                if self.finished() {
                    return None;
                }
            }
        }
        self.from_speech(timeline, &candidates)
    }

    /// Drops files that cannot span the video at any common frame rate, once its length is known.
    fn apply_shape_check(&self, state: &mut State) {
        let duration_ms = self.media_duration_ms.load(Ordering::SeqCst);
        if duration_ms <= 0 {
            return;
        }
        let mut ruled_out = 0;
        state.active.retain_mut(|candidate| {
            if candidate.scales.is_some() {
                return true;
            }
            let last_end_ms = candidate.track.ends_ms.iter().copied().max().unwrap_or(0);
            let scales: Vec<f64> = CANDIDATE_SCALES
                .iter()
                .copied()
                .filter(|scale| {
                    let mapped_end_ms = last_end_ms as f64 * scale;
                    mapped_end_ms <= duration_ms as f64 + tracker::MAX_SHIFT_MS
                        && mapped_end_ms >= duration_ms as f64 * MIN_LENGTH_COVERAGE
                })
                .collect();
            if scales.is_empty() {
                ruled_out += 1;
                (self.log)(&format!(
                    "candidate {} ruled out: ends at {}s, video {}s",
                    candidate.key,
                    last_end_ms / 1_000,
                    duration_ms / 1_000
                ));
                false
            } else {
                candidate.scales = Some(scales);
                true
            }
        });
        state.ruled_out += ruled_out;
    }

    /// A few candidates per call (in turn) against one transform of the latest detected speech.
    fn from_speech(&self, timeline: &SpeechTimeline, candidates: &[Candidate]) -> Option<Winner> {
        let segments = timeline.segments(0, i32::MAX, DEFAULT_JOIN_GAP_FRAMES, WINDOW_FRAMES);
        let known_frames: i32 = segments.iter().map(|s| s.known_frames()).sum();
        if known_frames < MIN_SCORING_FRAMES {
            self.state.lock().scored_in_pass = candidates.len();
            return None;
        }
        let Some(mut speech) =
            aligner::prepare(&segments, -tracker::MAX_SHIFT_MS, tracker::MAX_SHIFT_MS, DETECTOR_BIAS_MS)
        else {
            self.state.lock().scored_in_pass = candidates.len();
            return None;
        };
        let batch: Vec<&Candidate> = {
            let mut state = self.state.lock();
            let batch: Vec<&Candidate> = (0..BATCH_SIZE.min(candidates.len()))
                .map(|i| &candidates[(state.cursor + i) % candidates.len()])
                .collect();
            state.cursor = (state.cursor + batch.len()) % candidates.len();
            state.scored_in_pass += batch.len();
            batch
        };
        let mut best: Option<(&Candidate, Estimate)> = None;
        for candidate in batch {
            let scales = candidate.scales.clone().unwrap_or_else(|| CANDIDATE_SCALES.to_vec());
            let Some(estimate) = speech.estimate(&candidate.track, &scales, None, None) else { continue };
            let rival = tracker::rival_rate(&mut speech, &candidate.track, &estimate, &scales);
            if tracker::is_lockable(&estimate, &segments, known_frames, &candidate.track, rival.as_ref())
                && best.map_or(true, |(_, b)| estimate.prominence > b.prominence)
            {
                best = Some((candidate, estimate));
            }
            // Every inconclusive candidate is kept: a later sampled scene may confirm it.
        }
        let (candidate, estimate) = best?;
        (self.log)(&format!("candidate {} locked by speech detection: {estimate:?}", candidate.key));
        Some(self.win(candidate, estimate.scale, estimate.shift_ms, "speech detection"))
    }

    /// The English reference the heard words agree on is placed on the video's timeline, and each
    /// candidate is aligned to it like one subtitle file to another.
    fn from_recognition(&self, words: &[HeardWord], candidates: &[Candidate]) -> Option<Winner> {
        let references = self.state.lock().references.clone();
        let mut pinned: Option<(&Arc<Reference>, AnchorFit)> = None;
        for reference in &references {
            let Some(fit) = reference.matcher.fit(words) else { continue };
            // Placing the reference needs its frame rate, known only from a long span of words.
            if !fit.is_confident() || (fit.scale == 1.0 && fit.span_sec < RATE_SPAN_SEC) {
                continue;
            }
            if pinned.as_ref().map_or(true, |p| fit.score > p.1.score) {
                pinned = Some((reference, fit));
            }
        }
        let (reference, fit) = pinned?;
        let pin = format!("{}|{}|{}|{}", reference.key, fit.scale, kround(fit.shift_sec * 10.0), candidates.len());
        {
            let mut state = self.state.lock();
            if state.last_pin.as_deref() == Some(pin.as_str()) {
                return None;
            }
            state.last_pin = Some(pin);
        }

        // The reference's lines on the video's timeline stand in for detected speech.
        let frame_ms = FRAME_DURATION_MS;
        let centre_sec = words[words.len() / 2].time_sec;
        let from = ((centre_sec * 1_000.0 - PINNED_WINDOW_MS / 2.0).max(0.0) / frame_ms) as i32;
        let to = from + (PINNED_WINDOW_MS / frame_ms) as i32;
        let shift_frames = kround(fit.shift_sec * 1_000.0 / frame_ms) as i32;
        let coverage = reference.track.render(from - shift_frames, to - shift_frames, fit.scale);
        let probabilities: Vec<f32> = coverage.iter().map(|v| *v as f32).collect();
        let segments = [super::speech_timeline::SpeechSegment::new(from, probabilities)];
        let mut pinned_speech =
            aligner::prepare(&segments, -tracker::MAX_SHIFT_MS, tracker::MAX_SHIFT_MS, 0.0)?;

        let mut fits = |track: &SubtitleSpeechTrack, scales: &[f64]| -> Option<Estimate> {
            pinned_speech.estimate(track, scales, None, None).filter(|e| {
                !e.at_search_edge
                    && e.peak >= PINNED_MIN_PEAK
                    && e.prominence >= PINNED_MIN_PROMINENCE
                    && e.cue_count >= MIN_CUES as i32
            })
        };
        // The subtitle's own rate first, and never a 0.1% stretch.
        let own = fits(&self.target, &[1.0]).or_else(|| fits(&self.target, &measurable_scales(None)));
        if let Some(estimate) = own {
            self.finish(&format!("the chosen subtitle matches the recognised reference: {estimate:?}"));
            let model = SubtitleSyncModel::single(estimate.scale, estimate.shift_ms);
            return Some(Winner { key: String::new(), model, method: "speech recognition", chosen: true });
        }
        let mut best: Option<(&Candidate, Estimate)> = None;
        for candidate in candidates {
            let Some(estimate) = fits(&candidate.track, &measurable_scales(candidate.scales.as_deref())) else {
                continue;
            };
            if best.map_or(true, |(_, b)| estimate.peak > b.peak) {
                best = Some((candidate, estimate));
            }
        }
        let (candidate, estimate) = best?;
        (self.log)(&format!(
            "candidate {} locked through reference {}: fit={fit:?} {estimate:?}",
            candidate.key, reference.key
        ));
        Some(self.win(candidate, estimate.scale, estimate.shift_ms, "speech recognition"))
    }

    fn win(&self, candidate: &Candidate, scale: f64, shift_ms: f64, method: &'static str) -> Winner {
        self.finished.store(true, Ordering::SeqCst);
        Winner { key: candidate.key.clone(), model: SubtitleSyncModel::single(scale, shift_ms), method, chosen: false }
    }

    fn finish(&self, reason: &str) {
        self.finished.store(true, Ordering::SeqCst);
        (self.log)(&format!("candidate search stopped: {reason}"));
    }
}

/// The unstretched rate and the frame-rate conversions large enough to show within the window.
fn measurable_scales(scales: Option<&[f64]>) -> Vec<f64> {
    scales
        .unwrap_or(&CANDIDATE_SCALES)
        .iter()
        .copied()
        .filter(|s| *s == 1.0 || (s - 1.0).abs() > MIN_PINNED_STRETCH)
        .collect()
}

/// Identical timing, whatever the text or encoding, means the same file.
fn fingerprint(track: &SubtitleSpeechTrack) -> i64 {
    track
        .starts_ms
        .iter()
        .fold(track.size() as i64, |hash, start| hash.wrapping_mul(31).wrapping_add(start / 100))
}

const BIBLIOGRAPHIC: &str = "alb:sqi arm:hye baq:eus bur:mya chi:zho cze:ces dut:nld fre:fra geo:kat ger:deu \
gre:ell ice:isl mac:mkd mao:mri may:msa per:fas rum:ron mol:ron slo:slk tib:bod wel:cym scc:srp scr:hrv";

fn bibliographic(code: &str) -> Option<String> {
    BIBLIOGRAPHIC
        .split_whitespace()
        .filter_map(|pair| pair.split_once(':'))
        .find(|(from, _)| *from == code)
        .map(|(_, to)| to.to_string())
}

/// Subtitle site codes that name a regional variant.
fn variant_code(code: &str) -> Option<&'static str> {
    match code {
        "pob" | "pb" => Some("por-BR"),
        "spl" | "ea" => Some("spa-419"),
        "spn" | "sp" => Some("spa"),
        "zht" => Some("zho-Hant"),
        "zhs" => Some("zho"),
        _ => None,
    }
}

const BRAZILIAN: &[&str] = &["br", "bra", "brazil", "brasil", "brazilian", "brasileiro"];
const LATIN_AMERICAN: &[&str] = &["419", "la", "lat", "latam", "latin", "latino", "latinoamericano", "mx"];
const TRADITIONAL_CHINESE: &[&str] = &["hant", "tw", "hk", "mo", "taiwan", "hong", "traditional", "cht"];
const SIMPLIFIED_CHINESE: &[&str] = &["hans", "cn", "simplified"];

/// ISO 639-2/T code for a language code or English name, with a suffix for Brazilian Portuguese,
/// Latin American Spanish and Traditional Chinese.
pub fn language_key(language: Option<&str>) -> Option<String> {
    let value = language.map(|l| l.trim().to_lowercase()).filter(|v| !v.is_empty())?;
    let words: Vec<&str> =
        value.split(['-', '_', ' ', '(', ')', ',', '/']).filter(|w| !w.is_empty()).collect();
    let Some(&code) = words.first() else { return Some(value.clone()) };
    if let Some(variant) = variant_code(code) {
        return Some(variant.to_string());
    }
    let base = bibliographic(code)
        .or_else(|| audio_sync_iso3_language(&value, code).map(|iso3| bibliographic(&iso3).unwrap_or(iso3)))
        .unwrap_or_else(|| value.clone());
    let any = |set: &[&str]| words.iter().any(|w| set.contains(w));
    let variant = match base.as_str() {
        "por" => any(BRAZILIAN).then_some("BR"),
        "spa" => any(LATIN_AMERICAN).then_some("419"),
        "zho" => (any(TRADITIONAL_CHINESE) && !any(SIMPLIFIED_CHINESE)).then_some("Hant"),
        _ => None,
    };
    Some(match variant {
        None => base,
        Some(variant) => format!("{base}-{variant}"),
    })
}
