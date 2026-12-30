//! Port of SpeechTimeline.kt: speech probability per 32 ms frame on the media timeline.

use std::sync::atomic::{AtomicI64, Ordering};

use parking_lot::Mutex;

use super::silero_vad;

pub const FRAME_DURATION_US: i64 = silero_vad::CHUNK_DURATION_US;
pub const FRAME_DURATION_MS: f64 = FRAME_DURATION_US as f64 / 1_000.0;
const INITIAL_CAPACITY: usize = 1 << 15;
/// Two minutes: shorter gaps cost less to carry than a separate transform.
pub const DEFAULT_JOIN_GAP_FRAMES: i32 = (120_000.0 / FRAME_DURATION_MS) as i32;
/// Six hours; anything beyond is ignored.
const MAX_FRAMES: i32 = (6 * 3_600_000_000i64 / FRAME_DURATION_US) as i32;

pub fn frame_for_time_us(time_us: i64) -> i32 {
    time_us.div_euclid(FRAME_DURATION_US) as i32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Diagnostics {
    pub analysed_seconds: f64,
    pub speech_seconds: f64,
    pub last_media_ms: Option<i64>,
}

/// A stretch of the speech timeline: probabilities from `from_frame` on, NaN where unknown.
#[derive(Clone, Debug)]
pub struct SpeechSegment {
    pub from_frame: i32,
    pub probabilities: Vec<f32>,
}

impl SpeechSegment {
    pub fn new(from_frame: i32, probabilities: Vec<f32>) -> Self {
        Self { from_frame, probabilities }
    }

    pub fn to_frame(&self) -> i32 {
        self.from_frame + self.probabilities.len() as i32
    }

    pub fn known_frames(&self) -> i32 {
        self.probabilities.iter().filter(|p| !p.is_nan()).count() as i32
    }
}

struct Inner {
    values: Vec<u8>,
    known_frames: i32,
    /// One past the highest frame ever recorded, so scans stop there rather than at capacity.
    known_end: i32,
    probability_sum: f64,
}

impl Inner {
    fn range(&self, from_frame: i32, to_frame: i32) -> &[u8] {
        let start = from_frame.max(0);
        let end = to_frame.min((self.values.len() as i32).min(self.known_end));
        if end <= start {
            &[]
        } else {
            &self.values[start as usize..end as usize]
        }
    }
}

/// Thread-safe: the decoder thread writes while the aligner takes snapshots.
pub struct SpeechTimeline {
    inner: Mutex<Inner>,
    version: AtomicI64,
}

fn probability_of(value: u8) -> f64 {
    if value == 0 {
        return 0.0;
    }
    let root = (value - 1) as f64 / 254.0;
    root * root
}

fn decoded(value: u8) -> f32 {
    let root = (value - 1) as f32 / 254.0;
    root * root
}

impl Default for SpeechTimeline {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeechTimeline {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                values: vec![0; INITIAL_CAPACITY],
                known_frames: 0,
                known_end: 0,
                probability_sum: 0.0,
            }),
            version: AtomicI64::new(0),
        }
    }

    pub fn diagnostics(&self) -> Diagnostics {
        let inner = self.inner.lock();
        Diagnostics {
            analysed_seconds: inner.known_frames as f64 * FRAME_DURATION_MS / 1_000.0,
            speech_seconds: inner.probability_sum * FRAME_DURATION_MS / 1_000.0,
            last_media_ms: (inner.known_frames != 0).then(|| (inner.known_end as f64 * FRAME_DURATION_MS) as i64),
        }
    }

    pub fn version(&self) -> i64 {
        self.version.load(Ordering::Acquire)
    }

    pub fn record(&self, frame: i32, probability: f32) {
        let mut inner = self.inner.lock();
        if frame < 0 || frame >= MAX_FRAMES {
            return;
        }
        let required = frame as usize + 1;
        if required > inner.values.len() {
            let mut size = inner.values.len();
            while size < required {
                size *= 2;
            }
            inner.values.resize(size.min(MAX_FRAMES as usize), 0);
        }
        let quantized = (1 + (probability.clamp(0.0, 1.0).sqrt() * 254.0 + 0.5) as i32) as u8;
        let previous = inner.values[frame as usize];
        if previous == 0 {
            inner.known_frames += 1;
        }
        inner.probability_sum += probability_of(quantized) - probability_of(previous);
        inner.values[frame as usize] = quantized;
        if frame >= inner.known_end {
            inner.known_end = frame + 1;
        }
        self.version.fetch_add(1, Ordering::AcqRel);
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock();
        inner.values.fill(0);
        inner.known_frames = 0;
        inner.known_end = 0;
        inner.probability_sum = 0.0;
        self.version.fetch_add(1, Ordering::AcqRel);
    }

    pub fn known_frame_count(&self) -> i32 {
        self.inner.lock().known_frames
    }

    /// Even PCM shorter than one VAD frame must be fed while any of its audio is unknown.
    pub fn needs_analysis(&self, time_us: i64, duration_us: i64) -> bool {
        if duration_us <= 0 {
            return false;
        }
        let from = frame_for_time_us(time_us);
        let to = frame_for_time_us(time_us + duration_us - 1) + 1;
        self.known_frames_in(from, to) < to - from
    }

    /// Probabilities for [from_frame, to_frame); unknown frames are NaN.
    pub fn snapshot(&self, from_frame: i32, to_frame: i32) -> Vec<f32> {
        let mut out = vec![f32::NAN; to_frame.saturating_sub(from_frame).max(0) as usize];
        let start = from_frame.max(0);
        let inner = self.inner.lock();
        for (index, value) in inner.range(start, to_frame).iter().enumerate() {
            if *value != 0 {
                out[(start + index as i32 - from_frame) as usize] = decoded(*value);
            }
        }
        out
    }

    /// First and last known frame (inclusive), or None when nothing was analysed yet.
    pub fn known_range(&self) -> Option<(i32, i32)> {
        let inner = self.inner.lock();
        if inner.known_frames == 0 {
            return None;
        }
        let raw = inner.range(0, i32::MAX);
        let first = raw.iter().position(|v| *v != 0)?;
        let last = raw.iter().rposition(|v| *v != 0)?;
        Some((first as i32, last as i32))
    }

    pub fn known_frames_in(&self, from_frame: i32, to_frame: i32) -> i32 {
        self.inner.lock().range(from_frame, to_frame).iter().filter(|v| **v != 0).count() as i32
    }

    /// Known audio in [from_frame, to_frame) as separate stretches: runs of known frames, with unknown
    /// gaps shorter than `join_gap_frames` kept inside a stretch (as NaN). At most `max_frames` frames
    /// are returned, keeping the latest stretches.
    pub fn segments(&self, from_frame: i32, to_frame: i32, join_gap_frames: i32, max_frames: i32) -> Vec<SpeechSegment> {
        if self.known_frame_count() == 0 {
            return Vec::new();
        }
        let start = from_frame.max(0);
        // One consistent copy, then everything below runs without the lock.
        let raw = self.inner.lock().range(start, to_frame).to_vec();
        let mut runs: Vec<(i32, i32)> = Vec::new();
        let mut run_start = -1;
        let mut last_known = -1;
        for (index, value) in raw.iter().enumerate() {
            if *value == 0 {
                continue;
            }
            let frame = start + index as i32;
            if run_start >= 0 && frame - last_known - 1 >= join_gap_frames {
                runs.push((run_start, last_known));
                run_start = -1;
            }
            if run_start < 0 {
                run_start = frame;
            }
            last_known = frame;
        }
        if run_start >= 0 {
            runs.push((run_start, last_known));
        }
        let mut kept = Vec::new();
        let mut budget = max_frames;
        for &(run_first, run_last) in runs.iter().rev() {
            if budget <= 0 {
                break;
            }
            let first = run_first.max((run_last + 1).saturating_sub(budget));
            let probabilities = raw[(first - start) as usize..(run_last + 1 - start) as usize]
                .iter()
                .map(|v| if *v == 0 { f32::NAN } else { decoded(*v) })
                .collect();
            kept.push(SpeechSegment::new(first, probabilities));
            budget -= run_last + 1 - first;
        }
        kept.reverse();
        kept
    }
}
