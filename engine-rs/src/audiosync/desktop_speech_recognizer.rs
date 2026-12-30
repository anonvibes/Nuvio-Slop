//! Port of DesktopSpeechRecognizer.kt: the English speech model run through sherpa-onnx.
//! The Kotlin used the sherpa-onnx Java (JNI) library; Rust loads its C API,
//! `sherpa-onnx-c-api.dll` (v1.13.8), from next to the player library.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use super::asr::{asr_tokens, SpeechToText};
use super::sherpa_ffi::{SherpaOnnxOfflineRecognizerConfig, SherpaOnnxOfflineRecognizerResult};
use super::spot_audio_sync_engine::AudioSyncRecognizers;
use crate::core::Core;

const SPEECH_SAMPLE_RATE: i32 = 16_000;
const KEEP_AFTER_LAST_USE: Duration = Duration::from_secs(3 * 60);

type Ptr = *const c_void;

struct Api {
    create_recognizer: unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerConfig) -> Ptr,
    destroy_recognizer: unsafe extern "C" fn(Ptr),
    create_stream: unsafe extern "C" fn(Ptr) -> Ptr,
    accept_waveform: unsafe extern "C" fn(Ptr, i32, *const f32, i32),
    decode: unsafe extern "C" fn(Ptr, Ptr),
    get_result: unsafe extern "C" fn(Ptr) -> *const SherpaOnnxOfflineRecognizerResult,
    destroy_result: unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerResult),
    destroy_stream: unsafe extern "C" fn(Ptr),
    _library: libloading::Library,
}

impl Api {
    fn load(path: &Path) -> Result<Self, libloading::Error> {
        // SAFETY: the symbols have these signatures in sherpa-onnx v1.13.8 c-api.h, and the library
        // stays loaded as long as the function pointers.
        unsafe {
            let library = libloading::Library::new(path)?;
            Ok(Self {
                create_recognizer: *library.get(b"SherpaOnnxCreateOfflineRecognizer\0")?,
                destroy_recognizer: *library.get(b"SherpaOnnxDestroyOfflineRecognizer\0")?,
                create_stream: *library.get(b"SherpaOnnxCreateOfflineStream\0")?,
                accept_waveform: *library.get(b"SherpaOnnxAcceptWaveformOffline\0")?,
                decode: *library.get(b"SherpaOnnxDecodeOfflineStream\0")?,
                get_result: *library.get(b"SherpaOnnxGetOfflineStreamResult\0")?,
                destroy_result: *library.get(b"SherpaOnnxDestroyOfflineRecognizerResult\0")?,
                destroy_stream: *library.get(b"SherpaOnnxDestroyOfflineStream\0")?,
                _library: library,
            })
        }
    }
}

/// The model files and ONNX provider string (Kotlin `DesktopAsrModel.RecognizerFiles`).
pub struct RecognizerFiles {
    pub encoder: String,
    pub decoder: String,
    pub joiner: String,
    pub tokens: String,
    pub provider: String,
}

struct DesktopSpeechToText {
    api: Api,
    recognizer: Ptr,
}

// SAFETY: a sherpa-onnx offline recognizer may be used from any thread; each call makes its own stream.
unsafe impl Send for DesktopSpeechToText {}
// SAFETY: as above, decoding does not mutate shared recognizer state.
unsafe impl Sync for DesktopSpeechToText {}

impl DesktopSpeechToText {
    fn new(api: Api, files: &RecognizerFiles, threads: i32) -> Option<Self> {
        let encoder = CString::new(files.encoder.as_str()).ok()?;
        let decoder = CString::new(files.decoder.as_str()).ok()?;
        let joiner = CString::new(files.joiner.as_str()).ok()?;
        let tokens = CString::new(files.tokens.as_str()).ok()?;
        let provider = CString::new(files.provider.as_str()).ok()?;
        let model_type: &[u8] = b"transducer\0";
        let method: &[u8] = b"greedy_search\0";
        // SAFETY: the config is plain C data; all-zero means "use the default" for every field.
        let mut config: SherpaOnnxOfflineRecognizerConfig = unsafe { std::mem::zeroed() };
        config.feat_config.sample_rate = SPEECH_SAMPLE_RATE;
        config.feat_config.feature_dim = 80;
        config.model_config.transducer.encoder = encoder.as_ptr();
        config.model_config.transducer.decoder = decoder.as_ptr();
        config.model_config.transducer.joiner = joiner.as_ptr();
        config.model_config.tokens = tokens.as_ptr();
        config.model_config.num_threads = threads;
        config.model_config.model_type = model_type.as_ptr() as *const c_char;
        config.model_config.provider = provider.as_ptr();
        config.decoding_method = method.as_ptr() as *const c_char;
        // SAFETY: the config and the strings it points to outlive the call.
        let recognizer = unsafe { (api.create_recognizer)(&config) };
        (!recognizer.is_null()).then_some(Self { api, recognizer })
    }
}

