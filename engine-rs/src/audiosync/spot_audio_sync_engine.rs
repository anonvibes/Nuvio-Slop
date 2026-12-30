//! Port of SpotAudioSyncEngine.kt: times a subtitle against short spots of the stream's audio.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures::future::BoxFuture;
use parking_lot::Mutex;
use tokio::runtime::Handle;

use super::asr::subtitle_bridge;
use super::asr::word_anchor_matcher::tokenize;
use super::asr::{AsrLock, AsrSyncEngine, ReferenceSubtitle, SpeechSegmenter, SpeechToText};
use super::audio_sync_platform::audio_sync_nano_time;
use super::audio_sync_status::AudioSyncStatus;
use super::audio_sync_tracker::{AudioSyncTracker, Outcome, SubtitleSyncModel};
use super::dialogue_spot_planner;
use super::silero_vad::{self, SileroVad};
use super::speech_analyzer::{ChunkListener, SpeechAnalyzer};
use super::speech_timeline::{self, SpeechTimeline, DEFAULT_JOIN_GAP_FRAMES, FRAME_DURATION_MS};
use super::subtitle_candidate_pool::{self, SubtitleCandidatePool};
use super::subtitle_speech_track::{Cue, SubtitleSpeechTrack};
use super::AudioSamplingMode;
use crate::subsync_load::AutoSyncSubtitleCueParser;

