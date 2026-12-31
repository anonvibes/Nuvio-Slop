//! Port of SpotAudioSyncEngineTest.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::FutureExt;
use parking_lot::Mutex;

use super::asr::SpeechToText;
use super::spot_audio_sync_engine::{
    AudioSyncRecognizers, AudioSyncReference, AudioSyncSpotReader, AudioSyncSpotRequest, AudioSyncSpotResult,
    AudioSyncSpotSink, SpotAudioSyncDependencies, SpotAudioSyncEngine,
};
use super::subtitle_speech_track::Cue;
use super::test_random::KotlinRandom;
use super::{AudioSamplingMode, AudioSyncStatus};

#[derive(Default)]
struct RecordingReader {
    unmetered: bool,
    requests: Mutex<Vec<AudioSyncSpotRequest>>,
}

impl AudioSyncSpotReader for RecordingReader {
    fn is_unmetered(&self) -> bool {
        self.unmetered
    }

    fn read(&self, request: &AudioSyncSpotRequest, sink: &dyn AudioSyncSpotSink) -> AudioSyncSpotResult {
        self.requests.lock().push(request.clone());
        let silence = [0.0f32; 1_600];
        for spot in &request.spots_ms {
            if sink.is_cancelled() {
                break;
            }
            sink.on_pcm(&silence, 16_000, spot * 1_000);
            sink.on_spot_end();
        }
        AudioSyncSpotResult { sampled: request.spots_ms.len(), bytes: 1_000, failure: None }
    }
}

struct LiveStreamReader;

impl AudioSyncSpotReader for LiveStreamReader {
    fn is_unmetered(&self) -> bool {
        true
    }

    fn read(&self, _request: &AudioSyncSpotRequest, _sink: &dyn AudioSyncSpotSink) -> AudioSyncSpotResult {
        AudioSyncSpotResult { sampled: 0, bytes: 0, failure: Some("live streams cannot be sampled".into()) }
    }
}

/// A synthetic voice wherever `spoken` has a line.
struct SpeechGeneratingReader {
    spoken: Vec<Cue>,
    voice: Vec<f32>,
}

impl SpeechGeneratingReader {
    fn new(spoken: Vec<Cue>) -> Self {
        let mut state = 12_345i64;
        let two_pi = 2.0 * std::f64::consts::PI;
        let voice = (0..16_000)
            .map(|n| {
                state = (state * 1_103_515_245 + 12_345) % (1i64 << 31);
                let noise = state as f64 / (1i64 << 31) as f64 - 0.5;
                let envelope = 0.5 + 0.5 * (two_pi * 3.0 * n as f64 / 16_000.0).sin();
                let t = two_pi * n as f64 / 16_000.0;
                let tone = (180.0 * t).sin() + 0.5 * (360.0 * t).sin() + 0.25 * (540.0 * t).sin();
                (0.25 * envelope * tone + 0.02 * noise) as f32
            })
            .collect();
        Self { spoken, voice }
    }
}

impl AudioSyncSpotReader for SpeechGeneratingReader {
    fn is_unmetered(&self) -> bool {
        true
    }

    fn read(&self, request: &AudioSyncSpotRequest, sink: &dyn AudioSyncSpotSink) -> AudioSyncSpotResult {
        let mut chunk = vec![0.0f32; 1_600];
        let mut sampled = 0;
        for &spot in &request.spots_ms {
            if sink.is_cancelled() {
                break;
            }
            let end = spot + request.spot_ms;
            let overlapping: Vec<&Cue> = self.spoken.iter().filter(|c| c.1 > spot && c.0 < end).collect();
            let mut offset = 0;
            while offset < request.spot_ms && !sink.is_cancelled() {
                let start = spot + offset;
                chunk.fill(0.0);
                for cue in &overlapping {
                    let from = cue.0.max(start);
                    let to = cue.1.min(start + 100);
                    if to > from {
                        let a = ((from - start) * 16).clamp(0, 1_600) as usize;
                        let b = ((to - start) * 16).clamp(a as i64, 1_600) as usize;
                        for i in a..b {
                            chunk[i] = self.voice[((start * 16 + i as i64) % self.voice.len() as i64) as usize];
                        }
                    }
                }
                sink.on_pcm(&chunk, 16_000, start * 1_000);
                offset += 100;
            }
            sink.on_spot_end();
            sampled += 1;
        }
        AudioSyncSpotResult { sampled, bytes: 4_000_000, failure: None }
    }
}

struct NoRecognizers;

impl AudioSyncRecognizers for NoRecognizers {
    fn is_model_ready(&self) -> bool {
        false
    }

    fn acquire(&self) -> Option<Arc<dyn SpeechToText>> {
        None
    }

    fn release(&self) {}
}

#[derive(Clone, Default)]
struct Events {
    logs: Arc<Mutex<Vec<String>>>,
    statuses: Arc<Mutex<Vec<AudioSyncStatus>>>,
    switched: Arc<Mutex<Option<String>>>,
}

