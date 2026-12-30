//! Port of SiloPlayback.kt: the playback wire types and the bodies the player sends Silo.

use std::sync::atomic::{AtomicI64, Ordering};

use serde::{Deserialize, Deserializer};
use serde_json::{json, Map, Value};

const PROTOCOL_VERSION: i32 = 3;
const MAX_ATTEMPTED_KEYS: usize = 16;
const MAX_ATTEMPTS: usize = 8;
const DIRECT_VIDEO_CODECS: &[&str] = &["h264", "hevc", "av1", "vp9", "vp8", "mpeg2video", "mpeg4", "vc1"];
const HLS_VIDEO_CODECS: &[&str] = &["h264", "hevc"];
const DIRECT_AUDIO_CODECS: &[&str] = &[
    "aac", "ac3", "eac3", "truehd", "mlp", "dts", "flac", "alac", "opus", "vorbis", "mp3", "mp2", "pcm_s16le",
    "pcm_s24le", "pcm_s16be", "pcm_s24be", "pcm_bluray", "pcm_dvd",
];
const HLS_AUDIO_CODECS: &[&str] = &["aac", "ac3", "eac3"];
const DIRECT_CONTAINERS: &[&str] =
    &["mkv", "matroska", "mp4", "m4v", "mov", "webm", "avi", "ts", "mpegts", "m2ts", "wmv", "asf", "flv", "ogg"];
const HLS_CONTAINERS: &[&str] = &["m3u8", "hls", "ts", "mp4"];
const NO_LANGUAGE_CODES: &[&str] = &["und", "mul", "zxx", "mis"];

fn nd<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

