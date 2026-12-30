//! Port of features/tracking/TrackingListManager.kt.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LibraryListPrivacy { Private, Link, Friends, Public }

#[derive(Clone, Debug, PartialEq)]
pub struct TrackingListManagementCapabilities {
    pub privacy_options: Vec<LibraryListPrivacy>,
    pub supports_description: bool,
    pub supports_reordering: bool,
}

#[async_trait]
pub trait TrackingListManager: Send + Sync {
    fn capabilities(&self) -> TrackingListManagementCapabilities;
    async fn create_list(&self, name: &str, description: Option<&str>, privacy: LibraryListPrivacy) -> anyhow::Result<()>;
    async fn update_list(&self, key: &str, name: &str, description: Option<&str>, privacy: LibraryListPrivacy) -> anyhow::Result<()>;
    async fn delete_list(&self, key: &str) -> anyhow::Result<()>;
    async fn reorder_lists(&self, _keys: &[String]) -> anyhow::Result<()> { anyhow::bail!("Reordering is not supported") }
}
