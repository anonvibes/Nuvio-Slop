//! Port of SiloArtwork.kt.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiloArtworkKind {
    Poster,
    Backdrop,
    Logo,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SiloArtworkMark {
    pub connection_id: String,
    pub content_id: String,
    pub kind: SiloArtworkKind,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SiloArtworkLink;

impl SiloArtworkLink {
    pub fn mark(url: &str, connection_id: &str, content_id: &str, kind: SiloArtworkKind) -> String {
        todo!("{} {connection_id} {content_id} {kind:?}", url.len())
    }
    pub fn parse(url: &str) -> Option<SiloArtworkMark> {
        todo!("{}", url.len())
    }
    pub fn expires_at(url: &str) -> Option<i64> {
        todo!("{}", url.len())
    }
    pub fn without_mark(url: &str) -> String {
        url.split('#').next().unwrap_or(url).to_string()
    }
}

/// Kotlin `object SiloScreenArtwork` (used by the /silo-art route).
#[derive(Clone, Copy, Debug, Default)]
pub struct SiloScreenArtwork;

impl SiloScreenArtwork {
    pub fn is_expired(url: &str) -> bool {
        todo!("{}", url.len())
    }

    pub async fn fresh_link(core: &crate::core::Core, url: &str) -> String {
        let _ = core;
        todo!("{}", url.len())
    }
}
