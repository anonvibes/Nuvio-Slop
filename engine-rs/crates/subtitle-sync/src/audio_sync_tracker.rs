//! Port of AudioSyncTracker.kt. Pure logic: `update` is called periodically with the growing
//! speech timeline.

use std::fmt;
use std::sync::Arc;

use super::audio_sync_platform::kround;
use super::speech_timeline::{SpeechSegment, SpeechTimeline, DEFAULT_JOIN_GAP_FRAMES, FRAME_DURATION_MS};
use super::subtitle_audio_aligner::{
    self as aligner, Estimate, JointMatch, JointStarts, PreparedSpeech, CANDIDATE_SCALES, DETECTOR_BIAS_MS, EDGE_MARGIN_MS,
};
use super::subtitle_speech_track::SubtitleSpeechTrack;

/// Piecewise mapping media time = subtitle time * scale + shift, each piece starting at `from_media_ms`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubtitleSyncSegment {
    pub from_media_ms: i64,
    pub scale: f64,
    pub shift_ms: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleSyncModel {
    pub segments: Vec<SubtitleSyncSegment>,
}

impl SubtitleSyncModel {
    /// Kotlin requires `segments` non-empty.
    pub fn new(segments: Vec<SubtitleSyncSegment>) -> Self {
        assert!(!segments.is_empty());
        Self { segments }
    }

    pub fn single(scale: f64, shift_ms: f64) -> Self {
        Self::new(vec![SubtitleSyncSegment { from_media_ms: 0, scale, shift_ms }])
    }

    pub fn segment_at(&self, position_ms: i64) -> SubtitleSyncSegment {
        self.segments.iter().rev().find(|s| s.from_media_ms <= position_ms).copied().unwrap_or(self.segments[0])
    }

    /// Delay that makes the subtitle renderer show subtitle time (position - delay) at `position_us`.
    pub fn delay_us_at(&self, position_us: i64) -> i64 {
        let segment = self.segment_at(position_us / 1_000);
        let subtitle_time_us = (position_us as f64 - segment.shift_ms * 1_000.0) / segment.scale;
        kround(position_us as f64 - subtitle_time_us)
    }

    /// Where subtitle time `subtitle_us` plays on the media timeline; None for a line of a cut scene.
    pub fn media_time_us(&self, subtitle_us: i64) -> Option<i64> {
        for (index, segment) in self.segments.iter().enumerate() {
            let media_us = kround(subtitle_us as f64 * segment.scale + segment.shift_ms * 1_000.0);
            let from_us = if index == 0 { i64::MIN } else { segment.from_media_ms * 1_000 };
            let until_us = self.segments.get(index + 1).map(|s| s.from_media_ms * 1_000).unwrap_or(i64::MAX);
            if media_us >= from_us && media_us < until_us {
                return Some(media_us);
            }
        }
        None
    }
}

impl fmt::Display for SubtitleSyncModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts: Vec<String> = self
            .segments
            .iter()
            .map(|s| {
                format!("from={}ms scale={:.5} shift={}ms", s.from_media_ms, s.scale, kround(s.shift_ms))
            })
            .collect();
        write!(f, "[{}]", parts.join(", "))
    }
}

// Thresholds for the early, unconfirmed estimate shown while evidence is still thin.
const PROVISIONAL_MIN_KNOWN_SECONDS: f64 = 20.0;
const PROVISIONAL_MIN_CUES: i32 = 8;
const PROVISIONAL_MIN_SPEECH_SECONDS: f64 = 5.0;
const PROVISIONAL_MIN_PROMINENCE: f64 = 0.15;
const PROVISIONAL_AGREEMENT_MS: f64 = 300.0;
const PROVISIONAL_MIN_MOVEMENT_MS: f64 = 120.0;
/// Consecutive runs that must agree before the estimate is applied.
const PROVISIONAL_REQUIRED_REPEATS: i32 = 3;
const PROVISIONAL_MIN_EVIDENCE_GROWTH_SECONDS: f64 = 20.0;
const PROVISIONAL_NEAR_RANGE_MS: f64 = 8_000.0;
const PROVISIONAL_NEAR_MIN_CUES: i32 = 5;
const PROVISIONAL_NEAR_MIN_PROMINENCE: f64 = 0.08;
const PROVISIONAL_NEAR_REQUIRED_REPEATS: i32 = 2;
const PROVISIONAL_NEAR_MIN_EVIDENCE_GROWTH_SECONDS: f64 = 10.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    NotEnoughEvidence,
    Searching(Option<Estimate>),
    Provisional(SubtitleSyncModel, Estimate),
    /// The early estimate lost its support and was withdrawn.
    Retracted(Estimate),
    Locked(SubtitleSyncModel, Estimate),
    Refined(SubtitleSyncModel, Estimate),
    Jumped(SubtitleSyncModel, Estimate),
    Unchanged(Option<Estimate>),
}

const FRAMES_PER_SECOND: f64 = 1_000.0 / FRAME_DURATION_MS;
/// The most recent audio searched for a first lock.
pub const MAX_ANALYSIS_FRAMES: i32 = (20.0 * 60.0 * FRAMES_PER_SECOND) as i32;
const MIN_KNOWN_FRAMES: i32 = (60.0 * FRAMES_PER_SECOND) as i32;
const MIN_LOCAL_FRAMES: i32 = (120.0 * FRAMES_PER_SECOND) as i32;
const SEARCH_MIN_NEW_FRAMES: i32 = (30.0 * FRAMES_PER_SECOND) as i32;
const SEARCH_SKIP_FROM_FRAMES: i32 = (5.0 * 60.0 * FRAMES_PER_SECOND) as i32;
const SEARCH_SKIP_MAX_PEAK: f64 = 0.15;
const JOINT_RETRY_FRAMES: i32 = (15.0 * FRAMES_PER_SECOND) as i32;
const JOINT_MIN_FRAMES: i32 = (150.0 * FRAMES_PER_SECOND) as i32;
const LOCAL_BACK_FRAMES: i32 = (180.0 * FRAMES_PER_SECOND) as i32;
const LOCAL_AHEAD_FRAMES: i32 = (180.0 * FRAMES_PER_SECOND) as i32;
pub const MAX_SHIFT_MS: f64 = 60_000.0;
const DISTANT_SHIFT_MS: f64 = MAX_SHIFT_MS / 2.0;
const RATE_CHECK_MIN_FRAMES: i32 = (15.0 * 60.0 * FRAMES_PER_SECOND) as i32;
const RATE_CHECK_EVERY_RUNS: i32 = 6;
const NEAR_RATE: f64 = 24_000.0 / 23_976.0;
const RATE_SWITCH_MARGIN: f64 = 0.004;
const RATE_FAMILY_MARGIN: f64 = 0.03;
const RATE_STARTS_MARGIN: f64 = 0.03;
const MIN_CUES: i32 = 20;
const MIN_HALF_CUES: i32 = 8;
pub const HALF_AGREEMENT_MS: f64 = 400.0;
const NON_STANDARD_RATE_PENALTY: f64 = 0.04;
const MIN_LOCAL_CUES: i32 = 15;
const MIN_SPEECH_SECONDS: f64 = 12.0;
const MIN_HALF_SPEECH_SECONDS: f64 = 4.0;
pub const ACCEPT_PROMINENCE: f64 = 0.12;
/// Lock threshold on `Estimate::separation`.
pub const ACCEPT_SEPARATION: f64 = 0.12;
const ACCEPT_START_SEPARATION: f64 = 0.07;
pub const START_MIN_KNOWN_FRAMES: i32 = (90.0 * FRAMES_PER_SECOND) as i32;
const LOCAL_RATE_MARGIN: f64 = 0.001;
const STRETCH_OVERLAP_MARGIN: f64 = 0.005;
const STRETCH_STARTS_MARGIN: f64 = 0.005;
const STARTS_AGREEMENT_MS: f64 = 250.0;
pub const NEAR_SHIFT_MS: f64 = 8_000.0;
const FAR_SHIFT_PENALTY: f64 = 0.04;
const REVALIDATE_FRAMES: i32 = (45.0 * FRAMES_PER_SECOND) as i32;
const RELOCK_MIN_MS: f64 = 1_000.0;
const MIN_LOCK_SUPPORT: f64 = 0.2;
const SUPPORT_MIN_FRAMES: i32 = (240.0 * FRAMES_PER_SECOND) as i32;
const SUPPORT_WINDOW_MS: f64 = 100.0;
const STABLE_SHIFT_TOLERANCE_MS: f64 = 250.0;
const JUMP_THRESHOLD_MS: f64 = 1_000.0;
const REFINE_RANGE_MS: f64 = 1_500.0;
const REFINE_MAX_STEP_MS: f64 = JUMP_THRESHOLD_MS;
const REFINE_MIN_PROMINENCE: f64 = 0.05;
const REFINE_MIN_MOVEMENT_MS: f64 = 40.0;
const MIN_SEGMENT_MS: i64 = 30_000;
const NEAR_PEAK_TOLERANCE: f64 = 0.01;
const RETRACT_AFTER_CUES: i32 = 35;
const RETRACT_DISAGREEMENT_MS: f64 = 1_000.0;
const RETRACT_DISAGREEING_RUNS: i32 = 3;

