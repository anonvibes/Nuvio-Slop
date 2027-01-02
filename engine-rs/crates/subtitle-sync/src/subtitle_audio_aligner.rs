//! Port of SubtitleAudioAligner.kt: finds where a subtitle file lines up with detected speech.
//! The mapping is media time = subtitle time * scale + shift.

use std::collections::HashMap;
use std::sync::Arc;

use super::audio_sync_platform::kround;
use super::fft::Fft;
use super::speech_timeline::{SpeechSegment, FRAME_DURATION_MS};
use super::subtitle_speech_track::SubtitleSpeechTrack;

/// Common frame-rate mismatches between subtitle and video releases. 1.0 must stay first.
pub const CANDIDATE_SCALES: [f64; 7] = [
    1.0,
    24_000.0 / 23_976.0,
    23_976.0 / 24_000.0,
    25.0 / 23.976,
    23.976 / 25.0,
    25.0 / 24.0,
    24.0 / 25.0,
];

/// The raw correlation peak sits this much after the subtitle author's intended timing.
pub const DETECTOR_BIAS_MS: f64 = 200.0;
/// Excluded neighbourhood around the peak when measuring how much it stands out.
const PROMINENCE_EXCLUSION_MS: f64 = 2_500.0;
/// Peaks this close to either end of the searched shift range are flagged as unreliable.
pub const EDGE_MARGIN_MS: f64 = 1_500.0;
/// Searches over at most this many lags (about +-4 s) skip the FFTs.
const INTERVAL_MAX_LAGS: i64 = 256;
/// Keeps a mistaken ~0.1% ratio from winning on noise over the plain 1.0 hypothesis.
const SCALE_PREFERENCE_MARGIN: f64 = 0.01;
/// Frames either side of a frame compared by `speech_starts`: about 100 ms.
const START_SPAN_FRAMES: usize = 3;
/// About 30 s: the windows long stretches are split into when each is centred on its own mean.
const WINDOW_CHUNK_FRAMES: usize = 938;
/// Rises on a peak's slope smaller than this are noise, not the start of another peak.
const LOBE_TOLERANCE: f64 = 0.02;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    pub scale: f64,
    pub shift_ms: f64,
    /// Pearson correlation at the peak.
    pub peak: f64,
    /// Peak minus the best correlation more than 2.5 s away from it.
    pub prominence: f64,
    pub analysed_seconds: f64,
    pub speech_seconds: f64,
    pub cue_count: i32,
    /// The peak sits at the edge of the searched range, so it may not be a real maximum.
    pub at_search_edge: bool,
    /// Peak minus the highest correlation outside the peak's own lobe.
    pub separation: f64,
}

/// `probabilities` = speech probability per frame starting at `from_frame`, NaN when unknown.
pub fn estimate_probabilities(
    probabilities: Vec<f32>,
    from_frame: i32,
    track: &SubtitleSpeechTrack,
    scales: &[f64],
    min_shift_ms: f64,
    max_shift_ms: f64,
    detector_bias_ms: f64,
) -> Option<Estimate> {
    let segments = [SpeechSegment::new(from_frame, probabilities)];
    estimate(&segments, track, scales, min_shift_ms, max_shift_ms, detector_bias_ms)
}

/// Like the single-array form, over separate stretches of known speech.
pub fn estimate(
    segments: &[SpeechSegment],
    track: &SubtitleSpeechTrack,
    scales: &[f64],
    min_shift_ms: f64,
    max_shift_ms: f64,
    detector_bias_ms: f64,
) -> Option<Estimate> {
    prepare(segments, min_shift_ms, max_shift_ms, detector_bias_ms)?.estimate(track, scales, None, None)
}

/// One stretch of speech: transformed, or with no `fft` (a narrow search), `audio_re` and `audio_im`
/// are running sums of the centered values and of the known-frame mask instead.
struct Part {
    fft: Option<Arc<Fft>>,
    audio_re: Vec<f64>,
    audio_im: Vec<f64>,
    n: usize,
    from_frame: i32,
    g_length: usize,
    /// No unknown frames: the mask terms are plain window sums.
    fully_known: bool,
    known_count: usize,
}

fn floor_frames(shift_ms: f64) -> i64 {
    kround(shift_ms).div_euclid(FRAME_DURATION_MS as i64)
}

