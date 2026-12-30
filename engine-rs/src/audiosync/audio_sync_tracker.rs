//! Port of AudioSyncTracker.kt. Pure logic: `update` is called periodically with the growing
//! speech timeline.

use std::fmt;
use std::sync::Arc;

use super::audio_sync_platform::{kround, to_fixed};
use super::speech_timeline::{SpeechSegment, SpeechTimeline, DEFAULT_JOIN_GAP_FRAMES, FRAME_DURATION_MS};
use super::subtitle_audio_aligner::{
    self as aligner, Estimate, PreparedSpeech, CANDIDATE_SCALES, DETECTOR_BIAS_MS, EDGE_MARGIN_MS,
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
                format!("from={}ms scale={} shift={}ms", s.from_media_ms, to_fixed(s.scale, 5), kround(s.shift_ms))
            })
            .collect();
        write!(f, "[{}]", parts.join(", "))
    }
}

/// Thresholds for the early, unconfirmed estimate shown while evidence is still thin.
#[derive(Clone, Copy, Debug)]
pub struct ProvisionalPolicy {
    pub min_known_seconds: f64,
    pub min_cues: i32,
    pub min_speech_seconds: f64,
    pub min_prominence: f64,
    pub agreement_ms: f64,
    pub min_movement_ms: f64,
    /// Consecutive runs that must agree before the estimate is applied.
    pub required_repeats: i32,
    pub min_evidence_growth_seconds: f64,
    pub near_range_ms: f64,
    pub near_min_cues: i32,
    pub near_min_prominence: f64,
    pub near_required_repeats: i32,
    pub near_min_evidence_growth_seconds: f64,
    /// Negative disables the other-rate veto.
    pub rate_veto_margin: f64,
}

impl Default for ProvisionalPolicy {
    fn default() -> Self {
        Self {
            min_known_seconds: 20.0,
            min_cues: 8,
            min_speech_seconds: 5.0,
            min_prominence: 0.15,
            agreement_ms: 300.0,
            min_movement_ms: 120.0,
            required_repeats: 3,
            min_evidence_growth_seconds: 20.0,
            near_range_ms: 8_000.0,
            near_min_cues: 5,
            near_min_prominence: 0.08,
            near_required_repeats: 2,
            near_min_evidence_growth_seconds: 10.0,
            rate_veto_margin: 0.0,
        }
    }
}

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
const LOCAL_BACK_FRAMES: i32 = (180.0 * FRAMES_PER_SECOND) as i32;
const LOCAL_AHEAD_FRAMES: i32 = (180.0 * FRAMES_PER_SECOND) as i32;
pub const MAX_SHIFT_MS: f64 = 60_000.0;
const RATE_CHECK_MIN_FRAMES: i32 = (15.0 * 60.0 * FRAMES_PER_SECOND) as i32;
const RATE_CHECK_EVERY_RUNS: i32 = 6;
const NEAR_RATE: f64 = 24_000.0 / 23_976.0;
const RATE_SWITCH_MARGIN: f64 = 0.004;
const RATE_FAMILY_MARGIN: f64 = 0.03;
const RATE_STARTS_MARGIN: f64 = 0.03;
const MIN_CUES: i32 = 20;
const MIN_HALF_CUES: i32 = 8;
const HALF_AGREEMENT_MS: f64 = 400.0;
const NON_STANDARD_RATE_PENALTY: f64 = 0.04;
const MIN_LOCAL_CUES: i32 = 15;
const MIN_SPEECH_SECONDS: f64 = 12.0;
pub const ACCEPT_PROMINENCE: f64 = 0.12;
/// Lock threshold on `Estimate::separation`.
pub const ACCEPT_SEPARATION: f64 = 0.12;
const ACCEPT_START_SEPARATION: f64 = 0.07;
const START_MIN_KNOWN_FRAMES: i32 = (90.0 * FRAMES_PER_SECOND) as i32;
const LOCAL_RATE_MARGIN: f64 = 0.001;
const STRETCH_OVERLAP_MARGIN: f64 = 0.005;
const STRETCH_STARTS_MARGIN: f64 = 0.005;
const STARTS_AGREEMENT_MS: f64 = 250.0;
const NEAR_SHIFT_MS: f64 = 8_000.0;
const FAR_SHIFT_PENALTY: f64 = 0.04;
const REVALIDATE_FRAMES: i32 = (45.0 * FRAMES_PER_SECOND) as i32;
const RELOCK_MIN_MS: f64 = 1_000.0;
const MIN_LOCK_SUPPORT: f64 = 0.2;
const SUPPORT_MIN_FRAMES: i32 = (240.0 * FRAMES_PER_SECOND) as i32;
const SUPPORT_WINDOW_MS: f64 = 100.0;
const STABLE_SHIFT_TOLERANCE_MS: f64 = 250.0;
const JUMP_THRESHOLD_MS: f64 = 1_000.0;
const REFINE_RANGE_MS: f64 = 1_500.0;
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
    provisional_policy: ProvisionalPolicy,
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
    follow_runs: i32,
    pending_jump: Option<Estimate>,
    live_confirmed: bool,
    revalidated_frames: i32,
    searched_frames: i32,
    searched_playhead_frame: i32,
}

