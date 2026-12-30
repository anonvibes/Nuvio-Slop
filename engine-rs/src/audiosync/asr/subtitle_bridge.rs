//! Port of SubtitleBridge.kt: aligns a subtitle in any language to a reference subtitle of the same
//! film by their timing patterns alone.

use crate::audiosync::speech_timeline::FRAME_DURATION_MS;
use crate::audiosync::subtitle_audio_aligner::{self as aligner, CANDIDATE_SCALES};
use crate::audiosync::subtitle_speech_track::SubtitleSpeechTrack;

use super::word_anchor_matcher::MAX_SHIFT_SEC;

const MIN_PROMINENCE: f64 = 0.15;
const MIN_PEAK: f64 = 0.35;
/// Lines within this distance of the place asked about decide the local shift.
const LOCAL_WINDOW_SEC: f64 = 150.0;
/// How far the local shift may be from the whole-file one.
const LOCAL_SEARCH_SEC: f64 = 240.0;
const LOCAL_MIN_PEAK: f64 = 0.5;
const LOCAL_MIN_CUES: i32 = 20;

/// Reference time = target subtitle time * `scale` + `shift_sec`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BridgeFit {
    pub scale: f64,
    pub shift_sec: f64,
    pub peak: f64,
    pub prominence: f64,
}

pub fn align(target: &SubtitleSpeechTrack, reference: &SubtitleSpeechTrack) -> Option<BridgeFit> {
    if target.size() == 0 || reference.size() == 0 {
        return None;
    }
    let end_ms = reference.ends_ms.iter().copied().max()?;
    let frames = (end_ms as f64 / FRAME_DURATION_MS) as i32 + 1;
    // The reference's on-screen coverage stands in for "speech" in the audio aligner.
    let coverage = reference.render(0, frames, 1.0);
    let estimate = aligner::estimate_probabilities(
        coverage.iter().map(|v| *v as f32).collect(),
        0,
        target,
        &CANDIDATE_SCALES,
        -MAX_SHIFT_SEC * 1_000.0,
        MAX_SHIFT_SEC * 1_000.0,
        0.0,
    )?;
    if estimate.at_search_edge || estimate.peak < MIN_PEAK || estimate.prominence < MIN_PROMINENCE {
        return None;
    }
    Some(BridgeFit {
        scale: estimate.scale,
        shift_sec: estimate.shift_ms / 1_000.0,
        peak: estimate.peak,
        prominence: estimate.prominence,
    })
}

/// The bridge's shift around `reference_sec` only. None when the lines there don't match clearly.
pub fn local_shift_sec(
    target: &SubtitleSpeechTrack,
    reference: &SubtitleSpeechTrack,
    bridge: &BridgeFit,
    reference_sec: f64,
) -> Option<f64> {
    let from_frame = (((reference_sec - LOCAL_WINDOW_SEC) * 1_000.0 / FRAME_DURATION_MS) as i32).max(0);
    let to_frame = ((reference_sec + LOCAL_WINDOW_SEC) * 1_000.0 / FRAME_DURATION_MS) as i32;
    if to_frame <= from_frame {
        return None;
    }
    let coverage = reference.render(from_frame, to_frame, 1.0);
    let estimate = aligner::estimate_probabilities(
        coverage.iter().map(|v| *v as f32).collect(),
        from_frame,
        target,
        &[bridge.scale],
        (bridge.shift_sec - LOCAL_SEARCH_SEC) * 1_000.0,
        (bridge.shift_sec + LOCAL_SEARCH_SEC) * 1_000.0,
        0.0,
    )?;
    if estimate.at_search_edge
        || estimate.peak < LOCAL_MIN_PEAK
        || estimate.prominence < MIN_PROMINENCE
        || estimate.cue_count < LOCAL_MIN_CUES
    {
        return None;
    }
    Some(estimate.shift_ms / 1_000.0)
}