#[derive(Clone, Debug)]
pub struct AudioSyncReference {
    pub url: String,
    pub language: String,
    pub headers: HashMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct AudioSyncSpotRequest {
    pub url: String,
    pub headers: HashMap<String, String>,
    pub spots_ms: Vec<i64>,
    pub spot_ms: i64,
    pub target_bytes: i64,
    pub max_bytes: i64,
    pub min_spot_ms: i64,
    pub audio_language: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioSyncSpotResult {
    pub sampled: usize,
    pub bytes: i64,
    pub failure: Option<String>,
}

pub trait AudioSyncSpotSink {
    fn is_cancelled(&self) -> bool;
    fn on_pcm(&self, samples: &[f32], sample_rate: i32, time_us: i64);
    fn on_spot_end(&self);
}

pub trait AudioSyncSpotReader: Send + Sync {
    fn is_unmetered(&self) -> bool;
    /// Blocking.
    fn read(&self, request: &AudioSyncSpotRequest, sink: &dyn AudioSyncSpotSink) -> AudioSyncSpotResult;
}

pub trait AudioSyncRecognizers: Send + Sync {
    fn is_model_ready(&self) -> bool;
    /// Blocking.
    fn acquire(&self) -> Option<Arc<dyn SpeechToText>>;
    fn release(&self);
}

pub type Downloader =
    Arc<dyn Fn(AudioSyncReference) -> BoxFuture<'static, anyhow::Result<String>> + Send + Sync>;
pub type Log = Arc<dyn Fn(&str) + Send + Sync>;
pub type OnStatus = Arc<dyn Fn(AudioSyncStatus) + Send + Sync>;
pub type RequestSwitch = Arc<dyn Fn(&str) + Send + Sync>;

/// The constructor arguments of the Kotlin class.
pub struct SpotAudioSyncDependencies {
    pub reader: Arc<dyn AudioSyncSpotReader>,
    pub recognizers: Option<Arc<dyn AudioSyncRecognizers>>,
    pub log: Log,
    pub on_status: OnStatus,
    pub request_switch: RequestSwitch,
    /// Downloads a reference or alternative subtitle.
    pub download_subtitle: Downloader,
    /// Downloads the list of English subtitles from `fallback_base_url`.
    pub download_listing: Downloader,
    pub fallback_base_url: String,
    pub runtime: Handle,
}

struct Session {
    key: String,
    track: Arc<SubtitleSpeechTrack>,
    dialogue: Arc<Vec<Cue>>,
    tracker: Mutex<AudioSyncTracker>,
    maintained_by_recognition: AtomicBool,
}

struct Handover {
    key: String,
    model: Arc<SubtitleSyncModel>,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum FallbackState {
    #[default]
    Idle,
    Loading,
    Done,
}

type Dialogue = Arc<Vec<Cue>>;
type Listener = Box<dyn FnOnce(Dialogue) + Send>;

#[derive(Default)]
struct References {
    parsed: HashMap<String, Dialogue>,
    pending: HashMap<String, Vec<Listener>>,
    fallback_listeners: Vec<Box<dyn FnOnce() + Send>>,
}

#[derive(Default)]
struct PoolState {
    pool: Option<Arc<SubtitleCandidatePool>>,
    session: Option<Arc<Session>>,
    candidates_requested: HashSet<String>,
    references_requested: HashSet<String>,
    switched_away: HashSet<String>,
}

#[derive(Default)]
struct Fields {
    session: Option<Arc<Session>>,
    model: Option<Arc<SubtitleSyncModel>>,
    estimated: bool,
    handover: Option<Handover>,
    source_url: Option<String>,
    source_headers: HashMap<String, String>,
    spot_unavailable_reason: Option<String>,
    candidates: Vec<AudioSyncReference>,
    fallback_candidates: Vec<AudioSyncReference>,
    fallback_state: FallbackState,
    content_key: Option<String>,
    recognizer: Option<Arc<dyn SpeechToText>>,
    recognizer_failed: bool,
    recognizer_unavailable: bool,
    no_usable_reference: bool,
    audio_language: Option<String>,
}

#[derive(Default)]
struct AlignState {
    session: Option<Arc<Session>>,
    version: i64,
    pool_version: i64,
    at_ms: i64,
    recognizer_refresh_at_ms: i64,
}

const MIN_TRACK_CUES: usize = 20;
const ALIGN_INTERVAL_MS: i64 = 8_000;
const SEARCH_INTERVAL_MS: i64 = 3_000;
const RECOGNIZER_REFRESH_MS: i64 = 1_000;
const MAX_REFERENCES: usize = 4;
const MAX_ALTERNATIVES: usize = 12;
const REFERENCE_WAIT_MS: i64 = 30_000;
const MAX_FALLBACK_REFERENCES: usize = 6;
const DOWNLOAD_RETRIES: u64 = 3;
const DOWNLOAD_RETRY_DELAY_MS: u64 = 1_500;
const SPOT_COUNT: i32 = 4;
const LOW_SPOT_COUNT: i32 = 3;
const SPOT_MS: i64 = 30_000;
const TARGET_SPOT_BYTES: i64 = 150 * 1_000_000;
const MAX_SPOT_BYTES: i64 = 400 * 1_000_000;
const LOW_SPOT_BYTES: i64 = 75 * 1_000_000;
const MIN_RESUMED_SPOT_BYTES: i64 = 10 * 1_000_000;
const MAX_SPOT_RESTARTS: u32 = 2;
const MIN_SPOT_AUDIO_MS: i64 = 8_000;
const MIN_SYNC_MS: i64 = 60_000;
const SETTLE_MS: u64 = 60_000;
const RESUME_THRESHOLD_MS: i64 = 10 * 60_000;
const NOTIFY_CHANGE_MS: i64 = 1_000;
pub const OPEN_SUBTITLES_FALLBACK: &str = "https://opensubtitles-v3.strem.io";
const UNKNOWN_LANGUAGES: [&str; 5] = ["und", "mul", "zxx", "mis", "unknown"];
const ENGLISH_STOP_WORDS: [&str; 15] = [
    "the", "and", "you", "to", "is", "it", "that", "of", "what", "this", "don't", "we", "your", "are", "have",
];

pub fn is_english(language: Option<&str>) -> bool {
    let Some(value) = language.map(|l| l.trim().to_lowercase()) else { return false };
    value == "en" || value == "eng" || value.starts_with("en-") || value.starts_with("en_") || value.contains("english")
}

pub fn dialogue_of(body: &str, url: &str) -> anyhow::Result<Vec<Cue>> {
    Ok(AutoSyncSubtitleCueParser::parse(body, Some(url), None)?
        .into_iter()
        .map(|c| (c.start_time_ms, c.end_time_ms, c.text))
        .collect())
}

fn looks_english(dialogue: &[Cue]) -> bool {
    let words: Vec<String> =
        dialogue.iter().flat_map(|c| tokenize(&c.2)).take(2_000).collect();
    if words.len() < 50 {
        return false;
    }
    words.iter().filter(|w| ENGLISH_STOP_WORDS.contains(&w.as_str())).count() as f64 >= words.len() as f64 * 0.15
}

fn now_ms() -> i64 {
    audio_sync_nano_time() / 1_000_000
}

fn offset_ms(model: &SubtitleSyncModel, position_ms: i64) -> i64 {
    model.delay_us_at(position_ms * 1_000) / 1_000
}

fn rate_corrected(model: &SubtitleSyncModel) -> bool {
    model.segments.first().is_some_and(|s| s.scale != 1.0)
}

/// The text of a JSON primitive, as kotlinx's `jsonPrimitive.content`.
fn content(value: &serde_json::Value) -> anyhow::Result<String> {
    match value {
        serde_json::Value::String(s) => Ok(s.clone()),
        serde_json::Value::Object(_) | serde_json::Value::Array(_) => anyhow::bail!("not a JSON primitive"),
        other => Ok(other.to_string()),
    }
}

fn english_listing(body: &str) -> anyhow::Result<Vec<AudioSyncReference>> {
    let json: serde_json::Value = serde_json::from_str(body)?;
    let Some(object) = json.as_object() else { anyhow::bail!("not a JSON object") };
    let array = match object.get("subtitles") {
        None => return Ok(Vec::new()),
        Some(value) => value.as_array().ok_or_else(|| anyhow::anyhow!("not a JSON array"))?,
    };
    let mut found = Vec::new();
    for element in array {
        if found.len() >= MAX_FALLBACK_REFERENCES {
            break;
        }
        let Some(item) = element.as_object() else { continue };
        let Some(url) = item.get("url").map(content).transpose()?.filter(|u| !u.trim().is_empty()) else {
            continue;
        };
        let language = item.get("lang").map(content).transpose()?.unwrap_or_default();
        if is_english(Some(&language)) {
            found.push(AudioSyncReference { url, language, headers: HashMap::new() });
        }
    }
    Ok(found)
}

fn same_session(a: &Option<Arc<Session>>, b: &Arc<Session>) -> bool {
    a.as_ref().is_some_and(|a| Arc::ptr_eq(a, b))
}

pub struct SpotAudioSyncEngine {
    deps: SpotAudioSyncDependencies,
    me: Weak<SpotAudioSyncEngine>,
    /// Kotlin's `limitedParallelism(1)` dispatcher.
    serial: Arc<tokio::sync::Mutex<()>>,
    timeline: Arc<SpeechTimeline>,
    asr: Arc<AsrSyncEngine>,
    session_request: AtomicU32,
    align_running: AtomicBool,
    recognizer_loading: AtomicBool,
    spot_sampling_started: AtomicBool,
    spot_restarts: AtomicU32,
    references: Mutex<References>,
    pool: Mutex<PoolState>,
    pool_version: AtomicI64,
    fields: Mutex<Fields>,
    align_state: Mutex<AlignState>,
    released: AtomicBool,
    enabled: AtomicBool,
    high_sampling: AtomicBool,
    media_duration_ms: AtomicI64,
    playback_position_ms: AtomicI64,
    spot_bytes_used: AtomicI64,
}

impl SpotAudioSyncEngine {
    pub fn new(deps: SpotAudioSyncDependencies) -> Arc<Self> {
        Arc::new_cyclic(|me: &Weak<Self>| {
            let timeline = Arc::new(SpeechTimeline::new());
            let engine = me.clone();
            let asr = AsrSyncEngine::new(
                timeline.clone(),
                Box::new(move |lock| {
                    if let Some(engine) = engine.upgrade() {
                        engine.on_asr_lock(lock);
                    }
                }),
                deps.log.clone(),
            );
            Self {
                deps,
                me: me.clone(),
                serial: Arc::new(tokio::sync::Mutex::new(())),
                timeline,
                asr,
                session_request: AtomicU32::new(0),
                align_running: AtomicBool::new(false),
                recognizer_loading: AtomicBool::new(false),
                spot_sampling_started: AtomicBool::new(false),
                spot_restarts: AtomicU32::new(0),
                references: Mutex::default(),
                pool: Mutex::default(),
                pool_version: AtomicI64::new(0),
                fields: Mutex::default(),
                align_state: Mutex::new(AlignState { version: -1, pool_version: -1, ..Default::default() }),
                released: AtomicBool::new(false),
                enabled: AtomicBool::new(true),
                high_sampling: AtomicBool::new(false),
                media_duration_ms: AtomicI64::new(0),
                playback_position_ms: AtomicI64::new(0),
                spot_bytes_used: AtomicI64::new(0),
            }
        })
    }

    fn arc(&self) -> Option<Arc<Self>> {
        self.me.upgrade()
    }

    fn log(&self, message: &str) {
        (self.deps.log)(message);
    }

    fn status(&self, status: AudioSyncStatus) {
        (self.deps.on_status)(status);
    }

    fn released(&self) -> bool {
        self.released.load(Ordering::SeqCst)
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    pub fn set_enabled(&self, value: bool) {
        self.enabled.store(value, Ordering::SeqCst);
        if !value {
            self.fields.lock().model = None;
        }
    }

    pub fn set_sampling_mode(&self, mode: AudioSamplingMode) {
        self.high_sampling.store(mode == AudioSamplingMode::High, Ordering::SeqCst);
    }

    pub fn set_audio_language(&self, language: Option<String>) {
        self.fields.lock().audio_language = language;
        self.update_listening();
    }

    fn session(&self) -> Option<Arc<Session>> {
        self.fields.lock().session.clone()
    }

    fn is_current(&self, current: &Arc<Session>) -> bool {
        same_session(&self.fields.lock().session, current)
    }

    fn needs_model(&self) -> bool {
        let fields = self.fields.lock();
        fields.model.is_none() || fields.estimated
    }

    fn model_ready(&self) -> bool {
        self.deps.recognizers.as_ref().is_some_and(|r| r.is_model_ready())
    }

    pub fn set_source(&self, url: &str, headers: HashMap<String, String>) {
        let mut fields = self.fields.lock();
        if fields.source_url.as_deref() == Some(url) {
            return;
        }
        fields.source_url = Some(url.to_string());
        fields.source_headers = headers;
        fields.spot_unavailable_reason = None;
    }

    pub fn current_model(&self) -> Option<Arc<SubtitleSyncModel>> {
        let fields = self.fields.lock();
        fields.model.clone().filter(|_| self.enabled() && fields.session.is_some())
    }

    /// True when `current_model` is confirmed rather than an early provisional estimate.
    pub fn is_model_confirmed(&self) -> bool {
        let fields = self.fields.lock();
        self.enabled() && fields.session.is_some() && fields.model.is_some() && !fields.estimated
    }

    pub fn set_reference_subtitles(&self, list: Vec<AudioSyncReference>) {
        let any = !list.is_empty();
        self.fields.lock().candidates = list;
        if any {
            self.prepare_recognizer();
        }
        self.prefetch_references();
        if let Some(current) = self.session() {
            if self.needs_model() {
                self.start_pool(&current);
            }
        }
    }

    pub fn set_content(&self, content_type: Option<&str>, video_id: Option<&str>) {
        let parts = content_type
            .filter(|t| !t.trim().is_empty())
            .zip(video_id.filter(|v| !v.trim().is_empty()));
        let key = parts.map(|(t, v)| format!("{t}|{v}"));
        {
            let mut fields = self.fields.lock();
            if key == fields.content_key {
                return;
            }
            fields.content_key = key.clone();
            fields.fallback_candidates = Vec::new();
            fields.fallback_state = FallbackState::Idle;
        }
        self.references.lock().fallback_listeners.clear();
        if let (Some(key), Some((content_type, video_id))) = (key, parts) {
            if self.enabled() {
                self.load_fallback_candidates(key, content_type, video_id);
            }
        }
    }

    pub fn prepare_recognizer(&self) {
        if self.enabled() && !self.released() && !self.audio_is_foreign() && self.model_ready() {
            self.ensure_recognizer();
        }
    }

    pub fn start_session(&self, key: &str, dialogue: Vec<Cue>) {
        self.prepare_recognizer();
        let request = self.session_request.fetch_add(1, Ordering::SeqCst) + 1;
        self.fields.lock().session = None;
        self.stop_pool();
        let handed_over = {
            let mut fields = self.fields.lock();
            let handed_over = fields.handover.take().filter(|h| h.key == key);
            fields.model = None;
            fields.estimated = false;
            handed_over
        };
        let Some(engine) = self.arc() else { return };
        let key = key.to_string();
        let serial = self.serial.clone();
        self.deps.runtime.spawn(async move {
            let guard = serial.lock_owned().await;
            let _ = tokio::task::spawn_blocking(move || {
                let _guard = guard;
                engine.begin_session(request, key, dialogue, handed_over);
            })
            .await;
        });
    }

    fn begin_session(&self, request: u32, key: String, dialogue: Vec<Cue>, handed_over: Option<Handover>) {
        let track = SubtitleSpeechTrack::from_cues(&dialogue);
        if self.session_request.load(Ordering::SeqCst) != request || self.released() {
            return;
        }
        if track.size() < MIN_TRACK_CUES {
            self.log(&format!("subtitle {key} has only {} dialogue cues; audio sync skipped", track.size()));
            self.status(AudioSyncStatus::Failed);
            return;
        }
        let track = Arc::new(track);
        let started = Arc::new(Session {
            key: key.clone(),
            tracker: Mutex::new(AudioSyncTracker::new(track.clone())),
            track,
            dialogue: Arc::new(dialogue),
            maintained_by_recognition: AtomicBool::new(false),
        });
        self.fields.lock().session = Some(started.clone());
        self.log(&format!("sync session started for {key} with {} dialogue cues", started.track.size()));
        if !self.enabled() {
            return;
        }
        if let Some(handed_over) = handed_over {
            self.adopt_handover(&started, handed_over);
            return;
        }
        self.report_if_nothing_to_hear();
        self.start_recognition(&started);
        self.start_pool(&started);
    }

    pub fn stop_session(&self) {
        self.session_request.fetch_add(1, Ordering::SeqCst);
        self.stop_pool();
        self.asr.stop_session();
        let mut fields = self.fields.lock();
        fields.session = None;
        fields.model = None;
    }

    pub fn on_playback_position(&self, position_ms: i64, duration_ms: i64) {
        let position = position_ms.max(0);
        self.playback_position_ms.store(position, Ordering::SeqCst);
        if duration_ms > 0 {
            self.media_duration_ms.store(duration_ms, Ordering::SeqCst);
            if let Some(pool) = self.pool.lock().pool.as_ref() {
                pool.media_duration_ms.store(duration_ms, Ordering::SeqCst);
            }
        }
        self.asr.on_playhead(position);
        self.schedule_alignment();
        self.maybe_sample_spots();
        let now = now_ms();
        {
            let mut state = self.align_state.lock();
            if now - state.recognizer_refresh_at_ms < RECOGNIZER_REFRESH_MS {
                return;
            }
            state.recognizer_refresh_at_ms = now;
        }
        let missing = {
            let fields = self.fields.lock();
            fields.session.is_some() && fields.recognizer.is_none()
        };
        if missing
            && self.enabled()
            && !self.released()
            && self.model_downloaded()
            && !self.audio_is_foreign()
        {
            self.ensure_recognizer();
        }
    }

    /// Kotlin reads `SubtitleSyncStatus.speechModel.value.downloaded`, which the model publishes
    /// from the same readiness check the recognizers answer.
    fn model_downloaded(&self) -> bool {
        self.model_ready()
    }

    pub fn release(&self) {
        self.released.store(true, Ordering::SeqCst);
        self.fields.lock().session = None;
        self.stop_pool();
        self.fields.lock().model = None;
        self.asr.release();
        let had = self.fields.lock().recognizer.take().is_some();
        if had {
            if let Some(recognizers) = self.deps.recognizers.as_ref() {
                recognizers.release();
            }
        }
    }

    fn audio_is_foreign(&self) -> bool {
        let language = self.fields.lock().audio_language.as_ref().map(|l| l.trim().to_lowercase());
        match language {
            Some(l) if !l.is_empty() && !UNKNOWN_LANGUAGES.contains(&l.as_str()) => !is_english(Some(&l)),
            _ => false,
        }
    }

    fn update_listening(&self) {
        let foreign = self.audio_is_foreign();
        let on = {
            let fields = self.fields.lock();
            !fields.recognizer_unavailable && !fields.no_usable_reference && !foreign
        };
        self.asr.set_listening(on);
    }

    fn set_recognizer_unavailable(&self, failed: bool) {
        {
            let mut fields = self.fields.lock();
            fields.recognizer_failed |= failed;
            fields.recognizer_unavailable = true;
        }
        self.update_listening();
    }

    fn ensure_recognizer(&self) {
        let Some(source) = self.deps.recognizers.clone() else { return };
        {
            let fields = self.fields.lock();
            if fields.recognizer.is_some() || self.released() || fields.recognizer_failed {
                return;
            }
        }
        let Some(engine) = self.arc() else { return };
        if self.recognizer_loading.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return;
        }
        self.deps.runtime.spawn_blocking(move || {
            let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                engine.load_recognizer(source.as_ref())
            }));
            if loaded.is_err() {
                engine.log("speech recognizer unavailable");
                engine.set_recognizer_unavailable(true);
            }
            engine.recognizer_loading.store(false, Ordering::SeqCst);
        });
    }