/// Transforms the speech side once so several subtitle files can be scored against the same audio.
/// None when there is too little known speech.
pub fn prepare(
    segments: &[SpeechSegment],
    min_shift_ms: f64,
    max_shift_ms: f64,
    detector_bias_ms: f64,
) -> Option<PreparedSpeech> {
    prepare_centered(segments, min_shift_ms, max_shift_ms, detector_bias_ms, false)
}

/// Splits long stretches into about 30 s windows so silent openings cannot dominate the mean.
fn split_into_windows(segments: &[SpeechSegment]) -> Vec<SpeechSegment> {
    let chunk = WINDOW_CHUNK_FRAMES;
    let mut out = Vec::with_capacity(segments.len());
    for segment in segments {
        let n = segment.probabilities.len();
        if n <= chunk * 3 / 2 {
            out.push(segment.clone());
            continue;
        }
        let mut pos = 0;
        while pos < n {
            let remaining = n - pos;
            let take = if remaining < chunk * 3 / 2 { remaining } else { chunk };
            let slice = segment.probabilities[pos..pos + take].to_vec();
            out.push(SpeechSegment::new(segment.from_frame + pos as i32, slice));
            pos += take;
        }
    }
    out
}

/// Like `prepare`; with `per_window_center` every window is compared against its own mean.
pub fn prepare_centered(
    segments: &[SpeechSegment],
    min_shift_ms: f64,
    max_shift_ms: f64,
    detector_bias_ms: f64,
    per_window_center: bool,
) -> Option<PreparedSpeech> {
    let frame_ms = FRAME_DURATION_MS;
    let min_lag = floor_frames(min_shift_ms + detector_bias_ms);
    let max_lag = floor_frames(max_shift_ms + detector_bias_ms) + 1;
    let lag_count = max_lag - min_lag + 1;

    let windows;
    let segments = if per_window_center {
        windows = split_into_windows(segments);
        &windows[..]
    } else {
        segments
    };
    // One mean and norm over every known frame (or a mean per window).
    let known_sum = |segment: &SpeechSegment| {
        segment.probabilities.iter().filter(|p| !p.is_nan()).fold((0i64, 0.0f64), |(c, s), p| (c + 1, s + *p as f64))
    };
    let mut count = 0i64;
    let mut sum = 0.0f64;
    for segment in segments {
        let (known, total) = known_sum(segment);
        if per_window_center && known < 2 {
            continue;
        }
        count += known;
        sum += total;
    }
    if count < 2 {
        return None;
    }
    let global_mean = sum / count as f64;
    let mut energy = 0.0;
    let mut speech_seconds = 0.0;
    let mut parts = Vec::with_capacity(segments.len());
    for segment in segments {
        let n = segment.probabilities.len();
        if n == 0 {
            continue;
        }
        let (segment_known, segment_sum) = known_sum(segment);
        if segment_known == 0 || (per_window_center && segment_known < 2) {
            continue;
        }
        let mean = if per_window_center { segment_sum / segment_known as f64 } else { global_mean };
        // g covers frames [from_frame - max_lag, from_frame + n - min_lag).
        let g_length = (n as i64 + lag_count - 1).max(0) as usize;
        let interval = lag_count <= INTERVAL_MAX_LAGS;
        let size = if interval { n + 1 } else { g_length.next_power_of_two() };
        let mut re = vec![0.0; size];
        let mut im = vec![0.0; size];
        let mut known = 0usize;
        for (i, &p) in segment.probabilities.iter().enumerate() {
            let mut c = 0.0;
            if !p.is_nan() {
                c = p as f64 - mean;
                energy += c * c;
                speech_seconds += p as f64 * frame_ms / 1_000.0;
                known += 1;
            }
            if interval {
                re[i + 1] = re[i] + c;
                im[i + 1] = im[i] + if p.is_nan() { 0.0 } else { 1.0 };
            } else if !p.is_nan() {
                re[i] = c;
                im[i] = 1.0;
            }
        }
        if known == 0 {
            continue;
        }
        let fft = if interval {
            None
        } else {
            let fft = Fft::of(size);
            fft.transform(&mut re, &mut im, false);
            Some(fft)
        };
        parts.push(Part {
            fft,
            audio_re: re,
            audio_im: im,
            n,
            from_frame: segment.from_frame,
            g_length,
            fully_known: known == n,
            known_count: known,
        });
    }
    if energy <= 1e-9 || parts.is_empty() {
        return None;
    }
    Some(PreparedSpeech {
        parts,
        count,
        norm: energy.sqrt(),
        speech_seconds,
        min_lag,
        max_lag,
        detector_bias_ms,
        per_window_center,
        offset_penalties: Vec::new(),
        correlations: HashMap::new(),
    })
}

