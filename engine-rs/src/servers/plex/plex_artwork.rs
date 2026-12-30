//! Port of PlexArtwork.kt.

#[derive(Clone, Copy, Debug, Default)]
pub struct PlexArtwork;

impl PlexArtwork {
    pub fn needs_token(link: &str) -> bool {
        PlexArtworkLink::connection_id(link).is_some()
    }

    /// Needs the connection's address and token: the body reaches `app.servers.server_repository` via core.app().
    pub fn signed_url(core: &crate::core::Core, link: &str) -> Option<String> {
        let _ = core;
        todo!("{}", link.len())
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PlexArtworkLink;

impl PlexArtworkLink {
    pub fn picture(address: &str, connection_id: &str, path: &str, width: i32, height: i32) -> Option<String> {
        todo!("{address} {connection_id} {path} {width} {height}")
    }

    pub fn connection_id(url: &str) -> Option<String> {
        todo!("{}", url.len())
    }

    pub fn signed(url: &str, address: &str, token: &str) -> Option<String> {
        todo!("{} {address} {}", url.len(), token.len())
    }
}

#[derive(Clone, PartialEq)]
pub struct PlexArtworkAccess {
    pub address: String,
    pub token: String,
}
