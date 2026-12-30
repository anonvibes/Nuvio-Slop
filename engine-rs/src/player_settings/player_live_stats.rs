//! Port of PlayerLiveStats.kt and PlayerMediaInfo.kt.

use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use regex::Regex;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MpvColourParams {
    pub primaries: Option<String>,
    pub gamma: Option<String>,
    pub levels: Option<String>,
    pub sig_peak: Option<f64>,
    pub min_luma: Option<f64>,
    pub max_luma: Option<f64>,
    pub max_cll: Option<f64>,
    pub max_fall: Option<f64>,
}

impl MpvColourParams {
    pub fn is_hdr(&self) -> bool {
        matches!(self.gamma.as_deref(), Some("pq" | "hlg"))
    }
}

/// Values that change during playback; a field is None when mpv does not report it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PlayerLiveStats {
    pub container_fps: Option<f64>,
    pub output_fps: Option<f64>,
    pub display_fps: Option<f64>,
    /// Bits per second.
    pub video_bitrate: Option<i64>,
    pub audio_bitrate: Option<i64>,
    pub hwdec_current: Option<String>,
    pub video_output: Option<String>,
    pub gpu_api: Option<String>,
    pub pixel_format: Option<String>,
    pub hw_pixel_format: Option<String>,
    pub source_colour: MpvColourParams,
    pub output_colour: MpvColourParams,
    pub decoder_drops: Option<i64>,
    pub output_drops: Option<i64>,
    pub delayed_frames: Option<i64>,
    pub av_sync_seconds: Option<f64>,
    pub audio_output: Option<String>,
    pub audio_out_sample_rate: Option<i32>,
    pub audio_out_channels: Option<String>,
    pub audio_out_format: Option<String>,
    pub buffer_ahead_seconds: Option<f64>,
    pub download_bytes_per_second: Option<i64>,
    pub cache_bytes: Option<i64>,
    pub via_network: Option<bool>,
    pub file_format: Option<String>,
    pub file_size: Option<i64>,
    pub chapter: Option<i32>,
    pub chapter_count: Option<i32>,
}

impl PlayerLiveStats {
    /// Fills the frame rate, video bitrate and decoder from `previous` where mpv has none right now.
    pub fn keeping_last_known(&self, previous: Option<&PlayerLiveStats>) -> PlayerLiveStats {
        let Some(previous) = previous else { return self.clone() };
        PlayerLiveStats {
            container_fps: self.container_fps.or(previous.container_fps),
            video_bitrate: self.video_bitrate.or(previous.video_bitrate),
            hwdec_current: self.hwdec_current.clone().or_else(|| previous.hwdec_current.clone()),
            ..self.clone()
        }
    }
}

