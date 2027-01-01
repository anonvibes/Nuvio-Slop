//! Port of DesktopExternalProgressTest.kt: Continue Watching and scrobbling behind an external player.

use async_trait::async_trait;
use parking_lot::Mutex;

use super::*;
use crate::core::{Core, StateFlow};
use crate::testing::{FakeServer, Recorded};
use crate::tracking::{
    TrackingAuthProvider, TrackingCapability, TrackingProfileStore, TrackingProviderDescriptor, TrackingProviderId,
    TrackingScrobbler, TrackingSeekScrobblePolicy,
};
use crate::watch::{WatchProgressCodec, WatchProgressEntry};

struct FakeAuth(StateFlow<bool>);

impl TrackingProfileStore for FakeAuth {
    fn provider_id(&self) -> TrackingProviderId {
        TrackingProviderId::Simkl
    }
    fn on_profile_changed(&self) {}
    fn clear_local_state(&self) {}
    fn remove_stored_profile(&self, _profile_id: i32) {}
}

impl TrackingAuthProvider for FakeAuth {
    fn descriptor(&self) -> TrackingProviderDescriptor {
        TrackingProviderDescriptor {
            id: TrackingProviderId::Simkl,
            display_name: "Test".to_string(),
            capabilities: [TrackingCapability::Scrobble].into_iter().collect(),
        }
    }
    fn is_authenticated(&self) -> StateFlow<bool> {
        self.0.clone()
    }
    fn ensure_loaded(&self) {}
}

#[derive(Default)]
struct Scrobbled {
    actions: Mutex<Vec<&'static str>>,
    events: Mutex<Vec<TrackingScrobbleEvent>>,
}

struct FakeScrobbler {
    policy: TrackingSeekScrobblePolicy,
    seen: Arc<Scrobbled>,
    gate: Arc<tokio::sync::Semaphore>,
}

#[async_trait]
impl TrackingScrobbler for FakeScrobbler {
    fn provider_id(&self) -> TrackingProviderId {
        TrackingProviderId::Simkl
    }
    fn seek_scrobble_policy(&self) -> TrackingSeekScrobblePolicy {
        self.policy
    }
    async fn scrobble(
        &self,
        _profile_id: i32,
        action: TrackingScrobbleAction,
        event: &TrackingScrobbleEvent,
    ) -> anyhow::Result<()> {
        let _open = self.gate.acquire().await?;
        self.seen.actions.lock().push(action.wire_value());
        self.seen.events.lock().push(event.clone());
        Ok(())
    }
}

struct Fixture {
    app: Arc<App>,
    server: FakeServer,
    seen: Arc<Scrobbled>,
    gate: Arc<tokio::sync::Semaphore>,
    session: WatchProgressPlaybackSession,
    base: Instant,
}

async fn fixture(id: &str) -> Fixture {
    // The default is MDBList's: a seek closes the scrobble and opens a new one.
    fixture_with(id, TrackingSeekScrobblePolicy::StopAndRestart).await
}

async fn fixture_with(id: &str, policy: TrackingSeekScrobblePolicy) -> Fixture {
    let server = FakeServer::start(|_: &Recorded| (200, Value::Null)).await;
    let app = App::new(Core::for_tests(Some(&server.url)));
    app.watch.watch_progress_repository.ensure_loaded();
    app.watch.watched_repository.ensure_loaded();
    let seen = Arc::new(Scrobbled::default());
    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    let registry = &app.tracking.tracking_provider_registry;
    registry.register(Arc::new(FakeAuth(StateFlow::new(true))));
    registry.register_scrobbler(Arc::new(FakeScrobbler { policy, seen: seen.clone(), gate: gate.clone() }));
    let session = WatchProgressPlaybackSession {
        profile_id: app.account.profile_repository.active_profile_id(),
        content_type: "movie".to_string(),
        parent_meta_id: id.to_string(),
        parent_meta_type: "movie".to_string(),
        video_id: id.to_string(),
        title: "External playback".to_string(),
        logo: None,
        poster: Some("poster".to_string()),
        background: Some("background".to_string()),
        season_number: None,
        episode_number: None,
        episode_title: None,
        episode_thumbnail: None,
        provider_name: None,
        provider_addon_id: None,
        last_stream_title: None,
        last_stream_subtitle: None,
        pause_description: None,
        last_source_url: None,
    };
    Fixture { app, server, seen, gate, session, base: Instant::now() }
}

fn sample(position_ms: i64, duration_ms: i64, playing: bool) -> ExternalPlaybackSample {
    ExternalPlaybackSample { position_ms, duration_ms, playing, ended: false }
}

impl Fixture {
    fn at(&self, millis: u64) -> Instant {
        self.base + Duration::from_millis(millis)
    }

