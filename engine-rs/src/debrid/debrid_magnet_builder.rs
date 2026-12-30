//! Port of DebridMagnetBuilder.kt.
use std::collections::HashSet;

use super::encode_path_segment;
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
            magnet.push_str(&encode_path_segment(filename));
        }
        let mut seen = HashSet::new();
        for tracker in sources.iter().filter_map(|s| tracker_url(s)) {
            if seen.insert(tracker.clone()) {
                magnet.push_str("&tr=");
                magnet.push_str(&encode_path_segment(&tracker));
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