pub fn mpv_live_stats(property: &dyn Fn(&str) -> Option<String>) -> PlayerLiveStats {
    let text = |name: &str| property(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let double = |name: &str| text(name).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
    let long = |name: &str| {
        text(name).and_then(|v| {
            v.parse::<i64>()
                .ok()
                .or_else(|| v.parse::<f64>().ok().filter(|d| d.is_finite()).map(round_half_up))
        })
    };
    let colour = |prefix: &str| {
        let token = |name: &str| text(&format!("{prefix}/{name}")).map(|v| v.to_lowercase()).filter(|v| v != "auto");
        let number = |name: &str| double(&format!("{prefix}/{name}"));
        MpvColourParams {
            primaries: token("primaries"),
            gamma: token("gamma"),
            levels: token("colorlevels"),
            sig_peak: number("sig-peak").filter(|v| *v > 0.0),
            min_luma: number("min-luma").filter(|v| *v >= 0.0),
            max_luma: number("max-luma").filter(|v| *v > 0.0),
            max_cll: number("max-cll").filter(|v| *v > 0.0),
            max_fall: number("max-fall").filter(|v| *v > 0.0),
        }
    };
    let cache_state = text("demuxer-cache-state");
    let cache_state = cache_state.as_deref();
    PlayerLiveStats {
        container_fps: double("container-fps").filter(|v| *v > 0.0),
        output_fps: double("estimated-vf-fps").filter(|v| *v > 0.0),
        display_fps: double("display-fps").filter(|v| *v > 0.0),
        video_bitrate: long("video-bitrate").filter(|v| *v > 0),
        audio_bitrate: long("audio-bitrate").filter(|v| *v > 0),
        hwdec_current: text("hwdec-current"),
        video_output: text("current-vo"),
        gpu_api: text("current-gpu-context").or_else(|| text("gpu-api").filter(|v| !v.eq_ignore_ascii_case("auto"))),
        pixel_format: text("video-params/pixelformat"),
        hw_pixel_format: text("video-params/hw-pixelformat"),
        source_colour: colour("video-params"),
        output_colour: colour("video-out-params"),
        decoder_drops: long("decoder-frame-drop-count").filter(|v| *v >= 0),
        output_drops: long("frame-drop-count").filter(|v| *v >= 0),
        delayed_frames: long("vo-delayed-frame-count").filter(|v| *v >= 0),
        av_sync_seconds: double("avsync"),
        audio_output: text("current-ao"),
        audio_out_sample_rate: long("audio-out-params/samplerate").map(|v| v as i32).filter(|v| *v > 0),
        audio_out_channels: text("audio-out-params/hr-channels")
            .or_else(|| long("audio-out-params/channel-count").filter(|v| *v > 0).map(|v| format!("{v}ch"))),
        audio_out_format: text("audio-out-params/format"),
        buffer_ahead_seconds: double("demuxer-cache-duration").filter(|v| *v >= 0.0),
        download_bytes_per_second: long("cache-speed").filter(|v| *v >= 0),
        cache_bytes: mpv_node_number(cache_state, "total-bytes")
            .or_else(|| mpv_node_number(cache_state, "fw-bytes"))
            .or_else(|| long("demuxer-cache-state/fw-bytes").map(|v| v as f64))
            .map(round_half_up)
            .filter(|v| *v >= 0),
        via_network: match text("demuxer-via-network").map(|v| v.to_lowercase()).as_deref() {
            Some("yes" | "true") => Some(true),
            Some("no" | "false") => Some(false),
            _ => None,
        },
        file_format: text("file-format"),
        file_size: long("file-size").filter(|v| *v > 0),
        chapter: long("chapter").map(|v| v as i32),
        chapter_count: long("chapters").map(|v| v as i32).filter(|v| *v > 0),
    }
}

/// A number from mpv's string form of a node property (JSON, or `key=value`).
pub fn mpv_node_number(node: Option<&str>, key: &str) -> Option<f64> {
    let node = node.filter(|n| !n.trim().is_empty())?;
    let pattern = format!("\"?{}\"?\\s*[:=]\\s*(-?[0-9]+(?:\\.[0-9]+)?(?:[eE][-+]?[0-9]+)?)", regex::escape(key));
    let captures = Regex::new(&pattern).ok()?.captures(node)?;
    captures.get(1)?.as_str().parse::<f64>().ok().filter(|v| v.is_finite())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StreamInfoLiveSection {
    Video,
    Audio,
    Network,
    File,
}

/// Rows the live stats add to the Stream info panel, in display order within each section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StreamInfoLiveKey {
    OutputFrameRate, DisplayRefresh, Renderer, PixelFormat, Colour, ColourRange, OutputColour,
    MasteringLuminance, ContentLight, SignalPeak, DecoderDrops, OutputDrops, DelayedFrames, AvSync,
    AudioBitrate, AudioOutput, AudioOutputFormat, BufferAhead, CacheSize, DownloadSpeed, Container, FileSize,
    Chapter,
}

impl StreamInfoLiveKey {
    pub const ENTRIES: [StreamInfoLiveKey; 23] = {
        use StreamInfoLiveKey::*;
        [
            OutputFrameRate, DisplayRefresh, Renderer, PixelFormat, Colour, ColourRange, OutputColour,
            MasteringLuminance, ContentLight, SignalPeak, DecoderDrops, OutputDrops, DelayedFrames, AvSync,
            AudioBitrate, AudioOutput, AudioOutputFormat, BufferAhead, CacheSize, DownloadSpeed, Container,
            FileSize, Chapter,
        ]
    };

    /// Kotlin enum `name`.
    pub fn name(&self) -> String {
        format!("{self:?}")
    }

    pub fn section(&self) -> StreamInfoLiveSection {
        use StreamInfoLiveKey::*;
        match self {
            AudioBitrate | AudioOutput | AudioOutputFormat => StreamInfoLiveSection::Audio,
            BufferAhead | CacheSize | DownloadSpeed => StreamInfoLiveSection::Network,
            Container | FileSize | Chapter => StreamInfoLiveSection::File,
            _ => StreamInfoLiveSection::Video,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamInfoLiveWord {
    LevelsLimited,
    LevelsFull,
}

/// `value` is display text; `word`, when set, is translated by the UI and shown instead.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamInfoLiveRow {
    pub key: StreamInfoLiveKey,
    pub value: String,
    pub word: Option<StreamInfoLiveWord>,
}

pub const STREAM_INFO_LIVE_PLACEHOLDER: &str = "\u{2014}";
pub const STREAM_INFO_LIVE_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// A key in `sticky` whose value is missing now still gets a row, with the placeholder.
pub fn stream_info_live_rows(stats: &PlayerLiveStats, sticky: &HashSet<StreamInfoLiveKey>) -> Vec<StreamInfoLiveRow> {
    StreamInfoLiveKey::ENTRIES
        .into_iter()
        .filter_map(|key| {
            stream_info_live_row(stats, key).or_else(|| {
                sticky.contains(&key).then(|| StreamInfoLiveRow {
                    key,
                    value: STREAM_INFO_LIVE_PLACEHOLDER.to_string(),
                    word: None,
                })
            })
        })
        .collect()
}

pub fn next_stream_info_live_keys(
    stats: &PlayerLiveStats,
    sticky: &HashSet<StreamInfoLiveKey>,
) -> HashSet<StreamInfoLiveKey> {
    let mut keys = sticky.clone();
    keys.extend(StreamInfoLiveKey::ENTRIES.into_iter().filter(|k| stream_info_live_row(stats, *k).is_some()));
    keys
}

fn stream_info_live_row(stats: &PlayerLiveStats, key: StreamInfoLiveKey) -> Option<StreamInfoLiveRow> {
    use StreamInfoLiveKey as K;
    let source = &stats.source_colour;
    let mut word = None;
    let value: Option<String> = match key {
        K::OutputFrameRate => stats.output_fps.map(format_live_fps),
        K::DisplayRefresh => stats.display_fps.map(|v| format!("{} Hz", format_live_decimal(v, 2))),
        K::Renderer => stats.video_output.as_ref().map(|vo| match &stats.gpu_api {
            Some(api) => format!("{vo} ({api})"),
            None => vo.clone(),
        }),
        K::PixelFormat => match &stats.pixel_format {
            Some(format) => Some(match stats.hw_pixel_format.as_ref().filter(|hw| *hw != format) {
                Some(hw) => format!("{hw} ({format})"),
                None => format.clone(),
            }),
            None => stats.hw_pixel_format.clone(),
        },
        K::Colour => colour_summary(source),
        K::ColourRange => source.levels.as_ref().map(|levels| {
            word = match levels.as_str() {
                "limited" | "tv" => Some(StreamInfoLiveWord::LevelsLimited),
                "full" | "pc" => Some(StreamInfoLiveWord::LevelsFull),
                _ => None,
            };
            levels.clone()
        }),
        K::OutputColour => colour_summary(&stats.output_colour),
        K::MasteringLuminance => source.max_luma.filter(|_| source.is_hdr()).map(|max| {
            let max_text = format!("{} cd/m\u{b2}", format_live_decimal(max, 0));
            match source.min_luma.filter(|v| *v > 0.0) {
                Some(min) => format!("{}\u{2013}{max_text}", format_live_decimal(min, 4)),
                None => max_text,
            }
        }),
        K::ContentLight => (source.is_hdr() && (source.max_cll.is_some() || source.max_fall.is_some())).then(|| {
            let part = |v: Option<f64>| {
                v.map(|v| format_live_decimal(v, 0)).unwrap_or_else(|| STREAM_INFO_LIVE_PLACEHOLDER.to_string())
            };
            format!("{} / {} cd/m\u{b2}", part(source.max_cll), part(source.max_fall))
        }),
        // sig-peak is relative to SDR white; only worth showing without mastering metadata.
        K::SignalPeak => source
            .sig_peak
            .filter(|v| source.is_hdr() && source.max_luma.is_none() && *v > 1.0)
            .map(|v| format!("{}\u{d7}", format_live_decimal(v, 1))),
        K::DecoderDrops => stats.decoder_drops.map(|v| v.to_string()),
        K::OutputDrops => stats.output_drops.map(|v| v.to_string()),
        K::DelayedFrames => stats.delayed_frames.map(|v| v.to_string()),
        K::AvSync => stats.av_sync_seconds.map(format_av_sync),
        K::AudioBitrate => stats.audio_bitrate.map(format_live_bitrate),
        K::AudioOutput => stats.audio_output.clone(),
        K::AudioOutputFormat => {
            let parts: Vec<String> = [
                stats.audio_out_sample_rate.map(|r| format!("{} kHz", format_live_decimal(f64::from(r) / 1000.0, 1))),
                stats.audio_out_channels.clone(),
                stats.audio_out_format.clone(),
            ]
            .into_iter()
            .flatten()
            .collect();
            (!parts.is_empty()).then(|| parts.join(" \u{b7} "))
        }
        K::BufferAhead => stats.buffer_ahead_seconds.map(|v| format!("{} s", format_live_decimal(v, 1))),
        K::CacheSize => stats.cache_bytes.map(format_live_bytes),
        // A local file reports a cache speed of 0; only a network stream downloads.
        K::DownloadSpeed => stats
            .download_bytes_per_second
            .filter(|_| stats.via_network != Some(false))
            .map(|v| format!("{}/s", format_live_bytes(v))),
        K::Container => stats.file_format.clone(),
        K::FileSize => stats.file_size.map(format_live_bytes),
        K::Chapter => stats.chapter_count.and_then(|count| {
            stats.chapter.filter(|c| (0..count).contains(c)).map(|c| format!("{} / {count}", c + 1))
        }),
    };
    value.map(|value| StreamInfoLiveRow { key, value, word })
}

fn colour_summary(colour: &MpvColourParams) -> Option<String> {
    let parts: Vec<String> =
        [&colour.primaries, &colour.gamma].into_iter().flatten().map(|t| mpv_colour_name(t)).collect();
    (!parts.is_empty()).then(|| parts.join(" \u{b7} "))
}

pub fn mpv_colour_name(token: &str) -> String {
    let name = match token {
        "bt.2020" => "BT.2020",
        "bt.709" => "BT.709",
        "bt.470m" => "BT.470M",
        "bt.601-525" => "BT.601 (525)",
        "bt.601-625" => "BT.601 (625)",
        "dci-p3" => "DCI-P3",
        "display-p3" => "Display P3",
        "apple" => "Apple RGB",
        "adobe" => "Adobe RGB",
        "prophoto" => "ProPhoto",
        "cie1931" => "CIE 1931",
        "aces-ap0" => "ACES AP0",
        "aces-ap1" => "ACES AP1",
        "v-gamut" => "V-Gamut",
        "s-gamut" => "S-Gamut",
        "ebu3213" => "EBU 3213",
        "film-c" => "Film C",
        "pq" => "PQ",
        "hlg" => "HLG",
        "bt.1886" => "BT.1886",
        "srgb" => "sRGB",
        "linear" => "Linear",
        "st428" => "ST 428",
        "v-log" => "V-Log",
        "s-log1" => "S-Log1",
        "s-log2" => "S-Log2",
        _ => {
            return match token.strip_prefix("gamma") {
                Some(rest) => format!("\u{3b3} {rest}"),
                None => token.to_string(),
            }
        }
    };
    name.to_string()
}

pub fn format_live_fps(fps: f64) -> String {
    format!("{} fps", format_live_decimal(fps, 3))
}

/// Kotlin `roundToLong`/`roundToInt`: halves go up.
fn round_half_up(value: f64) -> i64 {
    (value + 0.5).floor() as i64
}

pub fn format_live_bitrate(bits_per_second: i64) -> String {
    if bits_per_second >= 1_000_000 {
        format!("{} Mbps", format_live_decimal(bits_per_second as f64 / 1_000_000.0, 1))
    } else if bits_per_second >= 1_000 {
        format!("{} kbps", round_half_up(bits_per_second as f64 / 1_000.0))
    } else {
        format!("{bits_per_second} bps")
    }
}

/// Binary units, written the way players and download tools usually write them (MB, GB).
pub fn format_live_bytes(bytes: i64) -> String {
    let kib = 1024.0_f64;
    let value = bytes as f64;
    if value >= kib * kib * kib {
        format!("{} GB", format_live_decimal(value / (kib * kib * kib), 2))
    } else if value >= kib * kib {
        format!("{} MB", format_live_decimal(value / (kib * kib), 1))
    } else if value >= kib {
        format!("{} KB", round_half_up(value / kib))
    } else {
        format!("{bytes} B")
    }
}

pub fn format_av_sync(seconds: f64) -> String {
    let ms = seconds * 1000.0;
    let text = format_live_decimal(ms.abs(), 1);
    if text == "0" {
        "0 ms".to_string()
    } else if ms > 0.0 {
        format!("+{text} ms")
    } else {
        format!("\u{2212}{text} ms")
    }
}

/// `value` rounded to `decimals` places, without a trailing ".0".
pub fn format_live_decimal(value: f64, decimals: i32) -> String {
    let mut factor = 1.0_f64;
    for _ in 0..decimals {
        factor *= 10.0;
    }
    let rounded = round_half_up(value * factor);
    let divisor = factor as i64;
    let whole = rounded.abs() / divisor;
    let fraction = format!("{:0width$}", rounded.abs() % divisor, width = decimals.max(0) as usize);
    let fraction = fraction.trim_end_matches('0');
    let sign = if rounded < 0 { "-" } else { "" };
    if fraction.is_empty() || decimals <= 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}

/// Held while the controls page keeps renewing it; runs out on its own after the timeout.
pub struct StreamInfoLiveLease {
    timeout: Duration,
    renewed_at: Option<Instant>,
}

impl Default for StreamInfoLiveLease {
    fn default() -> Self {
        Self::new(Duration::from_secs(3))
    }
}

impl StreamInfoLiveLease {
    pub fn new(timeout: Duration) -> Self {
        Self { timeout, renewed_at: None }
    }
    pub fn renew(&mut self) {
        self.renewed_at = Some(Instant::now());
    }
    pub fn end(&mut self) {
        self.renewed_at = None;
    }
    pub fn is_held(&self) -> bool {
        self.renewed_at.is_some_and(|at| at.elapsed() < self.timeout)
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PlayerMediaInfo {
    pub video_codec: Option<String>,
    pub video_width: Option<i32>,
    pub video_height: Option<i32>,
    pub video_frame_rate: Option<f32>,
    pub video_bitrate: Option<i32>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<i32>,
    pub audio_sample_rate: Option<i32>,
    pub audio_profiles: Vec<String>,
    pub hdr: Vec<String>,
    pub bit_depth: Option<i32>,
}

pub fn mpv_media_info(property: &dyn Fn(&str) -> Option<String>) -> PlayerMediaInfo {
    let positive = |name: &str| property(name).and_then(|v| v.parse::<i32>().ok()).filter(|v| *v > 0);
    let mut hdr = Vec::new();
    if property("current-tracks/video/dolby-vision-profile").is_some_and(|v| !v.trim().is_empty()) {
        hdr.push("DV".to_string());
    }
    match property("video-params/gamma").as_deref() {
        Some("pq") => hdr.push("HDR10".to_string()),
        Some("hlg") => hdr.push("HLG".to_string()),
        _ => {}
    }
    PlayerMediaInfo {
        video_codec: property("current-tracks/video/codec").and_then(|c| mpv_codec_label(&c)),
        video_width: positive("video-params/w"),
        video_height: positive("video-params/h"),
        video_frame_rate: property("container-fps").and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v > 0.0),
        video_bitrate: property("video-bitrate")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .map(|v| v as i32)
            .filter(|v| *v > 0),
        audio_codec: property("current-tracks/audio/codec").and_then(|c| mpv_codec_label(&c)),
        audio_channels: positive("audio-params/channel-count"),
        audio_sample_rate: positive("audio-params/samplerate"),
        audio_profiles: property("current-tracks/audio/codec-profile").into_iter().collect(),
        hdr,
        // With hardware decoding "pixelformat" only names the surface ("d3d11").
        bit_depth: property("video-params/hw-pixelformat")
            .or_else(|| property("video-params/pixelformat"))
            .and_then(|f| mpv_bit_depth(&f)),
    }
}

/// "yuv420p10" and "p010" are 10-bit; "nv12" is a layout name, not 12-bit.
fn mpv_bit_depth(pixel_format: &str) -> Option<i32> {
    static PATTERN: OnceLock<Option<Regex>> = OnceLock::new();
    let pattern = PATTERN.get_or_init(|| Regex::new("(?:p|p0|p[24]|y[24]|rgb|bgr)(10|12)").ok()).as_ref()?;
    pattern.captures(pixel_format)?.get(1)?.as_str().parse().ok()
}

fn mpv_codec_label(codec: &str) -> Option<String> {
    let lower = codec.trim().to_lowercase();
    let label = match lower.as_str() {
        "" => return None,
        "h264" => "AVC",
        "ac3" => "AC-3",
        "eac3" => "E-AC-3",
        "truehd" => "TrueHD",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        "dts" => "DTS",
        c if c.starts_with("pcm") => "PCM",
        _ => return Some(codec.trim().to_uppercase()),
    };
    Some(label.to_string())
}
