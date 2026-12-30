//! Port of SpeechSegmenter.kt: cuts the analysed 16 kHz audio into speech segments.

use std::collections::VecDeque;

use parking_lot::Mutex;

use crate::audiosync::silero_vad::CHUNK_SAMPLES;
use crate::audiosync::speech_analyzer::ChunkListener;

const SPEECH_THRESHOLD: f32 = 0.5;
const PREROLL_FRAMES: usize = 3;
const TAIL_FRAMES: i32 = 4;
const HANGOVER_FRAMES: i32 = 8;
const MIN_SPEECH_FRAMES: i32 = 6;
/// 12 s.
const MAX_SEGMENT_FRAMES: i32 = 375;

#[derive(Default)]
struct State {
    preroll: VecDeque<Vec<f32>>,
    buffer: Vec<f32>,
    in_speech: bool,
    start_frame: i32,
    last_speech_frame: i32,
    expected_frame: Option<i32>,
}

impl State {
    fn buffer_frames(&self) -> i32 {
        (self.buffer.len() / CHUNK_SAMPLES) as i32
    }
}

type OnSegment = Box<dyn Fn(i32, Vec<f32>) + Send + Sync>;

pub struct SpeechSegmenter {
    on_segment: OnSegment,
    state: Mutex<State>,
}

impl SpeechSegmenter {
    pub fn new(on_segment: impl Fn(i32, Vec<f32>) + Send + Sync + 'static) -> Self {
        Self { on_segment: Box::new(on_segment), state: Mutex::new(State::default()) }
    }

    /// The audio ends here (e.g. sampling is done): hands on the speech in progress.
    pub fn flush(&self) {
        self.flush_pending(&mut self.state.lock());
    }

    fn flush_pending(&self, state: &mut State) {
        if state.in_speech {
            self.finish(state);
        }
        state.preroll.clear();
        state.expected_frame = None;
    }

    fn finish(&self, state: &mut State) {
        let keep_frames = (state.last_speech_frame - state.start_frame + 1 + TAIL_FRAMES).min(state.buffer_frames());
        let speech_frames = state.last_speech_frame - state.start_frame + 1 - PREROLL_FRAMES as i32;
        if speech_frames >= MIN_SPEECH_FRAMES {
            let samples = state.buffer[..keep_frames.max(0) as usize * CHUNK_SAMPLES].to_vec();
            (self.on_segment)(state.start_frame, samples);
        }
        state.in_speech = false;
        state.buffer.clear();
        state.preroll.clear();
    }
}

impl ChunkListener for SpeechSegmenter {
    fn on_chunk(&self, frame: i32, chunk: &[f32], probability: f32) {
        let chunk = &chunk[..CHUNK_SAMPLES];
        let mut guard = self.state.lock();
        let state = &mut *guard;
        if state.expected_frame != Some(frame) {
            self.flush_pending(state);
        }
        state.expected_frame = Some(frame + 1);
        let speech = probability >= SPEECH_THRESHOLD;
        if !state.in_speech {
            if speech {
                state.in_speech = true;
                state.start_frame = frame - state.preroll.len() as i32;
                state.last_speech_frame = frame;
                state.buffer.clear();
                for earlier in state.preroll.drain(..) {
                    state.buffer.extend_from_slice(&earlier);
                }
                state.buffer.extend_from_slice(chunk);
            } else {
                state.preroll.push_back(chunk.to_vec());
                if state.preroll.len() > PREROLL_FRAMES {
                    state.preroll.pop_front();
                }
            }
            return;
        }
        state.buffer.extend_from_slice(chunk);
        if speech {
            state.last_speech_frame = frame;
        }
        if frame - state.last_speech_frame > HANGOVER_FRAMES || state.buffer_frames() >= MAX_SEGMENT_FRAMES {
            self.finish(state);
        }
    }

    fn on_reset(&self) {
        self.flush();
    }
}
