//! DirectDebridStreamPreparerTest.kt and TorboxDeviceAuthTest.kt

use std::collections::HashSet;

use nuvio_engine::debrid::{
    torbox_device_authorization_token_result, DebridApiResponse, DebridDeviceAuthorizationTokenResult, DebridProviders,
    DirectDebridStreamPreparer, TorboxDeviceTokenDto, TorboxEnvelopeDto,
};
use nuvio_engine::player_settings::PlayerSettingsUiState;
use nuvio_engine::streams::{StreamAutoPlayMode, StreamItem};
use serde_json::json;

fn direct(name: &str, info_hash: &str, url: Option<&str>) -> StreamItem {
    serde_json::from_value(json!({
        "name": name,
        "url": url,
        "addonName": "Addon",
        "addonId": "addon:test",
        "clientResolve": {
            "type": "debrid",
            "service": DebridProviders::TORBOX_ID,
            "isCached": true,
            "infoHash": info_hash,
            "fileIdx": 1,
            "filename": "video.mkv",
        },
    }))
    .expect("stream")
}

#[test]
fn prioritizes_the_autoplay_direct_debrid_match_before_display_order() {
    let first = direct("1080p", "hash-1", None);
    let matched = direct("2160p WEB", "hash-2", None);
    let remaining = direct("720p", "hash-3", None);
    let settings = PlayerSettingsUiState {
        stream_auto_play_mode: StreamAutoPlayMode::REGEX_MATCH,
        stream_auto_play_regex: "2160p".to_string(),
        ..Default::default()
    };
    let selected = DirectDebridStreamPreparer::prioritize_candidates(
        &[first.clone(), matched.clone(), remaining],
        2,
        &settings,
        &HashSet::new(),
    );
    assert_eq!(selected, vec![matched, first]);
}

#[test]
fn skips_already_resolved_and_duplicate_direct_debrid_candidates() {
    let unresolved = direct("1080p", "hash-1", None);
    let duplicate = direct("1080p Duplicate", "HASH-1", None);
    let resolved = direct("2160p", "hash-2", Some("https://example.com/ready.mp4"));
    let selected = DirectDebridStreamPreparer::prioritize_candidates(
        &[unresolved.clone(), duplicate, resolved],
        5,
        &PlayerSettingsUiState::default(),
        &HashSet::new(),
    );
    assert_eq!(selected, vec![unresolved]);
}

type Response = DebridApiResponse<TorboxEnvelopeDto<TorboxDeviceTokenDto>>;

fn response(status: u16, success: bool, detail: Option<&str>, token: Option<&str>) -> Response {
    let body = TorboxEnvelopeDto {
        success: Some(success),
        detail: detail.map(str::to_string),
        data: token.map(|t| TorboxDeviceTokenDto { access_token: Some(t.to_string()) }),
        error: None,
    };
    DebridApiResponse::new(status, Some(body), String::new())
}

#[test]
fn maps_an_unused_torbox_device_code_to_pending() {
    let unused = response(
        400,
        false,
        Some("This device code has not been used yet. Please wait for the user to scan the code."),
        None,
    );
    assert_eq!(torbox_device_authorization_token_result(unused), DebridDeviceAuthorizationTokenResult::Pending);
}

#[test]
fn maps_authorized_and_expired_torbox_device_states() {
    assert!(matches!(
        torbox_device_authorization_token_result(response(200, true, None, Some("tb-token"))),
        DebridDeviceAuthorizationTokenResult::Authorized { .. }
    ));
    assert_eq!(
        torbox_device_authorization_token_result(response(410, false, Some("Device code expired."), None)),
        DebridDeviceAuthorizationTokenResult::Expired
    );
}