/// The speech side of a correlation, transformed once. Computed correlations are kept.
pub struct PreparedSpeech {
    parts: Vec<Part>,
    count: i64,
    norm: f64,
    speech_seconds: f64,
    min_lag: i64,
    max_lag: i64,
    detector_bias_ms: f64,
    per_window_center: bool,
    /// Built on the first fallback search.
    offset_penalties: Vec<f64>,
    correlations: HashMap<(u64, u64), Vec<f64>>,
}

/// The line starts of the speech, shared by a batch of alternative files.
pub struct JointStarts {
    pub rises: Vec<SpeechSegment>,
    pub prepared: PreparedSpeech,
}

#[derive(Clone, Copy, Debug)]
pub struct JointMatch {
    pub scale: f64,
    pub shift_ms: f64,
    pub overlap: f64,
    pub onset: f64,
    pub margin: f64,
    pub family_margin: f64,
    pub overlap_loss: f64,
    pub onset_loss: f64,
}

fn rate_penalty(scale: f64) -> f64 {
    if scale == 1.0 {
        0.0
    } else if scale == 25.0 / 23.976 || scale == 23.976 / 25.0 {
        0.025
    } else if scale == 25.0 / 24.0 || scale == 24.0 / 25.0 {
        0.065
    } else {
        0.045
    }
}

impl PreparedSpeech {
    /// Best mapping of `track` onto the prepared speech among `scales`, with the shift searched in
    /// [min_shift_ms, max_shift_ms] (clipped to the prepared range; None keeps the full range).
    pub fn estimate(
        &mut self,
        track: &SubtitleSpeechTrack,
        scales: &[f64],
        min_shift_ms: Option<f64>,
        max_shift_ms: Option<f64>,
    ) -> Option<Estimate> {
        if track.size() == 0 {
            return None;
        }
        let frame_ms = FRAME_DURATION_MS;
        // Index k = max_lag - lag; a narrower shift range is a slice of the same lags.
        let range_max_lag = max_shift_ms
            .map(|v| (floor_frames(v + self.detector_bias_ms) + 1).min(self.max_lag))
            .unwrap_or(self.max_lag);
        let range_min_lag = min_shift_ms
            .map(|v| floor_frames(v + self.detector_bias_ms).max(self.min_lag))
            .unwrap_or(self.min_lag);
        if range_min_lag > range_max_lag {
            return None;
        }
        let from_index = self.max_lag - range_max_lag;
        let to_index = self.max_lag - range_min_lag + 1;
        if from_index < 0 || to_index > self.max_lag - self.min_lag + 1 || from_index >= to_index {
            return None;
        }
        let (from_index, to_index) = (from_index as usize, to_index as usize);
        // Use the listed value of a ratio that differs only in the last bit.
        let ratios: Vec<f64> = scales
            .iter()
            .map(|&s| CANDIDATE_SCALES.iter().copied().find(|c| (c - s).abs() < 1e-12).unwrap_or(s))
            .collect();
        let mut missing: Vec<f64> = Vec::new();
        for &scale in &ratios {
            if !self.correlations.contains_key(&(track.id, scale.to_bits())) && !missing.contains(&scale) {
                missing.push(scale);
            }
        }
        self.compute_correlations(track, &missing);
        let mut best: Option<(usize, Estimate)> = None;
        let mut best_peak = f64::NEG_INFINITY;
        let mut unit: Option<(usize, Estimate)> = None;
        for (position, &scale) in ratios.iter().enumerate() {
            let Some(cached) = self.correlations.get(&(track.id, scale.to_bits())) else { continue };
            let correlation = &cached[from_index..to_index];
            let Some(estimate) =
                correlation_peak(correlation, range_max_lag, scale, frame_ms, self.detector_bias_ms, None)
            else {
                continue;
            };
            let estimate = self.with_evidence(estimate, track);
            if scale == 1.0 {
                unit = Some((position, estimate));
            }
            if estimate.peak > best_peak {
                best_peak = estimate.peak;
                best = Some((position, estimate));
            }
        }
        if let (Some((unit_at, unit)), Some((best_at, best))) = (unit, best) {
            if unit_at != best_at && unit.peak >= best.peak - SCALE_PREFERENCE_MARGIN && is_near_unit(best.scale) {
                return Some(unit);
            }
        }
        best.map(|b| b.1)
    }