/// 24-based PAL rate -> its 23.976-based neighbour.
fn rate_23976_for(scale: f64) -> Option<f64> {
    if scale == 25.0 / 24.0 {
        Some(25.0 / 23.976)
    } else if scale == 24.0 / 25.0 {
        Some(23.976 / 25.0)
    } else {
        None
    }
}

/// Line starts of one set of segments prepared for a full-range search, built on first use
/// (Kotlin `preparedStarts`, cached by the segment list's identity).
#[derive(Default)]
struct Starts(Option<Option<PreparedSpeech>>);

impl Starts {
    fn get(&mut self, segments: &[SpeechSegment]) -> Option<&mut PreparedSpeech> {
        self.0
            .get_or_insert_with(|| {
                aligner::prepare(&aligner::speech_starts(segments), -MAX_SHIFT_MS, MAX_SHIFT_MS, DETECTOR_BIAS_MS)
            })
            .as_mut()
    }
}

fn known(segments: &[SpeechSegment]) -> i32 {
    segments.iter().map(SpeechSegment::known_frames).sum()
}

fn prepare_full(segments: &[SpeechSegment]) -> Option<PreparedSpeech> {
    aligner::prepare(segments, -MAX_SHIFT_MS, MAX_SHIFT_MS, DETECTOR_BIAS_MS)
}

fn all_segments(timeline: &SpeechTimeline, from: i32, to: i32) -> Vec<SpeechSegment> {
    timeline.segments(from, to, DEFAULT_JOIN_GAP_FRAMES, MAX_ANALYSIS_FRAMES)
}

/// Decides when the audio evidence is strong enough to move subtitles, then keeps refining the
/// result and watches for a later jump.
pub struct AudioSyncTracker {
    track: Arc<SubtitleSpeechTrack>,
    /// Confirmed mapping, or None while still searching.
    pub model: Option<SubtitleSyncModel>,
    /// Best unconfirmed mapping so far; superseded by `model` once confirmed.
    pub provisional_model: Option<SubtitleSyncModel>,
    previous_candidate: Option<Estimate>,
    agreeing_runs: i32,
    disagreeing_runs: i32,
    /// After a retraction only a confirmed lock may move subtitles again.
    provisional_blocked: bool,
    streak_start_analysed_seconds: f64,
    pub last_estimate: Option<Estimate>,
    /// Why speech detection has not confirmed a mapping.
    pub waiting_reason: String,
    last_joint_frames: i32,
    follow_runs: i32,
    pending_jump: Option<Estimate>,
    live_confirmed: bool,
    revalidated_frames: i32,
    searched_frames: i32,
    searched_playhead_frame: i32,
}

impl AudioSyncTracker {
    pub fn new(track: Arc<SubtitleSpeechTrack>) -> Self {
        Self {
            track,
            model: None,
            provisional_model: None,
            previous_candidate: None,
            agreeing_runs: 0,
            disagreeing_runs: 0,
            provisional_blocked: false,
            streak_start_analysed_seconds: 0.0,
            last_estimate: None,
            waiting_reason: "Waiting for analysed audio".to_string(),
            last_joint_frames: 0,
            follow_runs: 0,
            pending_jump: None,
            live_confirmed: false,
            revalidated_frames: 0,
            searched_frames: i32::MIN / 2,
            searched_playhead_frame: 0,
        }
    }

    /// Takes a mapping found elsewhere as the confirmed lock.
    pub fn adopt(&mut self, adopted: SubtitleSyncModel) {
        self.model = Some(adopted);
        self.provisional_model = None;
        self.pending_jump = None;
        self.live_confirmed = true;
        self.agreeing_runs = 0;
        self.disagreeing_runs = 0;
    }

    pub fn update(&mut self, timeline: &SpeechTimeline, playback_position_ms: i64) -> Outcome {
        let Some(known) = timeline.known_range() else {
            self.waiting_reason = "Waiting for analysed audio".to_string();
            return Outcome::NotEnoughEvidence;
        };
        match self.model.clone() {
            None => self.search(timeline, playback_position_ms),
            Some(current) => self.follow(timeline, known, current, playback_position_ms),
        }
    }

    fn search(&mut self, timeline: &SpeechTimeline, playback_position_ms: i64) -> Outcome {
        let track = self.track.clone();
        let segments = all_segments(timeline, 0, i32::MAX);
        let known_frames = known(&segments);
        let provisional_frames = (PROVISIONAL_MIN_KNOWN_SECONDS * FRAMES_PER_SECOND) as i32;
        let min_frames = MIN_KNOWN_FRAMES.min(provisional_frames);
        if known_frames < min_frames {
            self.waiting_reason = format!(
                "Collecting audio (need {}s for a first estimate)",
                (min_frames as f64 / FRAMES_PER_SECOND) as i32
            );
            return Outcome::NotEnoughEvidence;
        }
        // Over long known audio a search costs the most; skip one that would see almost nothing new.
        let playhead_frame = (playback_position_ms as f64 / FRAME_DURATION_MS) as i32;
        if known_frames.saturating_sub(self.searched_frames) < SEARCH_MIN_NEW_FRAMES
            && known_frames >= SEARCH_SKIP_FROM_FRAMES
            && self.last_estimate.map(|e| e.peak).unwrap_or(1.0) < SEARCH_SKIP_MAX_PEAK
            && (playhead_frame - self.searched_playhead_frame).abs() < SEARCH_MIN_NEW_FRAMES
        {
            return Outcome::Searching(self.last_estimate);
        }
        self.searched_frames = known_frames;
        self.searched_playhead_frame = playhead_frame;
        let Some(mut speech) = prepare_full(&segments) else {
            self.waiting_reason =
                "Speech activity is too constant to compare (silence, music or flat detector output)".to_string();
            self.last_estimate = None;
            return Outcome::NotEnoughEvidence;
        };
        let mut starts = Starts::default();
        let first = speech.estimate(&track, &CANDIDATE_SCALES, None, None);
        let Some(estimate) = first.map(|e| stretched_when_clear(&track, &mut speech, &mut starts, &segments, e)) else {
            self.waiting_reason = "No usable subtitle overlap within the 60s offset search".to_string();
            self.last_estimate = None;
            return Outcome::NotEnoughEvidence;
        };
        self.last_estimate = Some(estimate);
        let rival = rival_rate(&mut speech, &track, &estimate, &CANDIDATE_SCALES);
        let blocker = lock_blocker(&estimate, &segments, known_frames, &track, rival.as_ref(), &mut starts, false);
        let Some(blocker) = blocker else {
            return self.commit_lock(estimate, known_frames);
        };
        if let Some(outcome) = self.local_lock(timeline, &segments, playback_position_ms) {
            return outcome;
        }
        if joint_search_due(&estimate, known_frames, self.last_joint_frames) {
            self.last_joint_frames = known_frames;
            if let Some(mut joint) = prepare_joint_starts(&segments) {
                if let Some(raw) = speech.joint_match(&track, &mut joint, false) {
                    let timing = confirmed_joint_match(&joint, &track, raw)
                        .and_then(|fit| speech.joint_estimate(&track, &fit, false))
                        .or_else(|| fallback_timing(&mut speech, &mut joint, &track, raw))
                        .or_else(|| {
                            within_window_timing(&track, &segments, known_frames, &estimate, &mut joint, &mut starts)
                        });
                    if let Some(timing) = timing {
                        return self.commit_lock(timing, known_frames);
                    }
                }
            }
        }
        self.waiting_reason = blocker;
        let candidate = if estimate.scale == 1.0 {
            estimate
        } else {
            match speech.estimate(&track, &[1.0], None, None) {
                Some(c) => c,
                None => return Outcome::Searching(Some(estimate)),
            }
        };
        let near =
            speech.estimate(&track, &[1.0], Some(-PROVISIONAL_NEAR_RANGE_MS), Some(PROVISIONAL_NEAR_RANGE_MS));
        let use_near = near.filter(|n| {
            !n.at_search_edge
                && (candidate.shift_ms.abs() <= PROVISIONAL_NEAR_RANGE_MS
                    || n.peak >= candidate.peak - NEAR_PEAK_TOLERANCE)
        });
        let best = use_near.unwrap_or(candidate);
        if best.scale == 1.0 && estimate.scale != 1.0 && estimate.peak >= best.peak {
            if let Some(outcome) = self.retraction(estimate, estimate) {
                return outcome;
            }
            return Outcome::Searching(Some(estimate));
        }
        if let Some(outcome) = self.retraction(best, estimate) {
            return outcome;
        }
        if self.provisional_blocked {
            return Outcome::Searching(Some(estimate));
        }
        self.provisional(best, &segments, use_near.is_some()).unwrap_or(Outcome::Searching(Some(estimate)))
    }

