//! Kotlin MdbListApiClientTest and MdbListAccountControllerTest.
use super::auth::*;
use super::http::*;
use super::sync::MdbListSyncError;
use super::test_support::*;

fn connected() -> Harness {
    let h = Harness::new();
    h.connected();
    h
}
fn api(h: &Harness) -> &MdbListApiClient {
    &h.tracker().api
}
fn status_of(error: anyhow::Error) -> Option<u16> {
    error.downcast::<MdbListApiException>().expect("api error").status
}
fn authed(h: &Harness) -> bool {
    h.store().state.value().is_authenticated
}
fn username(h: &Harness) -> Option<String> {
    h.store().state.value().user.and_then(|u| u.username)
}

#[tokio::test]
async fn list_update_and_delete_preserve_scope_and_never_retry_ambiguous_failures() {
    for method in [MdbListHttpMethod::Put, MdbListHttpMethod::Delete] {
        for status in [204, 500] {
            let h = connected();
            h.reply(status, "");
            let result = if method == MdbListHttpMethod::Put {
                api(&h).put("/lists/42", "list-body", h.scope()).await
            } else {
                api(&h).delete("/lists/42", h.scope()).await
            };
            if status == 204 {
                assert_eq!(204, result.unwrap().status);
            } else {
                assert_eq!(Some(status), status_of(result.err().unwrap()));
            }
            assert_eq!(1, h.engine.count());
            assert_eq!(method, h.engine.last().method);
            assert!(!h.engine.last().retry_safe);
        }
    }
}

