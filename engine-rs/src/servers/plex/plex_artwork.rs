//! Port of PlexArtwork.kt: Plex artwork needs the server token. Links the app keeps only carry a mark in their
//! fragment naming the connection, so no token is saved or synced; it is added when the picture is downloaded.

use url::Url;

use crate::servers::http_util::{build_url, decode, encode_parameter, origin, web_url};

use super::plex_client::TOKEN_HEADER;

const MARK: &str = "nuvio-plex=";
pub(crate) const PHOTO_PATH: &str = "/photo/:/transcode";

#[derive(Clone, Copy, Debug, Default)]
pub struct PlexArtwork;

impl PlexArtwork {
    pub fn needs_token(link: &str) -> bool {
        PlexArtworkLink::connection_id(link).is_some()
    }

    /// `link` with the token added, or None when it is not a marked link of a connected Plex server.
    pub fn signed_url(core: &crate::core::Core, link: &str) -> Option<String> {
        let connection_id = PlexArtworkLink::connection_id(link)?;
        let session = core
            .app()
            .servers
            .server_repository
            .session(&connection_id)
            .filter(|s| s.connection.provider_id == super::plex_provider::PLEX_PROVIDER_ID)?;
        PlexArtworkLink::signed(link, &session.connection.address, &session.token)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PlexArtworkLink;

impl PlexArtworkLink {
    /// A resized copy of `path` from the server's picture service.
    pub fn picture(address: &str, connection_id: &str, path: &str, width: i32, height: i32) -> Option<String> {
        let lower = path.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            return Some(path.to_string());
        }
        if !path.starts_with('/') {
            return None;
        }
        let url = build_url(
            address,
            PHOTO_PATH,
            &[
                ("width", Some(width.to_string())),
                ("height", Some(height.to_string())),
                ("minSize", Some("1".into())),
                ("upscale", Some("1".into())),
                ("url", Some(path.to_string())),
            ],
        )
        .ok()?;
        Some(format!("{url}#{MARK}{}", encode_parameter(connection_id)))
    }

    pub fn connection_id(url: &str) -> Option<String> {
        let fragment = url.split_once('#').map(|(_, f)| f).unwrap_or("");
        let value = fragment.split('&').find_map(|part| part.strip_prefix(MARK))?;
        Some(decode(value)).filter(|v| !v.trim().is_empty())
    }

    /// The link to download: pointed at the connection's current address with the token in the query, so a
    /// redirect to another host never carries it.
    pub fn signed(url: &str, address: &str, token: &str) -> Option<String> {
        let link = Url::parse(url.split('#').next().unwrap_or(url)).ok()?;
        if !link.path().ends_with(PHOTO_PATH) {
            return None;
        }
        let server = web_url(address)?;
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        for (name, value) in link.query_pairs() {
            if !name.eq_ignore_ascii_case(TOKEN_HEADER) {
                query.append_pair(&name, &value);
            }
        }
        query.append_pair(TOKEN_HEADER, token);
        Some(format!("{}{}{PHOTO_PATH}?{}", origin(&server), server.path().trim_end_matches('/'), query.finish()))
    }
}

#[derive(Clone, PartialEq)]
pub struct PlexArtworkAccess {
    pub address: String,
    pub token: String,
}
