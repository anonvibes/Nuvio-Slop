//! TrackingReadsTest.kt, TrackingScrobbleCoordinatorTest.kt and SimklSettingsPolicyTest.kt

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use nuvio_engine::tracking::{
    dispatch_tracking_scrobble, dispatch_tracking_seek_scrobble, simkl_settings_refresh_action, SimklSettingsRefreshAction,
    SimklStoredAuthState, TrackingExternalIds, TrackingLibraryTab, TrackingMediaKind, TrackingMediaReference,
    TrackingProviderId, TrackingScrobbleAction, TrackingScrobbleEvent, TrackingScrobbler, TrackingSeekScrobblePolicy,
};
use serde_json::json;

fn tab(key: &str) -> TrackingLibraryTab {
    serde_json::from_value(json!({
        "key": key, "title": key, "providerId": TrackingProviderId::Simkl,
        "kind": nuvio_engine::tracking::TrackingLibraryTabKind::Status,
    }))
    .expect("tab")
}

#[test]
fn content_type_support_filters_provider_statuses() {
    let series_only = TrackingLibraryTab { supported_content_types: Some(vec!["series".to_string()]), ..tab("simkl:watching") };
    assert!(series_only.supports_content_type("SERIES"));
    assert!(!series_only.supports_content_type("movie"));
    assert!(tab("trakt:watchlist").supports_content_type("movie"));
}

struct FakeScrobbler {
    provider: TrackingProviderId,
    policy: TrackingSeekScrobblePolicy,
    fails: bool,
    calls: AtomicUsize,
}

impl FakeScrobbler {
    fn new(provider: TrackingProviderId, policy: TrackingSeekScrobblePolicy, fails: bool) -> Arc<Self> {
        Arc::new(Self { provider, policy, fails, calls: AtomicUsize::new(0) })
    }
    fn count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl TrackingScrobbler for FakeScrobbler {
    fn provider_id(&self) -> TrackingProviderId {
        self.provider
    }
    fn seek_scrobble_policy(&self) -> TrackingSeekScrobblePolicy {
        self.policy
    }
    async fn scrobble(
        &self,
        _profile_id: i32,
        _action: TrackingScrobbleAction,
        _event: &TrackingScrobbleEvent,
    ) -> anyhow::Result<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fails {
            anyhow::bail!("offline");
        }
        Ok(())
    }
}

fn event(progress_percent: f64) -> TrackingScrobbleEvent {
    let media: TrackingMediaReference = serde_json::from_value(json!({
        "kind": TrackingMediaKind::Movie, "ids": TrackingExternalIds { imdb: Some("tt0111161".to_string()), ..Default::default() },
    }))
    .expect("media");
    TrackingScrobbleEvent::new(media, progress_percent)
}

#[tokio::test]
async fn one_provider_failing_does_not_stop_the_others() {
    let successful = FakeScrobbler::new(TrackingProviderId::Mdblist, TrackingSeekScrobblePolicy::None, false);
    let failing = FakeScrobbler::new(TrackingProviderId::Simkl, TrackingSeekScrobblePolicy::None, true);
    let scrobblers: Vec<Arc<dyn TrackingScrobbler>> = vec![successful.clone(), failing.clone()];
    let failures = dispatch_tracking_scrobble(&scrobblers, 2, TrackingScrobbleAction::Pause, &event(42.5)).await;
    assert_eq!(successful.count(), 1);
    assert_eq!(failing.count(), 1);
    assert_eq!(failures.iter().map(|f| f.provider_id).collect::<Vec<_>>(), vec![TrackingProviderId::Simkl]);
}

#[tokio::test]
async fn a_seek_reaches_only_providers_that_restart_scrobbles() {
    let restarting =
        FakeScrobbler::new(TrackingProviderId::Mdblist, TrackingSeekScrobblePolicy::StopAndRestart, false);
    let simkl = FakeScrobbler::new(TrackingProviderId::Simkl, TrackingSeekScrobblePolicy::None, false);
    let scrobblers: Vec<Arc<dyn TrackingScrobbler>> = vec![restarting.clone(), simkl.clone()];
    dispatch_tracking_seek_scrobble(&scrobblers, 2, TrackingScrobbleAction::Stop, &event(55.0)).await;
    assert_eq!(restarting.count(), 1);
    assert_eq!(simkl.count(), 0);
}

const EARLIER: &str = "2026-07-22T08:48:07Z";

#[test]
fn a_missing_activity_watermark_does_not_fetch_settings() {
    assert_eq!(simkl_settings_refresh_action(&SimklStoredAuthState::default(), None), SimklSettingsRefreshAction::None);
}

#[test]
fn the_first_watermark_is_recorded_after_the_sign_in_fetch() {
    let state = SimklStoredAuthState { has_fetched_user_settings: true, ..Default::default() };
    assert_eq!(simkl_settings_refresh_action(&state, Some(EARLIER)), SimklSettingsRefreshAction::RecordWatermark);
}

#[test]
fn a_changed_watermark_fetches_settings() {
    let state = SimklStoredAuthState {
        has_fetched_user_settings: true,
        settings_activity_watermark: Some(EARLIER.to_string()),
        ..Default::default()
    };
    assert_eq!(simkl_settings_refresh_action(&state, Some(EARLIER)), SimklSettingsRefreshAction::None);
    assert_eq!(
        simkl_settings_refresh_action(&state, Some("2026-07-22T09:12:30Z")),
        SimklSettingsRefreshAction::Fetch
    );
}

#[test]
fn an_old_saved_login_fetches_once_before_recording() {
    let state = SimklStoredAuthState { username: Some("Nuvio User".to_string()), ..Default::default() };
    assert_eq!(simkl_settings_refresh_action(&state, Some(EARLIER)), SimklSettingsRefreshAction::Fetch);
}
