//! Port of features/profiles/AvatarRepository.kt and AvatarStorage(.desktop).kt.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::log::line;
use crate::core::{Core, StateFlow};

use super::{AvatarCatalogItem, CosmeticEntitlement, NuvioProfile};

const MEMBER_AVATAR_BUCKET: &str = "membership-profile-avatars";
const REFRESH_INTERVAL: Duration = Duration::from_secs(15 * 60);

#[derive(Default, Serialize, Deserialize)]
struct StoredAvatarCatalogPayload {
    #[serde(default)] items: Vec<AvatarCatalogItem>,
    #[serde(default, rename = "memberItems")] member_items: Vec<MemberAvatarCatalogItem>,
}

#[derive(Clone, Serialize, Deserialize)]
struct MemberAvatarCatalogItem {
    id: String,
    display_name: String,
    storage_path: String,
    category: String,
    #[serde(default)] sort_order: i32,
    #[serde(default)] bg_color: Option<String>,
    asset_version: i32,
}

#[derive(Default)]
struct Inner {
    standard: Vec<AvatarCatalogItem>,
    member: Vec<AvatarCatalogItem>,
    member_metadata: Vec<MemberAvatarCatalogItem>,
    cache_hydrated: bool,
    has_member_access: bool,
    last_standard_refresh: Option<Instant>,
    last_member_refresh: Option<Instant>,
}

pub struct AvatarRepository {
    core: Arc<Core>,
    pub avatars: StateFlow<Vec<AvatarCatalogItem>>,
    inner: parking_lot::Mutex<Inner>,
    access_observer_started: AtomicBool,
    standard_fetch: tokio::sync::Mutex<()>,
    member_fetch: tokio::sync::Mutex<()>,
}

