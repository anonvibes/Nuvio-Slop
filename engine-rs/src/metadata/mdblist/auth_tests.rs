//! Kotlin MdbListAuthStoreTest and MdbListAuthRepositoryTest.
use super::auth::*;
use super::test_support::*;
use crate::core::storage::Store;

fn stored(h: &Harness, profile_id: i32) -> Option<String> {
    let store: std::sync::Arc<Store> = h.app.core.storage.store(AUTH_STORE);
    store.get_string(&format!("mdblist_auth_payload_{profile_id}"))
}
fn user(id: i64, name: &str) -> MdbListUser {
    MdbListUser { id: Some(id), username: Some(name.into()), ..Default::default() }
}
fn authed(h: &Harness) -> bool {
    h.store().state.value().is_authenticated
}
fn access(h: &Harness) -> Option<String> {
    h.store().authorization().map(|a| a.tokens.access_token)
}
fn refresh(h: &Harness) -> Option<String> {
    h.store().authorization().map(|a| a.tokens.refresh_token)
}
fn auth_error(error: anyhow::Error) -> MdbListAuthError {
    error.downcast::<MdbListAuthException>().expect("auth error").0
}
fn cancelled<T>(result: anyhow::Result<T>) {
    assert!(is_cancelled(&result.err().expect("cancelled")));
}

#[tokio::test]
async fn profile_switches_load_isolated_credentials_and_reject_stale_scope() {
    let h = Harness::new();
    h.connected();
    let first = h.scope();
    h.store().select_profile(2);
    assert!(!authed(&h));
    h.connected_with("second", "second-refresh", 120_000);
    h.store().select_profile(1);
    assert_eq!(Some("access-one".to_string()), access(&h));
    assert!(!h.store().is_current(first));
    assert!(!h.store().save_user(user(99, "stale"), first));
    assert!(!h.store().clear_auth(first, None, None));
}

#[tokio::test]
async fn credentials_survive_process_restart_through_persistence() {
    let h = Harness::new();
    h.connected();
    h.store().save_user(user(42, "viewer"), h.scope());
    let reloaded = MdbListAuthStore::new(h.app.core.clone());
    let tokens = reloaded.authorization().unwrap().tokens;
    assert_eq!("access-one", tokens.access_token);
    assert_eq!("refresh-one", tokens.refresh_token);
    assert_eq!(Some(42), reloaded.state.value().user.unwrap().id);
}

#[tokio::test]
async fn removing_a_profile_deletes_only_that_profiles_credentials() {
    let h = Harness::new();
    h.connected();
    h.store().select_profile(2);
    h.connected_with("second", "second-refresh", 120_000);
    h.store().remove_profile(1);
    assert!(authed(&h));
    assert!(stored(&h, 1).is_none());
    assert!(stored(&h, 2).is_some());
    h.store().remove_profile(2);
    assert!(!authed(&h));
    assert!((1..=crate::account::MAX_PROFILES).all(|id| stored(&h, id).is_none()));
}

#[tokio::test]
async fn account_cleanup_deletes_every_profile_and_invalidates_current_operations() {
    let h = Harness::new();
    h.connected();
    h.store().select_profile(2);
    h.connected_with("second", "second-refresh", 120_000);
    let scope = h.scope();
    h.store().clear_all_profiles();
    assert!((1..=crate::account::MAX_PROFILES).all(|id| stored(&h, id).is_none()));
    assert!(!authed(&h));
    assert!(!h.store().is_current(scope));
}

#[tokio::test]
async fn late_unauthorized_response_for_rotated_token_cannot_clear_new_credentials() {
    let h = Harness::new();
    h.connected();
    let original = h.store().authorization().unwrap();
    h.store().refresh_tokens(
        MdbListTokens { access_token: "new".into(), refresh_token: "new-refresh".into(), expires_at_epoch_ms: h.now() + 600_000 },
        &original,
    );
    assert!(!h.store().clear_auth(original.scope, None, Some("access-one")));
    assert_eq!(Some("new".to_string()), access(&h));
}

#[tokio::test]
async fn corrupt_persisted_state_does_not_appear_connected() {
    let h = Harness::new();
    h.app.core.storage.store(AUTH_STORE).put_string("mdblist_auth_payload_1", Some("invalid"));
    let store = MdbListAuthStore::new(h.app.core.clone());
    store.scope();
    assert!(!store.state.value().is_authenticated);
}

