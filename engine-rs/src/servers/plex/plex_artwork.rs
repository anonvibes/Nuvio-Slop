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

/// Port of PlexArtworkTest.
#[cfg(test)]
mod tests {
    use super::*;

    fn link() -> String {
        PlexArtworkLink::picture("http://192.168.1.20:32400", "c1", "/library/metadata/1/thumb/2", 400, 600).unwrap()
    }

    fn query(url: &Url, name: &str) -> Option<String> {
        url.query_pairs().find(|(k, _)| k.as_ref() == name).map(|(_, v)| v.into_owned())
    }

    #[test]
    fn links_name_the_connection_but_carry_no_token() {
        let link = link();
        assert!(link.starts_with("http://192.168.1.20:32400/photo/:/transcode?width=400&height=600"));
        assert!(link.ends_with("#nuvio-plex=c1"));
        assert_eq!(PlexArtworkLink::connection_id(&link).as_deref(), Some("c1"));
        let remote = PlexArtworkLink::picture("https://media.example", "c1", "https://image.tmdb.org/a.jpg", 1, 1);
        assert_eq!(remote.as_deref(), Some("https://image.tmdb.org/a.jpg"));
        assert_eq!(PlexArtworkLink::picture("https://media.example", "c1", "relative/path", 1, 1), None);
        assert_eq!(PlexArtworkLink::connection_id("https://image.tmdb.org/a.jpg"), None);
    }

    #[test]
    fn signing_adds_the_token_and_follows_the_current_address() {
        let address = "https://203-0-113-5.abc.plex.direct:32400";
        let signed = Url::parse(&PlexArtworkLink::signed(&link(), address, "server-token").unwrap()).unwrap();
        assert_eq!(signed.host_str(), Some("203-0-113-5.abc.plex.direct"));
        assert_eq!(signed.port(), Some(32400));
        assert_eq!(signed.path(), "/photo/:/transcode");
        assert_eq!(signed.fragment(), None);
        assert_eq!(query(&signed, "width").as_deref(), Some("400"));
        assert_eq!(query(&signed, "url").as_deref(), Some("/library/metadata/1/thumb/2"));
        assert_eq!(query(&signed, TOKEN_HEADER).as_deref(), Some("server-token"));
        let file = "http://192.168.1.20:32400/library/parts/5/file.mkv#nuvio-plex=c1";
        assert_eq!(PlexArtworkLink::signed(file, "http://x", "t"), None);
    }
}