impl Events {
    fn saw(&self, wanted: impl Fn(&AudioSyncStatus) -> bool) -> bool {
        self.statuses.lock().iter().any(wanted)
    }

    fn logs(&self) -> String {
        self.logs.lock().join("\n")
    }
}

fn engine(
    reader: Arc<dyn AudioSyncSpotReader>,
    events: &Events,
    bodies: HashMap<String, String>,
) -> Arc<SpotAudioSyncEngine> {
    let bodies = Arc::new(bodies);
    let (logs, statuses, switched) = (events.logs.clone(), events.statuses.clone(), events.switched.clone());
    SpotAudioSyncEngine::new(SpotAudioSyncDependencies {
        reader,
        recognizers: Some(Arc::new(NoRecognizers)),
        log: Arc::new(move |message: &str| logs.lock().push(message.to_string())),
        on_status: Arc::new(move |status| statuses.lock().push(status)),
        request_switch: Arc::new(move |url: &str| *switched.lock() = Some(url.to_string())),
        download_subtitle: Arc::new(move |reference: AudioSyncReference| {
            let body = bodies.get(&reference.url).cloned();
            async move { body.ok_or_else(|| anyhow::anyhow!("no such subtitle")) }.boxed()
        }),
        download_listing: Arc::new(|_| async { Err::<String, anyhow::Error>(anyhow::anyhow!("no listing")) }.boxed()),
        fallback_base_url: String::new(),
        runtime: tokio::runtime::Handle::current(),
    })
}

fn dialogue() -> Vec<Cue> {
    (0..300i64)
        .map(|i| {
            let start = 60_000 + i * 7_000;
            (start, start + 2_500, format!("Line number {i} of the dialogue"))
        })
        .collect()
}

const FILM: &str = "https://example.com/film.mkv";
const SUBTITLE: &str = "https://example.com/subtitle.srt";

/// Reports the playhead until `until` or the time is up.
async fn drive(engine: &SpotAudioSyncEngine, limit: Duration, duration_ms: i64, until: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if until() {
            return true;
        }
        engine.on_playback_position(5_000, duration_ms);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    until()
}

const TEN_SECONDS: Duration = Duration::from_secs(10);
const LONG_FILM_MS: i64 = 45 * 60_000;