    fn load_recognizer(&self, source: &dyn AudioSyncRecognizers) {
        if self.released() || !self.enabled() {
            return;
        }
        self.fields.lock().recognizer_unavailable = false;
        self.update_listening();
        if !source.is_model_ready() {
            self.log("speech model not downloaded; using speech detection only");
            self.set_recognizer_unavailable(false);
            return;
        }
        let Some(loaded) = source.acquire() else {
            self.log("speech recognizer unavailable");
            self.set_recognizer_unavailable(true);
            return;
        };
        if self.released() || !self.enabled() {
            source.release();
            return;
        }
        self.fields.lock().recognizer = Some(loaded.clone());
        self.asr.set_recognizer(Some(loaded));
        self.log("speech recognizer ready");
    }

    fn start_recognition(&self, current: &Arc<Session>) {
        self.fields.lock().no_usable_reference = false;
        self.update_listening();
        if !self.audio_is_foreign() {
            self.ensure_recognizer();
        }
        let language = {
            let fields = self.fields.lock();
            fields.candidates.iter().find(|c| c.url == current.key).map(|c| c.language.clone())
        };
        if is_english(language.as_deref()) || looks_english(&current.dialogue) {
            let reference = ReferenceSubtitle::new(current.key.clone(), current.dialogue.as_slice(), None);
            self.asr.start_session(current.track.clone(), vec![reference]);
            return;
        }
        self.asr.start_session(current.track.clone(), Vec::new());
        if self.english_candidates().is_empty() {
            if self.fields.lock().fallback_state == FallbackState::Loading {
                self.asr.expect_references(REFERENCE_WAIT_MS);
                let engine = self.me.clone();
                let current = current.clone();
                self.references.lock().fallback_listeners.push(Box::new(move || {
                    if let Some(engine) = engine.upgrade() {
                        if engine.is_current(&current) {
                            engine.bridge_references(&current);
                        }
                    }
                }));
                return;
            }
            self.log("no English reference subtitle available; recognition idle");
            self.fields.lock().no_usable_reference = true;
            self.update_listening();
            return;
        }
        self.bridge_references(current);
    }