impl AvatarRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            avatars: StateFlow::new(Vec::new()),
            inner: Default::default(),
            access_observer_started: AtomicBool::new(false),
            standard_fetch: Default::default(),
            member_fetch: Default::default(),
        }
    }

    pub fn ensure_loaded(&self) {
        self.hydrate_from_cache_if_needed();
        self.ensure_member_access_observer();
        let app = self.core.app();
        tokio::spawn(async move { app.account.avatar_repository.refresh_avatars(false).await });
    }

    pub async fn shareable_image_url(&self, profile: &NuvioProfile) -> Option<String> {
        let backend = self.core.server_configuration.active.value().backend_url;
        let storage = format!("{backend}/storage/v1/object/");
        if let Some(url) = normalized_avatar_url(profile.avatar_url.as_deref()) {
            return Some(url).filter(|u| u.starts_with(&storage));
        }
        let id = profile.avatar_id.as_deref()?;
        let avatar = self.avatars.with(|list| list.iter().find(|a| a.id == id).cloned())?;
        if !avatar.member_only {
            return (!avatar.storage_path.trim().is_empty())
                .then(|| avatar_storage_url(&backend, &avatar.storage_path));
        }
        let path = format!("/storage/v1/object/sign/{MEMBER_AVATAR_BUCKET}/{}", avatar.storage_path);
        let body = Some(json!({ "expiresIn": 24 * 60 * 60 }));
        match self.core.supabase.raw_request(reqwest::Method::POST, &path, &[], body, &[]).await {
            Ok(answer) => answer
                .get("signedURL")
                .and_then(Value::as_str)
                .map(|signed| format!("{backend}/storage/v1/{}", signed.trim_start_matches('/'))),
            Err(error) => {
                line("AvatarRepository", &format!("Unable to share supporter avatar: {error}"));
                None
            }
        }
    }

    pub async fn refresh_avatars(&self, force: bool) {
        self.hydrate_from_cache_if_needed();
        self.ensure_member_access_observer();
        let due = |last: Option<Instant>| last.map_or(true, |at| at.elapsed() >= REFRESH_INTERVAL);
        let (standard_due, member_due) = {
            let inner = self.inner.lock();
            (
                force || due(inner.last_standard_refresh),
                inner.has_member_access && (force || due(inner.last_member_refresh)),
            )
        };
        if standard_due {
            self.fetch_standard_catalog().await;
        }
        if member_due {
            self.fetch_member_catalog().await;
        }
    }

    fn hydrate_from_cache_if_needed(&self) {
        {
            let mut inner = self.inner.lock();
            if inner.cache_hydrated {
                return;
            }
            inner.cache_hydrated = true;
        }
        let Some(payload) = self.core.storage.store("nuvio_avatars").get_string("avatars") else { return };
        let Ok(stored) = serde_json::from_str::<StoredAvatarCatalogPayload>(payload.trim()) else { return };
        let mut standard: Vec<_> = stored.items.into_iter().filter(|i| i.is_active).collect();
        sort_catalog(&mut standard);
        let mut member: Vec<_> = stored
            .member_items
            .iter()
            .filter_map(|item| {
                let url = self.core.app().account.member_asset_storage.load_profile_avatar(&cache_key(item))?;
                Some(to_catalog_item(item, url))
            })
            .collect();
        sort_catalog(&mut member);
        {
            let mut inner = self.inner.lock();
            inner.standard = standard;
            inner.member = member;
            inner.member_metadata = stored.member_items;
        }
        self.publish_catalog();
    }

    fn ensure_member_access_observer(&self) {
        if self.access_observer_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.core.app();
        app.account.member_access_repository.ensure_started();
        let has_access = app
            .account
            .member_access_repository
            .access
            .with(|a| a.entitlements.includes(CosmeticEntitlement::PROFILE_AVATARS));
        self.inner.lock().has_member_access = has_access;
        self.publish_catalog();
        let mut access = app.account.member_access_repository.access.subscribe();
        tokio::spawn(async move {
            let repository = &app.account.avatar_repository;
            if has_access {
                repository.fetch_member_catalog().await;
            }
            loop {
                let next = access.borrow_and_update().entitlements.includes(CosmeticEntitlement::PROFILE_AVATARS);
                let changed = {
                    let mut inner = repository.inner.lock();
                    let changed = inner.has_member_access != next;
                    inner.has_member_access = next;
                    changed
                };
                if changed {
                    if next {
                        repository.fetch_member_catalog().await;
                    } else {
                        repository.publish_catalog();
                    }
                }
                if access.changed().await.is_err() {
                    return;
                }
            }
        });
    }

    async fn fetch_standard_catalog(&self) {
        let Ok(_guard) = self.standard_fetch.try_lock() else { return };
        let result: anyhow::Result<Vec<AvatarCatalogItem>> =
            match self.core.supabase.rpc("get_avatar_catalog", json!({})).await {
                Ok(value) => serde_json::from_value(value).map_err(anyhow::Error::from),
                Err(error) => Err(error.into()),
            };
        match result {
            Ok(mut items) => {
                items.retain(|i| i.is_active);
                sort_catalog(&mut items);
                {
                    let mut inner = self.inner.lock();
                    inner.standard = items;
                    inner.last_standard_refresh = Some(Instant::now());
                }
                self.publish_catalog();
                self.save_cached_catalog();
            }
            Err(error) => line("AvatarRepository", &format!("Failed to fetch avatar catalog: {error}")),
        }
    }

    async fn fetch_member_catalog(&self) {
        let Ok(_guard) = self.member_fetch.try_lock() else { return };
        let result: anyhow::Result<Vec<MemberAvatarCatalogItem>> =
            match self.core.supabase.rpc("get_member_profile_avatar_catalog", json!({})).await {
                Ok(value) => serde_json::from_value(value).map_err(anyhow::Error::from),
                Err(error) => Err(error.into()),
            };
        match result {
            Ok(remote) => {
                {
                    let mut inner = self.inner.lock();
                    inner.last_member_refresh = Some(Instant::now());
                    inner.member_metadata = remote.clone();
                }
                self.save_cached_catalog();
                let loaded = futures::future::join_all(remote.iter().map(|item| self.load_member_avatar(item))).await;
                let mut member: Vec<_> = loaded.into_iter().flatten().collect();
                sort_catalog(&mut member);
                self.inner.lock().member = member;
                self.publish_catalog();
            }
            Err(error) => line("AvatarRepository", &format!("Unable to load supporter avatar catalog: {error}")),
        }
    }

    async fn load_member_avatar(&self, item: &MemberAvatarCatalogItem) -> Option<AvatarCatalogItem> {
        let key = cache_key(item);
        let app = self.core.app();
        if let Some(url) = app.account.member_asset_storage.load_profile_avatar(&key) {
            return Some(to_catalog_item(item, url));
        }
        let bytes = match self.core.supabase.storage_download(MEMBER_AVATAR_BUCKET, &item.storage_path).await {
            Ok(bytes) if !bytes.is_empty() => bytes,
            Ok(_) => return None,
            Err(error) => {
                line("AvatarRepository", &format!("Unable to load supporter avatar: {error}"));
                return None;
            }
        };
        // Same folder and file name rule as `MemberAssetStorage::load_profile_avatar`.
        let safe: String = key
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' })
            .collect();
        let folder = self.core.storage.cache_dir().join("member_profile_avatars");
        std::fs::create_dir_all(&folder).ok()?;
        std::fs::write(folder.join(safe), &bytes).ok()?;
        let url = app.account.member_asset_storage.load_profile_avatar(&key)?;
        Some(to_catalog_item(item, url))
    }

    fn save_cached_catalog(&self) {
        let payload = {
            let inner = self.inner.lock();
            StoredAvatarCatalogPayload { items: inner.standard.clone(), member_items: inner.member_metadata.clone() }
        };
        if let Ok(text) = serde_json::to_string(&payload) {
            self.core.storage.store("nuvio_avatars").put_string("avatars", Some(&text));
        }
    }

    fn publish_catalog(&self) {
        let catalog = {
            let inner = self.inner.lock();
            available_avatar_catalog(&inner.standard, &inner.member, inner.has_member_access)
        };
        self.avatars.set(catalog);
    }
}

