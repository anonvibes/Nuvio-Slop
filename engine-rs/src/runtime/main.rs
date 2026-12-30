//! Port of desktop-bridge `Main.kt`. The process entry (token on stdin, READY line) is the foundation's
//! `src/main.rs`; this keeps the Kotlin-specific setup it does before starting the runtime.

/// Kotlin `main()` log writer: lines from tag "StreamsRepo" at Info or above go to diagnostics with
/// URLs replaced by "[URL redacted]", the token by "[redacted]" and newlines by a space.
pub fn redact_stream_log_line(message: &str, token: &str) -> String {
    let _ = (message, token);
    todo!()
}
