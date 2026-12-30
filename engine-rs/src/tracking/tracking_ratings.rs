//! Port of features/tracking/TrackingRatings.kt (interfaces only).
use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;

use async_trait::async_trait;

use crate::core::Core;

use super::tracking_media::TrackingMediaReference;
use super::tracking_provider::TrackingProviderId;
use super::tracking_writes::TrackingMutationResult;

#[async_trait]
pub trait TrackingRatingProvider: Send + Sync {
    fn provider_id(&self) -> TrackingProviderId;
    fn supports(&self, media: &TrackingMediaReference) -> bool;
    fn rating(&self, media: &TrackingMediaReference) -> Option<f64>;
    async fn rate(&self, profile_id: i32, media: &TrackingMediaReference, rating: Option<i32>) -> anyhow::Result<TrackingMutationResult>;
    fn on_enabled(&self) {}
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TrackingRatingState {
    pub provider: Option<TrackingProviderId>,
    pub rating: Option<f64>,
}
impl TrackingRatingState {
    pub fn is_available(&self) -> bool { self.provider.is_some() }
}

/// Kotlin `object TrackingRatings`; `app.tracking.tracking_ratings`.
pub struct TrackingRatings {
    core: Arc<Core>,
    recent: Mutex<HashMap<String, Option<f64>>>,
}
impl TrackingRatings {
    pub const MAX: i32 = 10;

    pub fn new(core: Arc<Core>) -> Self { Self { core, recent: Mutex::new(HashMap::new()) } }

    pub fn current(&self, media: &TrackingMediaReference) -> TrackingRatingState {
        let Some(provider) = self.provider(media) else { return TrackingRatingState::default() };
        let key = self.rating_key(media, provider.provider_id());
        let stored = provider.rating(media);
        let mut recent = self.recent.lock();
        let rating = match recent.get(&key).copied() {
            Some(overridden) => {
                if overridden == stored {
                    recent.remove(&key);
                }
                overridden
            }
            None => stored,
        };
        TrackingRatingState { provider: Some(provider.provider_id()), rating }
    }

    pub async fn rate(&self, media: &TrackingMediaReference, rating: Option<i32>) -> bool {
        if rating.is_some_and(|r| !(1..=Self::MAX).contains(&r)) {
            return false;
        }
        let Some(provider) = self.provider(media) else { return false };
        let profile = self.core.app().account.profile_repository.active_profile_id();
        let key = self.rating_key(media, provider.provider_id());
        let media = media.clone();
        // Kotlin NonCancellable: the write finishes even if the caller goes away.
        let task = tokio::spawn(async move {
            provider.rate(profile, &media, rating).await.map(|r| r.is_complete()).unwrap_or(false)
        });
        let saved = task.await.unwrap_or(false);
        if saved {
            self.recent.lock().insert(key, rating.map(f64::from));
        }
        saved
    }

    pub fn set_source(&self, source: Option<TrackingProviderId>) {
        let app = self.core.app();
        app.tracking.tracking_settings_repository.set_rating_source(source);
        if let Some(provider) = source.and_then(|s| app.tracking.tracking_provider_registry.rating_provider(s)) {
            provider.on_enabled();
        }
    }

    fn provider(&self, media: &TrackingMediaReference) -> Option<Arc<dyn TrackingRatingProvider>> {
        let app = self.core.app();
        let source = app.tracking.tracking_settings_repository.ui_state.with(|s| s.rating_source)?;
        if !app.tracking.tracking_provider_registry.connected_provider_ids.with(|c| c.contains(&source)) {
            return None;
        }
        app.tracking.tracking_provider_registry.rating_provider(source).filter(|p| p.supports(media))
    }

    fn rating_key(&self, media: &TrackingMediaReference, provider: TrackingProviderId) -> String {
        let profile = self.core.app().account.profile_repository.active_profile_id();
        let mut key = format!("{profile}:{}:{}", provider.storage_id(), media.stable_key());
        if let Some(episode) = &media.episode {
            key.push_str(&format!(":{}:{}", episode.season.unwrap_or(-1), episode.number));
        }
        key
    }
}
