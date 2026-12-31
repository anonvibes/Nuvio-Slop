//! Ports of the Kotlin MpvErrorLogTest and NativePlayerErrorsTest. The codec-context case is
//! Android only.

use super::*;
use crate::player_settings::mpv_error_message;

const ERROR: i32 = 20;
const WARN: i32 = 30;
const INFO: i32 = 40;
const VERBOSE: i32 = 50;

const BLOCKED: &str = "The stream source is blocked or restricted. Try a different source.";

fn direct(file: &str, log: Option<&str>, status: &str) -> String {
    mpv_direct_error_message(Some(file), log, "Playback error", "", status)
}

#[test]
fn hotlink_block_shows_the_http_status_and_reason() {
    let log = MpvErrorLog::default();
    log.on_log("ffmpeg", WARN, "https: HTTP error 403 Forbidden");
    log.on_log("cplayer", ERROR, "Failed to open https://pixeldrain.dev/api/file/x?download.");
    log.on_log("ytdl_hook", ERROR, "Subprocess failed: init");
    log.on_log("ytdl_hook", ERROR, "youtube-dl failed: not found or not enough permissions");
    assert_eq!(mpv_http_status_code(log.log_line().as_deref()), Some(403));
    assert_eq!(
        mpv_end_file_error_message(-13, log.log_line().as_deref()),
        format!("{BLOCKED}\n\nHTTP 403 Forbidden [loading failed]")
    );
}

#[test]
fn log_gate_keeps_causes_and_drops_noise() {
    let log = MpvErrorLog::default();
    log.on_log("cplayer", WARN, "Timestamp discontinuity");
    log.on_log("cplayer", INFO, "fps 23.976");
    log.on_log("cplayer", VERBOSE, "verbose detail");
    assert_eq!(log.log_line(), None);
    log.on_log("vd", WARN, "Hardware decoding of hevc is not supported");
    log.on_log("cplayer", INFO, "VO: [gpu] 1920x1080 yuv420p");
    assert_eq!(
        log.log_line().as_deref(),
        Some("[vd] Hardware decoding of hevc is not supported\n[cplayer] VO: [gpu] 1920x1080 yuv420p")
    );
}

#[test]
fn direct_error_shows_http_cause_without_url() {
    let message = mpv_direct_error_message(
        Some("loading failed"),
        Some("[ffmpeg] https: HTTP error 428 \n[stream] Failed to open https://example.com/video.mp4?psig=secret\n[ytdl_hook] Subprocess failed: init"),
        "Playback error",
        &format!("\n\n{BLOCKED}"),
        "",
    );
    assert_eq!(message, format!("{BLOCKED}\n\nHTTP 428 [loading failed]"));
}

#[test]
fn direct_error_keeps_decoder_detail() {
    assert_eq!(
        direct(
            "video output initialization failed",
            Some("[vd] Could not open codec.\n[cplayer] Could not initialize video chain.\n[vo/gpu/libplacebo] Failed (re)creating swapchain!\n[ffmpeg] hevc @ 0x55aa: No decoder available for hardware decoding\n[ytdl_hook] Subprocess failed: init"),
            "",
        ),
        "video output initialization failed\nCould not open codec.\nFailed (re)creating swapchain!\nhevc: No decoder available for hardware decoding"
    );
    let status = "This stream uses a format your device may not support. Try a different source. [video output initialization failed]";
    assert_eq!(
        direct(
            "video output initialization failed",
            Some("[vd] Could not open codec.\n[ffmpeg] hevc: No decoder available for hardware decoding\nmp4, video hevc, 1920x1080, yuv420p10, hwdec mediacodec"),
            status,
        ),
        format!("{status}\n\nvideo output initialization failed\nCould not open codec.\nhevc: No decoder available for hardware decoding\nmp4, video hevc, 1920x1080, yuv420p10, hwdec mediacodec")
    );
}

#[test]
fn direct_error_shows_open_and_format_causes() {
    for (file, log, expected) in [
        (
            "loading failed",
            "[cplayer] VO: [gpu] 1920x1080 yuv420p\n[vd] Using hardware decoding (mediacodec).",
            "loading failed\nVO: [gpu] 1920x1080 yuv420p\nUsing hardware decoding (mediacodec).",
        ),
        ("loading failed", "[stream] Failed to open\n[ffmpeg] Connection refused", "loading failed\nConnection refused"),
        (
            "unrecognized file format",
            "[lavf] Invalid data found when processing input",
            "unrecognized file format\nInvalid data found when processing input",
        ),
        (
            "audio output initialization failed",
            "[ao] Failed to initialize audio driver 'audiotrack'\n[cplayer] Could not open/initialize audio device -> no sound.",
            "audio output initialization failed\nFailed to initialize audio driver 'audiotrack'",
        ),
    ] {
        assert_eq!(direct(file, Some(log), ""), expected);
    }
}

