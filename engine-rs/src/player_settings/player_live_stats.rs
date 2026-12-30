//! Port of PlayerLiveStats.kt and PlayerMediaInfo.kt.

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MpvColourParams {
    pub primaries: Option<String>,
    pub gamma: Option<String>,
    pub colormatrix: Option<String>,
    pub levels: Option<String>,
    pub sig_peak: Option<f64>,
    pub max_luma: Option<f64>,
}

/// Fields beyond the first ones are completed in stage 2 from PlayerLiveStats.kt.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PlayerLiveStats {
    pub container_fps: Option<f64>,
    pub output_fps: Option<f64>,
    pub display_fps: Option<f64>,
    pub video_bitrate: Option<i64>,
    pub audio_bitrate: Option<i64>,
    pub hwdec_current: Option<String>,
    pub video_output: Option<String>,
    pub gpu_api: Option<String>,
    pub pixel_format: Option<String>,
    pub hw_pixel_format: Option<String>,
    pub video_params: Option<MpvColourParams>,
    pub target_params: Option<MpvColourParams>,
    pub dropped_frames: Option<i64>,
    pub decoder_dropped_frames: Option<i64>,
    pub av_sync: Option<f64>,
    pub cache_duration: Option<f64>,
    pub cache_bytes: Option<i64>,
    pub input_rate: Option<i64>,
}

impl PlayerLiveStats {
    pub fn keeping_last_known(&self, previous: Option<&PlayerLiveStats>) -> PlayerLiveStats { let _ = previous; todo!() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StreamInfoLiveRow {
    pub key: String,
    pub value: String,
}

pub const STREAM_INFO_LIVE_PLACEHOLDER: &str = "\u{2014}";
pub const STREAM_INFO_LIVE_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

pub fn mpv_live_stats(property: &dyn Fn(&str) -> Option<String>) -> PlayerLiveStats { let _ = property; todo!() }
pub fn mpv_node_number(node: Option<&str>, key: &str) -> Option<f64> { let _ = (node, key); todo!() }
pub fn mpv_colour_name(token: &str) -> String { let _ = token; todo!() }
pub fn format_live_fps(fps: f64) -> String { let _ = fps; todo!() }
pub fn format_live_bitrate(bits_per_second: i64) -> String { let _ = bits_per_second; todo!() }
pub fn format_live_bytes(bytes: i64) -> String { let _ = bytes; todo!() }
pub fn format_av_sync(seconds: f64) -> String { let _ = seconds; todo!() }
pub fn format_live_decimal(value: f64, decimals: i32) -> String { let _ = (value, decimals); todo!() }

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

pub fn mpv_media_info(property: &dyn Fn(&str) -> Option<String>) -> PlayerMediaInfo { let _ = property; todo!() }
