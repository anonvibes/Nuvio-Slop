//! Port of LocalDebridAvailabilityService.kt + LocalDebridService.kt.
use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use serde_json::Value;

use super::*;
use crate::core::Core;
use crate::streams::{AddonStreamGroup, StreamDebridCacheState, StreamDebridCacheStatus, StreamItem};

#[derive(Clone, Debug, PartialEq)]
pub struct LocalDebridCachedItem {
    pub name: Option<String>,
    pub size: Option<i64>,
}

type CachedMap = BTreeMap<String, LocalDebridCachedItem>;

/// Kotlin `object LocalDebridService`.
pub struct LocalDebridService;
impl LocalDebridService {
    pub async fn check_cached(core: &Core, account: &DebridServiceCredential, hashes: &[String]) -> Option<CachedMap> {
        match account.provider.id.as_str() {
            DebridProviders::TORBOX_ID => check_torbox_cached(core, &account.api_key, hashes).await,
            DebridProviders::PREMIUMIZE_ID => check_premiumize_cached(core, &account.api_key, hashes).await,
            _ => None,
        }
    }

    pub async fn is_cached(core: &Core, account: &DebridServiceCredential, hash: &str) -> Option<bool> {
        let normalized = hash.trim().to_lowercase();
        if normalized.is_empty() {
            return None;
        }
        let cached = Self::check_cached(core, account, std::slice::from_ref(&normalized)).await?;
        Some(cached.contains_key(&normalized))
    }
}

async fn check_torbox_cached(core: &Core, api_key: &str, hashes: &[String]) -> Option<CachedMap> {
    let cached = request_torbox_cached(core, api_key, hashes).await?;
    Some(
        resolve_torbox_alias_matches(cached, hashes, |hash| async move {
            request_torbox_cached(core, api_key, std::slice::from_ref(&hash)).await
        })
        .await,
    )
}

async fn request_torbox_cached(core: &Core, api_key: &str, hashes: &[String]) -> Option<CachedMap> {
    let app = core.app();
    let response = app.debrid.torbox_api_client.check_cached(api_key, hashes).await.ok()?;
    if !response.is_successful || response.body.as_ref().is_some_and(|b| b.success == Some(false)) {
        return None;
    }
    Some(
        response
            .body
            .and_then(|b| b.data)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, value)| (key.to_lowercase(), LocalDebridCachedItem { name: value.name, size: value.size }))
            .collect(),
    )
}