    fn with_evidence(&self, mut estimate: Estimate, track: &SubtitleSpeechTrack) -> Estimate {
        let frame_ms = FRAME_DURATION_MS;
        estimate.cue_count = self
            .parts
            .iter()
            .map(|part| {
                track.count_cues_in(
                    part.from_frame as f64 * frame_ms,
                    (part.from_frame as i64 + part.n as i64) as f64 * frame_ms,
                    estimate.scale,
                    estimate.shift_ms,
                )
            })
            .sum();
        estimate.analysed_seconds = self.count as f64 * frame_ms / 1_000.0;
        estimate.speech_seconds = self.speech_seconds;
        estimate
    }

    /// Searches all rate/shift pairs together on coverage and line starts: a long opening without
    /// dialogue can make coverage alone look good at many offsets. `prefer_common` is the fallback
    /// ranking that discounts large offsets and unusual release rates.
    pub fn joint_match(
        &mut self,
        track: &SubtitleSpeechTrack,
        evidence: &mut JointStarts,
        prefer_common: bool,
    ) -> Option<JointMatch> {
        let starts = &mut evidence.prepared;
        if track.size() == 0
            || (self.min_lag, self.max_lag, self.detector_bias_ms)
                != (starts.min_lag, starts.max_lag, starts.detector_bias_ms)
        {
            return None;
        }
        let missing: Vec<f64> = CANDIDATE_SCALES
            .iter()
            .copied()
            .filter(|s| !self.correlations.contains_key(&(track.id, s.to_bits())))
            .collect();
        self.compute_correlations(track, &missing);
        // Only the current file keeps its line-start scores.
        let line_starts = track.starts();
        if starts.correlations.len() != CANDIDATE_SCALES.len()
            || starts.correlations.keys().any(|k| k.0 != line_starts.id)
        {
            starts.correlations.clear();
            starts.compute_correlations(line_starts, &CANDIDATE_SCALES);
        }
        if prefer_common && self.offset_penalties.is_empty() {
            self.offset_penalties = (0..=self.max_lag - self.min_lag)
                .map(|i| {
                    let offset = ((self.max_lag - i) as f64 * FRAME_DURATION_MS - self.detector_bias_ms).abs();
                    0.02 * (1.0 + offset / 1_800.0).ln()
                })
                .collect();
        }
        let score = |x: f64, y: f64, scale: f64, i: usize| {
            if prefer_common {
                x + 0.8 * y - rate_penalty(scale) - self.offset_penalties[i]
            } else {
                x + y
            }
        };
        let mut top = 0.0;
        let mut best: Option<(usize, f64, f64, f64)> = None;
        let (mut max_overlap, mut max_onset) = (0.0f64, 0.0f64);
        for &scale in &CANDIDATE_SCALES {
            let x = self.correlations.get(&(track.id, scale.to_bits()))?;
            let y = starts.correlations.get(&(line_starts.id, scale.to_bits()))?;
            for i in 0..x.len() {
                // `max` ignores NaN.
                max_overlap = max_overlap.max(x[i]);
                max_onset = max_onset.max(y[i]);
                let value = score(x[i], y[i], scale, i);
                if value > top {
                    top = value;
                    best = Some((i, scale, x[i], y[i]));
                }
            }
        }
        let (best, rate, overlap, onset) = best?;
        let (mut rival, mut family) = (0.0f64, 0.0f64);
        for &scale in &CANDIDATE_SCALES {
            let x = self.correlations.get(&(track.id, scale.to_bits()))?;
            let y = starts.correlations.get(&(line_starts.id, scale.to_bits()))?;
            for i in 0..x.len() {
                if scale == rate && i.abs_diff(best) as f64 * FRAME_DURATION_MS <= 1_000.0 {
                    continue;
                }
                let value = score(x[i], y[i], scale, i);
                rival = rival.max(value);
                if (scale - rate).abs() > 0.002 {
                    family = family.max(value);
                }
            }
        }
        Some(JointMatch {
            scale: rate,
            shift_ms: (self.max_lag - best as i64) as f64 * FRAME_DURATION_MS - self.detector_bias_ms,
            overlap,
            onset,
            margin: top - rival,
            family_margin: top - family,
            overlap_loss: max_overlap - overlap,
            onset_loss: max_onset - onset,
        })
    }

