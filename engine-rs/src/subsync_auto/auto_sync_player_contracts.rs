//! Kotlin `AutoSyncPlayerContracts.kt`.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSyncSubtitleCandidate {
    pub url: String,
    pub language: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
}

/// `(subtitleUrl, delayMs)`.
pub type AppliedListener = Arc<dyn Fn(&str, i32) + Send + Sync>;

pub trait AutoSyncPlayerController: Send + Sync {
    fn cancel_for_manual_subtitle_delay(&self);
    fn set_auto_sync_content(&self, _content_type: Option<&str>, _video_id: Option<&str>) {}
    fn set_auto_sync_subtitle_candidates(&self, candidates: Vec<AutoSyncSubtitleCandidate>);
    fn set_subtitle_uri_with_auto_sync(&self, url: &str);
    fn set_subtitle_uri_with_selected_auto_sync(&self, url: &str);
    /// A selection restored from an earlier episode: keep it if it fits, else search others.
    fn set_subtitle_uri_with_restored_auto_sync(&self, url: &str);
    fn set_auto_sync_applied_listener(&self, listener: Option<AppliedListener>);
}
