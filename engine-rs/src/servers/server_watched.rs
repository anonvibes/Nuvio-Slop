//! Port of ServerWatched.kt.

use std::sync::Arc;

use crate::core::Core;
use crate::watch::WatchedItem;

use super::server_models::ServerItemRef;

pub struct ServerWatched {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl ServerWatched {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn is_server_item(item: &WatchedItem) -> bool {
        ServerItemRef::is_server_id(Some(&item.id))
    }

    pub async fn apply(&self, items: &[WatchedItem], played: bool) -> anyhow::Result<()> {
        todo!("{} {played}", items.len())
    }

    /// Kotlin returns `Job?`; here the spawned task handle, or None when nothing is mirrored.
    pub fn mirror(&self, items: &[WatchedItem], played: bool) -> Option<tokio::task::JoinHandle<()>> {
        todo!("{} {played}", items.len())
    }
}