    fn commit_lock(&mut self, estimate: Estimate, known_frames: i32) -> Outcome {
        self.waiting_reason = String::new();
        let locked = SubtitleSyncModel::single(estimate.scale, estimate.shift_ms);
        self.last_estimate = Some(estimate);
        self.model = Some(locked.clone());
        self.provisional_model = None;
        self.live_confirmed = false;
        self.revalidated_frames = known_frames;
        Outcome::Locked(locked, estimate)
    }

    /// Locks on the audio around the playhead alone when it passes every lock check by itself.
    fn local_lock(
        &mut self,
        timeline: &SpeechTimeline,
        all: &[SpeechSegment],
        playback_position_ms: i64,
    ) -> Option<Outcome> {
        let track = self.track.clone();
        let playhead_frame = (playback_position_ms as f64 / FRAME_DURATION_MS) as i32;
        let from = (playhead_frame - LOCAL_BACK_FRAMES).max(0);
        let to = playhead_frame.saturating_add(LOCAL_AHEAD_FRAMES);
        let local = all_segments(timeline, from, to);
        let local_frames = known(&local);
        if local_frames < MIN_LOCAL_FRAMES || local_frames >= known(all) {
            return None;
        }
        let mut speech = prepare_full(&local)?;
        let estimate = speech.estimate(&track, &CANDIDATE_SCALES, None, None)?;
        let rival = rival_rate(&mut speech, &track, &estimate, &CANDIDATE_SCALES);
        let mut starts = Starts::default();
        if lock_blocker(&estimate, &local, local_frames, &track, rival.as_ref(), &mut starts, false).is_some() {
            return None;
        }
        // A few minutes can't tell a rate from its 0.1% neighbour. Wait until the rate is clear.
        let neighbour =
            speech.estimate(&track, &[estimate.scale * NEAR_RATE, estimate.scale / NEAR_RATE], None, None);
        if neighbour.is_some_and(|n| n.peak > estimate.peak - LOCAL_RATE_MARGIN) {
            return None;
        }
        let penalty = (if estimate.scale != 1.0 { NON_STANDARD_RATE_PENALTY } else { 0.0 })
            + (if estimate.shift_ms.abs() > NEAR_SHIFT_MS { FAR_SHIFT_PENALTY } else { 0.0 });
        if !starts_agree(&local, &estimate, &track, penalty, &mut starts) {
            return None;
        }
        let locked = SubtitleSyncModel::single(estimate.scale, estimate.shift_ms);
        self.model = Some(locked.clone());
        self.last_estimate = Some(estimate);
        self.provisional_model = None;
        self.waiting_reason = String::new();
        // Heard around the playhead itself: a later offset change there is a cut, not a wrong lock.
        self.live_confirmed = true;
        self.revalidated_frames = timeline.known_frame_count();
        Some(Outcome::Locked(locked, estimate))
    }

    /// Applies the current best guess early when it repeats on consecutive runs.
    fn provisional(&mut self, estimate: Estimate, segments: &[SpeechSegment], near: bool) -> Option<Outcome> {
        let previous = self.previous_candidate.replace(estimate);
        let min_prominence = if near { PROVISIONAL_NEAR_MIN_PROMINENCE } else { PROVISIONAL_MIN_PROMINENCE };
        let credible = !estimate.at_search_edge
            && estimate.cue_count >= (if near { PROVISIONAL_NEAR_MIN_CUES } else { PROVISIONAL_MIN_CUES })
            && estimate.speech_seconds >= PROVISIONAL_MIN_SPEECH_SECONDS
            && estimate.prominence >= min_prominence;
        let agrees = previous.is_some_and(|p| {
            p.scale == estimate.scale && (p.shift_ms - estimate.shift_ms).abs() <= PROVISIONAL_AGREEMENT_MS
        });
        self.agreeing_runs = if !credible {
            0
        } else if agrees {
            self.agreeing_runs + 1
        } else {
            1
        };
        if self.agreeing_runs == 1 {
            self.streak_start_analysed_seconds = estimate.analysed_seconds;
        }
        let repeats = if near { PROVISIONAL_NEAR_REQUIRED_REPEATS } else { PROVISIONAL_REQUIRED_REPEATS };
        let growth = if near {
            PROVISIONAL_NEAR_MIN_EVIDENCE_GROWTH_SECONDS
        } else {
            PROVISIONAL_MIN_EVIDENCE_GROWTH_SECONDS
        };
        if self.agreeing_runs < repeats {
            return None;
        }
        if estimate.analysed_seconds - self.streak_start_analysed_seconds < growth {
            return None;
        }
        if let Some(current) = self.provisional_model.as_ref().map(|m| m.segments[0]) {
            if current.scale == estimate.scale
                && (current.shift_ms - estimate.shift_ms).abs() < PROVISIONAL_MIN_MOVEMENT_MS
            {
                return None;
            }
        }
        if !distant_shift_supported(segments, &self.track, &estimate) {
            return None;
        }
        let updated = SubtitleSyncModel::single(estimate.scale, estimate.shift_ms);
        self.provisional_model = Some(updated.clone());
        Some(Outcome::Provisional(updated, estimate))
    }

    /// Withdraws an early estimate that newer audio keeps contradicting.
    fn retraction(&mut self, best: Estimate, global: Estimate) -> Option<Outcome> {
        let applied = self.provisional_model.as_ref()?.segments[0];
        self.disagreeing_runs = if (best.shift_ms - applied.shift_ms).abs() > RETRACT_DISAGREEMENT_MS {
            self.disagreeing_runs + 1
        } else {
            0
        };
        let stale = global.cue_count >= RETRACT_AFTER_CUES;
        if !stale && self.disagreeing_runs < RETRACT_DISAGREEING_RUNS {
            return None;
        }
        self.provisional_model = None;
        self.provisional_blocked = stale;
        self.agreeing_runs = 0;
        self.disagreeing_runs = 0;
        Some(Outcome::Retracted(best))
    }