    fn bridge_references(&self, current: &Arc<Session>) {
        let references: Vec<_> = self.english_candidates().into_iter().take(MAX_REFERENCES).collect();
        if references.is_empty() {
            self.asr.expect_references(0);
            self.fields.lock().no_usable_reference = true;
            self.update_listening();
            return;
        }
        let matched = Arc::new(AtomicU32::new(0));
        let finished = Arc::new(AtomicU32::new(0));
        let total = references.len() as u32;
        self.asr.expect_references(REFERENCE_WAIT_MS);
        for candidate in references {
            let engine = self.me.clone();
            let current = current.clone();
            let matched = matched.clone();
            let finished = finished.clone();
            let url = candidate.url.clone();
            self.fetch_reference(
                candidate,
                Some(Box::new(move |dialogue: Dialogue| {
                    let Some(engine) = engine.upgrade() else { return };
                    if !engine.is_current(&current) {
                        return;
                    }
                    let bridge =
                        subtitle_bridge::align(&current.track, &SubtitleSpeechTrack::from_cues(&dialogue));
                    engine.log(&format!("reference {url}: bridge={bridge:?}"));
                    if !dialogue.is_empty() {
                        let pool = engine.pool.lock().pool.clone();
                        if let Some(pool) = pool {
                            pool.add_reference(&url, &dialogue);
                            engine.pool_version.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    if let Some(bridge) = bridge {
                        matched.fetch_add(1, Ordering::SeqCst);
                        engine.asr.add_reference(ReferenceSubtitle::new(url.clone(), dialogue.as_slice(), Some(bridge)));
                        let was_unusable = std::mem::take(&mut engine.fields.lock().no_usable_reference);
                        if was_unusable {
                            engine.update_listening();
                        }
                    }
                    if finished.fetch_add(1, Ordering::SeqCst) + 1 == total && matched.load(Ordering::SeqCst) == 0 {
                        engine.asr.expect_references(0);
                        engine.fields.lock().no_usable_reference = true;
                        engine.update_listening();
                    }
                })),
            );
        }
    }

    /// The English candidates and fallbacks, one per address.
    fn english_candidates(&self) -> Vec<AudioSyncReference> {
        let fields = self.fields.lock();
        let mut seen = HashSet::new();
        fields
            .candidates
            .iter()
            .filter(|c| is_english(Some(&c.language)))
            .chain(fields.fallback_candidates.iter())
            .filter(|c| seen.insert(c.url.clone()))
            .cloned()
            .collect()
    }

    fn prefetch_references(&self) {
        if !self.model_ready() {
            return;
        }
        for candidate in self.english_candidates().into_iter().take(MAX_REFERENCES) {
            self.fetch_reference(candidate, None);
        }
    }

    fn fetch_reference(&self, candidate: AudioSyncReference, on_ready: Option<Listener>) {
        let (ready, listener) = {
            let mut references = self.references.lock();
            if let Some(parsed) = references.parsed.get(&candidate.url).cloned() {
                (Some(parsed), on_ready)
            } else if let Some(waiting) = references.pending.get_mut(&candidate.url) {
                waiting.extend(on_ready);
                (None, None)
            } else {
                let Some(engine) = self.arc() else { return };
                references.pending.insert(candidate.url.clone(), on_ready.into_iter().collect());
                self.deps.runtime.spawn(async move {
                    let dialogue = Arc::new(engine.download_dialogue(&candidate).await);
                    let listeners = {
                        let mut references = engine.references.lock();
                        references.parsed.insert(candidate.url.clone(), dialogue.clone());
                        references.pending.remove(&candidate.url).unwrap_or_default()
                    };
                    let _ = tokio::task::spawn_blocking(move || {
                        for listener in listeners {
                            let dialogue = dialogue.clone();
                            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener(dialogue)));
                        }
                    })
                    .await;
                });
                (None, None)
            }
        };
        if let (Some(ready), Some(listener)) = (ready, listener) {
            listener(ready);
        }
    }