    /// The ordinary sub-frame overlap timing when both peaks agree (the earlier of the two, since line
    /// starts can lead speech); otherwise the joint lag. Only independent scene or file support
    /// (`allow_weaker_overlap`) may overrule a better coverage peak.
    pub fn joint_estimate(
        &mut self,
        track: &SubtitleSpeechTrack,
        fit: &JointMatch,
        allow_weaker_overlap: bool,
    ) -> Option<Estimate> {
        let ordinary = self.estimate(track, &[fit.scale], None, None)?;
        if (0.0..=400.0).contains(&(fit.shift_ms - ordinary.shift_ms)) {
            return Some(ordinary);
        }
        let frame_ms = FRAME_DURATION_MS;
        let index = self.max_lag - kround((fit.shift_ms + self.detector_bias_ms) / frame_ms);
        let peak = correlation_peak(
            self.correlations.get(&(track.id, fit.scale.to_bits()))?,
            self.max_lag,
            fit.scale,
            frame_ms,
            self.detector_bias_ms,
            Some(index),
        )?;
        if !allow_weaker_overlap && peak.separation < 0.0 {
            return None;
        }
        Some(self.with_evidence(peak, track))
    }

    /// Masked Pearson correlation of `track` at each of `scales` for every prepared lag (NaN where
    /// undefined), added to the cache.
    fn compute_correlations(&mut self, track: &SubtitleSpeechTrack, scales: &[f64]) {
        if scales.is_empty() {
            return;
        }
        let lag_count = (self.max_lag - self.min_lag + 1) as usize;
        let mut c1 = vec![vec![0.0; lag_count]; scales.len()];
        let mut cm = vec![vec![0.0; lag_count]; scales.len()];
        let mut cm2 = vec![vec![0.0; lag_count]; scales.len()];
        for part in &self.parts {
            let g: Vec<Vec<f64>> = scales
                .iter()
                .map(|&scale| {
                    let mut out = vec![0.0; part.g_length];
                    let from = (part.from_frame as i64 - self.max_lag) as i32;
                    track.render_into(&mut out, from, scale);
                    out
                })
                .collect();
            // Centred per window, each part's own variance is what adds up.
            let (mut part_cm, mut part_cm2) = if self.per_window_center {
                (vec![vec![0.0; lag_count]; scales.len()], vec![vec![0.0; lag_count]; scales.len()])
            } else {
                (Vec::new(), Vec::new())
            };
            let (m, m2) =
                if self.per_window_center { (&mut part_cm, &mut part_cm2) } else { (&mut cm, &mut cm2) };
            let Some(fft) = part.fft.as_ref() else {
                for j in 0..scales.len() {
                    accumulate_interval_terms(part, &g[j], lag_count, &mut c1[j], &mut m[j], &mut m2[j]);
                }
                if self.per_window_center {
                    add_window_variance(&mut cm, &mut cm2, &part_cm, &part_cm2, part.known_count);
                }
                continue;
            };
            if part.fully_known {
                for (pair, outs) in g.chunks(2).zip(c1.chunks_mut(2)) {
                    let (first, second) = outs.split_at_mut(1);
                    accumulate_cross_terms(
                        fft,
                        part,
                        &pair[0],
                        pair.get(1).map(Vec::as_slice),
                        lag_count,
                        &mut first[0],
                        second.first_mut().map(Vec::as_mut_slice),
                    );
                }
                for j in 0..scales.len() {
                    accumulate_window_sums(&g[j], part.n, lag_count, &mut m[j], &mut m2[j]);
                }
            } else {
                for j in 0..scales.len() {
                    accumulate_terms(fft, part, &g[j], lag_count, &mut c1[j], &mut m[j], &mut m2[j]);
                }
            }
            if self.per_window_center {
                add_window_variance(&mut cm, &mut cm2, &part_cm, &part_cm2, part.known_count);
            }
        }
        let count = self.count as f64;
        for j in 0..scales.len() {
            let correlation = (0..lag_count)
                .map(|k| {
                    let variance =
                        if self.per_window_center { cm2[j][k] } else { cm2[j][k] - cm[j][k] * cm[j][k] / count };
                    if variance > 1e-6 * count && cm[j][k] > 0.5 {
                        c1[j][k] / (self.norm * variance.sqrt())
                    } else {
                        f64::NAN
                    }
                })
                .collect();
            self.correlations.insert((track.id, scales[j].to_bits()), correlation);
        }
    }
}