#[tokio::test]
async fn device_flow_uses_form_encoded_public_client_and_stores_both_verification_links() {
    let h = Harness::new();
    let session = h.pending().await;
    assert_eq!(1, h.engine.count());
    let request = h.engine.last();
    assert_eq!("/oauth/device-authorization/", request.path);
    let expected = [("client_id", "public-client"), ("scope", "write")]
        .map(|(k, v)| (k.to_string(), v.to_string()));
    assert_eq!(std::collections::BTreeMap::from(expected), form_of(&request));
    assert!(request.access_token.is_none());
    assert!(!request.retry_safe);
    assert_eq!("ABCD-EFGH", session.user_code);
    assert_eq!("https://mdblist.com/oauth/device/?user_code=ABCD-EFGH", session.verification_uri_complete);
    assert_eq!(h.now() + 300_000, session.expires_at_epoch_ms);
    assert!(!authed(&h));
}

#[tokio::test]
async fn missing_client_fails_before_network_access() {
    let h = Harness::new();
    set_client_id("");
    let error = h.auth().start_device_authorization(h.scope()).await.err().unwrap();
    assert_eq!(MdbListAuthError::MissingClientId, auth_error(error));
    assert_eq!(0, h.engine.count());
}

#[tokio::test]
async fn untrusted_verification_destination_and_invalid_response_do_not_persist_authorization() {
    for body in [
        "{}".to_string(),
        "not-json".to_string(),
        DEVICE_RESPONSE.replace("https://mdblist.com", "https://example.com"),
        DEVICE_RESPONSE.replace("\"expires_in\":300", "\"expires_in\":-1"),
        DEVICE_RESPONSE.replace("\"interval\":5", "\"interval\":0"),
    ] {
        let h = Harness::new();
        h.ok(&body);
        let error = h.auth().start_device_authorization(h.scope()).await.err().unwrap();
        assert_eq!(MdbListAuthError::InvalidResponse, auth_error(error));
        assert!(h.store().state.value().session.is_none());
    }
}

#[tokio::test]
async fn polling_before_server_interval_makes_no_request() {
    let h = Harness::new();
    h.pending().await;
    for _ in 0..3 {
        assert_eq!(MdbListDevicePollResult::Pending, h.auth().poll_device_authorization(h.scope()).await.unwrap());
    }
    assert_eq!(1, h.engine.count());
}

