//! Port of SubtitleSpeechTrack.kt: dialogue intervals of a subtitle file, in subtitle time (ms).

use std::sync::atomic::{AtomicU64, Ordering};

use once_cell::sync::{Lazy, OnceCell};
use regex::Regex;

use super::speech_timeline::FRAME_DURATION_MS;
use crate::player_settings::subtitle_text::SubtitleSdhFilter;

/// (startMs, endMs, text).
pub type Cue = (i64, i64, String);

static HTML_TAG: Lazy<Regex> = Lazy::new(|| Regex::new("</?[a-zA-Z][^>]*>").expect("regex"));
static MUSIC_LINE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(?:\s*[♪♫#].*|.*[♪♫]\s*)$").expect("regex"));
const MAX_CUE_DURATION_MS: i64 = 20_000;
/// Each line start counts within about 2.5 speech frames either side.
const START_HALF_WIDTH_MS: i64 = 80;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub struct SubtitleSpeechTrack {
    /// Stands in for Kotlin's object identity (cache keys).
    pub id: u64,
    pub starts_ms: Vec<i64>,
    pub ends_ms: Vec<i64>,
    starts: OnceCell<Box<SubtitleSpeechTrack>>,
}

impl SubtitleSpeechTrack {
    fn new(starts_ms: Vec<i64>, ends_ms: Vec<i64>) -> Self {
        Self { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), starts_ms, ends_ms, starts: OnceCell::new() }
    }

    pub fn size(&self) -> usize {
        self.starts_ms.len()
    }

    /// Where lines start, as short intervals around each start.
    pub fn starts(&self) -> &SubtitleSpeechTrack {
        self.starts.get_or_init(|| {
            Box::new(SubtitleSpeechTrack::new(
                self.starts_ms.iter().map(|s| s - START_HALF_WIDTH_MS).collect(),
                self.starts_ms.iter().map(|s| s + START_HALF_WIDTH_MS).collect(),
            ))
        })
    }

    /// Fractional on-screen coverage per 32 ms frame for [from_frame, to_frame) after mapping
    /// subtitle time t to media time t * scale.
    pub fn render(&self, from_frame: i32, to_frame: i32, scale: f64) -> Vec<f64> {
        let mut out = vec![0.0; to_frame.saturating_sub(from_frame).max(0) as usize];
        self.render_into(&mut out, from_frame, scale);
        out
    }

    pub fn render_into(&self, out: &mut [f64], from_frame: i32, scale: f64) {
        out.fill(0.0);
        if out.is_empty() {
            return;
        }
        let size = out.len();
        for i in 0..self.starts_ms.len() {
            let a = self.starts_ms[i] as f64 * scale / FRAME_DURATION_MS - from_frame as f64;
            let b = self.ends_ms[i] as f64 * scale / FRAME_DURATION_MS - from_frame as f64;
            if b <= 0.0 || a >= size as f64 {
                continue;
            }
            let start = a.max(0.0);
            let end = b.min(size as f64);
            let first = start as usize;
            let last = end as usize;
            if first == last {
                out[first] += end - start;
            } else {
                out[first] += first as f64 + 1.0 - start;
                for f in first + 1..last {
                    out[f] += 1.0;
                }
                if last < size {
                    out[last] += end - last as f64;
                }
            }
        }
        for value in out.iter_mut() {
            if *value > 1.0 {
                *value = 1.0;
            }
        }
    }

    /// Number of cues whose mapped interval overlaps media time [from_ms, to_ms).
    pub fn count_cues_in(&self, from_ms: f64, to_ms: f64, scale: f64, shift_ms: f64) -> i32 {
        self.starts_ms
            .iter()
            .zip(&self.ends_ms)
            .filter(|(s, e)| {
                let a = **s as f64 * scale + shift_ms;
                let b = **e as f64 * scale + shift_ms;
                b > from_ms && a < to_ms
            })
            .count() as i32
    }

    /// Builds the track from cues, dropping sound-effect and lyric-only cues.
    pub fn from_cues(cues: &[Cue]) -> Self {
        let mut kept: Vec<&Cue> = cues
            .iter()
            .filter(|(start, end, _)| *start >= 0 && end > start && end - start < MAX_CUE_DURATION_MS)
            .filter(|(_, _, text)| Self::is_dialogue(text))
            .collect();
        kept.sort_by_key(|c| c.0);
        Self::new(kept.iter().map(|c| c.0).collect(), kept.iter().map(|c| c.1).collect())
    }

    pub fn is_dialogue(text: &str) -> bool {
        // Bitmap or styled cues without text still mark dialogue.
        if text.chars().all(char::is_whitespace) {
            return true;
        }
        let plain = HTML_TAG.replace_all(text, "");
        let Some(filtered) = SubtitleSdhFilter::filter(&plain) else { return false };
        let filtered = filtered.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<&str> = filtered.split('\n').filter(|l| !l.trim().is_empty()).collect();
        let (Some(first), Some(last)) = (lines.first(), lines.last()) else { return false };
        let (first, last) = (first.trim(), last.trim());
        if (first.starts_with('♪') || first.starts_with('♫')) && (last.ends_with('♪') || last.ends_with('♫')) {
            return false;
        }
        lines.iter().filter(|l| !MUSIC_LINE.is_match(l)).any(|l| l.chars().any(char::is_alphanumeric))
    }
}
