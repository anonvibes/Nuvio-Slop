//! Kotlin `core/network`: server choice, discovery, fallback address, rate limits, reachability and DNS.

pub mod dns;
pub mod rate_limit;
pub mod server_configuration;
pub mod server_discovery;
pub mod status;
pub mod supabase_endpoint;

/// Kotlin `OfficialServerMode.OFFICIAL_NUVIO_SERVER`: this build signs in to the official Nuvio service,
/// so the fork-only writes (shared TMDB settings bucket, copying settings or home layout to another
/// profile, managed subtitles add-on, default add-on for an empty profile) stay switched off.
pub const OFFICIAL_NUVIO_SERVER: bool = true;

/// The home row layout is pulled from the account but never pushed back.
pub const OFFICIAL_SERVER_HOME_LAYOUT_READ_ONLY: bool = true;

/// Kotlin `API_RESPONSE_MAX_BYTES`.
pub const API_RESPONSE_MAX_BYTES: usize = 16 * 1024 * 1024;

/// Kotlin `readBoundedResponseBody`: the body as text, refused when larger than `max_bytes`.
pub async fn read_bounded_response_body(mut response: reqwest::Response, max_bytes: usize) -> Result<String, super::HttpError> {
    let too_large = || super::HttpError::Network("Response exceeds size limit".into());
    if response.content_length().is_some_and(|length| length > max_bytes as u64) {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > max_bytes {
            return Err(too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
