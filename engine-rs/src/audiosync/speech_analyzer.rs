//! Port of SpeechAnalyzer.kt: mono PCM at any rate -> 16 kHz -> 32 ms chunks aligned to the media
//! timeline -> Silero VAD -> SpeechTimeline.

use std::f64::consts::PI;
use std::sync::Arc;

use super::silero_vad::{self, SileroVad};
use super::speech_timeline::{SpeechTimeline, FRAME_DURATION_US};

const CONTINUITY_TOLERANCE_US: i64 = 40_000;
/// The LSTM needs a few chunks after a reset before its output is meaningful.
const WARMUP_CHUNKS: i32 = 4;

/// Receives every analysed 16 kHz chunk (after warm-up) with its frame and speech probability.
pub trait ChunkListener: Send + Sync {
    fn on_chunk(&self, frame: i32, chunk: &[f32], probability: f32);
    /// Audio continuity was lost (seek, dropped input); partial state must be discarded.
    fn on_reset(&self);
}

/// Blocks must arrive in presentation order. A timestamp jump or a rate change restarts the
/// resampler and the VAD state.
pub struct SpeechAnalyzer {
    vad: SileroVad,
    timeline: Arc<SpeechTimeline>,
    pub chunk_listener: Option<Arc<dyn ChunkListener>>,
    source_rate: i32,
    kernel: Option<ResampleKernel>,
    history: Vec<f32>,
    history_start: i64,
    run_start_time_us: i64,
    received_samples: i64,
    next_output_position: f64,
    output_step: f64,
    chunk: Vec<f32>,
    chunk_fill: usize,
    next_frame: i32,
    warmup_chunks: i32,
    running: bool,
    pub starts: i64,
}

impl SpeechAnalyzer {
    pub fn new(vad: SileroVad, timeline: Arc<SpeechTimeline>) -> Self {
        Self {
            vad,
            timeline,
            chunk_listener: None,
            source_rate: 0,
            kernel: None,
            history: Vec::new(),
            history_start: 0,
            run_start_time_us: 0,
            received_samples: 0,
            next_output_position: 0.0,
            output_step: 1.0,
            chunk: vec![0.0; silero_vad::CHUNK_SAMPLES],
            chunk_fill: 0,
            next_frame: 0,
            warmup_chunks: 0,
            running: false,
            starts: 0,
        }
    }

    /// Feeds mono samples starting at media time `time_us`.
    pub fn accept(&mut self, samples: &[f32], sample_rate: i32, time_us: i64) {
        if samples.is_empty() || sample_rate <= 0 {
            return;
        }
        let delta_us = if self.running { time_us - self.expected_next_time_us() } else { 0 };
        if !self.running || sample_rate != self.source_rate || delta_us.abs() > CONTINUITY_TOLERANCE_US {
            self.start(sample_rate, time_us);
        }
        self.history.extend_from_slice(samples);
        self.received_samples += samples.len() as i64;
        self.produce_output();
    }

    fn expected_next_time_us(&self) -> i64 {
        self.run_start_time_us + self.received_samples * 1_000_000 / self.source_rate.max(1) as i64
    }

    fn start(&mut self, sample_rate: i32, time_us: i64) {
        self.starts += 1;
        if sample_rate != self.source_rate || self.kernel.is_none() {
            self.source_rate = sample_rate;
            self.kernel = Some(ResampleKernel::create(sample_rate, silero_vad::SAMPLE_RATE));
        }
        self.running = true;
        self.vad.reset();
        if let Some(listener) = &self.chunk_listener {
            listener.on_reset();
        }
        self.chunk_fill = 0;
        self.history.clear();
        self.history_start = 0;
        self.received_samples = 0;
        self.run_start_time_us = time_us;
        self.output_step = sample_rate as f64 / silero_vad::SAMPLE_RATE as f64;
        // Start on the next frame boundary so chunks line up with the timeline grid.
        let first_frame = (time_us + FRAME_DURATION_US - 1).div_euclid(FRAME_DURATION_US);
        self.next_frame = first_frame as i32;
        let first_output_time_us = first_frame * FRAME_DURATION_US;
        self.next_output_position = (first_output_time_us - time_us) as f64 * sample_rate as f64 / 1_000_000.0;
        self.warmup_chunks = WARMUP_CHUNKS;
    }

