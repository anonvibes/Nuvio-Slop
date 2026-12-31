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

#[cfg(test)]
mod tests {
    //! PlaybackMatchTextTest.kt
    use super::*;
    use crate::player_settings::mpv_media_info;
    use crate::streams::{StreamBadgeFilter, StreamBadgeImport, StreamBadgeMatcher, StreamBadgeRules};

    fn grouped(name: &str, pattern: &str, image_url: &str, group_id: &str) -> StreamBadgeFilter {
        StreamBadgeFilter {
            name: name.to_string(),
            pattern: pattern.to_string(),
            image_url: image_url.to_string(),
            group_id: group_id.to_string(),
            is_enabled: true,
            ..Default::default()
        }
    }

    fn filter(name: &str, pattern: &str) -> StreamBadgeFilter {
        grouped(name, pattern, &format!("https://example.com/{name}.png"), "")
    }

    fn pack(source_url: &str, filters: Vec<StreamBadgeFilter>) -> StreamBadgeImport {
        StreamBadgeImport { source_url: source_url.to_string(), filters, groups: Vec::new(), is_active: true }
    }

    fn rules(filters: Vec<StreamBadgeFilter>) -> StreamBadgeRules {
        StreamBadgeRules { imports: vec![pack("https://example.com/badges.json", filters)] }
    }

    fn matched_names(info: &PlayerMediaInfo, languages: &[String]) -> Vec<String> {
        let filters = StreamBadgeMatcher::compile(&rules(vec![
            filter("4K", r"(?i)\b(2160p|4k)\b"),
            filter("WebDL", r"(?i)\bweb[-. ]?dl\b"),
            filter("Vision", r"(?i)\b(dv|dovi|dolby[ .]?vision)\b"),
            filter("HDR", r"(?i)\bhdr(10)?\b"),
            filter("10bit", r"(?i)\b10[ -]?bit\b"),
            filter("HEVC", r"(?i)\b(hevc|[xh][ .]?265)\b"),
            filter("Atmos", r"(?i)\batmos\b"),
            filter("English", r"(?i)\b(eng|english)\b"),
        ]));
        StreamBadgeMatcher::matched_badges_for(&[playback_match_text(info, languages)], &filters)
            .into_iter()
            .map(|it| it.name)
            .collect()
    }