fn add_window_variance(
    sum_g: &mut [Vec<f64>],
    var_g: &mut [Vec<f64>],
    part_cm: &[Vec<f64>],
    part_cm2: &[Vec<f64>],
    known: usize,
) {
    for j in 0..sum_g.len() {
        for k in 0..sum_g[j].len() {
            sum_g[j][k] += part_cm[j][k];
            let variance = part_cm2[j][k] - part_cm[j][k] * part_cm[j][k] / known as f64;
            if variance > 0.0 {
                var_g[j][k] += variance;
            }
        }
    }
}

fn is_near_unit(scale: f64) -> bool {
    (scale - 1.0).abs() < 0.002
}

/// Adds this stretch's correlation terms per lag: c1 = sum(centered * g), cm = sum(mask * g) and
/// cm2 = sum(mask * g^2), where index k = max_lag - lag.
fn accumulate_terms(fft: &Fft, part: &Part, g: &[f64], lag_count: usize, c1: &mut [f64], cm: &mut [f64], cm2: &mut [f64]) {
    let size = fft.size;
    let (audio_re, audio_im) = (&part.audio_re, &part.audio_im);
    // Subtitle side, packed as (g + i * g^2).
    let mut sub_re = vec![0.0; size];
    let mut sub_im = vec![0.0; size];
    for (i, &v) in g.iter().enumerate() {
        sub_re[i] = v;
        sub_im[i] = v * v;
    }
    fft.transform(&mut sub_re, &mut sub_im, false);
    let mut c1cm_re = vec![0.0; size];
    let mut c1cm_im = vec![0.0; size];
    let mut cm2_re = vec![0.0; size];
    let mut cm2_im = vec![0.0; size];
    for k in 0..size {
        let j = if k == 0 { 0 } else { size - k };
        let (a_re, a_im) = (audio_re[k], audio_im[k]);
        let (a_rej, a_imj) = (audio_re[j], -audio_im[j]);
        let (x_re, x_im) = (0.5 * (a_re + a_rej), 0.5 * (a_im + a_imj));
        let (m_re, m_im) = (0.5 * (a_im - a_imj), -0.5 * (a_re - a_rej));
        let (s_re, s_im) = (sub_re[k], sub_im[k]);
        let (s_rej, s_imj) = (sub_re[j], -sub_im[j]);
        let (g_re, g_im) = (0.5 * (s_re + s_rej), 0.5 * (s_im + s_imj));
        let (g2_re, g2_im) = (0.5 * (s_im - s_imj), -0.5 * (s_re - s_rej));
        // conj(X) * G
        let p1_re = x_re * g_re + x_im * g_im;
        let p1_im = x_re * g_im - x_im * g_re;
        // conj(M) * G
        let p2_re = m_re * g_re + m_im * g_im;
        let p2_im = m_re * g_im - m_im * g_re;
        c1cm_re[k] = p1_re - p2_im;
        c1cm_im[k] = p1_im + p2_re;
        cm2_re[k] = m_re * g2_re + m_im * g2_im;
        cm2_im[k] = m_re * g2_im - m_im * g2_re;
    }
    fft.transform(&mut c1cm_re, &mut c1cm_im, true);
    fft.transform(&mut cm2_re, &mut cm2_im, true);
    let inv = 1.0 / size as f64;
    for k in 0..lag_count {
        c1[k] += c1cm_re[k] * inv;
        cm[k] += c1cm_im[k] * inv;
        cm2[k] += cm2_re[k] * inv;
    }
}

