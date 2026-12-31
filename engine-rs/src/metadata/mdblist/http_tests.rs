//! Kotlin MdbListHttpClientTest and MdbListNetworkEngineTest.
use std::sync::Arc;

use super::auth::is_cancelled;
use super::http::*;
use super::test_support::Harness;

fn client(h: &Harness) -> MdbListHttpClient {
    MdbListHttpClient::new(h.engine.clone())
}
fn get_keyed(key: &str) -> MdbListHttpRequest {
    let mut request = MdbListHttpRequest::new(MdbListHttpMethod::Get, "/sync/playback");
    request.limit_key = key.into();
    request
}
fn get() -> MdbListHttpRequest {
    get_keyed("account")
}
fn post() -> MdbListHttpRequest {
    MdbListHttpRequest::new(MdbListHttpMethod::Post, "/scrobble/stop")
}
async fn run(http: &MdbListHttpClient, request: MdbListHttpRequest) -> anyhow::Result<MdbListHttpResponse> {
    http.execute(&request, &|| Ok(())).await
}
async fn failure(http: &MdbListHttpClient, request: MdbListHttpRequest) -> MdbListApiException {
    run(http, request).await.err().expect("a failure").downcast::<MdbListApiException>().expect("api error")
}

#[tokio::test]
async fn read_retries_transient_failures_with_bounded_backoff() {
    let h = Harness::new();
    h.reply(503, "{}");
    h.reply(502, "{}");
    h.ok("response");
    let result = run(&client(&h), get()).await.unwrap();
    assert_eq!("response", result.body);
    assert_eq!(vec![1_000, 2_000], h.sleeps());
    assert_eq!(3, h.engine.count());
}

#[tokio::test]
async fn write_failures_never_retry_uncertain_mutations() {
    let h = Harness::new();
    let http = client(&h);
    h.reply(503, "{}");
    assert_eq!(503, run(&http, post()).await.unwrap().status);
    assert_eq!(1, h.engine.count());
    assert!(h.sleeps().is_empty());

    *h.engine.broken.lock() = true;
    let error = failure(&http, post()).await;
    assert_eq!(2, h.engine.count());
    assert!(!format!("{error} {error:?}").contains("Bearer"));
    assert!(std::error::Error::source(&error).is_none());
}

#[tokio::test]
async fn daily_quota_blocks_subsequent_calls_without_waiting_until_tomorrow() {
    let h = Harness::new();
    let http = client(&h);
    h.engine.reply(429, "{}", &[("Retry-After", "3600")]);
    let first = failure(&http, get()).await;
    let second = failure(&http, get()).await;
    assert_eq!(Some(h.now() + 3_600_000), first.retry_at_epoch_ms);
    assert_eq!(first.retry_at_epoch_ms, second.retry_at_epoch_ms);
    assert_eq!(1, h.engine.count());
    assert!(h.sleeps().is_empty());
    h.advance(3_600_000);
    h.ok("{}");
    assert_eq!(200, run(&http, get()).await.unwrap().status);
}

#[tokio::test]
async fn successful_last_allowed_request_blocks_later_reads_until_reset() {
    let h = Harness::new();
    let http = client(&h);
    let reset = ((h.now() + 60_000) / 1_000).to_string();
    h.engine.reply(200, "{}", &[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", &reset)]);
    assert_eq!(200, run(&http, get()).await.unwrap().status);
    failure(&http, get()).await;
    assert_eq!(1, h.engine.count());
}

#[tokio::test]
async fn one_account_rate_limit_does_not_prevent_another_account_request() {
    let h = Harness::new();
    let http = client(&h);
    h.reply(429, "{}");
    failure(&http, get_keyed("first")).await;
    h.ok("{}");
    assert_eq!(200, run(&http, get_keyed("second")).await.unwrap().status);
}

#[tokio::test]
async fn long_server_retry_after_returns_immediately() {
    let h = Harness::new();
    h.engine.reply(503, "{}", &[("Retry-After", "120")]);
    let error = failure(&client(&h), get()).await;
    assert_eq!(Some(h.now() + 120_000), error.retry_at_epoch_ms);
    assert!(h.sleeps().is_empty());
}

/// Cancellation in Rust is dropping the future.
#[tokio::test]
async fn cancellation_is_propagated_without_retry() {
    let h = Harness::new();
    let http = client(&h);
    h.engine.intercept(|_| Box::pin(std::future::pending()));
    let cancelled = tokio::time::timeout(std::time::Duration::from_millis(20), run(&http, get())).await;
    assert!(cancelled.is_err());
    assert_eq!(1, h.engine.count());
    assert!(h.sleeps().is_empty());
}

#[tokio::test]
async fn queued_old_profile_request_is_discarded_before_network_dispatch() {
    let h = Harness::new();
    let http = client(&h);
    let scope = h.scope();
    let release = Arc::new(tokio::sync::Notify::new());
    let held = release.clone();
    h.ok("{}");
    h.engine.intercept(move |_| {
        let held = held.clone();
        Box::pin(async move { held.notified().await })
    });
    let check = || h.store().check_scope(scope);
    let request = get();
    let (first, second, ()) = tokio::join!(run(&http, get()), http.execute(&request, &check), async {
        tokio::task::yield_now().await;
        h.store().select_profile(2);
        release.notify_one();
    });
    // The first request was dispatched before the switch and its caller accepts any profile.
    first.unwrap();
    assert!(is_cancelled(&second.err().expect("discarded")));
    assert_eq!(1, h.engine.count());
}

#[test]
fn retry_after_supports_http_dates_and_rejects_invalid_or_overflowing_values() {
    assert_eq!(Some(1_000), retry_after_epoch_ms("1", 0));
    assert_eq!(Some(1_445_412_480_000), retry_after_epoch_ms("Wed, 21 Oct 2015 07:28:00 GMT", 0));
    assert_eq!(None, retry_after_epoch_ms("-1", 0));
    assert_eq!(None, retry_after_epoch_ms(&i64::MAX.to_string(), 0));
    assert_eq!(None, retry_after_epoch_ms("invalid", 0));
}

#[allow(dead_code)]
fn engine_is_object_safe(engine: Arc<super::test_support::TestEngine>) -> Arc<dyn MdbListHttpEngine> {
    engine
}
