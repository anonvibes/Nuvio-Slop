//! Port of features/tracking/TrackingAttribution.kt.
pub trait TrackingAttributedItem {
    fn tracking_content_id(&self) -> String;
    fn tracking_provider_id(&self) -> Option<String>;
    fn tracking_provider_item_id(&self) -> Option<String>;
    fn tracking_source_url(&self) -> Option<String>;
}