    fn produce_output(&mut self) {
        let Some(kernel) = self.kernel.as_ref() else { return };
        let available = self.history_start + self.history.len() as i64;
        loop {
            let center = self.next_output_position;
            if center.floor() as i64 + kernel.half_width >= available {
                break;
            }
            let sample = kernel.interpolate(&self.history, self.history_start, center);
            self.next_output_position += self.output_step;
            self.chunk[self.chunk_fill] = sample;
            self.chunk_fill += 1;
            if self.chunk_fill == silero_vad::CHUNK_SAMPLES {
                self.chunk_fill = 0;
                let probability = self.vad.process(&self.chunk);
                let frame = self.next_frame;
                self.next_frame += 1;
                if self.warmup_chunks > 0 {
                    self.warmup_chunks -= 1;
                } else {
                    self.timeline.record(frame, probability);
                    if let Some(listener) = &self.chunk_listener {
                        listener.on_chunk(frame, &self.chunk, probability);
                    }
                }
            }
        }
        // Drop history the kernel can no longer reach.
        let keep_from = self.next_output_position.floor() as i64 - kernel.half_width - 1;
        let drop = (keep_from - self.history_start).clamp(0, self.history.len() as i64) as usize;
        if drop > 0 {
            self.history.drain(..drop);
            self.history_start += drop as i64;
        }
    }
}

const ZERO_CROSSINGS: f64 = 6.0;
const PHASES: usize = 64;

/// Windowed-sinc low-pass resampler as a polyphase bank.
struct ResampleKernel {
    half_width: i64,
    bank: Vec<f32>,
}

impl ResampleKernel {
    fn interpolate(&self, history: &[f32], history_start: i64, position: f64) -> f32 {
        let length = history.len() as i64;
        if self.half_width == 0 {
            let index = position as i64 - history_start;
            return if (0..length).contains(&index) { history[index as usize] } else { 0.0 };
        }
        let taps = 2 * self.half_width;
        let base = position.floor() as i64;
        let mut phase = ((position - base as f64) * PHASES as f64 + 0.5) as usize;
        let mut first = base - self.half_width + 1;
        if phase == PHASES {
            phase = 0;
            first += 1;
        }
        let start = first - history_start;
        let offset = phase * taps as usize;
        let mut acc = 0f32;
        for k in 0..taps {
            let index = start + k;
            if (0..length).contains(&index) {
                acc += history[index as usize] * self.bank[offset + k as usize];
            }
        }
        acc
    }

    fn create(source_rate: i32, target_rate: i32) -> Self {
        if source_rate == target_rate {
            return Self { half_width: 0, bank: Vec::new() };
        }
        // Cutoff relative to the source Nyquist; keep a small guard band below 8 kHz.
        let cutoff = (target_rate as f64 / source_rate as f64).min(1.0) * 0.92;
        let half_width = (ZERO_CROSSINGS / cutoff).ceil() as i64;
        let taps = 2 * half_width as usize;
        let mut bank = vec![0f32; PHASES * taps];
        for phase in 0..PHASES {
            let fraction = phase as f64 / PHASES as f64;
            for k in 0..taps {
                // Tap k reads source sample (base - half_width + 1 + k).
                let x = (k as i64 - half_width + 1) as f64 - fraction;
                let ax = x.abs();
                let sinc = if ax < 1e-9 { 1.0 } else { (PI * cutoff * x).sin() / (PI * cutoff * x) };
                let window =
                    if ax >= half_width as f64 { 0.0 } else { 0.5 + 0.5 * (PI * x / half_width as f64).cos() };
                bank[phase * taps + k] = (cutoff * sinc * window) as f32;
            }
        }
        Self { half_width, bank }
    }
}
