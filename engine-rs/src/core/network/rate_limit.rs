//! Kotlin `BackendRateLimit.kt`: cooldown after 429/503 and which requests may be retried.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

const DEFAULT_RETRY_DELAY_MS: i64 = 1_000;
const MAXIMUM_FALLBACK_DELAY_MS: i64 = 30_000;
const MAXIMUM_JITTER_MS: i64 = 1_000;

#[derive(Default)]
pub struct BackendRateLimitCoordinator {
    cooldown_until_epoch_ms: AtomicI64,
}

impl BackendRateLimitCoordinator {
    pub fn record(&self, retry_after_header: Option<&str>) {
        self.record_at(retry_after_header, crate::core::time::now_millis());
    }

    fn record_at(&self, retry_after_header: Option<&str>, now: i64) {
        let delay = retry_after_delay_millis(retry_after_header, now, DEFAULT_RETRY_DELAY_MS);
        self.cooldown_until_epoch_ms.fetch_max(now.saturating_add(delay), Ordering::SeqCst);
    }

    /// Time left to wait at `now`.
    pub fn wait_millis(&self, now: i64) -> i64 {
        (self.cooldown_until_epoch_ms.load(Ordering::SeqCst) - now).max(0)
    }

    pub async fn await_permission(&self) {
        loop {
            let wait = self.wait_millis(crate::core::time::now_millis());
            if wait <= 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(wait as u64)).await;
        }
    }

    pub fn clear(&self) {
        self.cooldown_until_epoch_ms.store(0, Ordering::SeqCst);
    }
}

pub fn is_retryable_backend_response(status: u16) -> bool {
    status == 429 || status == 503
}

pub fn should_apply_backend_cooldown(status: u16, retry_after_header: Option<&str>) -> bool {
    status == 429 || (status == 503 && retry_after_header.is_some_and(|h| !h.trim().is_empty()))
}

pub fn is_safe_backend_retry_request(method: &str, encoded_path: &str) -> bool {
    if method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD") {
        return true;
    }
    if !method.eq_ignore_ascii_case("POST") {
        return false;
    }
    let rpc = encoded_path.split_once("/rpc/").map(|(_, rest)| rest).unwrap_or("");
    let rpc = rpc.split('/').next().unwrap_or("");
    let rpc = rpc.split('?').next().unwrap_or("");
    rpc.starts_with("sync_pull_") || rpc.starts_with("sync_get_") || SAFE_READ_RPC_NAMES.contains(&rpc)
}

pub fn retry_after_delay_millis(retry_after_header: Option<&str>, now_epoch_ms: i64, fallback_delay_ms: i64) -> i64 {
    let value = retry_after_header.map(str::trim).unwrap_or("");
    if let Ok(seconds) = value.parse::<i64>() {
        return seconds.max(0).saturating_mul(1_000);
    }
    if !value.is_empty() {
        if let Ok(date) = chrono::DateTime::parse_from_rfc2822(value) {
            return (date.timestamp_millis() - now_epoch_ms).max(0);
        }
    }
    fallback_delay_ms.max(0)
}

pub fn backend_retry_delay_millis(retry_count: u32, retry_after_header: Option<&str>, now_epoch_ms: i64, jitter_ms: i64) -> i64 {
    let exponential = (DEFAULT_RETRY_DELAY_MS << retry_count.min(5)).min(MAXIMUM_FALLBACK_DELAY_MS);
    retry_after_delay_millis(retry_after_header, now_epoch_ms, exponential).saturating_add(jitter_ms.clamp(0, MAXIMUM_JITTER_MS))
}

/// Kotlin `Random.nextLong(MaximumJitterMs + 1)`.
pub fn random_jitter_ms() -> i64 {
    rand::Rng::gen_range(&mut rand::thread_rng(), 0..=MAXIMUM_JITTER_MS)
}

const SAFE_READ_RPC_NAMES: &[&str] = &[
    "get_avatar_catalog",
    "get_member_profile_avatar_catalog",
    "get_member_profile_background_catalog",
    "get_my_member_access",
    "get_my_membership_overview",
    "get_sync_code",
    "get_sync_overview",
    "get_sync_owner",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_supports_seconds_and_http_dates() {
        assert_eq!(retry_after_delay_millis(Some("30"), 0, 1_000), 30_000);
        assert_eq!(retry_after_delay_millis(Some("Wed, 21 Oct 2015 07:28:00 GMT"), 1_445_412_470_000, 1_000), 10_000);
        assert_eq!(retry_after_delay_millis(Some("invalid"), 0, 1_000), 1_000);
    }

    #[test]
    fn retry_delay_uses_bounded_fallback_and_adds_jitter() {
        assert_eq!(backend_retry_delay_millis(0, None, 0, 250), 1_250);
        assert_eq!(backend_retry_delay_millis(10, None, 0, 500), 30_500);
        assert_eq!(backend_retry_delay_millis(0, Some("60"), 0, 250), 60_250);
    }

    #[test]
    fn automatic_retries_are_limited_to_reads() {
        assert!(is_safe_backend_retry_request("GET", "/rest/v1/plugins"));
        assert!(is_safe_backend_retry_request("POST", "/rest/v1/rpc/sync_pull_library_delta"));
        assert!(is_safe_backend_retry_request("POST", "/rest/v1/rpc/get_my_member_access"));
        assert!(!is_safe_backend_retry_request("POST", "/rest/v1/rpc/sync_push_watch_progress"));
        assert!(!is_safe_backend_retry_request("POST", "/rest/v1/rpc/verify_profile_pin"));
        assert!(!is_safe_backend_retry_request("DELETE", "/rest/v1/library"));
    }

    #[test]
    fn cooldown_uses_retry_after_and_keeps_the_longest() {
        assert!(should_apply_backend_cooldown(429, None));
        assert!(should_apply_backend_cooldown(503, Some("10")));
        assert!(!should_apply_backend_cooldown(503, None));
        assert!(!should_apply_backend_cooldown(500, Some("10")));
        let coordinator = BackendRateLimitCoordinator::default();
        coordinator.record_at(Some("2"), 1_000);
        coordinator.record_at(Some("5"), 1_000);
        coordinator.record_at(Some("1"), 1_000);
        assert_eq!(coordinator.wait_millis(1_000), 5_000);
    }
}
