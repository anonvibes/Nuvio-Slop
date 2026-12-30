//! Port of SileroVad.kt and SileroVadBundle.kt: inference for the 16 kHz branch of Silero VAD v5
//! (https://github.com/snakers4/silero-vad, MIT License, Copyright (c) 2020-present Silero Team).
//! The weights are compiled in.

use std::f64::consts::PI;
use std::sync::Arc;

use once_cell::sync::Lazy;
use parking_lot::Mutex;

use super::fft::Fft;

pub const SAMPLE_RATE: i32 = 16_000;
pub const CHUNK_SAMPLES: usize = 512;
pub const CHUNK_DURATION_US: i64 = CHUNK_SAMPLES as i64 * 1_000_000 / SAMPLE_RATE as i64;
const CONTEXT_SAMPLES: usize = 64;
const REFLECT_PAD: usize = 64;
const PADDED_SAMPLES: usize = CONTEXT_SAMPLES + CHUNK_SAMPLES + REFLECT_PAD;
const STFT_SIZE: usize = 256;
const STFT_HOP: usize = 128;
const STFT_BINS: usize = STFT_SIZE / 2 + 1;
const STFT_FRAMES: usize = (PADDED_SAMPLES - STFT_SIZE) / STFT_HOP + 1;
const LSTM_INPUT: usize = 128;
const LSTM_HIDDEN: usize = 128;

static HANN_WINDOW: Lazy<Vec<f32>> = Lazy::new(|| {
    (0..STFT_SIZE).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / STFT_SIZE as f64).cos()) as f32).collect()
});

const WEIGHTS: &[u8] = include_bytes!("silero_vad_v5_16k.bin");
static CACHED: Mutex<Option<Arc<SileroVadWeights>>> = Mutex::new(None);

/// Kotlin `SileroVadBundle.load()`.
pub fn load_bundled_weights() -> anyhow::Result<Arc<SileroVadWeights>> {
    let mut cached = CACHED.lock();
    if let Some(weights) = cached.as_ref() {
        return Ok(weights.clone());
    }
    let weights = Arc::new(SileroVadWeights::read(WEIGHTS)?);
    *cached = Some(weights.clone());
    Ok(weights)
}

pub struct SileroVad {
    weights: Arc<SileroVadWeights>,
    context: [f32; CONTEXT_SAMPLES],
    padded: Vec<f32>,
    magnitude: Vec<f32>,
    enc0: Vec<f32>,
    enc1: Vec<f32>,
    enc2: Vec<f32>,
    enc3: Vec<f32>,
    lstm_input: Vec<f32>,
    gates: Vec<f32>,
    cell: Vec<f32>,
    column: Vec<f32>,
    fft: Fft,
    fft_re: Vec<f64>,
    fft_im: Vec<f64>,
}

impl SileroVad {
    pub fn new(weights: Arc<SileroVadWeights>) -> Self {
        Self {
            weights,
            context: [0.0; CONTEXT_SAMPLES],
            padded: vec![0.0; PADDED_SAMPLES],
            magnitude: vec![0.0; STFT_BINS * STFT_FRAMES],
            enc0: vec![0.0; 128 * 4],
            enc1: vec![0.0; 64 * 2],
            enc2: vec![0.0; 64],
            enc3: vec![0.0; 128],
            lstm_input: vec![0.0; LSTM_INPUT + LSTM_HIDDEN],
            gates: vec![0.0; 4 * LSTM_HIDDEN],
            cell: vec![0.0; LSTM_HIDDEN],
            column: vec![0.0; STFT_BINS * 3],
            fft: Fft::new(STFT_SIZE),
            fft_re: vec![0.0; STFT_SIZE],
            fft_im: vec![0.0; STFT_SIZE],
        }
    }

    pub fn reset(&mut self) {
        self.context.fill(0.0);
        self.lstm_input.fill(0.0);
        self.cell.fill(0.0);
    }