    fn home_item(&self) -> Option<WatchProgressEntry> {
        let entries = self.app.watch.watch_progress_repository.continue_watching();
        entries.into_iter().find(|e| e.video_id == self.session.video_id)
    }

    fn home_position(&self) -> Option<i64> {
        self.home_item().map(|e| e.last_position_ms)
    }

    fn actions(&self) -> Vec<&'static str> {
        self.seen.actions.lock().clone()
    }

    fn percents(&self) -> Vec<f64> {
        self.seen.events.lock().iter().map(|e| (e.progress_percent * 1000.0).round() / 1000.0).collect()
    }

    fn pushed(&self, position: i64) -> bool {
        self.server.requests().iter().any(|request| {
            request.path.ends_with("/sync_push_watch_progress")
                && request.json()["p_entries"]
                    .as_array()
                    .is_some_and(|entries| entries.iter().any(|e| e["position"] == position))
        })
    }

    async fn await_push(&self, position: i64) {
        until(|| self.pushed(position)).await;
    }
}

async fn until(mut condition: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("timed out");
}

/// The seek debounce: the tracker must be waiting for it, then it runs out.
fn settle_seek(tracker: &mut Tracker) {
    assert!(tracker.seek_due.is_some(), "no seek is pending");
    tracker.seek_settled();
}

#[tokio::test]
async fn live_progress_and_early_exit() {
    let fixture = fixture("tt9010123").await;
    let (mut tracker, sender) = Tracker::new(fixture.app.clone(), fixture.session.clone());
    tracker.update_at(sample(20_000, 200_000, true), fixture.at(0));
    assert_eq!(fixture.home_position(), Some(20_000));
    tracker.update_at(sample(30_000, 200_000, true), fixture.at(10_000));
    let item = fixture.home_item().expect("item");
    assert_eq!(item.last_position_ms as f32 / item.duration_ms as f32, 0.15);
    tracker.update_at(sample(32_000, 200_000, false), fixture.at(12_000));
    tracker.update_at(sample(32_000, 200_000, false), fixture.at(13_000));
    assert_eq!(fixture.home_position(), Some(32_000));
    tracker.update_at(sample(32_000, 200_000, true), fixture.at(14_000));
    tracker.update_at(sample(56_000, 200_000, true), fixture.at(14_500));
    tracker.update_at(sample(80_000, 200_000, true), fixture.at(15_000));
    settle_seek(&mut tracker);
    assert_eq!(fixture.home_position(), Some(80_000));
    tracker.update_at(sample(83_000, 200_000, true), fixture.at(18_000));
    let result = tracker.finish(sender).await.expect("result");
    assert!(result.ended_by_user);
    record_external_playback_progress(&fixture.app, &result, None).await;
    assert_eq!(fixture.home_position(), Some(83_000));
    assert_eq!(fixture.actions(), ["start", "pause", "start", "stop", "start", "stop"]);
    assert_eq!(fixture.percents(), [10.0, 16.0, 16.0, 40.0, 40.0, 41.5]);
    let id = Some(fixture.session.video_id.as_str());
    assert!(fixture.seen.events.lock().iter().all(|e| e.media.ids.imdb.as_deref() == id));
    fixture.await_push(32_000).await;
    fixture.await_push(80_000).await;
    fixture.await_push(83_000).await;
}

#[tokio::test]
async fn completion_removes_continue_watching_and_records_history() {
    let fixture = fixture("tt9010124").await;
    let (mut tracker, sender) = Tracker::new(fixture.app.clone(), fixture.session.clone());
    tracker.update(sample(20_000, 200_000, true));
    assert!(fixture.home_item().is_some());
    tracker.update(ExternalPlaybackSample { ended: true, ..sample(199_000, 200_000, false) });
    let result = tracker.finish(sender).await.expect("result");
    record_external_playback_progress(&fixture.app, &result, None).await;
    assert!(fixture.home_item().is_none());
    let watched = &fixture.app.watch.watched_repository;
    until(|| watched.is_watched(&fixture.session.video_id, "movie", None, None)).await;
    assert_eq!(fixture.actions(), ["start", "stop"]);
    assert_eq!(fixture.percents().last(), Some(&100.0));
    fixture.await_push(200_000).await;
    until(|| fixture.server.requests().iter().any(|r| r.path.ends_with("/sync_push_watched_items"))).await;
}

