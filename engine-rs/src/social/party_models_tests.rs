//! The PartyStreamTest.kt details apart from link sharing, which party_models.rs tests.

use serde_json::json;

use super::*;

fn stream() -> PartyStream {
    serde_json::from_value(json!({
        "media_key": "movie|tt1||",
        "url": "https://cdn.example.com/movie.mkv",
        "headers": { "Referer": "https://example.com" },
        "response_headers": { "Content-Type": "video/x-matroska" },
        "name": "TB HD",
        "description": "Movie 2017\n1.5 GB",
        "addon_name": "Torrentio",
        "addon_id": "addon:torrentio",
        "addon_logo": "https://example.com/logo.png",
        "filename": "movie.mkv",
        "video_size": 1_500_000_000_i64,
        "binge_group": "torrentio|720p",
        "badges": [{ "name": "HDR", "imageURL": "https://example.com/hdr.png" }],
    }))
    .unwrap()
}

#[test]
fn shared_stream_keeps_card_details_and_headers() {
    let item = stream().to_stream_item();
    assert_eq!(item.playable_direct_url().as_deref(), Some("https://cdn.example.com/movie.mkv"));
    assert_eq!(item.stream_label(), "TB HD");
    assert_eq!(item.stream_subtitle().as_deref(), Some("Movie 2017\n1.5 GB"));
    assert_eq!(item.addon_name, "Torrentio");
    assert_eq!(item.addon_logo.as_deref(), Some("https://example.com/logo.png"));
    assert_eq!(item.behavior_hints.video_size, Some(1_500_000_000));
    assert_eq!(item.behavior_hints.filename.as_deref(), Some("movie.mkv"));
    let request = item.behavior_hints.proxy_headers.as_ref().and_then(|h| h.request.as_ref()).unwrap();
    assert_eq!(request.len(), 1);
    assert_eq!(request.get("Referer").map(String::as_str), Some("https://example.com"));
    assert_eq!(item.badges.len(), 1);
    assert_eq!(item.badges[0].name, "HDR");
    assert!(!item.is_torrent_stream());
}

#[test]
fn guests_get_the_host_clear_keys() {
    let keys = "00112233445566778899aabbccddeeff:ffeeddccbbaa99887766554433221100";
    let payload = serde_json::to_string(&PartyStream { clear_keys: Some(keys.into()), ..stream() }).unwrap();
    assert!(payload.contains("\"clear_keys\""));
    let decoded: PartyStream = serde_json::from_str(&payload).unwrap();
    assert_eq!(decoded.to_stream_item().behavior_hints.clear_keys.as_deref(), Some(keys));
}

#[test]
fn shared_stream_with_badges_survives_the_wire() {
    let shared = stream();
    let encoded = serde_json::to_string(&shared).unwrap();
    assert_eq!(serde_json::from_str::<PartyStream>(&encoded).unwrap(), shared);
}
