//! Port of the Kotlin PlayerLiveStatsTest.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::player_settings::*;

/// mpv's string forms for a 4K HDR10 file over HTTP.
const HDR10_STREAM: &[(&str, &str)] = &[
    ("container-fps", "23.976024"),
    ("estimated-vf-fps", "23.975986"),
    ("display-fps", "59.940060"),
    ("video-bitrate", "18234567.500000"),
    ("audio-bitrate", "640000.000000"),
    ("hwdec-current", "d3d11va"),
    ("current-vo", "gpu-next"),
    ("current-gpu-context", "d3d11"),
    ("gpu-api", "auto"),
    ("video-params/pixelformat", "d3d11"),
    ("video-params/hw-pixelformat", "p010"),
    ("video-params/primaries", "bt.2020"),
    ("video-params/gamma", "pq"),
    ("video-params/colorlevels", "limited"),
    ("video-params/sig-peak", "4.926108"),
    ("video-params/min-luma", "0.005000"),
    ("video-params/max-luma", "1000.000000"),
    ("video-params/max-cll", "1000.000000"),
    ("video-params/max-fall", "400.000000"),
    ("video-out-params/primaries", "bt.709"),
    ("video-out-params/gamma", "bt.1886"),
    ("video-out-params/colorlevels", "full"),
    ("decoder-frame-drop-count", "2"),
    ("frame-drop-count", "10"),
    ("vo-delayed-frame-count", "1"),
    ("avsync", "0.012345"),
    ("current-ao", "wasapi"),
    ("audio-out-params/samplerate", "48000"),
    ("audio-out-params/hr-channels", "5.1(side)"),
    ("audio-out-params/channel-count", "6"),
    ("audio-out-params/format", "floatp"),
    ("demuxer-cache-duration", "34.215000"),
    ("cache-speed", "4404019"),
    (
        "demuxer-cache-state",
        r#"{"seekable-ranges":[{"start":0.000000,"end":46.215000}],"bof-cached":true,"eof-cached":false,"fw-bytes":125829120,"file-cache-bytes":0,"cache-end":46.215000,"reader-pts":12.000000,"cache-duration":34.215000,"raw-input-rate":4404019,"total-bytes":157286400,"underrun":false,"idle":false}"#,
    ),
    ("demuxer-via-network", "yes"),
    ("file-format", "mkv"),
    ("file-size", "4831838208"),
    ("chapter", "2"),
    ("chapters", "12"),
];

/// A local 1080p SDR file decoded on the CPU.
const SDR_LOCAL_FILE: &[(&str, &str)] = &[
    ("container-fps", "24.000000"),
    ("display-fps", "60.000000"),
    ("hwdec-current", "no"),
    ("current-vo", "gpu-next"),
    ("gpu-api", "auto"),
    ("video-params/pixelformat", "yuv420p"),
    ("video-params/primaries", "bt.709"),
    ("video-params/gamma", "bt.1886"),
    ("video-params/colorlevels", "limited"),
    ("video-params/sig-peak", "1.000000"),
    ("video-params/max-luma", ""),
    ("frame-drop-count", "0"),
    ("decoder-frame-drop-count", "0"),
    ("avsync", "-0.000412"),
    ("cache-speed", "0"),
    ("demuxer-via-network", "no"),
    ("chapter", "-1"),
    ("chapters", "0"),
    ("file-format", "mp4"),
];

fn stats(properties: &[(&str, &str)]) -> PlayerLiveStats {
    let map: HashMap<&str, &str> = properties.iter().copied().collect();
    mpv_live_stats(&|name: &str| map.get(name).map(|v| v.to_string()))
}

fn rows(stats: &PlayerLiveStats) -> Vec<StreamInfoLiveRow> {
    stream_info_live_rows(stats, &HashSet::new())
}

fn value(rows: &[StreamInfoLiveRow], key: StreamInfoLiveKey) -> Option<&str> {
    rows.iter().find(|r| r.key == key).map(|r| r.value.as_str())
}

#[test]
fn parses_hdr10_strings() {
    let stats = stats(HDR10_STREAM);
    assert_eq!(stats.container_fps, Some(23.976024));
    assert_eq!(stats.video_bitrate, Some(18_234_568));
    assert_eq!(stats.gpu_api.as_deref(), Some("d3d11"));
    assert_eq!(
        stats.source_colour,
        MpvColourParams {
            primaries: Some("bt.2020".to_string()),
            gamma: Some("pq".to_string()),
            levels: Some("limited".to_string()),
            sig_peak: Some(4.926108),
            min_luma: Some(0.005),
            max_luma: Some(1000.0),
            max_cll: Some(1000.0),
            max_fall: Some(400.0),
        }
    );
    assert_eq!(stats.output_colour.primaries.as_deref(), Some("bt.709"));
    assert_eq!(stats.cache_bytes, Some(157_286_400));
    assert_eq!(stats.via_network, Some(true));
    assert_eq!(stats.chapter, Some(2));
}