    fn follow(
        &mut self,
        timeline: &SpeechTimeline,
        known_range: (i32, i32),
        current: SubtitleSyncModel,
        playback_position_ms: i64,
    ) -> Outcome {
        let track = self.track.clone();
        let frame_ms = FRAME_DURATION_MS;
        let segment = current.segments[current.segments.len() - 1];
        let segment_start_frame = (segment.from_media_ms as f64 / frame_ms) as i32;
        let to = known_range.1 + 1;

        // 1. Look for a jump near the playhead.
        let playhead_frame = (playback_position_ms as f64 / frame_ms) as i32;
        let local_from = known_range.0.max(segment_start_frame).max(playhead_frame - LOCAL_BACK_FRAMES);
        let local_to = to.min(playhead_frame.saturating_add(LOCAL_AHEAD_FRAMES));
        if local_to - local_from >= MIN_LOCAL_FRAMES
            && timeline.known_frames_in(local_from, local_to) >= MIN_LOCAL_FRAMES
        {
            let local = aligner::estimate_probabilities(
                timeline.snapshot(local_from, local_to),
                local_from,
                &track,
                &[segment.scale],
                -MAX_SHIFT_MS,
                MAX_SHIFT_MS,
                DETECTOR_BIAS_MS,
            );
            let usable =
                local.filter(|l| has_enough_evidence(l, MIN_LOCAL_CUES) && !l.at_search_edge);
            if usable.is_some_and(|l| {
                (l.shift_ms - segment.shift_ms).abs() <= STABLE_SHIFT_TOLERANCE_MS && l.separation >= ACCEPT_SEPARATION
            }) {
                self.live_confirmed = true;
            }
            if let Some(local) = usable.filter(|l| {
                (l.shift_ms - segment.shift_ms).abs() > JUMP_THRESHOLD_MS && l.prominence >= ACCEPT_PROMINENCE
            }) {
                let pending = self.pending_jump.replace(local);
                if pending.is_some_and(|p| (p.shift_ms - local.shift_ms).abs() <= STABLE_SHIFT_TOLERANCE_MS) {
                    self.pending_jump = None;
                    // Playback never heard the old mapping agree: replace it rather than add a step.
                    if !self.live_confirmed && current.segments.len() == 1 {
                        return self.relock(timeline, local, segment.scale);
                    }
                    if let Some(split) =
                        self.find_change_point(timeline, local_from, local_to, segment, local.shift_ms)
                    {
                        let mut segments = current.segments.clone();
                        segments.push(SubtitleSyncSegment {
                            from_media_ms: split,
                            scale: segment.scale,
                            shift_ms: local.shift_ms,
                        });
                        let jumped = SubtitleSyncModel::new(segments);
                        self.model = Some(jumped.clone());
                        self.last_estimate = Some(local);
                        return Outcome::Jumped(jumped, local);
                    }
                }
                return Outcome::Unchanged(Some(local));
            }
            self.pending_jump = None;
        }

        // 2. Re-check a single-segment lock against everything heard since.
        if current.segments.len() == 1 {
            if let Some(outcome) = self.revalidate(timeline, segment) {
                return outcome;
            }
        }

        // 3. Refine the active segment with everything heard since it started.
        let heard = all_segments(timeline, segment_start_frame, i32::MAX);
        let heard_frames = known(&heard);
        if heard_frames < MIN_KNOWN_FRAMES {
            return Outcome::Unchanged(None);
        }
        self.follow_runs += 1;
        if heard_frames >= RATE_CHECK_MIN_FRAMES && self.follow_runs % RATE_CHECK_EVERY_RUNS == 0 {
            if let Some(outcome) = self.rate_correction(&heard, &current, segment) {
                return outcome;
            }
        }
        let Some(refined) = aligner::estimate(
            &heard,
            &track,
            &[segment.scale],
            segment.shift_ms - REFINE_RANGE_MS,
            segment.shift_ms + REFINE_RANGE_MS,
            DETECTOR_BIAS_MS,
        ) else {
            return Outcome::Unchanged(None);
        };
        self.last_estimate = Some(refined);
        if refined.prominence < REFINE_MIN_PROMINENCE || !has_enough_evidence(&refined, MIN_CUES) {
            return Outcome::Unchanged(Some(refined));
        }
        let movement = (refined.shift_ms - segment.shift_ms).abs();
        if movement < REFINE_MIN_MOVEMENT_MS || movement > REFINE_MAX_STEP_MS {
            return Outcome::Unchanged(Some(refined));
        }
        let mut segments = current.segments.clone();
        let last = segments.len() - 1;
        segments[last] = SubtitleSyncSegment { shift_ms: refined.shift_ms, ..segment };
        let updated = SubtitleSyncModel::new(segments);
        self.model = Some(updated.clone());
        Outcome::Refined(updated, refined)
    }

    /// Replaces the whole mapping with one around `local`'s offset.
    fn relock(&mut self, timeline: &SpeechTimeline, local: Estimate, old_scale: f64) -> Outcome {
        let heard = all_segments(timeline, 0, i32::MAX);
        let scales = if old_scale == 1.0 { vec![1.0] } else { vec![1.0, old_scale] };
        let reach = REFINE_RANGE_MS + EDGE_MARGIN_MS;
        let track = self.track.clone();
        let refined = prepare_full(&heard)
            .and_then(|mut s| {
                s.estimate(&track, &scales, Some(local.shift_ms - reach), Some(local.shift_ms + reach))
            })
            .filter(|e| !e.at_search_edge)
            .unwrap_or(local);
        let relocked = SubtitleSyncModel::single(refined.scale, refined.shift_ms);
        self.model = Some(relocked.clone());
        self.last_estimate = Some(refined);
        self.live_confirmed = true;
        self.revalidated_frames = timeline.known_frame_count();
        Outcome::Jumped(relocked, refined)
    }

    /// Every REVALIDATE_FRAMES of new audio, searches everything heard as if no lock existed.
    fn revalidate(&mut self, timeline: &SpeechTimeline, segment: SubtitleSyncSegment) -> Option<Outcome> {
        let track = self.track.clone();
        let known_frames = timeline.known_frame_count();
        if known_frames - self.revalidated_frames < REVALIDATE_FRAMES {
            return None;
        }
        self.revalidated_frames = known_frames;
        let heard = all_segments(timeline, 0, i32::MAX);
        let heard_frames = known(&heard);
        let mut speech = prepare_full(&heard)?;
        if heard_frames >= SUPPORT_MIN_FRAMES {
            let support = speech.estimate(
                &track,
                &[segment.scale],
                Some(segment.shift_ms - SUPPORT_WINDOW_MS),
                Some(segment.shift_ms + SUPPORT_WINDOW_MS),
            );
            if let Some(support) = support.filter(|s| s.peak < MIN_LOCK_SUPPORT) {
                return Some(self.withdraw_lock(support));
            }
        }
        let mut starts = Starts::default();
        let peak = speech.estimate(&track, &CANDIDATE_SCALES, None, None)?;
        let candidate = stretched_when_clear(&track, &mut speech, &mut starts, &heard, peak);
        let rival = rival_rate(&mut speech, &track, &candidate, &CANDIDATE_SCALES);
        let fresh = if lock_blocker(&candidate, &heard, heard_frames, &track, rival.as_ref(), &mut starts, false)
            .is_none()
        {
            candidate
        } else if !self.live_confirmed && supports_correction(&mut speech, &track, &heard, segment, peak) {
            // A small rate adjustment can disguise an offset error: the original peak is checked unstretched.
            peak
        } else {
            return None;
        };
        // Compare where the two mappings put a line in the middle of what was heard.
        let middle = heard.get(heard.len() / 2)?;
        let mid_ms = (middle.from_frame + middle.probabilities.len() as i32 / 2) as f64 * FRAME_DURATION_MS;
        let subtitle_ms = (mid_ms - segment.shift_ms) / segment.scale;
        let apart = (subtitle_ms * fresh.scale + fresh.shift_ms - mid_ms).abs();
        if apart <= RELOCK_MIN_MS {
            return None;
        }
        let relocked = SubtitleSyncModel::single(fresh.scale, fresh.shift_ms);
        self.model = Some(relocked.clone());
        self.last_estimate = Some(fresh);
        self.live_confirmed = false;
        Some(Outcome::Jumped(relocked, fresh))
    }

