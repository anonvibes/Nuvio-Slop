//! AddonManifestCache.kt. Manifest responses change rarely, so the raw payload is cached by URL.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::core::Core;

use super::addon_manifest_parser::AddonManifestParser;
use super::addon_models::AddonManifest;
use super::addon_platform::AddonStorage;

pub const ADDON_MANIFEST_CACHE_TTL_MS: i64 = 12 * 60 * 60 * 1000;
const MANIFEST_CACHE_MAX_ENTRIES: usize = 200;
const MANIFEST_CACHE_PERSIST_DEBOUNCE_MS: u64 = 1_500;

#[derive(Clone, Debug, PartialEq)]
pub struct CachedAddonManifest {
    pub payload: String,
    pub fetched_at_ms: i64,
}

#[derive(Serialize, Deserialize)]
struct StoredManifestCache {
    #[serde(default)]
    entries: Vec<StoredManifestEntry>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredManifestEntry {
    url: String,
    payload: String,
    fetched_at_ms: i64,
}

pub fn is_addon_manifest_cache_fresh(fetched_at_ms: Option<i64>, now: i64) -> bool {
    fetched_at_ms.is_some_and(|at| now >= at && now - at < ADDON_MANIFEST_CACHE_TTL_MS)
}

/// Insertion ordered, like Kotlin's LinkedHashMap.
type Entries = Vec<(String, CachedAddonManifest)>;

fn put(entries: &mut Entries, url: &str, value: CachedAddonManifest) {
    match entries.iter_mut().find(|(u, _)| u == url) {
        Some(entry) => entry.1 = value,
        None => entries.push((url.to_string(), value)),
    }
}

pub struct AddonManifestCache {
    core: Arc<Core>,
    entries: Arc<Mutex<Entries>>,
    loaded: AtomicBool,
    persist_job: Mutex<Option<tokio::task::AbortHandle>>,
}

impl AddonManifestCache {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, entries: Arc::default(), loaded: AtomicBool::new(false), persist_job: Mutex::new(None) }
    }

    pub fn ensure_loaded(&self) {
        let mut entries = self.entries.lock();
        if self.loaded.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(blob) = AddonStorage::load_cached_manifests(&self.core).filter(|b| !b.trim().is_empty()) else { return };
        let Ok(stored) = serde_json::from_str::<StoredManifestCache>(&blob) else { return };
        let mut merged: Entries = Vec::new();
        for e in stored.entries {
            put(&mut merged, &e.url, CachedAddonManifest { payload: e.payload, fetched_at_ms: e.fetched_at_ms });
        }
        // Anything already recorded in memory this session is newer than storage.
        for (url, value) in entries.drain(..) {
            put(&mut merged, &url, value);
        }
        *entries = merged;
    }

    pub fn manifest(&self, manifest_url: &str) -> Option<AddonManifest> {
        self.ensure_loaded();
        let payload = self.entries.lock().iter().find(|(u, _)| u == manifest_url).map(|(_, e)| e.payload.clone())?;
        match AddonManifestParser::parse(manifest_url, &payload) {
            Ok(manifest) => Some(manifest),
            Err(_) => {
                self.entries.lock().retain(|(u, _)| u != manifest_url);
                None
            }
        }
    }

    /// Kotlin default `now = nowMs()`: pass `crate::core::time::now_millis()`.
    pub fn is_stale(&self, manifest_url: &str, now: i64) -> bool {
        let at = self.entries.lock().iter().find(|(u, _)| u == manifest_url).map(|(_, e)| e.fetched_at_ms);
        !is_addon_manifest_cache_fresh(at, now)
    }

    pub fn record(&self, manifest_url: &str, payload: &str, now: i64) {
        if payload.trim().is_empty() {
            return;
        }
        self.ensure_loaded();
        {
            let mut entries = self.entries.lock();
            put(&mut entries, manifest_url, CachedAddonManifest { payload: payload.to_string(), fetched_at_ms: now });
            while entries.len() > MANIFEST_CACHE_MAX_ENTRIES {
                let Some(oldest) = (0..entries.len()).min_by_key(|i| entries[*i].1.fetched_at_ms) else { break };
                entries.remove(oldest);
            }
        }
        self.schedule_persist();
    }

    pub fn clear(&self) {
        if let Some(job) = self.persist_job.lock().take() {
            job.abort();
        }
        self.entries.lock().clear();
        self.loaded.store(true, Ordering::SeqCst);
        AddonStorage::save_cached_manifests(&self.core, "");
    }

    fn schedule_persist(&self) {
        let mut job = self.persist_job.lock();
        if let Some(previous) = job.take() {
            previous.abort();
        }
        let entries = self.entries.clone();
        let core = self.core.clone();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            persist_now(&core, &entries);
            return;
        };
        *job = Some(
            runtime
                .spawn(async move {
                    tokio::time::sleep(Duration::from_millis(MANIFEST_CACHE_PERSIST_DEBOUNCE_MS)).await;
                    persist_now(&core, &entries);
                })
                .abort_handle(),
        );
    }
}

fn persist_now(core: &Core, entries: &Mutex<Entries>) {
    let stored = StoredManifestCache {
        entries: entries
            .lock()
            .iter()
            .map(|(url, e)| StoredManifestEntry { url: url.clone(), payload: e.payload.clone(), fetched_at_ms: e.fetched_at_ms })
            .collect(),
    };
    if let Ok(payload) = serde_json::to_string(&stored) {
        AddonStorage::save_cached_manifests(core, &payload);
    }
}
