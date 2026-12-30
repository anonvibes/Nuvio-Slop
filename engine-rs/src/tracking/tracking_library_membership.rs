//! Port of features/tracking/TrackingLibraryMembership.kt.
use std::collections::HashSet;

use super::tracking_provider::TrackingProviderId;

#[derive(Clone, Debug, PartialEq)]
pub struct TrackingMembershipResolution {
    pub provider_id: TrackingProviderId,
    pub requested_list_key: String,
    pub resolved_list_key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrackingMembershipRemovalImpact { WatchedHistory, Rating }

#[derive(Clone, Debug, PartialEq)]
pub struct TrackingMembershipRemovalConfirmation {
    pub provider_id: TrackingProviderId,
    pub impacts: HashSet<TrackingMembershipRemovalImpact>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TrackingMembershipApplyResult {
    pub resolutions: Vec<TrackingMembershipResolution>,
    pub required_removal_confirmations: Vec<TrackingMembershipRemovalConfirmation>,
}
impl TrackingMembershipApplyResult {
    pub fn requires_removal_confirmation(&self) -> bool { !self.required_removal_confirmations.is_empty() }
}