/// Kotlin `availableAvatarCatalog`.
fn available_avatar_catalog(
    standard: &[AvatarCatalogItem],
    member: &[AvatarCatalogItem],
    has_member_access: bool,
) -> Vec<AvatarCatalogItem> {
    let mut list = standard.to_vec();
    if has_member_access {
        list.extend(member.iter().cloned());
    }
    list
}

fn sort_catalog(items: &mut [AvatarCatalogItem]) {
    items.sort_by(|a, b| a.category.cmp(&b.category).then(a.sort_order.cmp(&b.sort_order)));
}

fn cache_key(item: &MemberAvatarCatalogItem) -> String {
    let extension = item
        .storage_path
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .filter(|ext| (2..=5).contains(&ext.chars().count()) && ext.chars().all(char::is_alphanumeric))
        .unwrap_or("img");
    format!("{}-v{}.{extension}", item.id, item.asset_version)
}

fn to_catalog_item(item: &MemberAvatarCatalogItem, local_image_url: String) -> AvatarCatalogItem {
    AvatarCatalogItem {
        id: item.id.clone(),
        display_name: item.display_name.clone(),
        storage_path: item.storage_path.clone(),
        category: item.category.clone(),
        sort_order: item.sort_order,
        is_active: true,
        bg_color: item.bg_color.clone(),
        local_image_url: Some(local_image_url),
        member_only: true,
    }
}

fn avatar_storage_url(backend: &str, storage_path: &str) -> String {
    if storage_path.starts_with("https://") || storage_path.starts_with("http://") {
        storage_path.to_string()
    } else {
        format!("{backend}/storage/v1/object/public/avatars/{storage_path}")
    }
}

/// Kotlin reads the active server from a global; here a relative path needs the backend address.
pub fn profile_avatar_image_url(
    profile: &NuvioProfile,
    avatars: &[AvatarCatalogItem],
    backend_url: &str,
) -> Option<String> {
    normalized_avatar_url(profile.avatar_url.as_deref()).or_else(|| {
        let id = profile.avatar_id.as_deref()?;
        avatar_image_url(avatars.iter().find(|a| a.id == id)?, backend_url)
    })
}

pub fn avatar_image_url(item: &AvatarCatalogItem, backend_url: &str) -> Option<String> {
    item.local_image_url.clone().or_else(|| {
        (!item.storage_path.trim().is_empty() && !item.member_only)
            .then(|| avatar_storage_url(backend_url, &item.storage_path))
    })
}

pub fn normalized_avatar_url(url: Option<&str>) -> Option<String> {
    let value = url?.trim();
    let valid = value.len() <= 2048
        && !value.chars().any(char::is_whitespace)
        && (value.starts_with("https://") || value.starts_with("http://"));
    valid.then(|| value.to_string())
}

/// Kotlin `AvatarAccessTest`.
#[cfg(test)]
mod avatar_access_tests {
    use super::*;

    fn avatar(id: &str, storage_path: &str, local: Option<&str>, member_only: bool) -> AvatarCatalogItem {
        serde_json::from_value::<AvatarCatalogItem>(serde_json::json!({"id": id, "storage_path": storage_path}))
            .map(|item| AvatarCatalogItem { local_image_url: local.map(str::to_string), member_only, ..item })
            .expect("avatar")
    }

    #[test]
    fn supporter_avatars_are_only_published_with_access() {
        let standard = avatar("standard", "standard.png", None, false);
        let supporter = avatar("supporter-gold", "gold.png", Some("file:///cache/supporter-gold.png"), true);
        let (standard_list, member_list) = ([standard.clone()], [supporter.clone()]);
        assert_eq!(available_avatar_catalog(&standard_list, &member_list, false), [standard.clone()]);
        assert_eq!(available_avatar_catalog(&standard_list, &member_list, true), [standard, supporter]);
    }

    #[test]
    fn supporter_avatar_uses_authenticated_local_asset() {
        let supporter = avatar("supporter-gold", "private/gold.png", Some("file:///cache/supporter-gold.png"), true);
        assert_eq!(
            avatar_image_url(&supporter, "https://backend.example").as_deref(),
            Some("file:///cache/supporter-gold.png")
        );
        assert_eq!(
            avatar_image_url(&AvatarCatalogItem { local_image_url: None, ..supporter }, "https://backend.example"),
            None
        );
    }
}
