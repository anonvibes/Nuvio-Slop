//! Port of watched/StoredWatchedPayload.kt (interfaces; internal compact storage format).
use serde::{Deserialize, Serialize};
use super::watched_models::WatchedItem;

// Field layouts are filled in stage 2 from the Kotlin file (serial names must match it).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct StoredWatchedPayload {}
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct StoredWatchedItemGroup {}
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct StoredWatchedAliasGroup {}

pub fn compact_provider_watched_items(items: &[WatchedItem]) -> Vec<StoredWatchedItemGroup> { todo!() }
pub fn expand_provider_watched_items(groups: &[StoredWatchedItemGroup]) -> Vec<WatchedItem> { todo!() }
pub fn compact_extra_watched_keys(keys: &[String]) -> Vec<StoredWatchedAliasGroup> { todo!() }
pub fn expand_extra_watched_keys(groups: &[StoredWatchedAliasGroup]) -> std::collections::BTreeSet<String> { todo!() }
