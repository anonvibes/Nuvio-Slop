//! Port of DialogueSpotPlanner.kt: chooses where to sample a film's audio ahead of playback.

use super::audio_sync_platform::binary_search_compat;
use super::subtitle_speech_track::SubtitleSpeechTrack;

/// Slack around a spot for subtitles that are off by this much.
const TIMING_SLACK_MS: i64 = 10_000;
const STEP_MS: i64 = 5_000;
/// A spot's opening that is read on any stream, and the timing error it should survive.
const OPENING_MS: i64 = 8_000;
const OPENING_SLACK_MS: i64 = 20_000;
/// Opening and closing credits rarely have dialogue.
const SKIP_START_MS: i64 = 3 * 60_000;
const SKIP_END_MS: i64 = 6 * 60_000;
/// Shorter videos skip a share of their length instead.
const FULL_LENGTH_MS: i64 = 20 * 60_000;

fn skip_start_ms(duration_ms: i64) -> i64 {
    if duration_ms < FULL_LENGTH_MS { duration_ms / 20 } else { SKIP_START_MS }
}

fn skip_end_ms(duration_ms: i64) -> i64 {
    if duration_ms < FULL_LENGTH_MS { duration_ms / 10 } else { SKIP_END_MS }
}

/// Length of each spot: `spot_ms`, or all there is of a video too short to hold two of them.
pub fn spot_length_ms(duration_ms: i64, spot_ms: i64) -> i64 {
    let window = duration_ms - skip_start_ms(duration_ms) - skip_end_ms(duration_ms);
    if duration_ms < FULL_LENGTH_MS && window < 2 * spot_ms { window.max(0) } else { spot_ms }
}

/// Up to `count` spot start times (media ms), in the order they should be fetched.
pub fn plan(
    tracks: &[&SubtitleSpeechTrack],
    duration_ms: i64,
    count: i32,
    spot_ms: i64,
    not_before_ms: i64,
) -> Vec<i64> {
    let short = duration_ms < FULL_LENGTH_MS;
    let from = skip_start_ms(duration_ms).max(not_before_ms);
    let to = duration_ms - skip_end_ms(duration_ms) - spot_ms;
    if count <= 0 || spot_ms <= 0 || to < from || (!short && to == from) {
        return Vec::new();
    }
    // A short video is packed back to back; a long one leaves room between spots.
    let span = if short { to + spot_ms - from } else { to - from };
    let per_spot = if short { spot_ms } else { 2 * spot_ms };
    let sections = (count as i64).min(span / per_spot).max(1);
    let section_ms = span / sections;
    let usable: Vec<&&SubtitleSpeechTrack> = tracks.iter().filter(|t| t.size() > 0).collect();
    let spots: Vec<i64> = (0..sections)
        .map(|index| {
            let section_start = from + index * section_ms;
            let section_end =
                if short { section_start + section_ms - spot_ms } else { section_start + section_ms };
            let middle =
                if short { (section_start + section_end) / 2 } else { section_start + section_ms / 2 };
            if usable.is_empty() {
                return middle;
            }
            let mut best = middle;
            let mut best_score = 0.0;
            let mut start = section_start;
            while start <= section_end {
                let total: f64 = usable
                    .iter()
                    .map(|t| score(t, start, start + spot_ms) * (0.5 + opening_share(t, start)))
                    .sum::<f64>()
                    / usable.len() as f64;
                if total > best_score {
                    best_score = total;
                    best = start;
                }
                start += STEP_MS;
            }
            best
        })
        .collect();
    spread_order(spots)
}

fn first_index(track: &SubtitleSpeechTrack, from_ms: i64) -> usize {
    let found = binary_search_compat(&track.starts_ms, from_ms);
    let mut index = (if found < 0 { -found - 1 } else { found }) as usize;
    while index > 0 && track.ends_ms[index - 1] > from_ms {
        index -= 1;
    }
    index
}

/// Dialogue covering [from_ms, to_ms), plus half of what covers the slack on either side, weighted up
/// by how irregular the lines' rhythm is.
fn score(track: &SubtitleSpeechTrack, from_ms: i64, to_ms: i64) -> f64 {
    let outer_from = from_ms - TIMING_SLACK_MS;
    let outer_to = to_ms + TIMING_SLACK_MS;
    let mut index = first_index(track, outer_from);
    let mut covered = 0.0;
    let mut lines = 0;
    let mut sum = 0.0;
    let mut squares = 0.0;
    let mut previous_start = -1i64;
    while index < track.starts_ms.len() && track.starts_ms[index] < outer_to {
        let a = track.starts_ms[index];
        let b = track.ends_ms[index];
        let inner = overlap(a, b, from_ms, to_ms);
        covered += inner + 0.5 * (overlap(a, b, outer_from, outer_to) - inner);
        if previous_start >= 0 {
            let gap = (a - previous_start) as f64;
            sum += gap;
            squares += gap * gap;
        }
        previous_start = a;
        lines += 1;
        index += 1;
    }
    if lines < 3 {
        return covered;
    }
    let mean = sum / (lines - 1) as f64;
    let variation = if mean > 0.0 {
        (squares / (lines - 1) as f64 - mean * mean).max(0.0).sqrt() / mean
    } else {
        0.0
    };
    covered * (1.0 + variation.min(1.0))
}

/// Share of the stretch around a spot's opening that is dialogue.
fn opening_share(track: &SubtitleSpeechTrack, start_ms: i64) -> f64 {
    let from_ms = start_ms - OPENING_SLACK_MS;
    let to_ms = start_ms + OPENING_MS + OPENING_SLACK_MS;
    let mut index = first_index(track, from_ms);
    let mut covered = 0.0;
    while index < track.starts_ms.len() && track.starts_ms[index] < to_ms {
        covered += overlap(track.starts_ms[index], track.ends_ms[index], from_ms, to_ms);
        index += 1;
    }
    (covered / (to_ms - from_ms) as f64).min(1.0)
}

fn overlap(a: i64, b: i64, from: i64, to: i64) -> f64 {
    (b.min(to) - a.max(from)).max(0) as f64
}

/// Middle first, then always the spot farthest from those already taken.
fn spread_order(mut remaining: Vec<i64>) -> Vec<i64> {
    let mut ordered = Vec::with_capacity(remaining.len());
    if remaining.is_empty() {
        return ordered;
    }
    ordered.push(remaining.remove(remaining.len() / 2));
    while !remaining.is_empty() {
        let mut best = 0;
        let mut best_distance = -1;
        for (index, spot) in remaining.iter().enumerate() {
            let distance = ordered.iter().map(|o: &i64| (o - spot).abs()).min().unwrap_or(0);
            if distance > best_distance {
                best_distance = distance;
                best = index;
            }
        }
        ordered.push(remaining.remove(best));
    }
    ordered
}