#[tokio::test]
async fn pending_response_preserves_device_code_and_schedules_next_poll() {
    let h = Harness::new();
    h.pending().await;
    h.advance(5_000);
    h.reply(400, r#"{"error":"authorization_pending"}"#);
    assert_eq!(MdbListDevicePollResult::Pending, h.auth().poll_device_authorization(h.scope()).await.unwrap());
    let request = h.engine.last();
    assert_eq!("/oauth/token/", request.path);
    let form = form_of(&request);
    assert_eq!("device-secret", form["device_code"]);
    assert_eq!("urn:ietf:params:oauth:grant-type:device_code", form["grant_type"]);
    assert_eq!("write", form["scope"]);
    assert_eq!(h.now() + 5_000, h.store().state.value().session.unwrap().next_poll_at_epoch_ms);
}

#[tokio::test]
async fn slow_down_permanently_increases_polling_interval() {
    let h = Harness::new();
    h.pending().await;
    let interval = || h.store().state.value().session.unwrap().interval_seconds;
    h.advance(5_000);
    h.reply(400, r#"{"error":"slow_down"}"#);
    h.auth().poll_device_authorization(h.scope()).await.unwrap();
    assert_eq!(10, interval());
    h.advance(5_000);
    h.auth().poll_device_authorization(h.scope()).await.unwrap();
    assert_eq!(2, h.engine.count());
    h.advance(5_000);
    h.reply(400, r#"{"error":"slow_down"}"#);
    h.auth().poll_device_authorization(h.scope()).await.unwrap();
    assert_eq!(15, interval());
}

#[tokio::test]
async fn expired_local_session_ends_without_polling() {
    let h = Harness::new();
    h.pending().await;
    h.advance(300_000);
    assert_eq!(MdbListDevicePollResult::Expired, h.auth().poll_device_authorization(h.scope()).await.unwrap());
    assert!(h.store().state.value().session.is_none());
    assert_eq!(1, h.engine.count());
}

#[tokio::test]
async fn denial_and_server_expiry_clear_pending_secret() {
    for (code, expected) in [("access_denied", MdbListDevicePollResult::Denied), ("expired_token", MdbListDevicePollResult::Expired)] {
        let h = Harness::new();
        h.pending().await;
        h.advance(5_000);
        h.reply(400, &format!(r#"{{"error":"{code}"}}"#));
        assert_eq!(expected, h.auth().poll_device_authorization(h.scope()).await.unwrap());
        assert!(h.store().device_code(h.scope()).is_none());
        assert!(!authed(&h));
    }
}

#[tokio::test]
async fn approval_stores_renewable_credentials_without_an_extra_identity_or_sync_request() {
    let h = Harness::new();
    h.pending().await;
    h.advance(5_000);
    h.ok(TOKEN_RESPONSE);
    assert_eq!(MdbListDevicePollResult::Authorized, h.auth().poll_device_authorization(h.scope()).await.unwrap());
    assert_eq!(Some("access-two".to_string()), access(&h));
    assert_eq!(Some("refresh-two".to_string()), refresh(&h));
    assert!(h.store().state.value().session.is_none());
    assert!(h.store().device_code(h.scope()).is_none());
    assert_eq!(2, h.engine.count());
}

#[tokio::test]
async fn read_only_token_cannot_silently_enable_watched_writes() {
    let h = Harness::new();
    h.pending().await;
    h.advance(5_000);
    h.ok(&TOKEN_RESPONSE.replace("\"scope\":\"write\"", "\"scope\":\"read\""));
    let error = h.auth().poll_device_authorization(h.scope()).await.err().unwrap();
    assert_eq!(MdbListAuthError::InsufficientScope, auth_error(error));
    assert!(!authed(&h));
}

#[tokio::test]
async fn profile_change_and_cancellation_reject_late_device_and_token_responses() {
    for approve in [false, true] {
        let h = Harness::new();
        if approve {
            h.pending().await;
            h.advance(5_000);
            h.ok(TOKEN_RESPONSE);
        } else {
            h.ok(DEVICE_RESPONSE);
        }
        let app = h.app.clone();
        h.engine.on_request(move |_| app.metadata.mdb_list_tracker.store.select_profile(2));
        let scope = h.scope();
        if approve {
            cancelled(h.auth().poll_device_authorization(scope).await);
        } else {
            cancelled(h.auth().start_device_authorization(scope).await);
        }
        assert!(!authed(&h));
        assert!(h.store().state.value().session.is_none());
        h.store().select_profile(1);
        assert!(!authed(&h));
    }
    let h = Harness::new();
    h.ok(DEVICE_RESPONSE);
    let app = h.app.clone();
    h.engine.on_request(move |_| app.metadata.mdb_list_tracker.auth.cancel_device_authorization());
    cancelled(h.auth().start_device_authorization(h.scope()).await);
    assert!(h.store().state.value().session.is_none());
}

#[tokio::test]
async fn queued_account_actions_cannot_use_another_profile_or_a_replaced_session() {
    for switch_profile in [false, true] {
        let h = Harness::new();
        let scope = h.scope();
        if switch_profile {
            h.store().select_profile(2);
        } else {
            h.store().cancel_session(None, scope);
        }
        cancelled(h.auth().start_device_authorization(scope).await);
        cancelled(h.auth().poll_device_authorization(scope).await);
        h.connected();
        cancelled(h.auth().try_disconnect(scope).await);
        assert!(authed(&h));
        assert_eq!(0, h.engine.count());
    }
}

#[tokio::test]
async fn simultaneous_requests_refresh_expiring_tokens_only_once() {
    let h = Harness::new();
    h.connected_with("access-one", "refresh-one", 30_000);
    let scope = h.scope();
    h.ok(TOKEN_RESPONSE);
    let results = futures::future::join_all((0..8).map(|_| h.auth().authorization(scope, None))).await;
    assert!(results.into_iter().all(|r| r.unwrap().tokens.access_token == "access-two"));
    assert_eq!(1, h.engine.count());
    assert_eq!("refresh_token", form_of(&h.engine.last())["grant_type"]);
    assert_eq!(Some("refresh-two".to_string()), refresh(&h));
}

#[tokio::test]
async fn refresh_response_may_retain_previous_refresh_token() {
    let h = Harness::new();
    h.connected_with("access-one", "refresh-one", 1);
    h.ok(r#"{"access_token":"renewed","token_type":"bearer","expires_in":300}"#);
    let current = h.auth().authorization(h.scope(), None).await.unwrap();
    assert_eq!("refresh-one", current.tokens.refresh_token);
}

#[tokio::test]
async fn invalid_grant_disconnects_while_transient_refresh_errors_keep_credentials() {
    for status in [400, 503] {
        let h = Harness::new();
        h.connected_with("access-one", "refresh-one", 1);
        h.reply(status, if status == 400 { r#"{"error":"invalid_grant"}"# } else { "{}" });
        assert!(h.auth().authorization(h.scope(), None).await.is_err());
        assert_eq!(status != 400, authed(&h));
        assert_eq!(1, h.engine.count());
    }
}

#[tokio::test]
async fn disconnect_removes_local_credentials_even_when_revocation_fails() {
    let h = Harness::new();
    h.connected();
    h.reply(503, "{}");
    assert!(!h.auth().try_disconnect(h.scope()).await.unwrap());
    assert!(!authed(&h));
    assert!(h.store().authorization().is_none());
    assert_eq!(1, h.engine.count());
    assert_eq!("/oauth/revoke_token/", h.engine.last().path);
    assert_eq!("refresh_token", form_of(&h.engine.last())["token_type_hint"]);
}
