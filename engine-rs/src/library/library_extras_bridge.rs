//! desktop-bridge LibraryExtrasBridge.kt (`library.extras`, `library.setLayout`, `library.setSort`, `cloud.snapshot`, `cloud.refresh`, ...).

use serde_json::Value;

use super::cloud_library_models::{CloudLibraryFile, CloudLibraryItem};

/// Kotlin `object LibraryExtrasBridge`; reached as `app.library.library_extras_bridge`.
pub struct LibraryExtrasBridge {
    /// Kotlin `val changes = MutableSharedFlow<Unit>` (a counter bumped on each change).
    pub changes: crate::core::StateFlow<u64>,
}

impl LibraryExtrasBridge {
    pub fn new() -> Self { Self { changes: crate::core::StateFlow::new(0) } }
    pub fn snapshot(&self) -> Value { todo!() }
    pub fn cloud_snapshot(&self) -> Value { todo!() }
    pub fn target(&self, item_key: &str, file_key: &str) -> anyhow::Result<(CloudLibraryItem, CloudLibraryFile)> { let _ = (item_key, file_key); todo!() }
    pub async fn resume_target(&self, item_key: &str, video_id: &str) -> anyhow::Result<(CloudLibraryItem, CloudLibraryFile)> { let _ = (item_key, video_id); todo!() }
}

impl Default for LibraryExtrasBridge {
    fn default() -> Self { Self::new() }
}
