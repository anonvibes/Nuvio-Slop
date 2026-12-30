//! Port of `features/player/PlaybackMatchText.kt`.

use once_cell::sync::Lazy;
use regex::Regex;

use crate::player_settings::PlayerMediaInfo;

pub fn playback_match_text(info: &PlayerMediaInfo, languages: &[String]) -> String {
    let mut tokens: Vec<String> = Vec::new();
    tokens.extend(resolution_tokens(info));
    tokens.extend(video_codec_tokens(info.video_codec.as_deref()));
    let has = |name: &str| info.hdr.iter().any(|h| h == name);
    if has("DV") {
        tokens.extend(["DV", "DoVi", "Dolby Vision"].map(String::from));
    }
    if has("HDR10") {
        tokens.extend(["HDR", "HDR10"].map(String::from));
    }
    if has("HLG") {
        tokens.extend(["HDR", "HLG"].map(String::from));
    }
    if let Some(depth) = info.bit_depth.or(if info.hdr.is_empty() { None } else { Some(10) }) {
        tokens.push(format!("{depth}bit"));
    }
    tokens.extend(audio_tokens(info.audio_codec.as_deref(), &info.audio_profiles));
    if let Some(channels) = channels_token(info.audio_channels) {
        tokens.push(channels.to_string());
    }
    tokens.extend(languages.iter().cloned());
    let mut distinct: Vec<String> = Vec::new();
    for token in tokens {
        if !distinct.contains(&token) {
            distinct.push(token);
        }
    }
    distinct.join(" ")
}

fn resolution_tokens(info: &PlayerMediaInfo) -> Vec<String> {
    let (Some(width), Some(height)) = (info.video_width, info.video_height) else { return Vec::new() };
    let list: Vec<String> = if width >= 3800 || height >= 2100 {
        ["2160p", "4K", "UHD"].map(String::from).to_vec()
    } else if width >= 2500 || height >= 1400 {
        ["1440p", "2K"].map(String::from).to_vec()
    } else if width >= 1900 || height >= 1000 {
        ["1080p", "FHD"].map(String::from).to_vec()
    } else if width >= 1260 || height >= 700 {
        vec!["720p".to_string()]
    } else {
        vec![format!("{height}p"), "SD".to_string()]
    };
    list
}

fn video_codec_tokens(codec: Option<&str>) -> Vec<String> {
    let Some(codec) = codec else { return Vec::new() };
    match codec.to_uppercase().as_str() {
        "HEVC" => ["HEVC", "H.265", "H265", "x265"].map(String::from).to_vec(),
        "AVC" => ["AVC", "H.264", "H264", "x264"].map(String::from).to_vec(),
        _ => vec![codec.to_string()],
    }
}

fn audio_tokens(codec: Option<&str>, profiles: &[String]) -> Vec<String> {
    let Some(codec) = codec else { return Vec::new() };
    let label = codec.to_uppercase();
    let profile_labels: Vec<String> = profiles.iter().map(|p| p.to_uppercase()).collect();
    let any_profile = |needle: &str| profile_labels.iter().any(|p| p.contains(needle));
    let mut out: Vec<String> = Vec::new();
    if label.starts_with("E-AC-3") {
        out.extend(["DD+", "DDP", "EAC3"].map(String::from));
    } else if label == "AC-3" {
        out.extend(["DD", "AC3"].map(String::from));
    } else if label == "AC-4" {
        out.extend(["AC-4", "AC4"].map(String::from));
    } else if label.starts_with("DTS") {
        out.push("DTS".to_string());
        if label.contains("HD") || any_profile("DTS-HD") {
            out.push("DTS-HD".to_string());
        }
        if any_profile("MA") {
            out.push("DTS-HD MA".to_string());
        }
        if any_profile("DTS:X") {
            out.push("DTS:X".to_string());
        }
    } else {
        out.push(codec.to_string());
    }
    if label.ends_with("JOC") || any_profile("ATMOS") {
        out.push("Atmos".to_string());
    }
    out
}

fn channels_token(channels: Option<i32>) -> Option<&'static str> {
    match channels {
        Some(1) => Some("1.0"),
        Some(2) => Some("2.0"),
        Some(6) => Some("5.1"),
        Some(8) => Some("7.1"),
        _ => None,
    }
}

static REFINE_DTS_HD_MA: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)dts-?hd[ ._-]?ma\b|master[ ._-]?audio").expect("regex"));
static REFINE_DTS_X: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bdts[ ._:-]?x\b").expect("regex"));
static REFINE_HDR10_PLUS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bhdr10\+").expect("regex"));

/// Refine the decoder-derived playback text with details the decoder cannot report but that the filename or
/// track label can confirm. Only adds tokens when the decoder already confirms the base format.
pub fn refine_playback_text(decoder_text: &str, metadata: &[String]) -> String {
    if decoder_text.trim().is_empty() || metadata.is_empty() {
        return decoder_text.to_string();
    }
    let joined = metadata.join(" ");
    let meta_lower = joined.to_lowercase();
    let mut extra: Vec<&str> = Vec::new();
    let has_eac3_or_truehd = decoder_text.contains("DD+")
        || decoder_text.contains("DDP")
        || decoder_text.contains("EAC3")
        || decoder_text.contains("TrueHD");
    if has_eac3_or_truehd && !decoder_text.contains("Atmos") && meta_lower.contains("atmos") {
        extra.push("Atmos");
    }
    if decoder_text.contains("DTS-HD") && !decoder_text.contains("DTS-HD MA") && REFINE_DTS_HD_MA.is_match(&joined) {
        extra.push("DTS-HD MA");
    }
    if decoder_text.contains("DTS") && !decoder_text.contains("DTS:X") && REFINE_DTS_X.is_match(&joined) {
        extra.push("DTS:X");
    }
    if decoder_text.contains("HDR10") && !decoder_text.contains("HDR10+") && REFINE_HDR10_PLUS.is_match(&joined) {
        extra.push("HDR10+");
    }
    if extra.is_empty() {
        return decoder_text.to_string();
    }
    format!("{decoder_text} {}", extra.join(" "))
}