    fn player_names(playback: &str, filenames: &[&str], filters: Vec<StreamBadgeFilter>) -> Vec<String> {
        let filters = StreamBadgeMatcher::compile(&rules(filters));
        let filenames: Vec<String> = filenames.iter().map(|it| it.to_string()).collect();
        StreamBadgeMatcher::matched_player_badges(Some(playback), &filenames, &filters)
            .into_iter()
            .map(|it| it.name)
            .collect()
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|it| it.to_string()).collect()
    }

    #[test]
    fn matches_what_is_playing() {
        let info = PlayerMediaInfo {
            video_codec: Some("HEVC".to_string()),
            video_width: Some(3840),
            video_height: Some(1600),
            audio_codec: Some("E-AC-3-JOC".to_string()),
            audio_channels: Some(6),
            hdr: strings(&["DV", "HDR10"]),
            bit_depth: Some(10),
            ..Default::default()
        };
        assert_eq!(
            matched_names(&info, &strings(&["eng"])),
            strings(&["4K", "Vision", "HDR", "10bit", "HEVC", "Atmos", "English"])
        );
    }

    #[test]
    fn skips_badges_the_playback_does_not_have() {
        let info = PlayerMediaInfo {
            video_codec: Some("AVC".to_string()),
            video_width: Some(1920),
            video_height: Some(1080),
            audio_codec: Some("AAC".to_string()),
            audio_channels: Some(2),
            ..Default::default()
        };
        assert!(matched_names(&info, &[]).is_empty());
        assert!(matched_names(&PlayerMediaInfo::default(), &[]).is_empty());
    }

    #[test]
    fn reads_atmos_from_the_audio_profile() {
        let info = PlayerMediaInfo {
            audio_codec: Some("TrueHD".to_string()),
            audio_profiles: strings(&["Dolby TrueHD + Dolby Atmos"]),
            ..Default::default()
        };
        assert_eq!(matched_names(&info, &[]), strings(&["Atmos"]));
    }

    #[test]
    fn uses_the_pack_chosen_for_the_player() {
        let both = StreamBadgeRules {
            imports: vec![
                pack("https://example.com/stream.json", vec![filter("Stream4K", "\u{2063}\u{200b}\u{2063}")]),
                pack("https://example.com/player.json", vec![filter("Player4K", r"(?i)\b2160p\b")]),
            ],
        }
        .normalized();
        let info = PlayerMediaInfo { video_width: Some(3840), video_height: Some(2160), ..Default::default() };
        let text = playback_match_text(&info, &[]);
        let names_for = |source: &str| -> Vec<String> {
            let filters = StreamBadgeMatcher::compile(&both.for_player(source));
            StreamBadgeMatcher::matched_badges_for(&[text.clone()], &filters).into_iter().map(|it| it.name).collect()
        };
        assert!(names_for("").is_empty());
        assert_eq!(names_for("https://example.com/player.json"), strings(&["Player4K"]));
        assert!(names_for("https://example.com/removed.json").is_empty());
    }

    #[test]
    fn a_german_label_is_not_dts_hd_master_audio() {
        let info = mpv_media_info(&|name: &str| match name {
            "current-tracks/audio/codec" => Some("dts".to_string()),
            "current-tracks/audio/codec-profile" => Some("DTS-HD HRA".to_string()),
            "audio-params/channel-count" => Some("8".to_string()),
            _ => None,
        });
        let text = playback_match_text(&info, &strings(&["ger", "German"]));
        assert!(!text.contains("DTS-HD MA"));
        assert!(text.contains("DTS-HD"));
    }

    #[test]
    fn dts_hd_ma_and_dts_x_both_appear() {
        let info = PlayerMediaInfo {
            audio_codec: Some("DTS".to_string()),
            audio_profiles: strings(&["DTS-HD MA", "DTS:X"]),
            audio_channels: Some(8),
            ..Default::default()
        };
        let text = playback_match_text(&info, &[]);
        assert!(text.contains("DTS-HD MA"));
        assert!(text.contains("DTS:X"));
    }

    #[test]
    fn bit_depth_comes_from_the_decoded_format_not_the_surface() {
        let depth = |properties: &[(&str, &str)]| {
            mpv_media_info(&|name: &str| properties.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string()))
                .bit_depth
        };
        assert_eq!(depth(&[("video-params/pixelformat", "d3d11"), ("video-params/hw-pixelformat", "p010")]), Some(10));
        assert_eq!(depth(&[("video-params/pixelformat", "nv12")]), None);
        for format in ["yuv420p10", "p210", "y410"] {
            assert_eq!(depth(&[("video-params/pixelformat", format)]), Some(10), "{format}");
        }
    }

    #[test]
    fn pcm_variants_map_to_pcm() {
        let info = mpv_media_info(&|name: &str| (name == "current-tracks/audio/codec").then(|| "pcm_s24le".to_string()));
        assert_eq!(info.audio_codec.as_deref(), Some("PCM"));
    }

    #[test]
    fn a_group_the_decoder_covers_ignores_the_filename() {
        let names = player_names(
            "DD+ 5.1 English",
            &["Movie.POL.ENG.WebDL.mkv"],
            vec![
                grouped("English", r"(?i)\benglish\b", "eng.png", "Language"),
                grouped("Polish", r"(?i)\bpol\b", "pol.png", "Language"),
                grouped("WebDL", r"(?i)\bweb[-.]?dl\b", "webdl.png", "Source"),
            ],
        );
        assert!(names.contains(&"English".to_string()));
        assert!(!names.contains(&"Polish".to_string()));
        assert!(names.contains(&"WebDL".to_string()));
    }

    #[test]
    fn the_filename_only_adds_what_the_decoder_supports() {
        let atmos = refine_playback_text("DD+ DDP EAC3 5.1", &strings(&["Movie.2160p.DDP5.1.Atmos.mkv"]));
        assert!(atmos.contains("Atmos"));
        let dts_x = refine_playback_text("DTS DTS-HD 7.1", &strings(&["Movie.2160p.DTS-X.mkv"]));
        assert!(dts_x.contains("DTS:X"));
        let aac = refine_playback_text("AAC 2.0", &strings(&["Movie.Atmos.mkv"]));
        assert!(!aac.contains("Atmos"));
    }

    #[test]
    fn badges_keep_the_pack_order_with_a_shared_image() {
        let names = player_names(
            "HEVC 2160p",
            &["Movie.Remux.mkv"],
            vec![
                grouped("Remux", r"(?i)\bremux\b", "remux.png", ""),
                grouped("HEVC", r"(?i)\bhevc\b", "hevc.png", ""),
                grouped("HEVC-alt", r"(?i)\bh\.?265\b", "hevc.png", ""),
            ],
        );
        assert_eq!(names[0], "Remux");
        assert_eq!(names[1], "HEVC");
    }
}