    /// The lock's own mapping barely matches speech over minutes of audio: it was chance.
    fn withdraw_lock(&mut self, support: Estimate) -> Outcome {
        self.model = None;
        self.provisional_model = None;
        self.provisional_blocked = true;
        self.previous_candidate = None;
        self.pending_jump = None;
        self.live_confirmed = false;
        self.last_joint_frames = 0;
        self.agreeing_runs = 0;
        self.disagreeing_runs = 0;
        self.last_estimate = Some(support);
        Outcome::Retracted(support)
    }

    /// Re-tests the neighbouring 0.1% ratios once enough audio is in.
    fn rate_correction(
        &mut self,
        heard: &[SpeechSegment],
        current: &SubtitleSyncModel,
        segment: SubtitleSyncSegment,
    ) -> Option<Outcome> {
        let mut speech = prepare_full(heard)?;
        let here = speech.estimate(&self.track, &[segment.scale], None, None)?;
        let neighbour =
            speech.estimate(&self.track, &[segment.scale * NEAR_RATE, segment.scale / NEAR_RATE], None, None)?;
        if neighbour.at_search_edge || neighbour.peak < here.peak + RATE_SWITCH_MARGIN {
            return None;
        }
        let mut segments = current.segments.clone();
        let last = segments.len() - 1;
        segments[last] = SubtitleSyncSegment { scale: neighbour.scale, shift_ms: neighbour.shift_ms, ..segment };
        let updated = SubtitleSyncModel::new(segments);
        self.model = Some(updated.clone());
        self.last_estimate = Some(neighbour);
        Some(Outcome::Refined(updated, neighbour))
    }

    fn find_change_point(
        &self,
        timeline: &SpeechTimeline,
        from: i32,
        to: i32,
        segment: SubtitleSyncSegment,
        new_shift_ms: f64,
    ) -> Option<i64> {
        change_point(timeline, &self.track, from, to, segment.scale, segment.shift_ms, new_shift_ms)
            .map(|p| p.max(segment.from_media_ms + MIN_SEGMENT_MS))
    }
}

