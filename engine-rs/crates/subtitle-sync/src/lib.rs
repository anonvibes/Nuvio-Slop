//! The sums behind subtitle timing: speech detection, matching lines to speech and reading subtitle text.
//! Nothing here knows about the app. The engine offers each module again under its old path.

pub mod asr;
pub mod audio_sync_platform;
pub mod audio_sync_status;
pub mod audio_sync_tracker;
pub mod auto_sync_ass_dialogue_filter;
pub mod auto_sync_subtitle_cue_parser;
pub mod dialogue_spot_planner;
pub mod fft;
pub mod silero_vad;
pub mod speech_analyzer;
pub mod speech_timeline;
pub mod spot_audio_sync_engine;
pub mod subtitle_audio_aligner;
pub mod subtitle_candidate_pool;
pub mod subtitle_speech_track;
pub mod subtitle_text;
mod cue;
mod sampling_mode;

pub use audio_sync_status::AudioSyncStatus;
pub use auto_sync_ass_dialogue_filter::AutoSyncAssDialogueFilter;
pub use auto_sync_subtitle_cue_parser::AutoSyncSubtitleCueParser;
pub use cue::SubtitleSyncCue;
pub use subtitle_text::*;
pub use sampling_mode::AudioSamplingMode;

#[cfg(test)]
#[path = "../../../src/core/random.rs"]
mod random;
#[cfg(test)]
mod tests_asr;
#[cfg(test)]
mod tests_engine;
#[cfg(test)]
mod tests_lock;