impl Drop for DesktopSpeechToText {
    fn drop(&mut self) {
        // SAFETY: created once, destroyed once.
        unsafe { (self.api.destroy_recognizer)(self.recognizer) }
    }
}

impl SpeechToText for DesktopSpeechToText {
    fn transcribe(&self, samples: &[f32]) -> anyhow::Result<Vec<(f64, String)>> {
        if samples.is_empty() {
            return Ok(Vec::new());
        }
        let length = i32::try_from(samples.len())?;
        // SAFETY: the recognizer is valid; the stream and result are destroyed here, and the result
        // arrays hold `count` entries.
        unsafe {
            let stream = (self.api.create_stream)(self.recognizer);
            anyhow::ensure!(!stream.is_null(), "could not create a recognition stream");
            (self.api.accept_waveform)(stream, SPEECH_SAMPLE_RATE, samples.as_ptr(), length);
            (self.api.decode)(self.recognizer, stream);
            let result = (self.api.get_result)(stream);
            let mut tokens = Vec::new();
            let mut timestamps = Vec::new();
            if let Some(r) = result.as_ref() {
                let count = r.count.max(0) as usize;
                if !r.tokens_arr.is_null() {
                    for i in 0..count {
                        let token = *r.tokens_arr.add(i);
                        if !token.is_null() {
                            tokens.push(CStr::from_ptr(token).to_string_lossy().into_owned());
                        }
                    }
                }
                if !r.timestamps.is_null() {
                    timestamps.extend((0..count).map(|i| *r.timestamps.add(i) as f64));
                }
                (self.api.destroy_result)(result);
            }
            (self.api.destroy_stream)(stream);
            Ok(asr_tokens::merge(&tokens, &timestamps))
        }
    }
}

#[derive(Default)]
struct Shared {
    recognizer: Option<Arc<DesktopSpeechToText>>,
    users: u32,
    /// Bumped to cancel a pending close.
    close_generation: u64,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared { recognizer: None, users: 0, close_generation: 0 });

/// Kotlin `DesktopAudioSyncRecognizers` + `DesktopSharedRecognizer`: one recogniser, kept for three
/// minutes after its last user.
pub struct DesktopAudioSyncRecognizers {
    core: Arc<Core>,
}

impl DesktopAudioSyncRecognizers {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    fn load_api(&self) -> Option<Api> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(bridge) = self.core.app().native.library() {
            candidates.push(bridge.directory.join("sherpa-onnx-c-api.dll"));
        }
        if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
            candidates.push(dir.join("sherpa-onnx-c-api.dll"));
        }
        let api = candidates.iter().filter(|p| p.is_file()).find_map(|p| Api::load(p).ok());
        if api.is_none() {
            crate::core::log::line("NuvioAsrModel", "sherpa-onnx-c-api.dll is not available");
        }
        api
    }
}

impl AudioSyncRecognizers for DesktopAudioSyncRecognizers {
    fn is_model_ready(&self) -> bool {
        self.core.app().audiosync.desktop_asr_model.is_ready()
    }

    fn acquire(&self) -> Option<Arc<dyn SpeechToText>> {
        let mut shared = SHARED.lock();
        shared.close_generation += 1;
        let current = match shared.recognizer.clone() {
            Some(current) => current,
            None => {
                let files = self.core.app().audiosync.desktop_asr_model.recognizer_files()?;
                let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4);
                let created = Arc::new(DesktopSpeechToText::new(self.load_api()?, &files, threads as i32)?);
                shared.recognizer = Some(created.clone());
                created
            }
        };
        shared.users += 1;
        Some(current)
    }

    fn release(&self) {
        let mut shared = SHARED.lock();
        if shared.users == 0 {
            return;
        }
        shared.users -= 1;
        if shared.users > 0 {
            return;
        }
        shared.close_generation += 1;
        let generation = shared.close_generation;
        super::audio_sync_platform::start_audio_sync_thread("NuvioAsrRelease", move || {
            std::thread::sleep(KEEP_AFTER_LAST_USE);
            let mut shared = SHARED.lock();
            if shared.users == 0 && shared.close_generation == generation {
                shared.recognizer = None;
            }
        });
    }
}
