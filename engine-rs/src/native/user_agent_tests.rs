//! Port of the Kotlin DesktopPlaybackUserAgentTest. The remembered hosts are process-wide, so each
//! test uses its own host names.

use super::*;

fn headers(entries: &[(&str, &str)]) -> Headers {
    entries.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn value<'a>(headers: &'a Headers, name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

#[test]
fn a_browser_agent_is_added_only_when_the_addon_sends_none() {
    let added = with_default_user_agent(&headers(&[("Referer", "https://example.com/")]));
    assert_eq!(value(&added, "User-Agent"), Some(DEFAULT_USER_AGENT));
    assert_eq!(value(&added, "Referer"), Some("https://example.com/"));
    let own = headers(&[("user-agent", "AddonAgent/1.0")]);
    assert_eq!(with_default_user_agent(&own), own);
}

#[test]
fn retries_once_on_403_and_428_and_only_for_browser_agents() {
    let requested = with_default_user_agent(&headers(&[("Referer", "https://example.com/")]));
    for status in [403, 428] {
        let retry = retry_headers(Some(status), &requested, &requested, false, false).unwrap();
        assert_eq!(value(&retry, "User-Agent"), Some(FALLBACK_USER_AGENT));
        assert_eq!(value(&retry, "Referer"), Some("https://example.com/"));
    }
    assert_eq!(retry_headers(Some(403), &requested, &requested, false, true), None);
    assert_eq!(retry_headers(Some(404), &requested, &requested, false, false), None);
    assert_eq!(retry_headers(None, &requested, &requested, false, false), None);
    let other = headers(&[("User-Agent", "Lavf/60.3.100")]);
    assert_eq!(retry_headers(Some(403), &other, &other, false, false), None);
}

#[test]
fn a_cached_host_rejecting_the_fallback_gets_the_requested_headers() {
    let requested = with_default_user_agent(&Vec::new());
    let sent = with_fallback_user_agent(&requested);
    assert_eq!(retry_headers(Some(428), &sent, &requested, true, false), Some(requested.clone()));
}

#[test]
fn remembers_and_forgets_fallback_hosts() {
    let url = "https://CDN.ua-test.example/video/master.m3u8?token=abc";
    let requested = with_default_user_agent(&Vec::new());
    assert!(!uses_fallback_for_host(url, &requested));
    remember_fallback_user_agent_host(url);
    assert!(uses_fallback_for_host("https://cdn.ua-test.example/other.mp4", &requested));
    assert!(!uses_fallback_for_host(url, &headers(&[("User-Agent", "Lavf/60.3.100")])));
    forget_fallback_user_agent_host(url);
    assert!(!uses_fallback_for_host(url, &requested));
}

#[test]
fn loopback_hosts_are_never_remembered() {
    remember_fallback_user_agent_host("http://127.0.0.1:11470/stream");
    assert!(!is_fallback_user_agent_host("http://127.0.0.1:11470/stream"));
}
