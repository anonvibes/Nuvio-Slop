//! Diagnostics. The shell saves the engine's stderr to bridge-diagnostics.log, so every line is
//! redacted: no URLs, no bearer values, no registered secrets, one line per message.

use once_cell::sync::Lazy;
use parking_lot::RwLock;
use regex::Regex;

static SECRETS: Lazy<RwLock<Vec<String>>> = Lazy::new(|| RwLock::new(Vec::new()));
static URL: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b[a-z][a-z0-9+.-]*://\S+").unwrap());
static BEARER: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bbearer\s+\S+").unwrap());
static KEYED: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?i)\b(api[_-]?key|apikey|access[_-]?token|refresh[_-]?token|token|password|secret|authorization)(["']?\s*[=:]\s*["']?)[^\s"'&,}]+"#).unwrap()
});
static NEWLINES: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\r\n]+").unwrap());

/// Registers a value (bridge token, API key, access token) that must never appear in a log line.
pub fn add_secret(secret: &str) {
    if secret.len() >= 6 {
        let mut secrets = SECRETS.write();
        if !secrets.iter().any(|s| s == secret) {
            secrets.push(secret.to_string());
        }
    }
}

/// Removes URLs, bearer values, `token=...`-style pairs, registered secrets and line breaks.
pub fn redact(message: &str) -> String {
    let mut text = message.to_string();
    for secret in SECRETS.read().iter() {
        text = text.replace(secret.as_str(), "[redacted]");
    }
    let text = URL.replace_all(&text, "[URL redacted]");
    let text = BEARER.replace_all(&text, "Bearer [redacted]");
    let text = KEYED.replace_all(&text, "$1$2[redacted]");
    NEWLINES.replace_all(&text, " ").into_owned()
}

/// Writes `[tag] message` to stderr, redacted. Use sparingly: phases and failure kinds, never payloads.
pub fn line(tag: &str, message: &str) {
    eprintln!("[{tag}] {}", redact(message));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_urls_tokens_and_secrets() {
        add_secret("super-secret-value");
        let out = redact("GET https://example.invalid/a?token=abc failed\nBearer xyz123 password=hunter2 super-secret-value");
        assert!(!out.contains("example.invalid"));
        assert!(!out.contains("xyz123"));
        assert!(!out.contains("hunter2"));
        assert!(!out.contains("super-secret-value"));
        assert!(!out.contains('\n'));
    }
}