/// sum(centered * g) per lag for one or two subtitle renderings of a stretch without gaps.
fn accumulate_cross_terms(
    fft: &Fft,
    part: &Part,
    g_a: &[f64],
    g_b: Option<&[f64]>,
    lag_count: usize,
    c1_a: &mut [f64],
    mut c1_b: Option<&mut [f64]>,
) {
    let size = fft.size;
    let (audio_re, audio_im) = (&part.audio_re, &part.audio_im);
    let mut sub_re = vec![0.0; size];
    let mut sub_im = vec![0.0; size];
    sub_re[..g_a.len()].copy_from_slice(g_a);
    if let Some(g_b) = g_b {
        sub_im[..g_b.len()].copy_from_slice(g_b);
    }
    fft.transform(&mut sub_re, &mut sub_im, false);
    let mut out_re = vec![0.0; size];
    let mut out_im = vec![0.0; size];
    for k in 0..size {
        let j = if k == 0 { 0 } else { size - k };
        let x_re = 0.5 * (audio_re[k] + audio_re[j]);
        let x_im = 0.5 * (audio_im[k] - audio_im[j]);
        let a_re = 0.5 * (sub_re[k] + sub_re[j]);
        let a_im = 0.5 * (sub_im[k] - sub_im[j]);
        let b_re = 0.5 * (sub_im[k] + sub_im[j]);
        let b_im = -0.5 * (sub_re[k] - sub_re[j]);
        let p_re = x_re * a_re + x_im * a_im;
        let p_im = x_re * a_im - x_im * a_re;
        let q_re = x_re * b_re + x_im * b_im;
        let q_im = x_re * b_im - x_im * b_re;
        out_re[k] = p_re - q_im;
        out_im[k] = p_im + q_re;
    }
    fft.transform(&mut out_re, &mut out_im, true);
    let inv = 1.0 / size as f64;
    for k in 0..lag_count {
        c1_a[k] += out_re[k] * inv;
        if let Some(c1_b) = c1_b.as_deref_mut() {
            c1_b[k] += out_im[k] * inv;
        }
    }
}

/// sum(mask * g) and sum(mask * g^2) per lag for a stretch without gaps: sliding sums over n frames.
fn accumulate_window_sums(g: &[f64], n: usize, lag_count: usize, cm: &mut [f64], cm2: &mut [f64]) {
    let mut prefix = vec![0.0; g.len() + 1];
    let mut squares = vec![0.0; g.len() + 1];
    for (i, &v) in g.iter().enumerate() {
        prefix[i + 1] = prefix[i] + v;
        squares[i + 1] = squares[i] + v * v;
    }
    for k in 0..lag_count {
        cm[k] += prefix[k + n] - prefix[k];
        cm2[k] += squares[k + n] - squares[k];
    }
}

/// The same terms as `accumulate_terms` for a stretch prepared without transforms.
fn accumulate_interval_terms(part: &Part, g: &[f64], lag_count: usize, c1: &mut [f64], cm: &mut [f64], cm2: &mut [f64]) {
    let centered = &part.audio_re;
    let mask = &part.audio_im;
    let n = part.n as i64;
    let mut from = 0usize;
    while from < g.len() {
        let value = g[from];
        let mut to = from + 1;
        while to < g.len() && g[to] == value {
            to += 1;
        }
        // Audio frames i with i + k in [from, to), clipped to [0, n).
        if value != 0.0 {
            let k_from = (from as i64 - n + 1).max(0);
            let k_to = (lag_count as i64 - 1).min(to as i64 - 1);
            for k in k_from..=k_to {
                let lo = (from as i64 - k).max(0);
                let hi = (to as i64 - k).min(n);
                if hi <= lo {
                    continue;
                }
                let (k, lo, hi) = (k as usize, lo as usize, hi as usize);
                let known = mask[hi] - mask[lo];
                c1[k] += value * (centered[hi] - centered[lo]);
                cm[k] += value * known;
                cm2[k] += value * value * known;
            }
        }
        from = to;
    }
}

