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