#[test]
fn file_errors_stay_under_the_explanation() {
    for file in [
        "loading failed",
        "audio output initialization failed",
        "video output initialization failed",
        "unrecognized file format",
        "no audio or video data played",
        "not supported",
        "something happened",
    ] {
        let message = direct(file, None, "Existing explanation");
        assert!(message.starts_with(&format!("Existing explanation\n\n{file}")), "{message}");
    }
    assert_eq!(direct("audio output initialization failed", None, ""), "audio output initialization failed");
}

#[test]
fn explanation_separates_format_invalid_content_and_open_failure() {
    let format = mpv_error_message(Some("video output initialization failed"), Some("[vd] Could not open codec."));
    assert!(format.starts_with("This stream uses a format"), "{format}");
    let invalid = mpv_error_message(Some("unrecognized file format"), None);
    assert!(invalid.starts_with("Source error:"), "{invalid}");
    let open = mpv_error_message(Some("loading failed"), None);
    assert!(open.starts_with("The stream server is currently unavailable"), "{open}");
}

#[test]
fn warn_lines_keep_codec_reasons() {
    for (prefix, text) in [
        ("vd", "Hardware decoding of hevc is not supported"),
        ("ffmpeg/video", "h264_mediacodec: Failed to initialize decoder"),
        ("vo/gpu/libplacebo", "Failed (re)creating swapchain!"),
        ("cplayer", "Could not initialize video chain."),
        ("vd", "Error while decoding frame!"),
        ("mkv", "EBML header parsing failed"),
        ("ffmpeg", "certificate verify failed"),
        ("autoconvert", "can't find video conversion for yuv420p10"),
    ] {
        assert!(warn_line_is_useful(prefix, text), "{text}");
    }
    for (prefix, text) in [
        ("cplayer", "Timestamp discontinuity"),
        ("ffmpeg", "Queue overflow"),
        ("stream", "Failed to open"),
        ("ytdl_hook", "codec not supported"),
    ] {
        assert!(!warn_line_is_useful(prefix, text), "{text}");
    }
    assert!(info_line_is_useful("VO: [gpu] 1920x1080 yuv420p"));
    assert!(info_line_is_useful("Using hardware decoding (mediacodec)."));
    assert!(!info_line_is_useful("fps 23.976"));
}

#[test]
fn remembered_log_keeps_the_cause() {
    let mut remembered = "[ffmpeg] Connection refused".to_string();
    for index in 0..8 {
        remembered = remember_mpv_error_log(Some(&remembered), &format!("[cplayer] packet {index}"));
    }
    assert!(direct("loading failed", Some(&remembered), "").contains("Connection refused"));

    let mut remembered = remember_mpv_error_log(None, "[ffmpeg] https: HTTP error 428");
    for line in [
        "[stream] Failed to open",
        "[ytdl_hook] Subprocess failed: init",
        "[ytdl_hook] youtube-dl failed: not found or not enough permissions",
        "[cplayer] loading failed",
    ] {
        remembered = remember_mpv_error_log(Some(&remembered), line);
    }
    assert_eq!(direct("loading failed", Some(&remembered), ""), "HTTP 428 [loading failed]");
}

#[test]
fn error_codes_and_diagnostic_lines() {
    assert_eq!(mpv_error_text(-13), "loading failed");
    assert_eq!(mpv_error_text(-99), "mpv error -99");
    assert_eq!(
        mpv_diagnostic_log_line("ffmpeg", 20, "https: HTTP error 502 Bad Gateway https://cdn.example.com/v.mkv?psig=secret\n").as_deref(),
        Some("mpv_log level=20 prefix=ffmpeg message=https: HTTP error 502 Bad Gateway <url>")
    );
    assert_eq!(mpv_diagnostic_log_line("cplayer", 40, "VO: [gpu-next] 3840x2160 yuv420p10\n"), None);
    assert_eq!(mpv_diagnostic_log_line("stream", 30, "\n"), None);
}

#[test]
fn end_file_error_ignores_deprecation_and_ytdl_lines() {
    let log = MpvErrorLog::default();
    log.on_log("cplayer", 30, "Warning: option --vd-lavc-software-fallback was replaced with --hwdec-software-fallback and might be removed in the future.\n");
    log.on_log("ffmpeg", 30, "https: HTTP error 502 Bad Gateway\n");
    log.on_log("stream", 20, "Failed to open https://pengu.example/direct/abc.\n");
    log.on_log("ytdl_hook", 20, "ERROR: [generic] Unable to download webpage: HTTP Error 502: Bad Gateway (caused by <HTTPError 502: Bad Gateway>)\n");
    log.on_log("ytdl_hook", 20, "youtube-dl failed: unexpected error occurred\n");
    let message = mpv_end_file_error_message(-13, log.log_line().as_deref());
    assert!(message.contains("HTTP 502 Bad Gateway [loading failed]"), "{message}");
    assert!(!message.contains("software-fallback"), "{message}");
    assert!(!message.to_lowercase().contains("ytdl"), "{message}");
    assert!(!message.contains("pengu.example"), "{message}");
}
