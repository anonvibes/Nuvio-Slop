//! Kotlin `SupabaseEndpointConfig.kt`: the fallback address and when it is used.
//! `primary`/`fallback` are Kotlin's active `backendUrl`/`fallbackBackendUrl`.

fn normalized(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len()).is_some_and(|s| s.eq_ignore_ascii_case(prefix))
}

pub fn has_fallback(primary: &str, fallback: &str) -> bool {
    let (primary, fallback) = (normalized(primary), normalized(fallback));
    !fallback.is_empty() && !fallback.eq_ignore_ascii_case(primary)
}

pub fn rest_endpoint_urls(primary: &str, fallback: &str) -> Vec<String> {
    let mut urls = Vec::new();
    if !normalized(primary).is_empty() {
        urls.push(format!("{}/rest/v1/", normalized(primary)));
    }
    if has_fallback(primary, fallback) {
        urls.push(format!("{}/rest/v1/", normalized(fallback)));
    }
    urls
}

pub fn realtime_url(backend_url: &str) -> String {
    let base = normalized(backend_url);
    let socket = if starts_with_ignore_case(base, "https://") {
        format!("wss://{}", &base[8..])
    } else if starts_with_ignore_case(base, "http://") {
        format!("ws://{}", &base[7..])
    } else {
        base.to_string()
    };
    format!("{socket}/realtime/v1?nuvio_realtime=1")
}

pub fn fallback_url_for(primary: &str, fallback: &str, request_url: &str) -> Option<String> {
    let primary = normalized(primary);
    if !has_fallback(primary, fallback) || primary.is_empty() {
        return None;
    }
    let url = request_url.trim();
    if !starts_with_ignore_case(url, primary) {
        return None;
    }
    Some(format!("{}{}", normalized(fallback), &url[primary.len()..]))
}

pub fn is_origin_failure_status(status: u16) -> bool {
    (520..=526).contains(&status) || matches!(status, 502..=504)
}

const ORIGIN_FAILURE_MARKERS: &[&str] = &[
    "ssl", "tls", "certificate", "certpath", "handshake", "timeout", "timed out", "connection reset",
    "failed to connect", "unable to resolve host", "network is unreachable", "closed",
];

pub fn is_origin_failure(error: &reqwest::Error) -> bool {
    if error.is_timeout() || error.is_connect() {
        return true;
    }
    // Only the causes are searched: reqwest's own message holds the request address.
    let mut text = String::new();
    let mut source = std::error::Error::source(error);
    while let Some(current) = source {
        text.push_str(&current.to_string().to_lowercase());
        text.push(' ');
        source = current.source();
    }
    ORIGIN_FAILURE_MARKERS.iter().any(|marker| text.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_rewrites_only_primary_requests() {
        let url = fallback_url_for("https://a.example/", "https://b.example", "https://a.example/rest/v1/x?y=1");
        assert_eq!(url.as_deref(), Some("https://b.example/rest/v1/x?y=1"));
        assert_eq!(fallback_url_for("https://a.example", "https://A.example/", "https://a.example/x"), None);
        assert_eq!(fallback_url_for("https://a.example", "https://b.example", "https://c.example/x"), None);
        assert_eq!(realtime_url("http://a.example/"), "ws://a.example/realtime/v1?nuvio_realtime=1");
    }
}
