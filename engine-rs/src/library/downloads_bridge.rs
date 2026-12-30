//! desktop-bridge features/DownloadsBridge.kt (methods `downloads.*`, topic snapshots).

use serde_json::Value;

use crate::app::App;
use crate::content::{MetaDetails, MetaVideo};
use crate::streams::StreamItem;
use super::downloads_models::{DownloadEnqueueResult, DownloadItem};

#[derive(Clone, Debug, PartialEq)]
pub enum DownloadEnqueueBridgeResult {
    RequiresReplacementConfirmation { existing_download: Value },
    Enqueued { result: DownloadEnqueueResult, snapshot: Value },
}

/// Kotlin `object DownloadsBridge`; reached as `app.library.downloads_bridge`.
pub struct DownloadsBridge;

impl DownloadsBridge {
    pub async fn dispatch(&self, app: &App, method: &str, params: &crate::bridge::Params) -> Result<Option<Value>, crate::bridge::BridgeError> {
        let _ = (app, method, params);
        todo!()
    }
    pub fn snapshot(&self) -> Value { todo!() }
    pub fn filter_snapshot(&self) -> Value { todo!() }
    /// Kotlin defaults: video = null, replaceExistingConfirmed = false.
    pub fn enqueue(&self, stream: &StreamItem, meta: &MetaDetails, video: Option<&MetaVideo>, replace_existing_confirmed: bool) -> DownloadEnqueueBridgeResult {
        let _ = (stream, meta, video, replace_existing_confirmed);
        todo!()
    }
    pub fn get_playable_item(&self, download_id: &str) -> Option<DownloadItem> { let _ = download_id; todo!() }
}
