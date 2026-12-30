//! Port of features/tracking/TrackingRatings.kt (interfaces only).
use std::sync::Arc;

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
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl TrackingRatings {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn current(&self, _media: &TrackingMediaReference) -> TrackingRatingState { todo!() }
    pub async fn rate(&self, _media: &TrackingMediaReference, _rating: Option<i32>) -> bool { todo!() }
    pub fn set_source(&self, _source: Option<TrackingProviderId>) { todo!() }
}