    /// Returns the speech probability of `chunk` (at least `CHUNK_SAMPLES` mono samples at 16 kHz).
    pub fn process(&mut self, chunk: &[f32]) -> f32 {
        let chunk = &chunk[..CHUNK_SAMPLES];
        self.padded[..CONTEXT_SAMPLES].copy_from_slice(&self.context);
        self.padded[CONTEXT_SAMPLES..CONTEXT_SAMPLES + CHUNK_SAMPLES].copy_from_slice(chunk);
        let input_length = CONTEXT_SAMPLES + CHUNK_SAMPLES;
        // Reflect-pad the right edge by 64 samples, as the exported model does.
        for j in 0..REFLECT_PAD {
            self.padded[input_length + j] = self.padded[input_length - 2 - j];
        }
        self.context.copy_from_slice(&chunk[CHUNK_SAMPLES - CONTEXT_SAMPLES..]);

        self.compute_stft_magnitude();
        let w = self.weights.clone();
        let col = &mut self.column;
        conv1d(&self.magnitude, (STFT_BINS, STFT_FRAMES), &w.enc0_weight, &w.enc0_bias, 1, &mut self.enc0, col);
        conv1d(&self.enc0, (128, 4), &w.enc1_weight, &w.enc1_bias, 2, &mut self.enc1, col);
        conv1d(&self.enc1, (64, 2), &w.enc2_weight, &w.enc2_bias, 2, &mut self.enc2, col);
        conv1d(&self.enc2, (64, 1), &w.enc3_weight, &w.enc3_bias, 1, &mut self.enc3, col);
        self.lstm_step()
    }

    fn compute_stft_magnitude(&mut self) {
        for frame in 0..STFT_FRAMES {
            let start = frame * STFT_HOP;
            for i in 0..STFT_SIZE {
                self.fft_re[i] = (self.padded[start + i] * HANN_WINDOW[i]) as f64;
                self.fft_im[i] = 0.0;
            }
            self.fft.transform(&mut self.fft_re, &mut self.fft_im, false);
            for bin in 0..STFT_BINS {
                let (re, im) = (self.fft_re[bin], self.fft_im[bin]);
                self.magnitude[bin * STFT_FRAMES + frame] = (re * re + im * im).sqrt() as f32;
            }
        }
    }

    fn lstm_step(&mut self) -> f32 {
        let hidden = LSTM_HIDDEN;
        // lstm_input = [encoder output (128), previous hidden state (128)]
        self.lstm_input[..LSTM_INPUT].copy_from_slice(&self.enc3[..LSTM_INPUT]);
        let width = LSTM_INPUT + hidden;
        for g in 0..4 * hidden {
            self.gates[g] = self.weights.lstm_bias[g]
                + dot(&self.weights.lstm_weight[g * width..g * width + width], &self.lstm_input[..width]);
        }
        let mut logit = self.weights.decoder_bias;
        for j in 0..hidden {
            let i = sigmoid(self.gates[j]);
            let f = sigmoid(self.gates[hidden + j]);
            let c = tanh(self.gates[2 * hidden + j]);
            let o = sigmoid(self.gates[3 * hidden + j]);
            let next_cell = f * self.cell[j] + i * c;
            self.cell[j] = next_cell;
            let h = o * tanh(next_cell);
            self.lstm_input[LSTM_INPUT + j] = h;
            if h > 0.0 {
                logit += self.weights.decoder_weight[j] * h;
            }
        }
        sigmoid(logit)
    }
}

/// a . b with four independent accumulators (same summation order as the Kotlin).
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 4];
    let mut a4 = a.chunks_exact(4);
    let mut b4 = b.chunks_exact(4);
    for (x, y) in (&mut a4).zip(&mut b4) {
        s[0] += x[0] * y[0];
        s[1] += x[1] * y[1];
        s[2] += x[2] * y[2];
        s[3] += x[3] * y[3];
    }
    for (x, y) in a4.remainder().iter().zip(b4.remainder()) {
        s[0] += x * y;
    }
    (s[0] + s[1]) + (s[2] + s[3])
}

fn sigmoid(x: f32) -> f32 {
    (1.0 / (1.0 + (-(x as f64)).exp())) as f32
}

fn tanh(x: f32) -> f32 {
    (x as f64).tanh() as f32
}

/// Conv1d with kernel 3 and padding 1, followed by ReLU. Layouts are [channel * time + t];
/// weights are [out][in][3]; the output channel count is the bias length.
fn conv1d(
    input: &[f32],
    (in_channels, in_length): (usize, usize),
    weight: &[f32],
    bias: &[f32],
    stride: usize,
    output: &mut [f32],
    column: &mut [f32],
) {
    let out_channels = bias.len();
    let out_length = (in_length - 1) / stride + 1;
    let width = in_channels * 3;
    for t in 0..out_length {
        let center = t * stride;
        let mut j = 0;
        let mut row = 0;
        for _ in 0..in_channels {
            column[j] = if center > 0 { input[row + center - 1] } else { 0.0 };
            column[j + 1] = input[row + center];
            column[j + 2] = if center + 1 < in_length { input[row + center + 1] } else { 0.0 };
            j += 3;
            row += in_length;
        }
        for o in 0..out_channels {
            let acc = bias[o] + dot(&weight[o * width..(o + 1) * width], &column[..width]);
            output[o * out_length + t] = if acc > 0.0 { acc } else { 0.0 };
        }
    }
}