#[tokio::test]
async fn episode_seek_uses_the_connected_providers_policy() {
    let fixture = fixture_with("tt9010126", TrackingSeekScrobblePolicy::None).await;
    let series = WatchProgressPlaybackSession {
        content_type: "series".to_string(),
        parent_meta_type: "series".to_string(),
        video_id: "tt9010126:2:4".to_string(),
        season_number: Some(2),
        episode_number: Some(4),
        episode_title: Some("Episode four".to_string()),
        ..fixture.session.clone()
    };
    let (mut tracker, sender) = Tracker::new(fixture.app.clone(), series.clone());
    tracker.update_at(sample(95_000, 200_000, true), fixture.at(0));
    tracker.update_at(sample(45_000, 200_000, true), fixture.at(500));
    settle_seek(&mut tracker);
    fixture.await_push(45_000).await;
    let result = tracker.finish(sender).await.expect("result");
    record_external_playback_progress(&fixture.app, &result, Some(&fixture.session)).await;
    let entries = fixture.app.watch.watch_progress_repository.continue_watching();
    let item = entries.into_iter().find(|e| e.parent_meta_id == series.parent_meta_id).expect("item");
    assert_eq!(item.video_id, series.video_id);
    assert_eq!(item.last_position_ms, 45_000);
    assert_eq!(fixture.actions(), ["start", "stop"]);
    assert_eq!(fixture.percents().last(), Some(&22.5));
    let events = fixture.seen.events.lock();
    let media = &events.last().expect("event").media;
    let episode = media.episode.as_ref().expect("episode");
    assert_eq!((episode.season, episode.number), (Some(2), 4));
    assert_eq!(media.ids.imdb.as_deref(), Some(series.parent_meta_id.as_str()));
}

#[tokio::test]
async fn paused_seek_updates_home_even_after_a_long_pause() {
    let fixture = fixture("tt9010127").await;
    let (mut tracker, sender) = Tracker::new(fixture.app.clone(), fixture.session.clone());
    tracker.update_at(sample(20_000, 200_000, true), fixture.at(0));
    tracker.update_at(sample(21_000, 200_000, false), fixture.at(1_000));
    tracker.update_at(sample(41_000, 200_000, false), fixture.at(31_000));
    settle_seek(&mut tracker);
    fixture.await_push(21_000).await;
    fixture.await_push(41_000).await;
    assert_eq!(fixture.home_position(), Some(41_000));
    tracker.update_at(sample(0, 200_000, false), fixture.at(32_000));
    let result = tracker.finish(sender).await.expect("result");
    record_external_playback_progress(&fixture.app, &result, None).await;
    assert_eq!(fixture.actions(), ["start", "pause", "stop"]);
    assert_eq!(fixture.percents().last(), Some(&0.0));
}

#[tokio::test]
async fn final_position_is_visible_while_start_scrobble_is_pending() {
    let fixture = fixture("tt9010128").await;
    let closed = fixture.gate.acquire().await.expect("gate");
    let (mut tracker, sender) = Tracker::new(fixture.app.clone(), fixture.session.clone());
    tracker.update_at(sample(20_000, 200_000, true), fixture.at(0));
    tracker.update_at(sample(26_000, 200_000, true), fixture.at(6_000));
    let finishing = tokio::spawn(tracker.finish(sender));
    until(|| fixture.home_position() == Some(26_000)).await;
    assert!(fixture.seen.events.lock().is_empty());
    drop(closed);
    let result = finishing.await.expect("finish").expect("result");
    record_external_playback_progress(&fixture.app, &result, None).await;
    assert_eq!(fixture.actions(), ["start", "stop"]);
    fixture.await_push(26_000).await;
}

#[tokio::test]
async fn invalid_samples_and_other_profiles_do_not_scrobble() {
    let fixture = fixture("tt9010125").await;
    let other = WatchProgressPlaybackSession { profile_id: 99, ..fixture.session.clone() };
    let (mut tracker, sender) = Tracker::new(fixture.app.clone(), other.clone());
    tracker.update(sample(0, 182_000, true));
    tracker.update(sample(10_000, 182_000, false));
    tracker.update(sample(5_000, 0, true));
    tracker.update(ExternalPlaybackSample { ended: true, ..sample(5_000, 30_000, true) });
    // Nothing was taken, so finishing now would give no result.
    assert!(tracker.last.is_none());
    tracker.update(sample(20_000, 182_000, true));
    let result = tracker.finish(sender).await.expect("result");
    record_external_playback_progress(&fixture.app, &result, Some(&fixture.session)).await;
    assert!(fixture.home_item().is_none());
    assert!(fixture.seen.events.lock().is_empty());
    fixture.await_push(20_000).await;
    let payload = fixture
        .app
        .core
        .storage
        .store("nuvio_watch_progress")
        .get_string(&format!("watch_progress_{}", other.profile_id))
        .expect("stored");
    let stored = WatchProgressCodec::decode_entries(&payload);
    let entry = stored.iter().find(|e| e.video_id == other.video_id).expect("entry");
    assert_eq!(entry.last_position_ms, 20_000);
}