#[test]
fn hdr10_rows() {
    use StreamInfoLiveKey as K;
    let rows = rows(&stats(HDR10_STREAM));
    for (key, expected) in [
        (K::OutputFrameRate, "23.976 fps"),
        (K::DisplayRefresh, "59.94 Hz"),
        (K::Renderer, "gpu-next (d3d11)"),
        (K::PixelFormat, "p010 (d3d11)"),
        (K::Colour, "BT.2020 \u{b7} PQ"),
        (K::OutputColour, "BT.709 \u{b7} BT.1886"),
        (K::MasteringLuminance, "0.005\u{2013}1000 cd/m\u{b2}"),
        (K::ContentLight, "1000 / 400 cd/m\u{b2}"),
        (K::DecoderDrops, "2"),
        (K::OutputDrops, "10"),
        (K::DelayedFrames, "1"),
        (K::AvSync, "+12.3 ms"),
        (K::AudioBitrate, "640 kbps"),
        (K::AudioOutput, "wasapi"),
        (K::AudioOutputFormat, "48 kHz \u{b7} 5.1(side) \u{b7} floatp"),
        (K::BufferAhead, "34.2 s"),
        (K::CacheSize, "150 MB"),
        (K::DownloadSpeed, "4.2 MB/s"),
        (K::Container, "mkv"),
        (K::FileSize, "4.5 GB"),
        (K::Chapter, "3 / 12"),
    ] {
        assert_eq!(value(&rows, key), Some(expected), "{key:?}");
    }
    assert_eq!(rows.iter().find(|r| r.key == K::ColourRange).and_then(|r| r.word), Some(StreamInfoLiveWord::LevelsLimited));
    assert_eq!(value(&rows, K::SignalPeak), None);
    let keys: Vec<usize> = rows.iter().map(|r| r.key as usize).collect();
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    assert_eq!(keys, sorted);
}

#[test]
fn sdr_local_file_has_no_hdr_rows() {
    use StreamInfoLiveKey as K;
    let stats = stats(SDR_LOCAL_FILE);
    let rows = rows(&stats);
    assert_eq!(stats.source_colour.max_luma, None);
    assert_eq!(stats.gpu_api, None);
    assert_eq!(value(&rows, K::Renderer), Some("gpu-next"));
    assert_eq!(value(&rows, K::PixelFormat), Some("yuv420p"));
    assert_eq!(value(&rows, K::Colour), Some("BT.709 \u{b7} BT.1886"));
    assert_eq!(value(&rows, K::AvSync), Some("\u{2212}0.4 ms"));
    for key in [
        K::MasteringLuminance,
        K::ContentLight,
        K::SignalPeak,
        K::DownloadSpeed,
        K::Chapter,
        K::OutputFrameRate,
        K::OutputColour,
        K::CacheSize,
    ] {
        assert_eq!(value(&rows, key), None, "{key:?} should be absent");
    }
}

#[test]
fn hlg_shows_signal_peak() {
    let rows = rows(&stats(&[
        ("video-params/primaries", "bt.2020"),
        ("video-params/gamma", "hlg"),
        ("video-params/sig-peak", "4.926108"),
    ]));
    assert_eq!(value(&rows, StreamInfoLiveKey::Colour), Some("BT.2020 \u{b7} HLG"));
    assert_eq!(value(&rows, StreamInfoLiveKey::SignalPeak), Some("4.9\u{d7}"));
    assert_eq!(value(&rows, StreamInfoLiveKey::MasteringLuminance), None);
}

#[test]
fn unavailable_and_garbage_values_are_dropped() {
    for blank in [None, Some(""), Some("  ")] {
        assert_eq!(mpv_live_stats(&|_: &str| blank.map(str::to_string)), PlayerLiveStats::default());
    }
    assert!(rows(&PlayerLiveStats::default()).is_empty());
    assert_eq!(
        stats(&[
            ("container-fps", "nan"),
            ("display-fps", "0.000000"),
            ("video-bitrate", "-1"),
            ("file-size", "abc"),
            ("video-params/primaries", "auto"),
        ]),
        PlayerLiveStats::default()
    );
}

