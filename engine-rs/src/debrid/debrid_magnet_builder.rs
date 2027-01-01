//! Port of DebridMagnetBuilder.kt.
use std::collections::HashSet;

use crate::content::encode_addon_path_segment;
use crate::streams::StreamItem;

pub struct DebridMagnetBuilder;
impl DebridMagnetBuilder {
    pub fn from_stream(stream: &StreamItem) -> Option<String> {
        if let Some(magnet) = stream.torrent_magnet_uri().filter(|m| !m.trim().is_empty()) {
            return Some(magnet);
        }
        let hash = stream.p2p_info_hash()?;
        Some(Self::build(&hash, &stream.sources, stream.behavior_hints.filename.as_deref()))
    }

    pub fn build(hash: &str, sources: &[String], filename: Option<&str>) -> String {
        let mut magnet = format!("magnet:?xt=urn:btih:{hash}");
        if let Some(filename) = filename.map(str::trim).filter(|f| !f.is_empty()) {
            magnet.push_str("&dn=");
            magnet.push_str(&encode_addon_path_segment(filename));
        }
        let mut seen = HashSet::new();
        for tracker in sources.iter().filter_map(|s| tracker_url(s)) {
            if seen.insert(tracker.clone()) {
                magnet.push_str("&tr=");
                magnet.push_str(&encode_addon_path_segment(&tracker));
            }
        }
        magnet
    }
}

fn tracker_url(source: &str) -> Option<String> {
    let value = source.trim();
    if value.is_empty() || value.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("dht:")) {
        return None;
    }
    let value = value.strip_prefix("tracker:").unwrap_or(value).trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// Kotlin `DebridMagnetBuilderTest`.
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    fn from(url: Option<String>, info_hash: Option<&str>) -> Option<String> {
        let stream: StreamItem = serde_json::from_value(
            json!({"url": url, "infoHash": info_hash, "addonName": "TestAddon", "addonId": "test.addon"}),
        )
        .expect("stream");
        DebridMagnetBuilder::from_stream(&stream)
    }

    #[test]
    fn magnets_come_from_hashes_and_magnet_links_only() {
        let magnet = format!("magnet:?xt=urn:btih:{HASH}");
        assert_eq!(from(Some(format!("torrent://{HASH}")), None), Some(magnet.clone()));
        assert_eq!(from(None, Some(HASH)), Some(magnet.clone()));
        assert_eq!(from(Some(format!("{magnet}&dn=Test")), None), Some(format!("{magnet}&dn=Test")));
        assert_eq!(from(Some("torrent://null".into()), None), None);
        assert_eq!(from(Some("https://cdn.example.invalid/video.mp4".into()), None), None);
    }
}
