//! Port of desktop-bridge `Main.kt`. The process entry (token on stdin, READY line) is the foundation's
//! `src/main.rs`; this keeps the Kotlin-specific setup it does before starting the runtime.
//! (The Compose application scope Kotlin keeps alive for player windows is UI, not engine work.)

use std::sync::OnceLock;

use regex::Regex;

/// Kotlin `main()` log writer: lines from tag "StreamsRepo" at Info or above go to diagnostics with
/// URLs replaced by "[URL redacted]", the token by "[redacted]" and newlines by a space.
pub fn redact_stream_log_line(message: &str, token: &str) -> String {
    static URL: OnceLock<Regex> = OnceLock::new();
    static NEWLINES: OnceLock<Regex> = OnceLock::new();
    let url = URL.get_or_init(|| Regex::new(r"https?://\S+").expect("static regex"));
    let newlines = NEWLINES.get_or_init(|| Regex::new(r"[\r\n]+").expect("static regex"));
    let safe = url.replace_all(message, "[URL redacted]").into_owned();
    // Java's String.replace("", x) inserts x between every char; a token is never empty (checked at start).
    let safe = if token.is_empty() { safe } else { safe.replace(token, "[redacted]") };
    newlines.replace_all(&safe, " ").into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn redacts_urls_token_and_newlines() {
        let out = super::redact_stream_log_line("got https://a.b/c?x=1 with SECRET\r\nnext", "SECRET");
        assert_eq!(out, "got [URL redacted] with [redacted] next");
    }
}
