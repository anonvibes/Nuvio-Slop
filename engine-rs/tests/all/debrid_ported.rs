//! DebridSettingsTest.kt, LocalDebridServiceTest.kt and part of PremiumizeDeviceAuthTest.kt

use std::collections::BTreeMap;

use nuvio_engine::debrid::{
    premiumize_device_authorization_token_result, resolve_torbox_alias_matches, DebridApiResponse,
    DebridDeviceAuthorizationTokenResult, DebridProviders, DebridSettings, LocalDebridCachedItem, PremiumizeDeviceTokenDto,
};
use parking_lot::Mutex;

fn keys(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn api_keys_are_read_by_normalised_provider_id() {
    let settings = DebridSettings {
        provider_api_keys: keys(&[(DebridProviders::TORBOX_ID, "tb_key")]),
        ..Default::default()
    };
    assert_eq!(settings.api_key_for(Some("TORBOX")), "tb_key");
    assert_eq!(settings.torbox_api_key(), "tb_key");
    assert_eq!(settings.api_key_for(Some(DebridProviders::REAL_DEBRID_ID)), "");
}

#[test]
fn configured_services_are_the_visible_registered_providers() {
    let settings = DebridSettings {
        provider_api_keys: keys(&[
            (DebridProviders::TORBOX_ID, "tb_key"),
            (DebridProviders::PREMIUMIZE_ID, "pm_key"),
            (DebridProviders::REAL_DEBRID_ID, "rd_key"),
        ]),
        ..Default::default()
    };
    let services = DebridProviders::configured_services(&settings);
    let ids: Vec<&str> = services.iter().map(|s| s.provider.id.as_str()).collect();
    let api_keys: Vec<&str> = services.iter().map(|s| s.api_key.as_str()).collect();
    assert_eq!(ids, vec![DebridProviders::TORBOX_ID, DebridProviders::PREMIUMIZE_ID]);
    assert_eq!(api_keys, vec!["tb_key", "pm_key"]);
    assert!(settings.has_any_api_key());
    assert!(!DebridProviders::is_visible(Some(DebridProviders::REAL_DEBRID_ID)));
}

#[test]
fn the_saved_resolver_is_used_when_connected_and_replaced_otherwise() {
    let preferred = DebridSettings {
        enabled: true,
        provider_api_keys: keys(&[(DebridProviders::TORBOX_ID, "tb_key"), (DebridProviders::PREMIUMIZE_ID, "pm_key")]),
        preferred_resolver_provider_id: DebridProviders::PREMIUMIZE_ID.to_string(),
        ..Default::default()
    };
    let fallback = DebridSettings {
        preferred_resolver_provider_id: DebridProviders::REAL_DEBRID_ID.to_string(),
        ..preferred.clone()
    };
    assert_eq!(preferred.active_resolver_provider_id().as_deref(), Some(DebridProviders::PREMIUMIZE_ID));
    assert_eq!(fallback.active_resolver_provider_id().as_deref(), Some(DebridProviders::TORBOX_ID));
    assert!(preferred.can_resolve_playable_links());
}

#[test]
fn the_cloud_library_and_link_resolving_are_independent() {
    let settings = DebridSettings {
        enabled: false,
        cloud_library_enabled: true,
        provider_api_keys: keys(&[(DebridProviders::TORBOX_ID, "tb_key")]),
        ..Default::default()
    };
    assert!(settings.cloud_library_enabled && settings.has_cloud_library_provider());
    assert!(!settings.can_resolve_playable_links());
}

const CANONICAL: &str = "7db44b3713094e622246b715de410bb9b6d91230";
const REQUESTED: &str = "b72ca5570c56c2387526b6aab184f0cf0075cff0";

fn cached(name: &str, size: i64) -> LocalDebridCachedItem {
    LocalDebridCachedItem { name: Some(name.to_string()), size: Some(size) }
}

#[tokio::test]
async fn exact_matches_stay_untouched_without_extra_requests() {
    let answer = BTreeMap::from([("abc123".to_string(), cached("exact.mkv", 1))]);
    let asked = Mutex::new(Vec::new());
    let resolved = resolve_torbox_alias_matches(answer.clone(), &["abc123".to_string()], |hash: String| {
        asked.lock().push(hash);
        async { None }
    })
    .await;
    assert_eq!(resolved, answer);
    assert!(asked.lock().is_empty());
}

#[tokio::test]
async fn a_single_aliased_answer_maps_back_to_the_requested_hash() {
    let answer = BTreeMap::from([(CANONICAL.to_string(), cached("aliased.mkv", 2))]);
    let asked = Mutex::new(Vec::new());
    let resolved = resolve_torbox_alias_matches(answer, &[REQUESTED.to_string()], |hash: String| {
        asked.lock().push(hash);
        async { None }
    })
    .await;
    assert_eq!(resolved, BTreeMap::from([(REQUESTED.to_string(), cached("aliased.mkv", 2))]));
    assert!(asked.lock().is_empty());
}

#[tokio::test]
async fn only_the_hashes_missing_from_a_batch_are_asked_again() {
    let exact = cached("exact.mkv", 3);
    let aliased = cached("aliased.mkv", 2);
    let answer = BTreeMap::from([("abc123".to_string(), exact.clone()), (CANONICAL.to_string(), aliased.clone())]);
    let asked = Mutex::new(Vec::new());
    let again = BTreeMap::from([(CANONICAL.to_string(), aliased.clone())]);
    let resolved = resolve_torbox_alias_matches(answer, &["abc123".to_string(), REQUESTED.to_string()], |hash: String| {
        asked.lock().push(hash);
        let again = again.clone();
        async move { Some(again) }
    })
    .await;
    assert_eq!(*asked.lock(), vec![REQUESTED.to_string()]);
    assert_eq!(
        resolved,
        BTreeMap::from([
            ("abc123".to_string(), exact),
            (CANONICAL.to_string(), aliased.clone()),
            (REQUESTED.to_string(), aliased),
        ])
    );
}

// PremiumizeDeviceAuthTest.kt (the OAuth state mapping)

fn token_error(error: &str) -> DebridApiResponse<PremiumizeDeviceTokenDto> {
    let body = PremiumizeDeviceTokenDto {
        error: Some(error.to_string()),
        error_description: Some(error.to_string()),
        ..Default::default()
    };
    DebridApiResponse::new(400, Some(body), format!(r#"{{"error":"{error}"}}"#))
}

#[test]
fn pending_and_slow_down_both_mean_pending() {
    for error in ["authorization_pending", "slow_down"] {
        assert!(matches!(
            premiumize_device_authorization_token_result(token_error(error)),
            DebridDeviceAuthorizationTokenResult::Pending
        ));
    }
}

#[test]
fn success_expired_and_denied_oauth_states_are_mapped() {
    let body = PremiumizeDeviceTokenDto {
        access_token: Some("pm-token".to_string()),
        token_type: Some("Bearer".to_string()),
        ..Default::default()
    };
    assert!(matches!(
        premiumize_device_authorization_token_result(DebridApiResponse::new(200, Some(body), String::new())),
        DebridDeviceAuthorizationTokenResult::Authorized { .. }
    ));
    assert!(matches!(
        premiumize_device_authorization_token_result(token_error("invalid_grant")),
        DebridDeviceAuthorizationTokenResult::Expired
    ));
    assert!(matches!(
        premiumize_device_authorization_token_result(token_error("access_denied")),
        DebridDeviceAuthorizationTokenResult::Failed { .. }
    ));
}