/// Peak of `correlation` (index k = max_lag - lag), its prominence and refined shift.
fn correlation_peak(
    correlation: &[f64],
    max_lag: i64,
    scale: f64,
    frame_ms: f64,
    detector_bias_ms: f64,
    selected_index: Option<i64>,
) -> Option<Estimate> {
    let lag_count = correlation.len() as i64;
    let at = |k: i64| correlation[k as usize];
    let mut peak_index = selected_index.unwrap_or(-1);
    if selected_index.is_none() {
        for k in 0..lag_count {
            let value = at(k);
            if !value.is_nan() && (peak_index < 0 || value > at(peak_index)) {
                peak_index = k;
            }
        }
    }
    if peak_index < 0 || peak_index >= lag_count {
        return None;
    }
    let peak = at(peak_index);
    if peak.is_nan() {
        return None;
    }
    let exclusion = (PROMINENCE_EXCLUSION_MS / frame_ms) as i64;
    let mut runner_up = f64::NEG_INFINITY;
    for k in 0..lag_count {
        let value = at(k);
        if !value.is_nan() && (k - peak_index).abs() > exclusion && value > runner_up {
            runner_up = value;
        }
    }
    // The peak's lobe: outwards from the peak while the curve keeps falling.
    let mut lobe_from = peak_index;
    let mut lowest = peak;
    while lobe_from > 0 {
        let value = at(lobe_from - 1);
        if value.is_nan() || value > lowest + LOBE_TOLERANCE {
            break;
        }
        if value < lowest {
            lowest = value;
        }
        lobe_from -= 1;
    }
    let mut lobe_to = peak_index;
    lowest = peak;
    while lobe_to < lag_count - 1 {
        let value = at(lobe_to + 1);
        if value.is_nan() || value > lowest + LOBE_TOLERANCE {
            break;
        }
        if value < lowest {
            lowest = value;
        }
        lobe_to += 1;
    }
    lobe_from = lobe_from.min(peak_index - exclusion);
    lobe_to = lobe_to.max(peak_index + exclusion);
    let mut competitor = f64::NEG_INFINITY;
    for k in 0..lag_count {
        let value = at(k);
        if !value.is_nan() && (k < lobe_from || k > lobe_to) && value > competitor {
            competitor = value;
        }
    }
    let mut refined_index = peak_index as f64;
    if selected_index.is_none() && peak_index >= 1 && peak_index < lag_count - 1 {
        let left = at(peak_index - 1);
        let right = at(peak_index + 1);
        let curvature = left - 2.0 * peak + right;
        if !left.is_nan() && !right.is_nan() && curvature < 0.0 {
            refined_index += (0.5 * (left - right) / curvature).clamp(-0.5, 0.5);
        }
    }
    let lag_frames = max_lag as f64 - refined_index;
    let edge_frames = (EDGE_MARGIN_MS / frame_ms) as i64;
    Some(Estimate {
        scale,
        shift_ms: lag_frames * frame_ms - detector_bias_ms,
        peak,
        prominence: if runner_up.is_finite() { peak - runner_up } else { peak },
        analysed_seconds: 0.0,
        speech_seconds: 0.0,
        cue_count: 0,
        at_search_edge: peak_index < edge_frames || peak_index >= lag_count - edge_frames,
        separation: if competitor.is_finite() { peak - competitor } else { peak },
    })
}

/// Where speech starts: how much the speech probability rises across about 100 ms either side of
/// each frame (0 where it falls or stays), unknown where either side is unknown.
pub fn speech_starts(segments: &[SpeechSegment]) -> Vec<SpeechSegment> {
    segments
        .iter()
        .filter_map(|segment| {
            let p = &segment.probabilities;
            if p.len() <= 2 * START_SPAN_FRAMES {
                return None;
            }
            let rises = (0..p.len() - 2 * START_SPAN_FRAMES)
                .map(|j| {
                    let i = j + START_SPAN_FRAMES;
                    let before = p[i - START_SPAN_FRAMES];
                    let after = p[i + START_SPAN_FRAMES];
                    if before.is_nan() || after.is_nan() || p[i].is_nan() {
                        f32::NAN
                    } else {
                        (after - before).max(0.0)
                    }
                })
                .collect();
            Some(SpeechSegment::new(segment.from_frame + START_SPAN_FRAMES as i32, rises))
        })
        .collect()
}

/// Two short box filters give the speech rises a triangular tolerance for subtitle lead-in. Unknown
/// frames stay unknown, including the edges of gaps.
pub fn smooth_starts(segments: &[SpeechSegment]) -> Vec<SpeechSegment> {
    speech_starts(segments)
        .into_iter()
        .map(|part| {
            let mut x = part.probabilities;
            for _ in 0..2 {
                x = (0..x.len())
                    .map(|i| {
                        let sum: f32 = x[i.saturating_sub(4)..(i + 5).min(x.len())].iter().sum();
                        sum / 9.0
                    })
                    .collect();
            }
            SpeechSegment::new(part.from_frame, x)
        })
        .collect()
}
