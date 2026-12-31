//! DesktopPlaybackUserAgent.kt: which User-Agent the player sends, and the one retry after a 403/428.

use std::collections::HashSet;

use once_cell::sync::Lazy;
use parking_lot::Mutex;

pub const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36";
pub const FALLBACK_USER_AGENT: &str = "NuvioPlayer/1.0";
const UA_REJECTION_CODES: [i32; 2] = [428, 403];
const FALLBACK_UA_HOSTS_MAX: usize = 64;

/// Ordered header list (the Kotlin maps keep insertion order).
pub type Headers = Vec<(String, String)>;

static FALLBACK_HOSTS: Lazy<Mutex<HashSet<String>>> = Lazy::new(|| Mutex::new(HashSet::new()));

pub fn is_browser_user_agent(user_agent: Option<&str>) -> bool {
    user_agent.map(|ua| ua.trim().to_lowercase().starts_with("mozilla/")).unwrap_or(false)
}

pub fn user_agent(headers: &Headers) -> Option<String> {
    headers
        .iter()
        .find(|(k, v)| k.trim().eq_ignore_ascii_case("User-Agent") && !v.trim().is_empty())
        .map(|(_, v)| v.trim().to_string())
}

pub fn with_default_user_agent(headers: &Headers) -> Headers {
    let mut out = headers.clone();
    if user_agent(headers).is_none() {
        out.retain(|(k, _)| k != "User-Agent");
        out.push(("User-Agent".into(), DEFAULT_USER_AGENT.into()));
    }
    out
}

pub fn with_fallback_user_agent(headers: &Headers) -> Headers {
    let mut out: Headers = headers.iter().filter(|(k, _)| !k.trim().eq_ignore_ascii_case("User-Agent")).cloned().collect();
    out.push(("User-Agent".into(), FALLBACK_USER_AGENT.into()));
    out
}

pub fn uses_fallback_for_host(url: &str, headers: &Headers) -> bool {
    is_fallback_user_agent_host(url) && is_browser_user_agent(user_agent(headers).as_deref())
}

pub fn retry_headers(
    http_status: Option<i32>,
    sent_headers: &Headers,
    requested_headers: &Headers,
    fallback_from_host_cache: bool,
    already_retried: bool,
) -> Option<Headers> {
    if already_retried || !http_status.map(|s| UA_REJECTION_CODES.contains(&s)).unwrap_or(false) {
        return None;
    }
    if fallback_from_host_cache {
        return Some(requested_headers.clone());
    }
    if !is_browser_user_agent(user_agent(sent_headers).as_deref()) {
        return None;
    }
    Some(with_fallback_user_agent(requested_headers))
}

pub fn is_fallback_user_agent_host(url: &str) -> bool {
    host_of(url).map(|host| FALLBACK_HOSTS.lock().contains(&host)).unwrap_or(false)
}

pub fn remember_fallback_user_agent_host(url: &str) {
    let Some(host) = host_of(url) else { return };
    if matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]") {
        return;
    }
    let mut hosts = FALLBACK_HOSTS.lock();
    if hosts.len() >= FALLBACK_UA_HOSTS_MAX {
        hosts.clear();
    }
    hosts.insert(host);
}

pub fn forget_fallback_user_agent_host(url: &str) {
    if let Some(host) = host_of(url) {
        FALLBACK_HOSTS.lock().remove(&host);
    }
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url.trim()).ok()?.host_str().map(str::to_lowercase).filter(|h| !h.is_empty())
}

/// toHeaderLines: "Key: Value", blanks dropped.
pub fn to_header_lines(headers: &Headers) -> Vec<String> {
    headers
        .iter()
        .filter_map(|(k, v)| {
            let (k, v) = (k.trim(), v.trim());
            (!k.is_empty() && !v.is_empty()).then(|| format!("{k}: {v}"))
        })
        .collect()
}

/// toHeaderMap.
pub fn from_header_lines(lines: &[String]) -> Headers {
    let mut out: Headers = Vec::new();
    for line in lines {
        let Some(separator) = line.find(':') else { continue };
        if separator == 0 {
            continue;
        }
        let key = line[..separator].trim().to_string();
        let value = line[separator + 1..].trim().to_string();
        out.retain(|(k, _)| k != &key);
        out.push((key, value));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_agent_retries_once_with_the_fallback() {
        let requested = with_default_user_agent(&vec![]);
        let retry = retry_headers(Some(403), &requested, &requested, false, false).unwrap();
        assert_eq!(user_agent(&retry).as_deref(), Some(FALLBACK_USER_AGENT));
        assert!(retry_headers(Some(403), &requested, &requested, false, true).is_none());
        assert!(retry_headers(Some(404), &requested, &requested, false, false).is_none());
    }
}

#[cfg(test)]
#[path = "user_agent_tests.rs"]
mod ported_tests;