    async fn download_dialogue(&self, candidate: &AudioSyncReference) -> Vec<Cue> {
        let mut attempt = 0u64;
        loop {
            let result = (self.deps.download_subtitle)(candidate.clone())
                .await
                .and_then(|body| dialogue_of(&body, &candidate.url));
            let error = match result {
                Ok(dialogue) => return dialogue,
                Err(error) => error,
            };
            let throttled = error.to_string().contains("429");
            attempt += u64::from(throttled);
            if !throttled || attempt > DOWNLOAD_RETRIES || self.released() {
                self.log(&format!("reference download failed for {}: {error}", candidate.url));
                return Vec::new();
            }
            tokio::time::sleep(Duration::from_millis(DOWNLOAD_RETRY_DELAY_MS * attempt)).await;
        }
    }

    fn load_fallback_candidates(&self, key: String, content_type: &str, video_id: &str) {
        self.fields.lock().fallback_state = FallbackState::Loading;
        let Some(engine) = self.arc() else { return };
        let canonical_type = if content_type.eq_ignore_ascii_case("tv") {
            "series".to_string()
        } else {
            content_type.to_lowercase()
        };
        let video_id = video_id.to_string();
        let url = format!("{}/subtitles/{canonical_type}/{video_id}.json", self.deps.fallback_base_url);
        self.deps.runtime.spawn(async move {
            let listing = AudioSyncReference { url, language: String::new(), headers: HashMap::new() };
            let found = (engine.deps.download_listing)(listing).await.and_then(|body| english_listing(&body));
            let found = found.unwrap_or_else(|error| {
                engine.log(&format!("English reference lookup failed for {video_id}: {error}"));
                Vec::new()
            });
            let _ = tokio::task::spawn_blocking(move || {
                {
                    let mut fields = engine.fields.lock();
                    if fields.content_key.as_deref() != Some(key.as_str()) {
                        return;
                    }
                    engine.log(&format!("English reference lookup for {video_id} found {}", found.len()));
                    fields.fallback_candidates = found;
                    fields.fallback_state = FallbackState::Done;
                }
                engine.prefetch_references();
                if let Some(current) = engine.session() {
                    if engine.needs_model() {
                        engine.start_pool(&current);
                    }
                }
                let listeners = std::mem::take(&mut engine.references.lock().fallback_listeners);
                for listener in listeners {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(listener));
                }
            })
            .await;
        });
    }

    fn start_pool(&self, current: &Arc<Session>) {
        if !self.enabled() || self.released() || !self.is_current(current) {
            return;
        }
        if self.pool.lock().switched_away.contains(&current.key) {
            return;
        }
        let (language, alternatives) = {
            let fields = self.fields.lock();
            let language = subtitle_candidate_pool::language_key(
                fields.candidates.iter().find(|c| c.url == current.key).map(|c| c.language.as_str()),
            );
            let Some(language) = language else { return };
            let mut seen = HashSet::new();
            let alternatives: Vec<AudioSyncReference> = fields
                .candidates
                .iter()
                .filter(|c| {
                    c.url != current.key
                        && subtitle_candidate_pool::language_key(Some(&c.language)).as_ref() == Some(&language)
                })
                .filter(|c| seen.insert(c.url.clone()))
                .take(MAX_ALTERNATIVES)
                .cloned()
                .collect();
            (language, alternatives)
        };
        if alternatives.is_empty() {
            return;
        }
        let active = {
            let mut state = self.pool.lock();
            if !same_session(&state.session, current) {
                state.candidates_requested.clear();
                state.references_requested.clear();
                state.session = Some(current.clone());
                let pool = SubtitleCandidatePool::new(current.track.clone(), self.deps.log.clone());
                pool.media_duration_ms.store(self.media_duration_ms.load(Ordering::SeqCst), Ordering::SeqCst);
                state.pool = Some(Arc::new(pool));
                self.log(&format!("testing {} other {language} subtitles against the audio", alternatives.len()));
            }
            state.pool.clone()
        };
        let Some(active) = active else { return };
        for alternative in alternatives {
            if !self.pool.lock().candidates_requested.insert(alternative.url.clone()) {
                continue;
            }
            let engine = self.me.clone();
            let active = active.clone();
            let url = alternative.url.clone();
            self.fetch_reference(
                alternative,
                Some(Box::new(move |dialogue: Dialogue| {
                    let Some(engine) = engine.upgrade() else { return };
                    if engine.is_active_pool(&active) && active.add_candidate(&url, &dialogue) {
                        engine.pool_version.fetch_add(1, Ordering::SeqCst);
                    }
                })),
            );
        }
        if !self.model_ready() {
            return;
        }
        for reference in self.english_candidates().into_iter().take(MAX_REFERENCES) {
            if reference.url == current.key || !self.pool.lock().references_requested.insert(reference.url.clone()) {
                continue;
            }
            let engine = self.me.clone();
            let active = active.clone();
            let url = reference.url.clone();
            self.fetch_reference(
                reference,
                Some(Box::new(move |dialogue: Dialogue| {
                    let Some(engine) = engine.upgrade() else { return };
                    if engine.is_active_pool(&active) && !dialogue.is_empty() {
                        active.add_reference(&url, &dialogue);
                        engine.pool_version.fetch_add(1, Ordering::SeqCst);
                    }
                })),
            );
        }
    }

    fn is_active_pool(&self, pool: &Arc<SubtitleCandidatePool>) -> bool {
        self.pool.lock().pool.as_ref().is_some_and(|p| Arc::ptr_eq(p, pool))
    }

    fn stop_pool(&self) {
        let mut state = self.pool.lock();
        state.pool = None;
        state.session = None;
        state.candidates_requested.clear();
        state.references_requested.clear();
    }

    fn update_pool(&self, current: &Arc<Session>) {
        let Some(alternatives) = self.pool.lock().pool.clone() else { return };
        {
            let fields = self.fields.lock();
            if !same_session(&fields.session, current) || (fields.model.is_some() && !fields.estimated) {
                return;
            }
        }
        let words = self.asr.heard_words();
        let Some(winner) = alternatives.update(&self.timeline, Some(&words), now_ms()) else { return };
        if !self.is_current(current) || !self.enabled() || self.released() {
            return;
        }
        if winner.chosen {
            self.stop_pool();
            current.tracker.lock().adopt(winner.model.clone());
            {
                let mut fields = self.fields.lock();
                fields.model = Some(Arc::new(winner.model.clone()));
                fields.estimated = false;
            }
            self.log(&format!("LOCK of the chosen subtitle through the recognised reference: {}", winner.model));
            self.status(AudioSyncStatus::Synced {
                offset_ms: offset_ms(&winner.model, self.playback_position_ms.load(Ordering::SeqCst)),
                rate_corrected: rate_corrected(&winner.model),
            });
            return;
        }
        self.log(&format!(
            "SWITCHING subtitle {} -> {} via {}: {}",
            current.key, winner.key, winner.method, winner.model
        ));
        self.pool.lock().switched_away.insert(current.key.clone());
        self.stop_pool();
        self.fields.lock().handover =
            Some(Handover { key: winner.key.clone(), model: Arc::new(winner.model.clone()) });
        (self.deps.request_switch)(&winner.key);
    }

    fn adopt_handover(&self, current: &Arc<Session>, handed_over: Handover) {
        let model = handed_over.model;
        current.tracker.lock().adopt((*model).clone());
        {
            let mut fields = self.fields.lock();
            fields.model = Some(model.clone());
            fields.estimated = false;
        }
        self.log(&format!("adopted mapping of switched-to subtitle {model}"));
        self.status(AudioSyncStatus::Synced {
            offset_ms: offset_ms(&model, self.playback_position_ms.load(Ordering::SeqCst)),
            rate_corrected: rate_corrected(&model),
        });
    }

    fn schedule_alignment(&self) {
        let Some(current) = self.session() else { return };
        if !self.enabled() || self.released() {
            return;
        }
        // The tracker is busy only while an alignment runs, and then nothing new may start.
        if self.align_running.load(Ordering::SeqCst) {
            return;
        }
        let now = now_ms();
        let version = self.timeline.version();
        let word_count = self.asr.heard_word_count();
        let pool_version = self.pool_version.load(Ordering::SeqCst);
        let pool = self.pool.lock().pool.clone();
        let has_pool_work = pool.is_some_and(|p| p.has_pending_work(version, word_count));
        let interval =
            if current.tracker.lock().model.is_none() { SEARCH_INTERVAL_MS } else { ALIGN_INTERVAL_MS };
        let timeline_due;
        {
            let mut state = self.align_state.lock();
            timeline_due = !same_session(&state.session, &current)
                || (version != state.version && now - state.at_ms >= interval);
            let pool_due = has_pool_work
                && ((pool_version != state.pool_version && now - state.at_ms >= SEARCH_INTERVAL_MS)
                    || now - state.at_ms >= ALIGN_INTERVAL_MS);
            if !timeline_due && !pool_due {
                return;
            }
            if self.align_running.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                return;
            }
            state.session = Some(current.clone());
            if timeline_due {
                state.version = version;
            }
            state.pool_version = pool_version;
            state.at_ms = now;
        }
        let position = self.playback_position_ms.load(Ordering::SeqCst);
        let Some(engine) = self.arc() else { return };
        let serial = self.serial.clone();
        self.deps.runtime.spawn(async move {
            let guard = serial.lock_owned().await;
            let worker = engine.clone();
            let result = tokio::task::spawn_blocking(move || {
                let _guard = guard;
                worker.align(&current, position, timeline_due);
            })
            .await;
            if let Err(error) = result {
                engine.log(&format!("alignment failed: {error}"));
            }
            engine.align_running.store(false, Ordering::SeqCst);
        });
    }

    fn align(&self, current: &Arc<Session>, position_ms: i64, run_tracker: bool) {
        if run_tracker && !current.maintained_by_recognition.load(Ordering::SeqCst) {
            let outcome = current.tracker.lock().update(&self.timeline, position_ms);
            if !self.is_current(current) {
                return;
            }
            let set = |model: &SubtitleSyncModel, estimated: Option<bool>| {
                let mut fields = self.fields.lock();
                fields.model = Some(Arc::new(model.clone()));
                if let Some(estimated) = estimated {
                    fields.estimated = estimated;
                }
            };
            match outcome {
                Outcome::Provisional(model, _) => {
                    set(&model, Some(true));
                    self.log(&format!("provisional {model}"));
                }
                Outcome::Retracted(_) => {
                    {
                        let mut fields = self.fields.lock();
                        fields.model = None;
                        fields.estimated = false;
                    }
                    self.log("early estimate withdrawn");
                    self.status(AudioSyncStatus::Withdrawn);
                }
                Outcome::Locked(model, estimate) => {
                    self.stop_pool();
                    set(&model, Some(false));
                    self.log(&format!("LOCKED {model}"));
                    self.status(AudioSyncStatus::Synced {
                        offset_ms: offset_ms(&model, position_ms),
                        rate_corrected: estimate.scale != 1.0,
                    });
                }
                Outcome::Refined(model, _) => {
                    set(&model, None);
                    self.log(&format!("refined {model}"));
                }
                Outcome::Jumped(model, _) => {
                    set(&model, None);
                    self.log(&format!("jump detected {model}"));
                    self.status(AudioSyncStatus::Adjusted { offset_ms: offset_ms(&model, position_ms) });
                }
                _ => {}
            }
        }
        if !self.is_current(current) {
            return;
        }
        if self.needs_model() {
            self.update_pool(current);
        }
    }

    fn on_asr_lock(&self, result: AsrLock) {
        let Some(current) = self.session() else { return };
        if !self.enabled() || self.released() {
            return;
        }
        let previous = {
            let fields = self.fields.lock();
            if !result.is_final && fields.model.is_some() && !fields.estimated {
                return;
            }
            fields.model.clone()
        };
        let adopted = Arc::new(SubtitleSyncModel::new(result.segments.clone()));
        let was_final = current.maintained_by_recognition.load(Ordering::SeqCst);
        current.tracker.lock().adopt((*adopted).clone());
        if result.is_final {
            self.stop_pool();
            current.maintained_by_recognition.store(true, Ordering::SeqCst);
        }
        {
            let mut fields = self.fields.lock();
            fields.model = Some(adopted.clone());
            fields.estimated = !result.is_final;
        }
        let position = self.playback_position_ms.load(Ordering::SeqCst);
        let offset = offset_ms(&adopted, position);
        self.log(&format!(
            "RECOGNITION LOCK {adopted} via {} final={}",
            result.reference_key, result.is_final
        ));
        let moved = previous.map_or(true, |p| (offset_ms(&p, position) - offset).abs() >= NOTIFY_CHANGE_MS);
        if result.is_final && was_final {
            if moved {
                self.status(AudioSyncStatus::Adjusted { offset_ms: offset });
            }
        } else if result.is_final {
            self.status(AudioSyncStatus::Synced { offset_ms: offset, rate_corrected: result.scale != 1.0 });
        } else if moved {
            self.status(AudioSyncStatus::Estimated { offset_ms: offset });
        }
    }

    fn maybe_sample_spots(&self) {
        if self.spot_sampling_started.load(Ordering::SeqCst) {
            return;
        }
        let (url, current, settled, reason, headers) = {
            let fields = self.fields.lock();
            let Some(url) = fields.source_url.clone() else { return };
            let Some(current) = fields.session.clone() else { return };
            (
                url,
                current,
                fields.model.is_some() && !fields.estimated,
                fields.spot_unavailable_reason.clone(),
                fields.source_headers.clone(),
            )
        };
        if !self.enabled() || self.released() || settled {
            return;
        }
        let duration = self.media_duration_ms.load(Ordering::SeqCst);
        if duration <= 0 {
            return;
        }
        let Some(engine) = self.arc() else { return };
        if self.spot_sampling_started.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return;
        }
        if let Some(reason) = reason {
            self.log(&format!("audio sampling skipped: {reason}"));
            return;
        }
        if duration < MIN_SYNC_MS {
            self.give_up("the video is too short");
            return;
        }
        self.deps.runtime.spawn(async move {
            let (worker, session) = (engine.clone(), current.clone());
            let complete =
                tokio::task::spawn_blocking(move || worker.sample_spots(&url, headers, &session)).await;
            if !matches!(complete, Ok(true)) {
                return;
            }
            // Nothing more will be heard: say so once what was heard has been worked through.
            tokio::time::sleep(Duration::from_millis(SETTLE_MS)).await;
            let unheard = {
                let fields = engine.fields.lock();
                same_session(&fields.session, &current) && fields.model.is_none()
            };
            if unheard && engine.enabled() && !engine.released() {
                engine.status(AudioSyncStatus::Failed);
            }
        });
    }

    /// Sampling cannot work for this video, so its audio will never be heard.
    fn give_up(&self, reason: &str) {
        self.fields.lock().spot_unavailable_reason = Some(reason.to_string());
        self.log(&format!("audio sampling not possible: {reason}"));
        self.report_if_nothing_to_hear();
    }

    fn report_if_nothing_to_hear(&self) {
        {
            let fields = self.fields.lock();
            if fields.spot_unavailable_reason.is_none() || fields.session.is_none() || fields.model.is_some() {
                return;
            }
        }
        if self.enabled() && !self.released() && self.timeline.known_frame_count() == 0 {
            self.status(AudioSyncStatus::Unavailable);
        }
    }

    fn sampling_stopped(&self, url: &str) -> bool {
        let fields = self.fields.lock();
        self.released()
            || !self.enabled()
            || fields.source_url.as_deref() != Some(url)
            || fields.session.is_none()
            || (fields.model.is_some() && !fields.estimated)
    }

    /// True when every planned spot was read for `current`. Blocking.
    fn sample_spots(&self, url: &str, headers: HashMap<String, String>, current: &Arc<Session>) -> bool {
        let Ok(weights) = silero_vad::load_bundled_weights() else {
            self.give_up("speech detector weights unavailable");
            return false;
        };
        let high = self.high_sampling.load(Ordering::SeqCst) && self.deps.reader.is_unmetered();
        let spot_count = if high { SPOT_COUNT } else { LOW_SPOT_COUNT };
        let used = self.spot_bytes_used.load(Ordering::SeqCst);
        let target_bytes = (if high { TARGET_SPOT_BYTES } else { LOW_SPOT_BYTES }) - used;
        let max_bytes = (if high { MAX_SPOT_BYTES } else { LOW_SPOT_BYTES }) - used;
        if target_bytes < MIN_RESUMED_SPOT_BYTES {
            self.log("audio sampling budget for this stream is spent");
            return false;
        }
        let engine = self.me.clone();
        let segmenter = Arc::new(SpeechSegmenter::new(move |start_frame, samples| {
            if let Some(engine) = engine.upgrade() {
                engine.asr.offer_segment(start_frame, samples, true);
            }
        }));
        let mut analyzer = SpeechAnalyzer::new(SileroVad::new(weights), self.timeline.clone());
        analyzer.chunk_listener = Some(segmenter.clone() as Arc<dyn ChunkListener>);
        let sink = Sink {
            engine: self,
            url,
            analyzer: Mutex::new(analyzer),
            segmenter: segmenter.clone(),
            interrupted: AtomicBool::new(false),
        };

        let english = self.english_candidates();
        let reference_tracks: Vec<SubtitleSpeechTrack> = {
            let references = self.references.lock();
            english
                .iter()
                .filter_map(|c| references.parsed.get(&c.url).filter(|cues| !cues.is_empty()).cloned())
                .collect::<Vec<_>>()
        }
        .iter()
        .map(|cues| SubtitleSpeechTrack::from_cues(cues))
        .collect();
        let tracks: Vec<&SubtitleSpeechTrack> =
            std::iter::once(current.track.as_ref()).chain(reference_tracks.iter()).collect();
        let position = self.playback_position_ms.load(Ordering::SeqCst);
        let covered_ms = self
            .timeline
            .segments(
                speech_timeline::frame_for_time_us(position * 1_000),
                i32::MAX,
                DEFAULT_JOIN_GAP_FRAMES,
                i32::MAX,
            )
            .first()
            .map_or(0, |s| (s.to_frame() as f64 * FRAME_DURATION_MS) as i64);
        let duration_ms = self.media_duration_ms.load(Ordering::SeqCst);
        let spot_length_ms = dialogue_spot_planner::spot_length_ms(duration_ms, SPOT_MS);
        // A short video has no room to skip past audio that was never heard.
        let skip_ahead = position < RESUME_THRESHOLD_MS && (covered_ms > 0 || duration_ms >= 2 * RESUME_THRESHOLD_MS);
        let not_before_ms = if skip_ahead { covered_ms + spot_length_ms } else { 0 };
        let spots: Vec<i64> =
            dialogue_spot_planner::plan(&tracks, duration_ms, spot_count, spot_length_ms, not_before_ms)
                .into_iter()
                .filter(|spot_ms| {
                    let from = speech_timeline::frame_for_time_us(spot_ms * 1_000);
                    let to = speech_timeline::frame_for_time_us((spot_ms + spot_length_ms) * 1_000);
                    self.timeline.known_frames_in(from, to) * 2 < to - from
                })
                .collect();
        let planned = spots.len();
        if spots.is_empty() {
            self.give_up("no suitable dialogue spots");
            return false;
        }
        self.log(&format!(
            "sampling audio at {:?}s",
            spots.iter().map(|s| s / 1_000).collect::<Vec<_>>()
        ));
        let request = AudioSyncSpotRequest {
            url: url.to_string(),
            headers,
            spots_ms: spots,
            spot_ms: spot_length_ms,
            target_bytes,
            max_bytes,
            min_spot_ms: MIN_SPOT_AUDIO_MS,
            audio_language: self.fields.lock().audio_language.clone(),
        };
        let mut sampled = 0;
        let failure;
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let result = self.deps.reader.read(&request, &sink);
            self.spot_bytes_used.fetch_add(result.bytes, Ordering::SeqCst);
            self.log(&format!(
                "sampled {} spots, {} MB, failure={:?}",
                result.sampled,
                result.bytes / 1_000_000,
                result.failure
            ));
            segmenter.flush();
            result
        }));
        match read {
            Ok(result) => {
                sampled = result.sampled;
                failure = result.failure;
            }
            Err(_) => {
                self.log("audio sampling failed");
                failure = None;
            }
        }
        let interrupted = sink.interrupted.load(Ordering::SeqCst);
        let stopped = self.sampling_stopped(url);
        if !stopped && !interrupted && sampled == 0 {
            self.give_up(failure.as_deref().unwrap_or("no audio could be read"));
            return false;
        }
        let cut_short = {
            let fields = self.fields.lock();
            sampled < planned
                && (!same_session(&fields.session, current) || interrupted)
                && fields.source_url.as_deref() == Some(url)
                && !self.released()
                && self.enabled()
                && (fields.model.is_none() || fields.estimated)
        };
        if cut_short && self.spot_restarts.fetch_add(1, Ordering::SeqCst) + 1 <= MAX_SPOT_RESTARTS {
            self.log(&format!(
                "audio sampling cut short by a subtitle change ({sampled} of {planned} spots); resuming for the next subtitle"
            ));
            self.spot_sampling_started.store(false, Ordering::SeqCst);
        }
        !stopped && sampled >= planned && self.is_current(current)
    }
}

struct Sink<'a> {
    engine: &'a SpotAudioSyncEngine,
    url: &'a str,
    analyzer: Mutex<SpeechAnalyzer>,
    segmenter: Arc<SpeechSegmenter>,
    /// The reader was told to stop, if only for the moment a subtitle change takes.
    interrupted: AtomicBool,
}

impl AudioSyncSpotSink for Sink<'_> {
    fn is_cancelled(&self) -> bool {
        let cancelled = self.engine.sampling_stopped(self.url);
        if cancelled {
            self.interrupted.store(true, Ordering::SeqCst);
        }
        cancelled
    }

    fn on_pcm(&self, samples: &[f32], sample_rate: i32, time_us: i64) {
        self.analyzer.lock().accept(samples, sample_rate, time_us);
    }

    fn on_spot_end(&self) {
        self.segmenter.flush();
    }
}