/// Media time within frames [from, to) where the subtitle stops following `old_shift_ms` and starts
/// following `new_shift_ms`. None when that stretch holds no known audio.
pub fn change_point(
    timeline: &SpeechTimeline,
    track: &SubtitleSpeechTrack,
    from: i32,
    to: i32,
    scale: f64,
    old_shift_ms: f64,
    new_shift_ms: f64,
) -> Option<i64> {
    let frame_ms = FRAME_DURATION_MS;
    let probabilities = timeline.snapshot(from, to);
    let mut sum = 0.0;
    let mut count = 0;
    for p in &probabilities {
        if !p.is_nan() {
            sum += *p as f64;
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    let mean = sum / count as f64;
    let bias_frames = DETECTOR_BIAS_MS / frame_ms;
    let old_lag = kround(old_shift_ms / frame_ms + bias_frames) as i32;
    let new_lag = kround(new_shift_ms / frame_ms + bias_frames) as i32;
    let old_track = track.render(from - old_lag, to - old_lag, scale);
    let new_track = track.render(from - new_lag, to - new_lag, scale);
    // Best split maximises the suffix sum of (new - old) agreement.
    let mut suffix = 0.0;
    let mut best_suffix = 0.0;
    let mut best_index = None;
    for i in (0..probabilities.len()).rev() {
        let p = probabilities[i];
        if !p.is_nan() {
            suffix += (p as f64 - mean) * (new_track[i] - old_track[i]);
        }
        if suffix > best_suffix {
            best_suffix = suffix;
            best_index = Some(i);
        }
    }
    best_index.map(|i| kround((from as i64 + i as i64) as f64 * frame_ms))
}

/// Whether `estimate` is strong enough to confirm `track`'s mapping.
pub fn is_lockable(
    estimate: &Estimate,
    segments: &[SpeechSegment],
    known_frames: i32,
    track: &SubtitleSpeechTrack,
    rival: Option<&Estimate>,
) -> bool {
    lock_blocker(estimate, segments, known_frames, track, rival, &mut Starts::default(), false).is_none()
}

/// Best match of `track` at a rate of another family than `estimate`'s, among `scales`.
pub fn rival_rate(
    speech: &mut PreparedSpeech,
    track: &SubtitleSpeechTrack,
    estimate: &Estimate,
    scales: &[f64],
) -> Option<Estimate> {
    let mut best: Option<Estimate> = None;
    for &scale in scales.iter().filter(|s| rate_family(**s) != rate_family(estimate.scale)) {
        if let Some(rival) = speech.estimate(track, &[scale], None, None).filter(|r| !r.at_search_edge) {
            if best.map_or(true, |b| rival.peak > b.peak) {
                best = Some(rival);
            }
        }
    }
    best
}

/// 0 for 1.0 and its 0.1% neighbours, +1 / -1 for the PAL speed-up / slow-down rates.
fn rate_family(scale: f64) -> i32 {
    if scale > 1.02 {
        1
    } else if scale < 0.98 {
        -1
    } else {
        0
    }
}

/// The plain rate is preferred over its 0.1% neighbours unless one fits clearly better.
fn stretched_when_clear(
    track: &SubtitleSpeechTrack,
    speech: &mut PreparedSpeech,
    starts: &mut Starts,
    segments: &[SpeechSegment],
    estimate: Estimate,
) -> Estimate {
    if let Some(rate23976) = rate_23976_for(estimate.scale) {
        return pal_rate(track, speech, starts, segments, estimate, rate23976);
    }
    if estimate.scale != 1.0 {
        return estimate;
    }
    let Some(neighbour) = speech.estimate(track, &[NEAR_RATE, 1.0 / NEAR_RATE], None, None) else { return estimate };
    if neighbour.at_search_edge || neighbour.peak < estimate.peak + STRETCH_OVERLAP_MARGIN {
        return estimate;
    }
    let Some(starts) = starts.get(segments) else { return estimate };
    let Some(plain) = starts.estimate(track.starts(), &[1.0], None, None) else { return estimate };
    let Some(stretched) = starts.estimate(track.starts(), &[neighbour.scale], None, None) else { return estimate };
    if stretched.peak >= plain.peak + STRETCH_STARTS_MARGIN {
        neighbour
    } else {
        estimate
    }
}

/// 25/24 and 25/23.976 score almost alike; keep the 24-based rate only when it clearly wins.
fn pal_rate(
    track: &SubtitleSpeechTrack,
    speech: &mut PreparedSpeech,
    starts: &mut Starts,
    segments: &[SpeechSegment],
    estimate: Estimate,
    rate23976: f64,
) -> Estimate {
    let Some(neighbour) = speech.estimate(track, &[rate23976], None, None) else { return estimate };
    if neighbour.at_search_edge {
        return estimate;
    }
    if estimate.peak < neighbour.peak + STRETCH_OVERLAP_MARGIN {
        return neighbour;
    }
    let Some(starts) = starts.get(segments) else { return estimate };
    let Some(base) = starts.estimate(track.starts(), &[estimate.scale], None, None) else { return estimate };
    let Some(other) = starts.estimate(track.starts(), &[rate23976], None, None) else { return estimate };
    if other.peak > base.peak + STRETCH_STARTS_MARGIN {
        neighbour
    } else {
        estimate
    }
}

fn lock_blocker(
    estimate: &Estimate,
    segments: &[SpeechSegment],
    known_frames: i32,
    track: &SubtitleSpeechTrack,
    rival: Option<&Estimate>,
    starts: &mut Starts,
    per_window_center: bool,
) -> Option<String> {
    // Separation, not prominence; other rates and far offsets need a clearer winner.
    let mut required = ACCEPT_SEPARATION;
    if estimate.scale != 1.0 {
        required += NON_STANDARD_RATE_PENALTY;
    }
    if estimate.shift_ms.abs() > NEAR_SHIFT_MS {
        required += FAR_SHIFT_PENALTY;
    }
    let reason = if known_frames < MIN_KNOWN_FRAMES {
        "Collecting audio (need 60s for confirmation)".to_string()
    } else if estimate.cue_count < MIN_CUES {
        format!("Too few overlapping dialogue lines (need {MIN_CUES})")
    } else if !(estimate.speech_seconds >= MIN_SPEECH_SECONDS) {
        format!("Too little detected speech (need {}s)", MIN_SPEECH_SECONDS as i32)
    } else if estimate.at_search_edge {
        "Best timing is at the 60s search boundary; match is unreliable".to_string()
    } else if rival.is_some_and(|rival| {
        rival.peak >= estimate.peak - RATE_FAMILY_MARGIN
            && !starts_prefer_rate(segments, estimate, rival, track, starts)
    }) {
        "Another frame rate matches almost as well; waiting for audio that tells them apart".to_string()
    } else if !(estimate.separation >= required)
        && !(known_frames >= START_MIN_KNOWN_FRAMES
            && starts_agree(segments, estimate, track, required - ACCEPT_SEPARATION, starts))
    {
        "Several timings match similarly; waiting for a clearer match".to_string()
    } else if !confirmed_by_both_halves(segments, estimate, track, per_window_center) {
        "Timing does not agree across both halves of the analysed audio".to_string()
    } else if !distant_shift_supported(segments, track, estimate) {
        "Timing lacks support from speech starts".to_string()
    } else {
        return None;
    };
    Some(reason)
}

/// An ambiguous overlap still counts as clear when line starts alone find the same offset.
fn starts_agree(
    segments: &[SpeechSegment],
    estimate: &Estimate,
    track: &SubtitleSpeechTrack,
    penalty: f64,
    starts: &mut Starts,
) -> bool {
    let Some(found) = starts.get(segments).and_then(|s| s.estimate(track.starts(), &[estimate.scale], None, None))
    else {
        return false;
    };
    !found.at_search_edge
        && (found.shift_ms - estimate.shift_ms).abs() <= STARTS_AGREEMENT_MS
        && found.separation >= ACCEPT_START_SEPARATION + penalty / 2.0
}

/// Settles a rate that overlap alone can't tell from `rival`'s, by line starts.
fn starts_prefer_rate(
    segments: &[SpeechSegment],
    estimate: &Estimate,
    rival: &Estimate,
    track: &SubtitleSpeechTrack,
    starts: &mut Starts,
) -> bool {
    let Some(starts) = starts.get(segments) else { return false };
    let Some(own) = starts.estimate(track.starts(), &[estimate.scale], None, None) else { return false };
    let other = starts
        .estimate(track.starts(), &[rival.scale], None, None)
        .map(|e| e.peak)
        .unwrap_or(f64::NEG_INFINITY);
    !own.at_search_edge
        && (own.shift_ms - estimate.shift_ms).abs() <= STARTS_AGREEMENT_MS
        && own.peak >= other + RATE_STARTS_MARGIN
}

fn has_enough_evidence(estimate: &Estimate, min_cues: i32) -> bool {
    estimate.cue_count >= min_cues && estimate.speech_seconds >= MIN_SPEECH_SECONDS
}

/// A real match shows up in both halves of the audio.
fn confirmed_by_both_halves(
    segments: &[SpeechSegment],
    estimate: &Estimate,
    track: &SubtitleSpeechTrack,
    per_window_center: bool,
) -> bool {
    let frame_halves = split_by_known_frames(segments);
    if halves_agree(&frame_halves, estimate, track, per_window_center) {
        return true;
    }
    if segments.len() < 2 {
        return false;
    }
    // Speech-balanced halves only when one half is speech-starved (a silent opening).
    let speech = |half: &[SpeechSegment]| half.iter().map(speech_sum).sum::<f64>();
    let (first, second) = (speech(&frame_halves[0]), speech(&frame_halves[1]));
    let total = first + second;
    if total <= 0.0 || first.min(second) >= total * 0.25 {
        return false;
    }
    split_segments_by_speech(segments)
        .is_some_and(|halves| halves_agree(&halves, estimate, track, per_window_center))
}

fn speech_sum(segment: &SpeechSegment) -> f64 {
    segment.probabilities.iter().filter(|p| !p.is_nan()).map(|p| *p as f64).sum()
}

fn halves_agree(
    halves: &[Vec<SpeechSegment>; 2],
    estimate: &Estimate,
    track: &SubtitleSpeechTrack,
    per_window_center: bool,
) -> bool {
    halves.iter().all(|half| {
        aligner::prepare_centered(half, -MAX_SHIFT_MS, MAX_SHIFT_MS, DETECTOR_BIAS_MS, per_window_center)
            .and_then(|mut s| s.estimate(track, &[estimate.scale], None, None))
            .is_some_and(|r| {
                !r.at_search_edge
                    && r.cue_count >= MIN_HALF_CUES
                    && (r.shift_ms - estimate.shift_ms).abs() <= HALF_AGREEMENT_MS
            })
    })
}

/// Splits at a segment boundary into parts with balanced speech. None unless at least two segments
/// carry meaningful speech, so a single noisy stretch can never confirm itself.
fn split_segments_by_speech(segments: &[SpeechSegment]) -> Option<[Vec<SpeechSegment>; 2]> {
    if segments.len() < 2 {
        return None;
    }
    let minimum = MIN_HALF_SPEECH_SECONDS * FRAMES_PER_SECOND;
    let per_segment: Vec<f64> = segments.iter().map(speech_sum).collect();
    let total: f64 = per_segment.iter().sum();
    if per_segment.iter().filter(|s| **s >= minimum).count() < 2 {
        return None;
    }
    let mut best: Option<(usize, f64)> = None;
    let mut seen = 0.0;
    for (i, speech) in per_segment.iter().enumerate().take(segments.len() - 1) {
        seen += speech;
        let difference = (seen - total / 2.0).abs();
        if seen >= minimum && total - seen >= minimum && best.map_or(true, |b| difference < b.1) {
            best = Some((i + 1, difference));
        }
    }
    let (split, _) = best?;
    Some([segments[..split].to_vec(), segments[split..].to_vec()])
}

/// Splits `segments` in time into two parts holding half of the known frames each.
fn split_by_known_frames(segments: &[SpeechSegment]) -> [Vec<SpeechSegment>; 2] {
    let half = known(segments) / 2;
    let mut first = Vec::new();
    let mut second = Vec::new();
    let mut seen = 0;
    for segment in segments {
        let frames = segment.known_frames();
        if seen >= half {
            second.push(segment.clone());
        } else if seen + frames <= half {
            first.push(segment.clone());
        } else {
            let p = &segment.probabilities;
            let mut split = 0;
            let mut count = seen;
            while split < p.len() && count < half {
                if !p[split].is_nan() {
                    count += 1;
                }
                split += 1;
            }
            first.push(SpeechSegment::new(segment.from_frame, p[..split].to_vec()));
            second.push(SpeechSegment::new(segment.from_frame + split as i32, p[split..].to_vec()));
        }
        seen += frames;
    }
    [first, second]
}

pub fn is_standard_rate(scale: f64) -> bool {
    (scale - 1.0).abs() < 0.002
}

/// Reuses the initial search. A weak peak can still have strong line starts, but a long rolling
/// window would repeatedly test chance matches.
pub fn joint_search_due(estimate: &Estimate, frames: i32, previous: i32) -> bool {
    (JOINT_MIN_FRAMES..=SEARCH_SKIP_FROM_FRAMES).contains(&frames)
        && frames - previous >= JOINT_RETRY_FRAMES
        && estimate.speech_seconds >= MIN_SPEECH_SECONDS
        && estimate.peak >= MIN_LOCK_SUPPORT
}

pub fn prepare_joint_starts(segments: &[SpeechSegment]) -> Option<JointStarts> {
    if segments.len() < 2 || known(segments) < JOINT_MIN_FRAMES {
        return None;
    }
    let rises = aligner::smooth_starts(segments);
    let prepared = aligner::prepare(&rises, -MAX_SHIFT_MS, MAX_SHIFT_MS, DETECTOR_BIAS_MS)?;
    Some(JointStarts { rises, prepared })
}

/// A late second opinion for a dispersed set of samples: the same mapping must be near the best on
/// both channels and beat every competing rate.
pub fn joint_lock(
    speech: &mut PreparedSpeech,
    starts: &mut JointStarts,
    track: &SubtitleSpeechTrack,
) -> Option<JointMatch> {
    let fit = speech.joint_match(track, starts, false)?;
    confirmed_joint_match(starts, track, fit)
}

fn confirmed_joint_match(starts: &JointStarts, track: &SubtitleSpeechTrack, fit: JointMatch) -> Option<JointMatch> {
    let offset = fit.shift_ms.abs();
    // A small adjustment at normal speed is not worth taking over from the file.
    if fit.scale == 1.0 && offset < HALF_AGREEMENT_MS {
        return None;
    }
    // A small rate change can hide an edit between samples.
    if fit.scale != 1.0 && is_standard_rate(fit.scale) && offset > NEAR_SHIFT_MS {
        return None;
    }
    if offset >= MAX_SHIFT_MS - EDGE_MARGIN_MS
        || fit.overlap < 0.4
        || fit.onset < 0.16
        || fit.margin < 0.025
        || fit.family_margin < 0.07
        || (fit.scale != 1.0 && fit.margin < 0.04)
        || fit.overlap_loss > 0.015
        || fit.onset_loss > 0.015
    {
        return None;
    }
    let support = start_support(&starts.rises, track, fit.scale, fit.shift_ms);
    if support.scenes < 2 || support.hits < 8 || support.cues < 12 {
        return None;
    }
    if support.hits < 12 && fit.margin < ACCEPT_START_SEPARATION {
        return None;
    }
    // At normal speed three separate scenes can independently confirm the delay.
    let consistent = fit.scale == 1.0 && fit.overlap >= 0.60 && support.strong_scenes >= 3;
    let required = if offset > DISTANT_SHIFT_MS
        || (fit.scale != 1.0 && offset > NEAR_SHIFT_MS && fit.family_margin < ACCEPT_SEPARATION)
    {
        5.5
    } else if consistent && offset <= NEAR_SHIFT_MS && support.hits >= MIN_CUES {
        3.5
    } else if consistent && fit.margin >= ACCEPT_SEPARATION {
        4.0
    } else if support.hits < 12 {
        5.0
    } else if offset > NEAR_SHIFT_MS {
        4.75
    } else {
        4.25
    };
    (support.score >= required).then_some(fit)
}

/// A poor coverage score can still have many precisely timed starts across scenes.
fn fallback_timing(
    speech: &mut PreparedSpeech,
    starts: &mut JointStarts,
    track: &SubtitleSpeechTrack,
    raw: JointMatch,
) -> Option<Estimate> {
    let onset = start_support(&starts.rises, track, raw.scale, raw.shift_ms);
    let raw_offset = raw.shift_ms.abs();
    let strong_onset_only = raw.overlap >= 0.15
        && onset.hits >= 15
        && onset.strong_scenes >= 3
        && ((raw_offset < NEAR_SHIFT_MS
            && raw.onset >= 0.20
            && raw.margin >= 0.03
            && raw.family_margin >= 0.04
            && onset.score >= 5.0)
            || (raw_offset < DISTANT_SHIFT_MS
                && raw.onset >= 0.22
                && raw.margin >= 0.06
                && raw.family_margin >= 0.10
                && onset.score >= 5.5
                && (raw.scale == 1.0 || !is_standard_rate(raw.scale))));
    if strong_onset_only {
        return speech.joint_estimate(track, &raw, true);
    }
    // A tiny drift should not overrule a materially better overlap peak.
    if raw.scale != 1.0
        && is_standard_rate(raw.scale)
        && raw_offset < NEAR_SHIFT_MS
        && raw.overlap_loss <= RATE_FAMILY_MARGIN
        && raw.overlap >= 0.70
        && raw.onset >= 0.25
        && raw.margin >= 0.02
        && raw.family_margin >= 0.05
        && onset.score >= 4.0
        && onset.hits >= 12
        && onset.scenes >= 2
    {
        return speech.joint_estimate(track, &raw, true);
    }
    // Resolve close rivals in favour of common frame rates and smaller offsets. The preference only ranks
    // candidates: coverage and line starts are still checked unweighted.
    let fit = speech.joint_match(track, starts, true)?;
    let offset = fit.shift_ms.abs();
    if offset > MAX_SHIFT_MS - EDGE_MARGIN_MS {
        return None;
    }
    let support = if fit.scale == raw.scale && fit.shift_ms == raw.shift_ms {
        onset
    } else {
        start_support(&starts.rises, track, fit.scale, fit.shift_ms)
    };
    let pal_conversion = fit.scale == 25.0 / 23.976 || fit.scale == 23.976 / 25.0;
    // Sparse dialogue can miss the normal cue minimum even late in the search.
    let sparse_pal = pal_conversion
        && offset <= NEAR_SHIFT_MS
        && support.cues < MIN_CUES
        && fit.family_margin >= 2.0 * ACCEPT_SEPARATION
        && fit.overlap >= 0.6
        && fit.onset >= 0.2
        && fit.margin >= 0.025
        && support.score >= 4.0
        && support.hits >= 4
        && support.hits * 3 >= support.cues
        && support.strong_scenes >= 1
        && known(&starts.rises) >= JOINT_MIN_FRAMES + JOINT_RETRY_FRAMES;
    let small_offset = fit.scale == 1.0 && (HALF_AGREEMENT_MS..=NEAR_SHIFT_MS).contains(&offset);
    let dense = small_offset
        && support.scenes >= 3
        && support.cues >= 12
        && support.hits >= MIN_HALF_CUES
        && support.score >= 2.0
        && fit.overlap >= 0.75
        && fit.overlap_loss <= NEAR_PEAK_TOLERANCE
        && fit.family_margin >= ACCEPT_SEPARATION;
    if sparse_pal || dense {
        // Coverage alone and the weighted search must agree on rate and offset.
        let peak = speech.estimate(track, &CANDIDATE_SCALES, None, None)?;
        if fit.scale == peak.scale && (fit.shift_ms - peak.shift_ms).abs() <= HALF_AGREEMENT_MS {
            return Some(peak);
        }
    }
    if support.scenes < 2 || support.cues < 12 || support.hits < 6 {
        return None;
    }
    let precise_starts = small_offset
        && fit.overlap >= 0.5
        && fit.onset >= 0.2
        && fit.margin >= ACCEPT_START_SEPARATION
        && fit.family_margin >= ACCEPT_SEPARATION
        && support.score >= 5.0
        && support.strong_scenes >= 2;
    let consistent = support.strong_scenes >= 3
        && offset <= NEAR_SHIFT_MS
        && fit.margin >= ACCEPT_START_SEPARATION
        && fit.family_margin >= ACCEPT_SEPARATION;
    let strong = fit.onset >= 0.25
        && fit.overlap >= 0.6
        && support.score >= 4.5
        && (fit.margin >= ACCEPT_SEPARATION || consistent);
    let near = small_offset
        && fit.overlap >= 0.75
        && fit.onset >= 0.16
        && fit.margin >= 0.02
        && fit.family_margin >= ACCEPT_SEPARATION
        && support.score >= 2.7
        && support.hits >= MIN_HALF_CUES;
    // For a large PAL conversion also require the unweighted overlap peak at the same lag.
    let pal = pal_conversion
        && offset > NEAR_SHIFT_MS
        && offset <= DISTANT_SHIFT_MS
        && fit.overlap >= 0.6
        && fit.onset >= 0.17
        && fit.margin >= 0.04
        && fit.family_margin >= 0.04
        && fit.overlap_loss <= 0.01
        && support.score >= 2.7
        && support.strong_scenes >= 2
        && support.hits >= 8
        && {
            let unweighted = speech.estimate(track, &[fit.scale], None, None)?;
            (0.0..=HALF_AGREEMENT_MS).contains(&(fit.shift_ms - unweighted.shift_ms))
        };
    if !precise_starts && !strong && !near && !pal {
        return None;
    }
    speech.joint_estimate(track, &fit, true)
}

/// A quiet opening can make a step-shaped plateau across segments. Centring each window on its own mean
/// removes the difference between them and restores the peak.
fn within_window_timing(
    track: &SubtitleSpeechTrack,
    segments: &[SpeechSegment],
    known_frames: i32,
    global: &Estimate,
    joint: &mut JointStarts,
    starts: &mut Starts,
) -> Option<Estimate> {
    if segments.len() < 2 {
        return None;
    }
    let mut within = aligner::prepare_centered(segments, -MAX_SHIFT_MS, MAX_SHIFT_MS, DETECTOR_BIAS_MS, true)?;
    if let Some(raw) = within.estimate(track, &CANDIDATE_SCALES, None, None) {
        let candidate = match rate_23976_for(raw.scale) {
            Some(rate) => pal_rate(track, &mut within, starts, segments, raw, rate),
            None => raw,
        };
        let agrees_with_global =
            candidate.scale == global.scale && (candidate.shift_ms - global.shift_ms).abs() <= HALF_AGREEMENT_MS;
        let rate_trusted = candidate.scale == 1.0 || !is_standard_rate(candidate.scale) || agrees_with_global;
        let penalty = (if candidate.scale != 1.0 { NON_STANDARD_RATE_PENALTY } else { 0.0 })
            + (if candidate.shift_ms.abs() > NEAR_SHIFT_MS { FAR_SHIFT_PENALTY } else { 0.0 });
        if rate_trusted {
            let rival = rival_rate(&mut within, track, &candidate, &CANDIDATE_SCALES);
            if lock_blocker(&candidate, segments, known_frames, track, rival.as_ref(), starts, true).is_none()
                && (agrees_with_global
                    || (starts_agree(segments, &candidate, track, penalty, starts) && {
                        let support = start_support(&joint.rises, track, candidate.scale, candidate.shift_ms);
                        support.scenes >= 2 && support.hits >= 8 && support.score >= 3.5
                    }))
            {
                return Some(candidate);
            }
        }
    }
    let fit = within.joint_match(track, joint, false)?;
    let offset = fit.shift_ms.abs();
    if offset >= MAX_SHIFT_MS - EDGE_MARGIN_MS
        || (fit.scale == 1.0 && offset < HALF_AGREEMENT_MS)
        || (fit.scale != 1.0 && is_standard_rate(fit.scale) && offset > NEAR_SHIFT_MS)
    {
        return None;
    }
    let distant_or_rated = fit.scale != 1.0 || offset > NEAR_SHIFT_MS;
    let min_margin = if distant_or_rated { 0.12 } else { 0.10 };
    let min_family_margin = if distant_or_rated { 0.14 } else { 0.12 };
    if fit.overlap < 0.30
        || fit.onset < 0.16
        || fit.margin < min_margin
        || fit.family_margin < min_family_margin
        || fit.overlap_loss > 0.02
        || fit.onset_loss > 0.02
    {
        return None;
    }
    let support = start_support(&joint.rises, track, fit.scale, fit.shift_ms);
    if support.scenes < 2 || support.hits < 8 || support.cues < 12 || support.score < 4.5 {
        return None;
    }
    within.joint_estimate(track, &fit, false)
}

/// A lock made from distant samples can fail both the two-half test and the local jump test once playback
/// reaches a different scene. It is only replaced when the full overlap peak and line starts beat it.
fn supports_correction(
    speech: &mut PreparedSpeech,
    track: &SubtitleSpeechTrack,
    heard: &[SpeechSegment],
    old: SubtitleSyncSegment,
    fresh: Estimate,
) -> bool {
    if fresh.scale != 1.0
        || fresh.shift_ms.abs() > NEAR_SHIFT_MS
        || fresh.peak < 0.55
        || fresh.separation < ACCEPT_START_SEPARATION
        || !has_enough_evidence(&fresh, MIN_CUES)
    {
        return false;
    }
    if old.scale == fresh.scale && (fresh.shift_ms - old.shift_ms).abs() <= RELOCK_MIN_MS {
        return false;
    }
    let Some(previous) = speech.estimate(
        track,
        &[old.scale],
        Some(old.shift_ms - SUPPORT_WINDOW_MS),
        Some(old.shift_ms + SUPPORT_WINDOW_MS),
    ) else {
        return false;
    };
    if previous.peak + RATE_FAMILY_MARGIN > fresh.peak {
        return false;
    }
    let Some(mut starts) = prepare_joint_starts(heard) else { return false };
    let Some(fit) = speech.joint_match(track, &mut starts, false) else { return false };
    if fit.scale != fresh.scale
        || (fit.shift_ms - fresh.shift_ms).abs() > HALF_AGREEMENT_MS
        || fit.family_margin < ACCEPT_SEPARATION
    {
        return false;
    }
    let support = start_support(&starts.rises, track, fit.scale, fit.shift_ms);
    if support.scenes < 2 || support.hits < MIN_LOCAL_CUES {
        return false;
    }
    // Nearby rates often tie. When coverage improves decisively, agreement across one more scene is asked.
    let decisive =
        fresh.peak - previous.peak >= ACCEPT_START_SEPARATION && support.scenes >= 3 && support.score >= 3.5;
    decisive || (fit.margin >= RATE_FAMILY_MARGIN && support.score >= 4.0)
}

/// Weak coverage, a rate change or a long shift can align unrelated stretches of dialogue on both halves:
/// the line boundaries are checked before such a match is shown.
fn distant_shift_supported(segments: &[SpeechSegment], track: &SubtitleSpeechTrack, estimate: &Estimate) -> bool {
    let offset = estimate.shift_ms.abs();
    if (offset <= NEAR_SHIFT_MS && (estimate.scale == 1.0 || estimate.peak >= 0.5))
        || (offset <= DISTANT_SHIFT_MS && estimate.peak >= 0.65)
        || estimate.peak >= 0.70
    {
        return true;
    }
    let support = start_support(&aligner::smooth_starts(segments), track, estimate.scale, estimate.shift_ms);
    if estimate.scale == 1.0
        && offset <= DISTANT_SHIFT_MS
        && support.scenes >= 2
        && support.hits >= 5
        && estimate.peak >= 0.55
    {
        return true;
    }
    support.hits >= 4 && support.score >= 2.5
}

#[derive(Clone, Copy, Debug)]
pub struct StartSupport {
    pub score: f64,
    pub hits: i32,
    pub cues: i32,
    pub scenes: i32,
    pub strong_scenes: i32,
}

/// How far the middle value stands out from the others, in standard deviations.
fn centre_score(values: &[f64]) -> f64 {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let deviation = (values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n).sqrt();
    if deviation > 0.0 {
        (values[values.len() / 2] - mean) / deviation
    } else {
        0.0
    }
}

/// Tests the coincidence of line starts against other placements in the same scenes. This discounts
/// dense dialogue where almost any offset looks good.
pub fn start_support(rises: &[SpeechSegment], track: &SubtitleSpeechTrack, scale: f64, shift_ms: f64) -> StartSupport {
    // 100 placements either side in 128 ms steps. The centre is the proposed mapping.
    const CENTRE: i64 = 100;
    let mut sums = [0.0f64; 2 * CENTRE as usize + 1];
    let mut support = StartSupport { score: 0.0, hits: 0, cues: 0, scenes: 0, strong_scenes: 0 };
    for part in rises {
        let p = &part.probabilities;
        if (p.len() as f64) < 10.0 * FRAMES_PER_SECOND {
            continue;
        }
        let mut local = 0;
        let mut local_sums = [0.0f64; 2 * CENTRE as usize + 1];
        for &start in &track.starts_ms {
            let frame = kround((start as f64 * scale + shift_ms + DETECTOR_BIAS_MS) / FRAME_DURATION_MS)
                - part.from_frame as i64;
            if frame < 0 || frame >= p.len() as i64 || p[frame as usize].is_nan() {
                continue;
            }
            support.cues += 1;
            if p[frame as usize] >= 0.18 {
                local += 1;
            }
            for (i, sum) in local_sums.iter_mut().enumerate() {
                let value = p[(frame + (i as i64 - CENTRE) * 4).rem_euclid(p.len() as i64) as usize];
                if !value.is_nan() {
                    *sum += value as f64;
                }
            }
        }
        support.hits += local;
        for (sum, value) in sums.iter_mut().zip(&local_sums) {
            *sum += value;
        }
        if local >= 2 {
            support.scenes += 1;
            if centre_score(&local_sums) >= 1.5 {
                support.strong_scenes += 1;
            }
        }
    }
    support.score = centre_score(&sums);
    support
}