impl AudioSyncTracker {
    pub fn new(track: Arc<SubtitleSpeechTrack>) -> Self {
        Self::with_policy(track, ProvisionalPolicy::default())
    }

    pub fn with_policy(track: Arc<SubtitleSpeechTrack>, provisional_policy: ProvisionalPolicy) -> Self {
        Self {
            track,
            provisional_policy,
            model: None,
            provisional_model: None,
            previous_candidate: None,
            agreeing_runs: 0,
            disagreeing_runs: 0,
            provisional_blocked: false,
            streak_start_analysed_seconds: 0.0,
            last_estimate: None,
            waiting_reason: "Waiting for analysed audio".to_string(),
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
        let provisional_frames = (self.provisional_policy.min_known_seconds * FRAMES_PER_SECOND) as i32;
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
        let blocker = lock_blocker(&estimate, &segments, known_frames, &track, rival.as_ref(), &mut starts);
        let Some(blocker) = blocker else {
            self.waiting_reason = String::new();
            let locked = SubtitleSyncModel::single(estimate.scale, estimate.shift_ms);
            self.model = Some(locked.clone());
            self.provisional_model = None;
            self.live_confirmed = false;
            self.revalidated_frames = known_frames;
            return Outcome::Locked(locked, estimate);
        };
        if let Some(outcome) = self.local_lock(timeline, &segments, playback_position_ms) {
            return outcome;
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
        let policy = self.provisional_policy;
        let near = speech.estimate(&track, &[1.0], Some(-policy.near_range_ms), Some(policy.near_range_ms));
        let use_near = near.filter(|n| {
            !n.at_search_edge
                && (candidate.shift_ms.abs() <= policy.near_range_ms || n.peak >= candidate.peak - NEAR_PEAK_TOLERANCE)
        });
        let best = use_near.unwrap_or(candidate);
        if policy.rate_veto_margin >= 0.0
            && best.scale == 1.0
            && estimate.scale != 1.0
            && estimate.peak >= best.peak + policy.rate_veto_margin
        {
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
        self.provisional(best, use_near.is_some()).unwrap_or(Outcome::Searching(Some(estimate)))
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
        if lock_blocker(&estimate, &local, local_frames, &track, rival.as_ref(), &mut starts).is_some() {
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
    fn provisional(&mut self, estimate: Estimate, near: bool) -> Option<Outcome> {
        let policy = self.provisional_policy;
        let previous = self.previous_candidate.replace(estimate);
        let min_prominence = if near { policy.near_min_prominence } else { policy.min_prominence };
        let credible = !estimate.at_search_edge
            && estimate.cue_count >= (if near { policy.near_min_cues } else { policy.min_cues })
            && estimate.speech_seconds >= policy.min_speech_seconds
            && estimate.prominence >= min_prominence;
        let agrees = previous.is_some_and(|p| {
            p.scale == estimate.scale && (p.shift_ms - estimate.shift_ms).abs() <= policy.agreement_ms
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
        let repeats = if near { policy.near_required_repeats } else { policy.required_repeats };
        let growth =
            if near { policy.near_min_evidence_growth_seconds } else { policy.min_evidence_growth_seconds };
        if self.agreeing_runs < repeats {
            return None;
        }
        if estimate.analysed_seconds - self.streak_start_analysed_seconds < growth {
            return None;
        }
        if let Some(current) = self.provisional_model.as_ref().map(|m| m.segments[0]) {
            if current.scale == estimate.scale
                && (current.shift_ms - estimate.shift_ms).abs() < policy.min_movement_ms
            {
                return None;
            }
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
        if movement < REFINE_MIN_MOVEMENT_MS || movement > REFINE_RANGE_MS - 2.0 * frame_ms {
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
        let fresh = speech.estimate(&track, &CANDIDATE_SCALES, None, None)?;
        let fresh = stretched_when_clear(&track, &mut speech, &mut starts, &heard, fresh);
        let rival = rival_rate(&mut speech, &track, &fresh, &CANDIDATE_SCALES);
        if lock_blocker(&fresh, &heard, heard_frames, &track, rival.as_ref(), &mut starts).is_some() {
            return None;
        }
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
    lock_blocker(estimate, segments, known_frames, track, rival, &mut Starts::default()).is_none()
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
    } else if !confirmed_by_both_halves(segments, estimate, track) {
        "Timing does not agree across both halves of the analysed audio".to_string()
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
fn confirmed_by_both_halves(segments: &[SpeechSegment], estimate: &Estimate, track: &SubtitleSpeechTrack) -> bool {
    split_by_known_frames(segments).iter().all(|half| {
        aligner::estimate(half, track, &[estimate.scale], -MAX_SHIFT_MS, MAX_SHIFT_MS, DETECTOR_BIAS_MS)
            .is_some_and(|r| {
                !r.at_search_edge
                    && r.cue_count >= MIN_HALF_CUES
                    && (r.shift_ms - estimate.shift_ms).abs() <= HALF_AGREEMENT_MS
            })
    })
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