macro_rules! wire {
    ($($name:ident { $($(#[$meta:meta])* $field:ident : $kind:ty),* $(,)? })*) => {$(
        #[derive(Clone, Default, Deserialize)]
        #[serde(default)]
        pub(crate) struct $name { $($(#[$meta])* pub $field: $kind),* }
    )*};
}

wire! {
    PlaybackCapabilitiesWire {
        installation_id: Option<String>,
        #[serde(deserialize_with = "nd")] state: String,
        #[serde(deserialize_with = "nd")] allowed: bool,
        #[serde(deserialize_with = "nd")] protocol_versions: Vec<i32>,
        #[serde(deserialize_with = "nd")] features: Vec<String>,
    }
    WatchStateWire { #[serde(deserialize_with = "nd")] versions: Vec<WatchVersionWire>, user_data: Option<WatchUserDataWire> }
    WatchUserDataWire { last_file_id: Option<String> }
    WatchVersionWire {
        #[serde(deserialize_with = "nd")] file_id: String,
        #[serde(deserialize_with = "nd")] resolution: String,
        #[serde(deserialize_with = "nd")] codec_video: String,
        #[serde(deserialize_with = "nd")] container: String,
        #[serde(deserialize_with = "nd")] hdr: bool,
        file_size: Option<i64>,
        file_name: Option<String>,
        edition_raw: Option<String>,
        #[serde(deserialize_with = "nd")] video_tracks: Vec<VideoTrackWire>,
        #[serde(deserialize_with = "nd")] audio_tracks: Vec<AudioTrackWire>,
    }
    VideoTrackWire { video_range_type: Option<String>, dv_profile: Option<i32>, dv_bl_compat_id: Option<i32> }
    AudioTrackWire {
        codec: Option<String>,
        profile: Option<String>,
        layout: Option<String>,
        language: Option<String>,
        title: Option<String>,
        #[serde(rename = "default", deserialize_with = "nd")] is_default: bool,
    }
    DecisionWire {
        #[serde(deserialize_with = "nd")] outcome: String,
        session_id: Option<String>,
        terminal: Option<TerminalWire>,
        #[serde(rename = "playback_plan")] plan: Option<PlanWire>,
    }
    TerminalWire { #[serde(deserialize_with = "nd")] reason: String }
    PlanWire {
        #[serde(deserialize_with = "nd")] plan_id: String,
        #[serde(deserialize_with = "nd")] plan_attempt_key: String,
        #[serde(deserialize_with = "nd")] delivery: String,
        #[serde(deserialize_with = "nd")] stream: PlanStreamWire,
        #[serde(deserialize_with = "nd")] timeline: TimelineWire,
        #[serde(deserialize_with = "nd")] selected_tracks: SelectedTracksWire,
        #[serde(deserialize_with = "nd")] subtitle: PlanSubtitleWire,
        #[serde(deserialize_with = "nd")] degradation_warnings: Vec<WarningWire>,
        decision_reason: Option<String>,
        effective_media_file_id: Option<String>,
        #[serde(deserialize_with = "nd")] source: PlanSourceWire,
    }
    PlanSourceWire { duration_seconds: Option<f64> }
    PlanStreamWire { #[serde(deserialize_with = "nd")] url: String, #[serde(deserialize_with = "nd")] protocol: String }
    SelectedTracksWire { audio: Option<SelectedTrackWire>, subtitle: Option<SelectedTrackWire> }
    SelectedTrackWire { #[serde(deserialize_with = "nd")] id: String, index: Option<i32> }
    PlanSubtitleWire { #[serde(deserialize_with = "nd")] inventory: Vec<SubtitleEntryWire> }
    SubtitleEntryWire {
        #[serde(deserialize_with = "nd")] combined_index: i32,
        #[serde(deserialize_with = "nd")] source: String,
        codec: Option<String>,
        language: Option<String>,
        label: Option<String>,
        #[serde(deserialize_with = "nd")] delivery: String,
        url: Option<String>,
        #[serde(deserialize_with = "nd")] unplayable: bool,
    }
    WarningWire { #[serde(deserialize_with = "nd")] code: String }
}

#[derive(Clone, Deserialize)]
pub(crate) struct TimelineWire {
    #[serde(default)]
    pub timeline_offset_seconds: f64,
    #[serde(default = "yes")]
    pub can_seek_anywhere: bool,
}

fn yes() -> bool {
    true
}

impl Default for TimelineWire {
    fn default() -> Self {
        Self { timeline_offset_seconds: 0.0, can_seek_anywhere: true }
    }
}

impl SubtitleEntryWire {
    /// Older servers don't send the flag; an embedded track they can't name has no route either.
    pub fn is_unplayable(&self) -> bool {
        self.unplayable || (self.source == "embedded" && self.codec.as_deref().map_or(true, |c| c.trim().is_empty()))
    }
}

/// What a Silo playback needs to keep reporting to the server after it started.
pub(crate) struct SiloPlayState {
    pub installation_id: String,
    /// Kept like Kotlin's SiloPlayState.itemId, which is never read either.
    #[allow(dead_code)]
    pub item_id: String,
    pub timeline_offset_seconds: f64,
    sequence: AtomicI64,
}

impl SiloPlayState {
    pub fn new(installation_id: String, item_id: String, timeline_offset_seconds: f64) -> Self {
        Self { installation_id, item_id, timeline_offset_seconds, sequence: AtomicI64::new(0) }
    }

    pub fn next_sequence(&self) -> i64 {
        self.sequence.fetch_add(1, Ordering::SeqCst) + 1
    }
}

/// What the device's player can take straight from the file.
pub(crate) struct SiloDirectSupport {
    pub containers: &'static [&'static str],
    pub video_codecs: &'static [&'static str],
    pub audio_codecs: &'static [&'static str],
    pub dolby_vision_profiles: &'static [i32],
}

impl SiloDirectSupport {
    /// mpv plays any file.
    pub const ANY: SiloDirectSupport = SiloDirectSupport {
        containers: DIRECT_CONTAINERS,
        video_codecs: DIRECT_VIDEO_CODECS,
        audio_codecs: DIRECT_AUDIO_CODECS,
        dolby_vision_profiles: &[4, 5, 7, 8],
    };
    /// ExoPlayer on a phone.
    pub const EXOPLAYER: SiloDirectSupport = SiloDirectSupport {
        containers: &["mp4", "m4v", "mkv", "matroska", "webm", "mov"],
        video_codecs: &["h264", "hevc", "vp8", "vp9", "av1"],
        audio_codecs: &["aac", "mp3", "ac3", "eac3", "flac", "opus", "vorbis"],
        dolby_vision_profiles: &[8],
    };
}

pub(crate) struct SiloStartRequest<'a> {
    pub installation_id: &'a str,
    pub file_id: &'a str,
    pub profile_id: &'a str,
    pub attempt_id: &'a str,
    pub direct: bool,
    pub audio_index: Option<i32>,
    pub subtitle_index: Option<i32>,
    pub platform: &'a str,
    pub form_factor: &'a str,
    pub app_version: &'a str,
}

/// What the player asks Silo for. Direct playback asks for the original file when `support` covers it, and falls back
/// to a plain HLS conversion when the player can't play it. Servers from before mid October 2026 need
/// `legacy_quality` ("original" and the `metered` flag they still require).
pub(crate) fn silo_start_body(request: &SiloStartRequest<'_>, support: &SiloDirectSupport, legacy_quality: bool) -> Value {
    let direct = request.direct;
    let video = if direct { support.video_codecs } else { HLS_VIDEO_CODECS };
    let audio = if direct { support.audio_codecs } else { HLS_AUDIO_CODECS };
    let dolby: &[i32] = if direct { support.dolby_vision_profiles } else { &[] };
    let hdr = json!({ "hdr10": direct, "hdr10_plus": direct, "hlg": direct, "dolby_vision_profiles": dolby });
    let mut video_with_dolby = video.to_vec();
    if !dolby.is_empty() {
        video_with_dolby.push("dolby_vision");
    }
    let containers = if direct { support.containers } else { HLS_CONTAINERS };
    let mut deliveries = Map::new();
    if direct {
        deliveries.insert("original_http".into(), delivery(support.containers, video, audio, true));
    }
    deliveries.insert("hls".into(), delivery(HLS_CONTAINERS, HLS_VIDEO_CODECS, HLS_AUDIO_CODECS, false));
    let version: String = request.app_version.chars().take(64).collect();
    let decode: Vec<Value> =
        video.iter().map(|codec| json!({ "codec": codec, "hardware": true, "bit_depths": [8, 10, 12] })).collect();
    let mut body = json!({
        "installation_id": request.installation_id,
        "protocol_version": PROTOCOL_VERSION,
        "client_features": ["playback_plan_v3", "direct_stream_resume_v1"],
        "file_id": request.file_id,
        "profile_id": request.profile_id,
        "playback_attempt_id": request.attempt_id,
        "quality_preference": if legacy_quality { "original" } else { "auto" },
        "subtitle_fidelity_preference": if direct { "preserve" } else { "compatible" },
        "start_position": 0,
        "client_capabilities": {
            "video_evidence": "exact",
            "audio_evidence": "exact",
            "codecs_video": video_with_dolby,
            "codecs_video_hardware": video_with_dolby,
            "codecs_audio": audio,
            "containers": containers,
            "max_resolution": "2160p",
            "hdr": direct,
            "hdr_details": hdr,
            "video_decode": decode,
        },
        "client_playback_context": {
            "protocol_version": PROTOCOL_VERSION,
            "form_factor": request.form_factor,
            "app_version": if version.trim().is_empty() { "1".to_string() } else { version },
            "device": { "platform": request.platform },
            "output": { "hdr_details": hdr, "output_context_id": "1" },
            "deliveries": deliveries,
        },
    });
    if legacy_quality {
        body["metered"] = json!(false);
    }
    if let Some(index) = request.audio_index {
        body["audio_track_index"] = json!(index);
    }
    if let Some(index) = request.subtitle_index {
        body["subtitle_track_index"] = json!(index);
    }
    body
}

fn delivery(containers: &[&str], video: &[&str], audio: &[&str], direct: bool) -> Value {
    let features: &[&str] = if direct { &[] } else { &["hls"] };
    let claims: &[&str] =
        if direct { &["client_managed_dynamic_range_v1", "client_selected_audio_track_v1"] } else { &[] };
    json!({
        "enabled": true,
        "supported_on_device": true,
        "containers": containers,
        "video_codecs": video,
        "audio_decode_codecs": audio,
        "audio_passthrough_codecs": [],
        "subtitles": {
            "embedded_text": direct,
            "sidecar_text": true,
            "ass_styling": direct,
            "embedded_bitmap": direct,
            "sidecar_bitmap": false,
            "font_attachments": false,
        },
        "features": features,
        "auth_header_refresh": false,
        "validated_claims": claims,
        "transformations": [],
    })
}

/// Asks Silo for another route than `plan`, one the player can seek in by itself. A copy remux can only be moved by
/// asking Silo again for every seek, which the app's player does not do.
pub(crate) fn silo_replan_body(start: &Value, plan: &PlanWire, attempted: &[String], replan_id: &str) -> Value {
    let mut body = Map::new();
    let keys =
        ["installation_id", "protocol_version", "client_features", "playback_attempt_id", "quality_preference", "metered"];
    for key in keys {
        if let Some(value) = start.get(key) {
            body.insert(key.into(), value.clone());
        }
    }
    let kept = &attempted[attempted.len().saturating_sub(MAX_ATTEMPTED_KEYS)..];
    let track = |t: &SelectedTrackWire| {
        let mut value = json!({ "id": t.id });
        if let Some(index) = t.index {
            value["index"] = json!(index);
        }
        value
    };
    let mut selected = Map::new();
    if let Some(audio) = &plan.selected_tracks.audio {
        selected.insert("audio".into(), track(audio));
    }
    if let Some(subtitle) = &plan.selected_tracks.subtitle {
        selected.insert("subtitle".into(), track(subtitle));
    }
    let extra = [
        ("operation", json!("failure_recovery")),
        ("replan_request_id", json!(replan_id)),
        ("failed_plan_id", json!(plan.plan_id)),
        ("plan_attempt_id", json!(replan_id)),
        ("plan_attempt_key", json!(plan.plan_attempt_key)),
        ("attempted_plan_keys", json!(kept)),
        ("attempt_count", json!(attempted.len().clamp(1, MAX_ATTEMPTS))),
        ("position_seconds", json!(0)),
        ("selected_tracks", Value::Object(selected)),
        ("failure", json!({ "classification": "player_failure" })),
    ];
    for (key, value) in extra {
        body.insert(key.into(), value);
    }
    for key in ["client_capabilities", "client_playback_context"] {
        if let Some(value) = start.get(key) {
            body.insert(key.into(), value.clone());
        }
    }
    Value::Object(body)
}

pub(crate) fn silo_stop_body(installation_id: &str, stop_id: &str, sequence: i64, position_seconds: f64) -> Value {
    json!({
        "installation_id": installation_id,
        "stop_id": stop_id,
        "sequence": sequence,
        "position": position_seconds,
        "is_paused": true,
    })
}

pub(crate) fn silo_progress_body(installation_id: &str, sequence: i64, position_seconds: f64, paused: bool) -> Value {
    json!({
        "installation_id": installation_id,
        "sequence": sequence,
        "position": position_seconds,
        "is_paused": paused,
    })
}

/// A short line for a version: codec and the Dolby Vision / HDR kind, as the other servers show it.
pub(crate) fn video_label(version: &WatchVersionWire) -> Option<String> {
    let track = version.video_tracks.first();
    let codec = match version.codec_video.to_lowercase().as_str() {
        "hevc" | "h265" => Some("HEVC".to_string()),
        "h264" | "avc" => Some("AVC".to_string()),
        "" => None,
        _ => Some(version.codec_video.to_uppercase()),
    };
    let range_type = track.and_then(|t| t.video_range_type.as_deref()).unwrap_or("").to_lowercase();
    let range = if let Some(profile) = track.and_then(|t| t.dv_profile) {
        Some(match track.and_then(|t| t.dv_bl_compat_id).filter(|c| *c > 0) {
            Some(compat) => format!("DV P{profile}.{compat}"),
            None => format!("DV P{profile}"),
        })
    } else if range_type.contains("hdr10plus") {
        Some("HDR10+".to_string())
    } else if range_type == "hlg" {
        Some("HLG".to_string())
    } else {
        version.hdr.then(|| "HDR10".to_string())
    };
    Some([codec, range].into_iter().flatten().collect::<Vec<_>>().join(" \u{2022} ")).filter(|l| !l.is_empty())
}

pub(crate) fn audio_label(track: &AudioTrackWire) -> String {
    let profile = track.profile.as_deref().unwrap_or("");
    let name = match track.codec.as_deref().map(str::to_lowercase).as_deref() {
        Some("truehd") => Some("TrueHD".to_string()),
        Some("eac3") => Some("EAC3".to_string()),
        Some("ac3") => Some("AC3".to_string()),
        Some("dts") => Some(if profile.to_lowercase().contains("ma") { "DTS-HD MA" } else { "DTS" }.to_string()),
        Some("aac") => Some("AAC".to_string()),
        Some("flac") => Some("FLAC".to_string()),
        None | Some("") => None,
        _ => track.codec.as_ref().map(|c| c.to_uppercase()),
    };
    let atmos = [&track.profile, &track.title].into_iter().flatten().any(|v| v.to_lowercase().contains("atmos"));
    let layout = track.layout.as_deref();
    let channels = layout
        .map(|l| l.split('(').next().unwrap_or(""))
        .filter(|l| !l.trim().is_empty() && *l != "stereo")
        .map(str::to_string)
        .or_else(|| (layout == Some("stereo")).then(|| "2.0".to_string()));
    let language = track
        .language
        .clone()
        .filter(|l| !l.trim().is_empty() && !NO_LANGUAGE_CODES.contains(&l.to_lowercase().as_str()));
    let name = name.map(|n| if atmos { format!("{n} Atmos") } else { n });
    let line = [language, name, channels].into_iter().flatten().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        track.title.clone().unwrap_or_else(|| "Audio".to_string())
    } else {
        line
    }
}
