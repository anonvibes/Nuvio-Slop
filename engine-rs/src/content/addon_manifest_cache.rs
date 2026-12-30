//! AddonManifestCache.kt (stage 1: signatures).
#![allow(dead_code, unused_variables)]

use std::sync::Arc;

use crate::core::Core;

use super::addon_models::AddonManifest;

#[derive(Clone, Debug, PartialEq)]
pub struct CachedAddonManifest {
    pub payload: String,
    pub fetched_at_ms: i64,
}

pub fn is_addon_manifest_cache_fresh(fetched_at_ms: Option<i64>, now: i64) -> bool { todo!() }

pub struct AddonManifestCache {
    core: Arc<Core>,
}

impl AddonManifestCache {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn manifest(&self, manifest_url: &str) -> Option<AddonManifest> { todo!() }
    /// Kotlin default `now = nowMs()`: pass `crate::core::time::now_millis()`.
    pub fn is_stale(&self, manifest_url: &str, now: i64) -> bool { todo!() }
    pub fn record(&self, manifest_url: &str, payload: &str, now: i64) { todo!() }
    pub fn clear(&self) { todo!() }
}
