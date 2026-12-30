//! Kotlin `ServerDiscovery.kt`: reading a self-hosted server's `/.well-known/nuvio` document.

use std::time::Duration;

use serde::Deserialize;
use url::Url;

use super::server_configuration::{ServerCapabilities, ServerConfiguration};
use crate::core::config;
use crate::core::HttpClient;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerDiscoveryFailure {
    InvalidUrl,
    OfficialServer,
    ConnectionFailed,
    HttpError,
    ResponseTooLarge,
    InvalidDocument,
    UnsupportedVersion,
    WrongService,
    NotSelfHosted,
    MissingConfiguration,
    UnsupportedAuthentication,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{failure:?}")]
pub struct ServerDiscoveryError {
    pub failure: ServerDiscoveryFailure,
    pub status_code: Option<u16>,
}

fn fail(failure: ServerDiscoveryFailure) -> ServerDiscoveryError {
    ServerDiscoveryError { failure, status_code: None }
}

#[derive(Deserialize)]
struct DiscoveryDocument {
    version: i32,
    service: String,
    self_hosted: bool,
    backend_url: String,
    publishable_key: String,
    capabilities: DiscoveryCapabilities,
}

#[derive(Deserialize)]
struct DiscoveryCapabilities {
    #[serde(default)]
    email_password_auth: bool,
    #[serde(default)]
    tv_login: bool,
    #[serde(default)]
    watch_party: bool,
}

const DISCOVERY_PATH: &str = "/.well-known/nuvio";
const CANONICAL_OFFICIAL_BACKEND: &str = "https://api.nuvio.tv";
const REQUEST_TIMEOUT: Duration = Duration::from_millis(15_000);
const MAX_DOCUMENT_BYTES: usize = 64 * 1024;

pub fn discovery_url(input: &str) -> Result<String, ServerDiscoveryError> {
    let normalized = input.trim();
    if normalized.is_empty() {
        return Err(fail(ServerDiscoveryFailure::InvalidUrl));
    }
    let with_scheme = if normalized.contains("://") { normalized.to_string() } else { format!("https://{normalized}") };
    let parsed = parse_http_url(&with_scheme, ServerDiscoveryFailure::InvalidUrl)?;
    if authority_of(&with_scheme).contains('@') {
        return Err(fail(ServerDiscoveryFailure::InvalidUrl));
    }
    let path = parsed.path();
    let base = path.strip_suffix(DISCOVERY_PATH).unwrap_or(path).trim_end_matches('/');
    Ok(format!("{}{base}{DISCOVERY_PATH}", origin_of(&parsed)))
}

pub fn parse(discovery_url: &str, document: &str) -> Result<ServerConfiguration, ServerDiscoveryError> {
    let payload: DiscoveryDocument = serde_json::from_str(document).map_err(|_| fail(ServerDiscoveryFailure::InvalidDocument))?;
    if payload.version != 1 {
        return Err(fail(ServerDiscoveryFailure::UnsupportedVersion));
    }
    if !payload.service.eq_ignore_ascii_case("nuvio") {
        return Err(fail(ServerDiscoveryFailure::WrongService));
    }
    if !payload.self_hosted {
        return Err(fail(ServerDiscoveryFailure::NotSelfHosted));
    }
    let backend_url = normalize_backend_url(&payload.backend_url)?;
    let key = payload.publishable_key.trim().to_string();
    if key.is_empty() {
        return Err(fail(ServerDiscoveryFailure::MissingConfiguration));
    }
    if !payload.capabilities.email_password_auth {
        return Err(fail(ServerDiscoveryFailure::UnsupportedAuthentication));
    }
    Ok(ServerConfiguration {
        backend_url,
        publishable_key: key,
        capabilities: ServerCapabilities {
            email_password_auth: payload.capabilities.email_password_auth,
            tv_login: payload.capabilities.tv_login,
            watch_party: payload.capabilities.watch_party,
            media_server_sync: false,
        },
        is_custom: true,
        discovery_url: Some(discovery_url.to_string()),
        fallback_backend_url: None,
    })
}

pub fn is_official(candidate_url: &str) -> bool {
    matches_backend(candidate_url, config::SUPABASE_URL) || matches_backend(candidate_url, CANONICAL_OFFICIAL_BACKEND)
}

fn matches_backend(candidate: &str, backend: &str) -> bool {
    let (Ok(candidate), Ok(backend)) = (Url::parse(candidate), Url::parse(backend)) else { return false };
    let (Some(a), Some(b)) = (candidate.host_str(), backend.host_str()) else { return false };
    a.eq_ignore_ascii_case(b) && candidate.port_or_known_default() == backend.port_or_known_default()
}

fn normalize_backend_url(value: &str) -> Result<String, ServerDiscoveryError> {
    let normalized = value.trim();
    let parsed = parse_http_url(normalized, ServerDiscoveryFailure::MissingConfiguration)?;
    if authority_of(normalized).contains('@')
        || parsed.query().is_some_and(|q| !q.is_empty())
        || parsed.fragment().is_some_and(|f| !f.trim().is_empty())
    {
        return Err(fail(ServerDiscoveryFailure::MissingConfiguration));
    }
    Ok(format!("{}{}", origin_of(&parsed), parsed.path()).trim_end_matches('/').to_string())
}

fn parse_http_url(value: &str, failure: ServerDiscoveryFailure) -> Result<Url, ServerDiscoveryError> {
    let parsed = Url::parse(value).map_err(|_| fail(failure))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().unwrap_or("").is_empty() {
        return Err(fail(failure));
    }
    Ok(parsed)
}

fn origin_of(url: &Url) -> String {
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    format!("{}://{}{port}", url.scheme(), url.host_str().unwrap_or(""))
}

fn authority_of(value: &str) -> &str {
    let rest = value.split_once("://").map(|(_, r)| r).unwrap_or(value);
    rest.split(['/', '?', '#']).next().unwrap_or("")
}

/// Kotlin `ServerDiscoveryService.discover`.
pub async fn discover(http: &HttpClient, input: &str) -> Result<ServerConfiguration, ServerDiscoveryError> {
    let url = discovery_url(input)?;
    if is_official(&url) {
        return Err(fail(ServerDiscoveryFailure::OfficialServer));
    }
    let request = async {
        let agent = format!("Mobile/{}", if config::VERSION_NAME.trim().is_empty() { "dev" } else { config::VERSION_NAME });
        let response = http
            .raw_following()
            .get(&url)
            .header("Accept", "application/json")
            .header("User-Agent", agent)
            .send()
            .await
            .map_err(|_| fail(ServerDiscoveryFailure::ConnectionFailed))?;
        let status = response.status().as_u16();
        if !(200..=299).contains(&status) {
            return Err(ServerDiscoveryError { failure: ServerDiscoveryFailure::HttpError, status_code: Some(status) });
        }
        if url.starts_with("https://") && response.url().scheme() != "https" {
            return Err(fail(ServerDiscoveryFailure::ConnectionFailed));
        }
        super::read_bounded_response_body(response, MAX_DOCUMENT_BYTES)
            .await
            .map_err(|_| fail(ServerDiscoveryFailure::ResponseTooLarge))
    };
    let body = tokio::time::timeout(REQUEST_TIMEOUT, request).await.map_err(|_| fail(ServerDiscoveryFailure::ConnectionFailed))??;
    parse(&url, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_discovery_address_and_reads_the_document() {
        let url = discovery_url(" my.server:8000/base/.well-known/nuvio ").unwrap();
        assert_eq!(url, "https://my.server:8000/base/.well-known/nuvio");
        assert_eq!(discovery_url("https://u@my.server").unwrap_err().failure, ServerDiscoveryFailure::InvalidUrl);
        let doc = r#"{"version":1,"service":"Nuvio","self_hosted":true,"backend_url":"https://my.server/","publishable_key":" k ","capabilities":{"email_password_auth":true},"x":1}"#;
        let parsed = parse(&url, doc).unwrap();
        assert_eq!((parsed.backend_url.as_str(), parsed.publishable_key.as_str()), ("https://my.server", "k"));
    }
}