async fn first_request(unmetered: bool, mode: AudioSamplingMode) -> AudioSyncSpotRequest {
    let reader = Arc::new(RecordingReader { unmetered, ..Default::default() });
    let events = Events::default();
    let engine = engine(reader.clone(), &events, HashMap::new());
    engine.set_sampling_mode(mode);
    engine.set_source(FILM, HashMap::from([("Referer".to_string(), "https://example.com".to_string())]));
    engine.start_session(SUBTITLE, dialogue());
    assert!(
        drive(&engine, TEN_SECONDS, LONG_FILM_MS, || !reader.requests.lock().is_empty()).await,
        "{}",
        events.logs()
    );
    engine.release();
    let requests = reader.requests.lock().clone();
    assert_eq!(1, requests.len());
    requests[0].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn samples_planned_dialogue_spots_once_a_session_starts() {
    let request = first_request(false, AudioSamplingMode::Low).await;
    assert_eq!(FILM, request.url);
    assert_eq!(Some("https://example.com"), request.headers.get("Referer").map(String::as_str));
    assert_eq!(30_000, request.spot_ms);
    assert_eq!(75 * 1_000_000, request.target_bytes);
    assert!(!request.spots_ms.is_empty() && request.spots_ms.len() <= 3);
    assert!(request.spots_ms.iter().all(|s| (0..LONG_FILM_MS).contains(s)));
}

#[tokio::test(flavor = "multi_thread")]
async fn high_sampling_on_unmetered_networks_uses_the_larger_budget() {
    let request = first_request(true, AudioSamplingMode::High).await;
    assert_eq!(150 * 1_000_000, request.target_bytes);
}

#[tokio::test(flavor = "multi_thread")]
async fn short_subtitles_do_not_start_a_session() {
    let reader = Arc::new(RecordingReader::default());
    let events = Events::default();
    let engine = engine(reader.clone(), &events, HashMap::new());
    engine.set_source(FILM, HashMap::new());
    engine.start_session(SUBTITLE, dialogue().into_iter().take(5).collect());
    let failed = || events.saw(|s| *s == AudioSyncStatus::Failed);
    assert!(drive(&engine, TEN_SECONDS, LONG_FILM_MS, failed).await);
    assert!(reader.requests.lock().is_empty());
    assert!(engine.current_model().is_none());
    engine.release();
}

#[tokio::test(flavor = "multi_thread")]
async fn too_short_videos_say_at_once_that_the_audio_cannot_be_used() {
    let reader = Arc::new(RecordingReader::default());
    let events = Events::default();
    let engine = engine(reader.clone(), &events, HashMap::new());
    engine.set_source("https://example.com/clip.mp4", HashMap::new());
    engine.start_session(SUBTITLE, dialogue());
    let unavailable = || events.saw(|s| *s == AudioSyncStatus::Unavailable);
    assert!(drive(&engine, TEN_SECONDS, 45_000, unavailable).await);
    assert!(reader.requests.lock().is_empty());
    engine.release();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_the_reader_cannot_read_is_reported() {
    let events = Events::default();
    let engine = engine(Arc::new(LiveStreamReader), &events, HashMap::new());
    engine.set_source("https://example.com/live/master.m3u8", HashMap::new());
    engine.start_session(SUBTITLE, dialogue());
    let unavailable = || events.saw(|s| *s == AudioSyncStatus::Unavailable);
    assert!(drive(&engine, TEN_SECONDS, LONG_FILM_MS, unavailable).await);
    engine.release();
}

#[tokio::test(flavor = "multi_thread")]
async fn short_playlist_videos_are_sampled() {
    let reader = Arc::new(RecordingReader::default());
    let events = Events::default();
    let engine = engine(reader.clone(), &events, HashMap::new());
    engine.set_source("https://example.com/episode/master.m3u8", HashMap::new());
    engine.start_session(SUBTITLE, dialogue());
    let asked = || !reader.requests.lock().is_empty();
    assert!(drive(&engine, TEN_SECONDS, 8 * 60_000, asked).await);
    engine.release();
    let requests = reader.requests.lock().clone();
    assert_eq!(1, requests.len());
    assert_eq!(30_000, requests[0].spot_ms);
    let mut spots = requests[0].spots_ms.clone();
    spots.sort();
    assert_eq!(3, spots.len());
    assert!(spots[0] >= 0 && spots[2] + 30_000 <= 8 * 60_000, "spots {spots:?}");
    assert!(spots.windows(2).all(|w| w[1] - w[0] >= 30_000), "spots {spots:?}");
}

fn synthetic_cues(seed: i32, duration_ms: i64) -> Vec<Cue> {
    let mut random = KotlinRandom::new(seed);
    let mut cues: Vec<Cue> = Vec::new();
    let mut t = 5_000 + random.long(20_000);
    while t < duration_ms - 60_000 {
        let length = 800 + random.long(3_700);
        cues.push((t, t + length, format!("Line {} of dialogue", cues.len())));
        let bound = if random.index(5) == 0 { 9_000 } else { 2_500 };
        t += length + 200 + random.long(bound);
    }
    cues
}

fn srt(cues: &[Cue]) -> String {
    let time = |ms: i64| {
        let ms = ms.max(0);
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1_000 % 60, ms % 1_000)
    };
    cues.iter()
        .enumerate()
        .map(|(i, c)| format!("{}\n{} --> {}\n{}\n\n", i + 1, time(c.0), time(c.1), c.2))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn switches_to_the_matching_same_language_candidate_and_adopts_it() {
    let spoken = synthetic_cues(202, LONG_FILM_MS);
    let chosen = synthetic_cues(101, LONG_FILM_MS);
    let decoy = synthetic_cues(303, LONG_FILM_MS);
    let winner: Vec<Cue> = spoken.iter().map(|(a, b, t)| (a - 2_500, b - 2_500, t.clone())).collect();
    let chosen_url = "https://example.com/chosen.srt";
    let decoy_url = "https://example.com/decoy.srt";
    let winner_url = "https://example.com/winner.srt";
    let bodies =
        HashMap::from([(decoy_url.to_string(), srt(&decoy)), (winner_url.to_string(), srt(&winner))]);

    let events = Events::default();
    let engine = engine(Arc::new(SpeechGeneratingReader::new(spoken)), &events, bodies);
    engine.set_sampling_mode(AudioSamplingMode::High);
    engine.set_source(FILM, HashMap::new());
    let reference = |url: &str, language: &str| AudioSyncReference {
        url: url.into(),
        language: language.into(),
        headers: HashMap::new(),
    };
    engine.set_reference_subtitles(vec![
        reference(chosen_url, "ro"),
        reference(decoy_url, "Romanian"),
        reference(winner_url, "rum"),
    ]);
    engine.start_session(chosen_url, chosen);
    let switched = || events.switched.lock().is_some();
    // Generous limit: the matching is heavy arithmetic and test builds are not optimised.
    assert!(drive(&engine, Duration::from_secs(600), LONG_FILM_MS, switched).await, "{}", events.logs());
    assert_eq!(Some(winner_url), events.switched.lock().as_deref(), "{}", events.logs());

    engine.start_session(winner_url, winner);
    let synced = AtomicBool::new(false);
    let adopted = || {
        if events.saw(|s| matches!(s, AudioSyncStatus::Synced { .. })) {
            synced.store(true, Ordering::SeqCst);
        }
        synced.load(Ordering::SeqCst) && engine.is_model_confirmed()
    };
    assert!(drive(&engine, Duration::from_secs(600), LONG_FILM_MS, adopted).await, "{}", events.logs());
    let model = engine.current_model().expect("a model");
    let delay = model.delay_us_at(600_000_000) as f64 / 1_000.0;
    assert!((delay - 2_500.0).abs() < 250.0, "delay {delay}\n{}", events.logs());
    engine.release();
}