pub struct SileroVadWeights {
    pub enc0_weight: Vec<f32>,
    pub enc0_bias: Vec<f32>,
    pub enc1_weight: Vec<f32>,
    pub enc1_bias: Vec<f32>,
    pub enc2_weight: Vec<f32>,
    pub enc2_bias: Vec<f32>,
    pub enc3_weight: Vec<f32>,
    pub enc3_bias: Vec<f32>,
    /// Row-major [4 * 128, 128 + 128]: input weights followed by recurrent weights, gate order i, f, g, o.
    pub lstm_weight: Vec<f32>,
    /// Sum of the input and recurrent LSTM biases.
    pub lstm_bias: Vec<f32>,
    pub decoder_weight: Vec<f32>,
    pub decoder_bias: f32,
}

const MAGIC: &[u8] = b"NSVAD16\0";

impl SileroVadWeights {
    /// Reads the float16 weight file produced from the official ONNX export.
    pub fn read(bytes: &[u8]) -> anyhow::Result<Self> {
        let mut data = Reader { bytes, position: 0 };
        anyhow::ensure!(data.take(MAGIC.len())? == MAGIC, "Unexpected Silero VAD weight file");
        let count = data.int()?;
        anyhow::ensure!(count == 14, "Unexpected Silero VAD tensor count {count}");
        let mut tensors: Vec<Vec<f32>> = Vec::with_capacity(14);
        for _ in 0..count {
            let size = data.int()? as usize;
            let raw = data.take(size.checked_mul(2).ok_or_else(truncated)?)?;
            tensors.push(
                raw.chunks_exact(2).map(|h| half_to_float(u16::from_le_bytes([h[0], h[1]]) as u32)).collect(),
            );
        }
        anyhow::ensure!(tensors[8].len() == 512 * 128 && tensors[9].len() == 512 * 128, "Unexpected LSTM shape");
        let mut lstm_weight = vec![0f32; 512 * 256];
        for g in 0..512 {
            lstm_weight[g * 256..g * 256 + 128].copy_from_slice(&tensors[8][g * 128..g * 128 + 128]);
            lstm_weight[g * 256 + 128..g * 256 + 256].copy_from_slice(&tensors[9][g * 128..g * 128 + 128]);
        }
        anyhow::ensure!(tensors[10].len() == 512 && tensors[11].len() == 512, "Unexpected LSTM bias shape");
        let lstm_bias = (0..512).map(|i| tensors[10][i] + tensors[11][i]).collect();
        let mut take = |index: usize, expected: usize| -> anyhow::Result<Vec<f32>> {
            let tensor = std::mem::take(&mut tensors[index]);
            anyhow::ensure!(
                tensor.len() == expected,
                "Unexpected Silero VAD tensor size {} (expected {expected})",
                tensor.len()
            );
            Ok(tensor)
        };
        Ok(Self {
            enc0_weight: take(0, 128 * 129 * 3)?,
            enc0_bias: take(1, 128)?,
            enc1_weight: take(2, 64 * 128 * 3)?,
            enc1_bias: take(3, 64)?,
            enc2_weight: take(4, 64 * 64 * 3)?,
            enc2_bias: take(5, 64)?,
            enc3_weight: take(6, 128 * 64 * 3)?,
            enc3_bias: take(7, 128)?,
            lstm_weight,
            lstm_bias,
            decoder_weight: take(12, 128)?,
            decoder_bias: take(13, 1)?[0],
        })
    }
}

fn truncated() -> anyhow::Error {
    anyhow::anyhow!("Silero VAD weight file is truncated")
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> anyhow::Result<&'a [u8]> {
        let end = self.position.checked_add(count).filter(|e| *e <= self.bytes.len()).ok_or_else(truncated)?;
        let out = &self.bytes[self.position..end];
        self.position = end;
        Ok(out)
    }

    fn int(&mut self) -> anyhow::Result<i32> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

fn half_to_float(half: u32) -> f32 {
    let sign = (half & 0x8000) << 16;
    let exponent = (half >> 10) & 0x1F;
    let mantissa = half & 0x3FF;
    if exponent == 0 {
        // Zero or subnormal: mantissa * 2^-24.
        let magnitude = mantissa as f32 * 5.960_464_5e-8;
        return if sign != 0 { -magnitude } else { magnitude };
    }
    let bits = if exponent == 0x1F {
        sign | 0x7F80_0000 | (mantissa << 13)
    } else {
        sign | ((exponent + 127 - 15) << 23) | (mantissa << 13)
    };
    f32::from_bits(bits)
}
