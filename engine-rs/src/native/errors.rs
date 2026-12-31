//! mpv error text: NativePlayerErrors.kt and the desktop-relevant half of commonMain MpvErrorLog.kt.
//! Keep in step with those files (NuvioTV builds the same message).

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::{Regex, RegexBuilder};

use crate::player_settings::{http_status_explanation, mpv_error_message};

const MPV_ERROR_LOG_LINES: usize = 6;
const MPV_LOG_LEVEL_ERROR: i32 = 20;
const MPV_LOG_LEVEL_WARN: i32 = 30;
const MPV_LOG_LEVEL_INFO: i32 = 40;

fn ci(pattern: &str) -> Regex {
    RegexBuilder::new(pattern).case_insensitive(true).build().expect("valid regex")
}

static HTTP_ERROR: Lazy<Regex> = Lazy::new(|| ci(r"HTTP error (\d{3})(?:\s+(.+))?"));
static URL: Lazy<Regex> = Lazy::new(|| Regex::new(r"https?://\S+").unwrap());
static DEPRECATION: Lazy<Regex> = Lazy::new(|| ci("was replaced with|is deprecated"));
static FFMPEG_ADDR: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s*@\s*0x[0-9a-fA-F]+").unwrap());
static BRACKET_PREFIX: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\[[^\]]+]\s*").unwrap());
static DIAGNOSTIC: Lazy<Regex> =
    Lazy::new(|| ci("codec|decoder|hwdec|mediacodec|hwaccel|profile|pix_fmt|pixel format|unsupported|not supported"));
static INFO_CAUSE: Lazy<Regex> = Lazy::new(|| {
    ci("^VO:|^AO:|selected video codec|selected audio codec|using hardware decoding|falling back to software")
});
static OUTPUT_CAUSE: Lazy<Regex> = Lazy::new(|| {
    ci(concat!(
        "video chain|audio chain|swapchain|cannot convert|could not initialize|failed to initialize|failed \\(re\\)creating|hw format|no video|no sound|no audio|",
        "connection refused|timed out|timeout|handshake|invalid data|unknown format|recognize file format|protocol not found|i/o error|input/output error|",
        "decoding frame|certificate|moov atom|ebml|avformat_open_input|initcheck|name resolution|unreachable|permission denied|video conversion"
    ))
});

pub fn mpv_error_text(code: i32) -> String {
    match code {
        -13 => "loading failed".into(),
        -14 => "audio output initialization failed".into(),
        -15 => "video output initialization failed".into(),
        -16 => "no audio or video data played".into(),
        -17 => "unrecognized file format".into(),
        -18 => "not supported".into(),
        -19 => "operation not implemented".into(),
        -20 => "something happened".into(),
        _ => format!("mpv error {code}"),
    }
}

/// The mpv log lines behind a failed load (MpvErrorLog).
#[derive(Default)]
pub struct MpvErrorLog {
    log_line: Mutex<Option<String>>,
}

impl MpvErrorLog {
    pub fn on_log(&self, prefix: &str, level: i32, text: &str) {
        let is_http = HTTP_ERROR.is_match(text);
        if level > MPV_LOG_LEVEL_INFO || DEPRECATION.is_match(text) {
            return;
        }
        let is_info = level > MPV_LOG_LEVEL_WARN;
        if is_info && !info_line_is_useful(text) {
            return;
        }
        if !is_info && level > MPV_LOG_LEVEL_ERROR && !is_http && !warn_line_is_useful(prefix, text) {
            return;
        }
        let body: String = URL.replace_all(text, "").trim().chars().take(300).collect();
        if body.is_empty() {
            return;
        }
        let line = if prefix.trim().is_empty() { body } else { format!("[{}] {body}", prefix.trim()) };
        let mut current = self.log_line.lock();
        *current = Some(remember_mpv_error_log(current.as_deref(), &line));
    }

    pub fn log_line(&self) -> Option<String> {
        self.log_line.lock().clone()
    }
}

pub fn mpv_http_status_code(log_line: Option<&str>) -> Option<i32> {
    let captures = HTTP_ERROR.captures(log_line?)?;
    let code: i32 = captures.get(1)?.as_str().parse().ok()?;
    (100..=599).contains(&code).then_some(code)
}

fn warn_line_is_useful(prefix: &str, text: &str) -> bool {
    !prefix.to_lowercase().contains("ytdl_hook") && log_text_is_cause(text)
}

fn log_text_is_cause(text: &str) -> bool {
    DIAGNOSTIC.is_match(text) || OUTPUT_CAUSE.is_match(text) || info_line_is_useful(text)
}

fn info_line_is_useful(text: &str) -> bool {
    INFO_CAUSE.is_match(text.trim())
}