fn as_long(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

async fn check_premiumize_cached(core: &Core, api_key: &str, hashes: &[String]) -> Option<CachedMap> {
    let app = core.app();
    let sources: Vec<String> = hashes.iter().map(|h| format!("magnet:?xt=urn:btih:{h}")).collect();
    let response = app.debrid.premiumize_api_client.check_cache(api_key, &sources).await.ok()?;
    let body = response.body;
    let error = body.as_ref().and_then(|b| b.status.as_deref()).is_some_and(|s| s.eq_ignore_ascii_case("error"));
    if !response.is_successful || error {
        return None;
    }
    let Some(body) = body else { return Some(CachedMap::new()) };
    Some(
        hashes
            .iter()
            .enumerate()
            .filter(|(i, _)| body.response.as_ref().and_then(|r| r.get(*i)) == Some(&true))
            .map(|(i, hash)| {
                let item = LocalDebridCachedItem {
                    name: body.filename.as_ref().and_then(|f| f.get(i)).cloned().flatten(),
                    size: body.filesize.as_ref().and_then(|f| f.get(i)).and_then(as_long),
                };
                (hash.clone(), item)
            })
            .collect(),
    )
}

/// TorBox matches hashes through its alternative-hash index and answers with the canonical hash as
/// key, so an alias hit would otherwise read as a cache miss.
pub async fn resolve_torbox_alias_matches<F, Fut>(cached: CachedMap, requested_hashes: &[String], fetch_cached: F) -> CachedMap
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<CachedMap>>,
{
    if cached.keys().all(|k| requested_hashes.contains(k)) {
        return cached;
    }
    // One requested hash: every returned entry can only be its match.
    if requested_hashes.len() == 1 {
        return match cached.values().next() {
            Some(item) => BTreeMap::from([(requested_hashes[0].clone(), item.clone())]),
            None => cached,
        };
    }
    let mut resolved = cached.clone();
    let pending: Vec<&String> = requested_hashes.iter().filter(|h| !resolved.contains_key(*h)).collect();
    let matches = futures::future::join_all(pending.iter().map(|hash| fetch_cached((*hash).clone()))).await;
    for (hash, found) in pending.into_iter().zip(matches) {
        if let Some(item) = found.and_then(|m| m.into_values().next()) {
            resolved.insert(hash.clone(), item);
        }
    }
    resolved
}

fn is_final(stream: &StreamItem) -> bool {
    matches!(
        stream.debrid_cache_status.as_ref().map(|s| s.state),
        Some(StreamDebridCacheState::CACHED | StreamDebridCacheState::NOT_CACHED)
    )
}

pub(crate) fn local_availability_hash(stream: &StreamItem) -> Option<String> {
    let hash = stream.info_hash.as_deref()?.trim().to_lowercase();
    (stream.is_installed_addon_stream() && stream.needs_local_debrid_resolve() && !hash.is_empty()).then_some(hash)
}

fn eligible(group: &AddonStreamGroup, ids: Option<&HashSet<String>>) -> bool {
    ids.is_none_or(|ids| ids.contains(&group.addon_id))
}

fn update_availability_status(
    groups: &[AddonStreamGroup],
    ids: Option<&HashSet<String>>,
    transform: impl Fn(&StreamItem) -> StreamItem,
) -> Vec<AddonStreamGroup> {
    groups
        .iter()
        .map(|group| {
            let mut group = group.clone();
            if eligible(&group, ids) {
                group.streams = group.streams.iter().map(&transform).collect();
            }
            group
        })
        .collect()
}

fn with_status(stream: &StreamItem, account: &DebridServiceCredential, state: StreamDebridCacheState, item: Option<&LocalDebridCachedItem>) -> StreamItem {
    let mut out = stream.clone();
    out.debrid_cache_status = Some(StreamDebridCacheStatus {
        provider_id: account.provider.id.clone(),
        provider_name: account.provider.display_name.clone(),
        state,
        cached_name: item.and_then(|i| i.name.clone()),
        cached_size: item.and_then(|i| i.size),
    });
    out
}

/// Kotlin `object LocalDebridAvailabilityService`.
pub struct LocalDebridAvailabilityService { core: Arc<Core> }
impl LocalDebridAvailabilityService {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }

    pub fn has_pending_cache_check(&self, groups: &[AddonStreamGroup], eligible_group_ids: Option<&HashSet<String>>) -> bool {
        if self.cache_check_account().is_none() {
            return false;
        }
        groups.iter().filter(|g| eligible(g, eligible_group_ids)).any(|group| {
            group.streams.iter().any(|s| local_availability_hash(s).is_some() && !is_final(s))
        })
    }

    pub fn mark_checking(&self, groups: &[AddonStreamGroup], eligible_group_ids: Option<&HashSet<String>>) -> Vec<AddonStreamGroup> {
        let Some(account) = self.cache_check_account() else { return groups.to_vec() };
        update_availability_status(groups, eligible_group_ids, |stream| {
            let cached = stream.debrid_cache_status.as_ref().map(|s| s.state) == Some(StreamDebridCacheState::CACHED);
            if local_availability_hash(stream).is_none() || cached {
                stream.clone()
            } else {
                with_status(stream, &account, StreamDebridCacheState::CHECKING, None)
            }
        })
    }

    pub async fn annotate_cached_availability(&self, groups: Vec<AddonStreamGroup>, eligible_group_ids: Option<HashSet<String>>) -> Vec<AddonStreamGroup> {
        let Some(account) = self.cache_check_account() else { return groups };
        let ids = eligible_group_ids.as_ref();
        let mut hashes: Vec<String> = Vec::new();
        for stream in groups.iter().filter(|g| eligible(g, ids)).flat_map(|g| g.streams.iter()) {
            if let Some(hash) = local_availability_hash(stream).filter(|_| !is_final(stream)) {
                if !hashes.contains(&hash) {
                    hashes.push(hash);
                }
            }
        }
        if hashes.is_empty() {
            return groups;
        }
        let Some(cached) = LocalDebridService::check_cached(&self.core, &account, &hashes).await else {
            return update_availability_status(&groups, ids, |stream| match local_availability_hash(stream) {
                None => stream.clone(),
                Some(_) => with_status(stream, &account, StreamDebridCacheState::UNKNOWN, None),
            });
        };
        update_availability_status(&groups, ids, |stream| {
            let Some(hash) = local_availability_hash(stream) else { return stream.clone() };
            if is_final(stream) {
                return stream.clone();
            }
            let item = cached.get(&hash);
            let state = if item.is_none() { StreamDebridCacheState::NOT_CACHED } else { StreamDebridCacheState::CACHED };
            with_status(stream, &account, state, item)
        })
    }

    /// Identifies the account used for cache checks, without the raw key, so a source search checked
    /// with another account or none is not reused.
    pub fn cache_check_configuration(&self) -> String {
        self.cache_check_account()
            .map(|a| format!("{}:{}", a.provider.id, java_string_hash(&a.api_key)))
            .unwrap_or_else(|| "none".to_string())
    }

    fn cache_check_account(&self) -> Option<DebridServiceCredential> {
        let settings = self.core.app().debrid.debrid_settings_repository.snapshot();
        if !settings.can_resolve_playable_links() {
            return None;
        }
        settings
            .active_resolver_credential()
            .filter(|c| c.provider.supports(DebridProviderCapability::LocalTorrentCacheCheck))
    }
}