#[tokio::test]
async fn initial_user_response_quota_follows_the_newly_identified_account() {
    let h = connected();
    let reset = ((h.now() + 60_000) / 1_000).to_string();
    h.engine.reply(200, r#"{"user_id":42,"username":"viewer"}"#, &[("X-RateLimit-Remaining", "0"), ("X-RateLimit-Reset", &reset)]);
    api(&h).refresh_user(h.scope()).await.unwrap();
    let blocked = api(&h).get("/sync/playback", &[], h.scope()).await;
    assert!(blocked.err().unwrap().is::<MdbListApiException>());
    assert_eq!(1, h.engine.count());
}

#[tokio::test]
async fn valid_token_reads_user_once_and_stores_identity() {
    let h = connected();
    h.ok(r#"{"user_id":42,"username":"viewer","is_supporter":true,"unknown":"field"}"#);
    let user = api(&h).refresh_user(h.scope()).await.unwrap();
    assert_eq!(Some(42), user.id);
    assert_eq!(Some("viewer".to_string()), username(&h));
    assert!(user.is_supporter);
    assert_eq!(1, h.engine.count());
    assert_eq!(Some("access-one"), h.engine.last().access_token.as_deref());
    assert!(h.engine.last().query.is_empty());
}

#[tokio::test]
async fn rejected_access_token_refreshes_then_replays_original_request_exactly_once() {
    let h = connected();
    h.reply(401, "{}");
    h.ok(TOKEN_RESPONSE);
    h.ok(r#"{"added":{"movies":1}}"#);
    api(&h).post("/sync/watched", "movie-body", h.scope(), &[]).await.unwrap();
    assert_eq!(vec!["/sync/watched", "/oauth/token/", "/sync/watched"], h.engine.paths());
    assert_eq!(Some("access-two"), h.engine.last().access_token.as_deref());
    assert_eq!("movie-body", h.engine.last().body);
}

#[tokio::test]
async fn second_unauthorized_response_ends_connection_instead_of_refreshing_forever() {
    let h = connected();
    h.reply(401, "{}");
    h.ok(TOKEN_RESPONSE);
    h.reply(401, "{}");
    let result = api(&h).get("/sync/playback", &[], h.scope()).await;
    assert!(result.err().unwrap().is::<MdbListAuthException>());
    assert_eq!(3, h.engine.count());
    assert!(!authed(&h));
}

#[tokio::test]
async fn unrelated_http_failures_do_not_clear_connection() {
    for status in [400, 403, 404, 409] {
        let h = connected();
        h.reply(status, "{}");
        let result = api(&h).get("/sync/playback", &[], h.scope()).await;
        assert_eq!(Some(status), status_of(result.err().unwrap()));
        assert!(authed(&h));
        assert_eq!(1, h.engine.count());
    }
}

#[tokio::test]
async fn stale_profile_response_cannot_update_or_clear_another_account() {
    for status in [200, 401] {
        let h = connected();
        h.reply(status, r#"{"user_id":42,"username":"old-user"}"#);
        let app = h.app.clone();
        let expires = h.now() + 120_000;
        h.engine.on_request(move |_| {
            let store = &app.metadata.mdb_list_tracker.store;
            store.select_profile(2);
            let tokens = MdbListTokens {
                access_token: "profile-two-access".into(),
                refresh_token: "profile-two-refresh".into(),
                expires_at_epoch_ms: expires,
            };
            store.authorize(tokens, store.scope());
        });
        let result = api(&h).refresh_user(h.scope()).await;
        assert!(is_cancelled(&result.err().unwrap()));
        assert_eq!(Some("profile-two-access".to_string()), h.store().authorization().map(|a| a.tokens.access_token));
        assert!(h.store().state.value().user.is_none());
        assert_eq!(1, h.engine.count());
    }
}

#[tokio::test]
async fn malformed_user_response_never_overwrites_cached_identity() {
    let h = connected();
    let user = MdbListUser { id: Some(42), username: Some("existing".into()), ..Default::default() };
    h.store().save_user(user, h.scope());
    h.ok("{}");
    assert!(api(&h).refresh_user(h.scope()).await.err().unwrap().is::<MdbListAuthException>());
    assert_eq!(Some("existing".to_string()), username(&h));
}

// ---- MdbListAccountControllerTest ----

#[tokio::test]
async fn failed_remote_revocation_keeps_local_disconnect_and_explains_remaining_access() {
    let h = connected();
    let controller = &h.tracker().account;
    h.reply(503, "{}");
    controller.disconnect(None).await;
    assert!(!authed(&h));
    assert!(controller.status.value().revoke_failed);
    assert_eq!(Some(h.scope()), controller.status.value().scope);
    h.ok(DEVICE_RESPONSE);
    controller.connect(None).await;
    assert!(!controller.status.value().revoke_failed);
    controller.stop_polling();
}

/// Rust drops a stale action silently instead of throwing.
#[tokio::test]
async fn successful_revocation_clears_busy_state_and_stale_disconnect_cannot_affect_new_profile() {
    let h = connected();
    let controller = &h.tracker().account;
    h.reply(204, "{}");
    controller.disconnect(None).await;
    assert!(!controller.status.value().is_busy);
    assert!(!controller.status.value().revoke_failed);
    assert_eq!(Some(h.scope()), controller.status.value().scope);
    let stale = h.scope();
    h.store().select_profile(2);
    h.connected();
    controller.disconnect(Some(stale)).await;
    assert!(authed(&h));
    assert_eq!(1, h.engine.count());
}

/// The approval callback is the user lookup in Rust, so it adds a third request.
#[tokio::test]
async fn connection_polls_after_interval_and_publishes_approved_scope() {
    let h = Harness::new();
    let controller = &h.tracker().account;
    h.ok(DEVICE_RESPONSE);
    let url = controller.connect(None).await.unwrap();
    assert!(url.starts_with("https://mdblist.com/oauth/device/"));
    assert_eq!(1, h.engine.count());
    assert!(!controller.status.value().is_busy);
    h.ok(TOKEN_RESPONSE);
    h.ok(r#"{"user_id":42,"username":"viewer"}"#);
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(vec![5_000], h.sleeps());
    assert!(authed(&h));
    assert_eq!(vec!["/oauth/device-authorization/", "/oauth/token/", "/user"], h.engine.paths());
    assert_eq!(Some(42), h.store().state.value().user.and_then(|u| u.id));
}

#[tokio::test]
async fn cancel_and_profile_change_reject_old_screen_actions() {
    let h = Harness::new();
    let controller = &h.tracker().account;
    h.ok(DEVICE_RESPONSE);
    controller.connect(None).await;
    controller.cancel(None);
    h.advance(10_000);
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(1, h.engine.count());
    let old = h.scope();
    h.store().select_profile(2);
    assert!(controller.connect(Some(old)).await.is_none());
    controller.disconnect(Some(old)).await;
    assert_eq!(1, h.engine.count());
}

#[tokio::test]
async fn reopening_pending_sign_in_reuses_code_and_connection_errors_can_be_retried() {
    let h = Harness::new();
    let controller = &h.tracker().account;
    h.reply(503, "{}");
    assert!(controller.connect(None).await.is_none());
    assert_eq!(Some(MdbListSyncError::Unavailable), controller.status.value().error);
    h.ok(DEVICE_RESPONSE);
    let first = controller.connect(None).await;
    let second = controller.connect(None).await;
    assert_eq!(first, second);
    assert_eq!(2, h.engine.count());
    assert_eq!(None, controller.status.value().error);
    controller.stop_polling();
}