fn is_hook(line: &str) -> bool {
    line.to_lowercase().contains("ytdl_hook")
}

pub fn remember_mpv_error_log(current: Option<&str>, line: &str) -> String {
    let mut lines: Vec<String> = current
        .map(|c| c.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
        .unwrap_or_default();
    let has_player_http = lines.iter().any(|l| HTTP_ERROR.is_match(l) && !is_hook(l));
    if is_hook(line) && has_player_http {
        return current.unwrap_or_default().to_string();
    } else if HTTP_ERROR.is_match(line) {
        lines.retain(|l| !HTTP_ERROR.is_match(l));
        lines.insert(0, line.to_string());
    } else if !lines.iter().any(|l| l.eq_ignore_ascii_case(line)) {
        lines.push(line.to_string());
    }
    let http: Vec<&String> = lines.iter().filter(|l| HTTP_ERROR.is_match(l)).collect();
    let pinned: Vec<&String> =
        lines.iter().filter(|l| log_text_is_cause(l) && !HTTP_ERROR.is_match(l)).take(MPV_ERROR_LOG_LINES).collect();
    let other: Vec<&String> =
        lines.iter().filter(|l| !HTTP_ERROR.is_match(l) && !log_text_is_cause(l) && !is_hook(l)).collect();
    let hook: Vec<&String> = lines.iter().filter(|l| is_hook(l)).collect();
    let room = MPV_ERROR_LOG_LINES.saturating_sub(pinned.len());
    let detail: Vec<&String> = if !http.is_empty() || !pinned.is_empty() || !other.is_empty() {
        pinned.into_iter().chain(other.iter().skip(other.len().saturating_sub(room)).copied()).collect()
    } else {
        hook.iter().skip(hook.len().saturating_sub(MPV_ERROR_LOG_LINES)).copied().collect()
    };
    http.into_iter().chain(detail).cloned().collect::<Vec<_>>().join("\n")
}

fn display_detail(line: &str) -> Option<String> {
    if HTTP_ERROR.is_match(line) || is_hook(line) {
        return None;
    }
    let stripped = URL.replace_all(line, "");
    let stripped = BRACKET_PREFIX.replace(&stripped, "");
    let stripped = FFMPEG_ADDR.replace_all(&stripped, "");
    let stripped = stripped.trim().trim_end_matches(['?', ':', '-']).trim().to_string();
    (!stripped.is_empty() && !stripped.contains("://")).then_some(stripped)
}

fn detail_is_generic(detail: &str) -> bool {
    detail.eq_ignore_ascii_case("Failed to open") || detail.eq_ignore_ascii_case("loading failed")
}

fn detail_is_wrapper(detail: &str) -> bool {
    detail_is_generic(detail)
        || [
            "Could not initialize video chain.",
            "Could not initialize video chain",
            "Video: no video",
            "Could not open/initialize audio device -> no sound.",
            "Could not open/initialize audio device -> no sound",
        ]
        .iter()
        .any(|w| detail.eq_ignore_ascii_case(w))
}

fn file_error_heads_cause(file_error: &str) -> bool {
    [
        "loading failed",
        "audio output initialization failed",
        "video output initialization failed",
        "unrecognized file format",
        "no audio or video data played",
        "not supported",
        "something happened",
    ]
    .iter()
    .any(|w| file_error.eq_ignore_ascii_case(w))
}

fn distinct_ci(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    items.into_iter().filter(|item| seen.insert(item.to_lowercase())).collect()
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// mpvDirectErrorMessage.
pub fn mpv_direct_error_message(
    file_error: Option<&str>,
    log_line: Option<&str>,
    fallback: &str,
    http_explanation: &str,
    status_explanation: &str,
) -> String {
    let lines: Vec<&str> =
        log_line.map(|l| l.lines().map(str::trim).filter(|l| !l.is_empty()).collect()).unwrap_or_default();
    let http = lines.iter().find_map(|l| HTTP_ERROR.captures(l));
    let details: Vec<String> = lines.iter().filter_map(|l| display_detail(l)).collect();
    let file = file_error.map(str::trim).filter(|f| !f.is_empty());
    if let Some(http) = http {
        let code = http.get(1).map(|m| m.as_str()).unwrap_or_default();
        let reason = http
            .get(2)
            .map(|m| URL.replace_all(m.as_str(), "").trim().trim_end_matches(['?', ':', '-']).to_string())
            .filter(|r| !r.is_empty() && !r.contains("://"));
        let specific = distinct_ci(details.into_iter().filter(|d| !detail_is_generic(d)).collect());
        let mut out = String::new();
        let explanation = http_explanation.trim();
        if !explanation.is_empty() {
            out.push_str(explanation);
            out.push_str("\n\n");
        }
        out.push_str(&format!("HTTP {code}"));
        if let Some(reason) = reason {
            out.push(' ');
            out.push_str(&reason);
        }
        if let Some(file) = file {
            out.push_str(&format!(" [{file}]"));
        }
        for line in specific.iter().take(MPV_ERROR_LOG_LINES) {
            if let Some(file) = file {
                if contains_ci(line, file) || contains_ci(file, line) {
                    continue;
                }
            }
            out.push('\n');
            out.push_str(line);
        }
        return out;
    }
    let unique = distinct_ci(details);
    let specific: Vec<String> = unique.iter().filter(|d| !detail_is_wrapper(d)).cloned().collect();
    let mut chosen: Vec<String> = if !specific.is_empty() {
        specific
    } else {
        let non_generic: Vec<String> = unique.iter().filter(|d| !detail_is_generic(d)).cloned().collect();
        if non_generic.is_empty() {
            unique.clone()
        } else {
            non_generic
        }
    };
    chosen.truncate(MPV_ERROR_LOG_LINES);
    if chosen.is_empty() {
        return prepend_status_explanation(status_explanation, file.unwrap_or(fallback), fallback);
    }
    if let Some(file) = file {
        if !chosen.iter().any(|c| c.eq_ignore_ascii_case(file) || contains_ci(c, file)) {
            if file_error_heads_cause(file) {
                chosen.insert(0, file.to_string());
            } else {
                chosen[0] = format!("{} [{file}]", chosen[0]);
            }
        }
    }
    prepend_status_explanation(status_explanation, &chosen.join("\n"), fallback)
}

fn prepend_status_explanation(status_explanation: &str, technical: &str, fallback: &str) -> String {
    let explanation = status_explanation.trim();
    let detail = technical.trim();
    if explanation.is_empty() {
        return detail.to_string();
    }
    if detail.is_empty() || detail.eq_ignore_ascii_case(fallback) {
        return explanation.to_string();
    }
    format!("{explanation}\n\n{detail}")
}

/// English fallback for Res.string.player_unable_to_play_stream. The player runtime may localize.
pub const UNABLE_TO_PLAY_STREAM: &str = "Unable to play this stream.";

/// mpvEndFileErrorMessage with mpvErrorMessage folded in (no codec context on desktop): the reason
/// for the HTTP status or for the failure kind, in English, above mpv's technical text.
pub fn mpv_end_file_error_message(error_code: i32, log_line: Option<&str>) -> String {
    let file_error = mpv_error_text(error_code);
    let (http, status) = match mpv_http_status_code(log_line) {
        Some(code) => (http_status_explanation(code).unwrap_or_default().to_string(), String::new()),
        None => (String::new(), mpv_error_message(Some(&file_error), log_line)),
    };
    mpv_direct_error_message(Some(&file_error), log_line, UNABLE_TO_PLAY_STREAM, &http, &status)
}

/// mpvDiagnosticLogLine: warnings and errors for the log, URLs hidden.
pub fn mpv_diagnostic_log_line(prefix: &str, level: i32, text: &str) -> Option<String> {
    if level > MPV_LOG_LEVEL_WARN {
        return None;
    }
    let message = sanitize(text)?;
    Some(format!("mpv_log level={level} prefix={} message={message}", prefix.trim()))
}

/// mpvPersistedLogLine: same, keeping info lines.
pub fn mpv_persisted_log_line(prefix: &str, level: i32, text: &str) -> Option<String> {
    if level > MPV_LOG_LEVEL_INFO {
        return None;
    }
    let message = sanitize(text)?;
    Some(format!("level={level} prefix={} message={message}", prefix.trim()))
}

fn sanitize(text: &str) -> Option<String> {
    let cleaned: String = URL.replace_all(text, "<url>").replace(['\n', '\r'], " ").trim().chars().take(300).collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_status_is_read_from_the_log() {
        let log = MpvErrorLog::default();
        log.on_log("ffmpeg", 20, "HTTP error 403 Forbidden https://x.example/a");
        assert_eq!(mpv_http_status_code(log.log_line().as_deref()), Some(403));
        let message = mpv_end_file_error_message(-13, log.log_line().as_deref());
        assert_eq!(
            message,
            "The stream source is blocked or restricted. Try a different source.\n\nHTTP 403 Forbidden [loading failed]"
        );
    }

    #[test]
    fn non_http_failure_names_the_cause() {
        let message = mpv_end_file_error_message(-17, Some("[ffmpeg] Failed to recognize file format."));
        assert!(message.contains("unrecognized file format"), "{message}");
    }
}

#[cfg(test)]
#[path = "errors_tests.rs"]
mod ported_tests;