#[test]
fn cache_bytes_and_node_numbers() {
    assert_eq!(stats(&[("demuxer-cache-state", r#"{"fw-bytes":125829120}"#)]).cache_bytes, Some(125_829_120));
    assert_eq!(
        stats(&[("demuxer-cache-state", "not json"), ("demuxer-cache-state/fw-bytes", "2048")]).cache_bytes,
        Some(2048)
    );
    assert_eq!(stats(&[("demuxer-cache-state", "{}")]).cache_bytes, None);

    let both = r#"{"fw-bytes":123,"total-bytes":456}"#;
    assert_eq!(mpv_node_number(Some(both), "fw-bytes"), Some(123.0));
    assert_eq!(mpv_node_number(Some(both), "total-bytes"), Some(456.0));
    assert_eq!(mpv_node_number(Some(r#"{"total-bytes":1.5e9}"#), "total-bytes"), Some(1.5e9));
    assert_eq!(mpv_node_number(Some("fw-bytes=7,total-bytes=9"), "fw-bytes"), Some(7.0));
    assert_eq!(mpv_node_number(None, "fw-bytes"), None);
    assert_eq!(mpv_node_number(Some(r#"{"underrun":false}"#), "fw-bytes"), None);
}

#[test]
fn rows_that_had_a_value_stay() {
    let first = stats(HDR10_STREAM);
    let sticky = next_stream_info_live_keys(&first, &HashSet::new());
    assert!(sticky.contains(&StreamInfoLiveKey::DownloadSpeed));
    assert!(sticky.contains(&StreamInfoLiveKey::AvSync));

    let later = PlayerLiveStats { download_bytes_per_second: None, av_sync_seconds: None, ..first.clone() };
    let sticky_rows = stream_info_live_rows(&later, &sticky);
    let keys = |rows: &[StreamInfoLiveRow]| rows.iter().map(|r| r.key).collect::<Vec<_>>();
    assert_eq!(keys(&sticky_rows), keys(&rows(&first)));
    assert_eq!(value(&sticky_rows, StreamInfoLiveKey::DownloadSpeed), Some(STREAM_INFO_LIVE_PLACEHOLDER));
    assert_eq!(value(&rows(&later), StreamInfoLiveKey::DownloadSpeed), None);
    assert_eq!(next_stream_info_live_keys(&later, &sticky), sticky);
}

#[test]
fn keeps_last_known_values() {
    let previous = stats(HDR10_STREAM);
    let next = PlayerLiveStats {
        video_bitrate: None,
        container_fps: None,
        hwdec_current: None,
        decoder_drops: Some(3),
        ..previous.clone()
    };
    let kept = next.keeping_last_known(Some(&previous));
    assert_eq!(kept.video_bitrate, previous.video_bitrate);
    assert_eq!(kept.container_fps, previous.container_fps);
    assert_eq!(kept.hwdec_current, previous.hwdec_current);
    assert_eq!(kept.decoder_drops, Some(3));
    assert_eq!(next.keeping_last_known(None), next);
    let newer = PlayerLiveStats { video_bitrate: Some(19_000_000), ..next };
    assert_eq!(newer.keeping_last_known(Some(&previous)).video_bitrate, Some(19_000_000));
}

#[test]
fn formats_values() {
    assert_eq!(format_live_bytes(0), "0 B");
    assert_eq!(format_live_bytes(512), "512 B");
    assert_eq!(format_live_bytes(2048), "2 KB");
    assert_eq!(format_live_bytes(1_572_864), "1.5 MB");
    assert_eq!(format_live_bytes(1_073_741_824), "1 GB");
    assert_eq!(format_av_sync(0.00001), "0 ms");
    assert_eq!(format_av_sync(-0.004), "\u{2212}4 ms");
    assert_eq!(format_live_bitrate(950), "950 bps");
    assert_eq!(format_live_bitrate(5_000_000), "5 Mbps");
    assert_eq!(format_live_decimal(23.976024, 3), "23.976");
    assert_eq!(format_live_decimal(-1.5, 1), "-1.5");
    assert_eq!(format_live_decimal(0.005, 4), "0.005");
    assert_eq!(format_live_decimal(999.6, 0), "1000");
    assert_eq!(mpv_colour_name("gamma2.2"), "\u{3b3} 2.2");
    assert_eq!(mpv_colour_name("unknown-token"), "unknown-token");
}

#[test]
fn lease_runs_out_unless_renewed() {
    let mut lease = StreamInfoLiveLease::new(Duration::from_secs(2));
    assert!(!lease.is_held());
    lease.renew();
    assert!(lease.is_held());
    lease.end();
    assert!(!lease.is_held());

    let mut short = StreamInfoLiveLease::new(Duration::from_millis(20));
    short.renew();
    std::thread::sleep(Duration::from_millis(60));
    assert!(!short.is_held());
}
