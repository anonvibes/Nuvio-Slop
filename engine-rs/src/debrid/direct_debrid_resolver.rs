//! Port of DirectDebridResolver.kt and DebridProviderApis.kt (file selectors have their own file).
use std::collections::HashMap;
use std::sync::Arc;

use futures::future::{BoxFuture, FutureExt, Shared};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::*;
use crate::core::Core;
use crate::streams::{StreamClientResolve, StreamDebridCacheState, StreamItem};

#[derive(Clone, Debug, PartialEq)]
pub enum DirectDebridPlayableResult { Success(StreamItem), MissingApiKey, NotCached, Stale, Error }

impl DirectDebridPlayableResult {
    /// Kotlin `DirectDebridPlayableResult.toastMessage()`.
    pub fn toast_message(&self) -> Option<String> {
        let text = match self {
            Self::Success(_) => return None,
            Self::MissingApiKey => "Connect an account in Settings.",
            Self::NotCached => "Not cached on Torbox.",
            Self::Stale => "This link expired. Refreshing results.",
            Self::Error => "Could not open this link.",
        };
        Some(text.to_string())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DirectDebridResolveResult {
    Success { url: String, filename: Option<String>, video_size: Option<i64> },
    MissingApiKey, NotCached, Stale, Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebridDeviceAuthorization {
    pub provider_id: String,
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub friendly_verification_url: String,
    pub interval_seconds: i32,
    pub expires_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DebridDeviceAuthorizationTokenResult { Authorized { access_token: String }, Pending, Expired, Unsupported, Failed { message: Option<String> } }

fn non_blank(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.trim().is_empty())
}

pub fn premiumize_device_authorization_from_response(
    response: DebridApiResponse<PremiumizeDeviceAuthorizationDto>,
    provider_id: &str,
) -> Option<DebridDeviceAuthorization> {
    let successful = response.is_successful;
    let data = response.body.filter(|_| successful)?;
    let device_code = non_blank(data.device_code)?;
    let user_code = non_blank(data.user_code)?;
    let verification_url = non_blank(data.verification_uri)?;
    Some(DebridDeviceAuthorization {
        provider_id: provider_id.to_string(),
        device_code,
        user_code,
        friendly_verification_url: non_blank(data.verification_uri_complete).unwrap_or_else(|| verification_url.clone()),
        verification_url,
        interval_seconds: data.interval.map(|i| i.max(1)).unwrap_or(5),
        expires_at: data.expires_in.filter(|e| *e > 0).map(|e| format!("{e}s")),
    })
}

pub fn torbox_device_authorization_token_result(
    response: DebridApiResponse<TorboxEnvelopeDto<TorboxDeviceTokenDto>>,
) -> DebridDeviceAuthorizationTokenResult {
    use DebridDeviceAuthorizationTokenResult as R;
    let envelope = response.body;
    let access_token = envelope
        .as_ref()
        .filter(|e| response.is_successful && e.success != Some(false))
        .and_then(|e| non_blank(e.data.as_ref().and_then(|d| d.access_token.clone())));
    if let Some(access_token) = access_token {
        return R::Authorized { access_token };
    }
    let error = envelope.as_ref().and_then(|e| e.error.clone());
    let detail = envelope.as_ref().and_then(|e| e.detail.clone());
    let message = [error.as_deref(), detail.as_deref(), Some(response.raw_body.as_str())]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if ["pending", "not authorized", "not been used", "not used yet", "scan the code"].iter().any(|w| message.contains(w)) {
        R::Pending
    } else if message.contains("expired") {
        R::Expired
    } else if matches!(response.status, 404 | 409 | 425) {
        R::Pending
    } else if response.status == 410 {
        R::Expired
    } else {
        R::Failed { message: detail.or(error) }
    }
}

pub fn premiumize_device_authorization_token_result(
    response: DebridApiResponse<PremiumizeDeviceTokenDto>,
) -> DebridDeviceAuthorizationTokenResult {
    use DebridDeviceAuthorizationTokenResult as R;
    let body = response.body;
    let token = body.as_ref().and_then(|b| non_blank(b.access_token.clone()));
    if let Some(access_token) = token.filter(|_| response.is_successful) {
        return R::Authorized { access_token };
    }
    let error = body.as_ref().and_then(|b| b.error.clone());
    let description = body.as_ref().and_then(|b| b.error_description.clone());
    match error.as_deref().map(str::to_lowercase).as_deref() {
        Some("authorization_pending" | "slow_down") => R::Pending,
        Some("invalid_grant" | "expired_token") => R::Expired,
        Some("access_denied") => R::Failed { message: description },
        _ => {
            if response.status == 400 && error.as_deref().is_none_or(|e| e.trim().is_empty()) {
                R::Pending
            } else {
                R::Failed { message: description.or(error).or(Some(response.raw_body)) }
            }
        }
    }
}

/// Kotlin `object DebridProviderApis` (+ `DebridProviderApi` implementations).
pub struct DebridProviderApis { core: Arc<Core>, pub premiumize_client_id: String }
impl DebridProviderApis {
    pub fn new(core: Arc<Core>) -> Self {
        // Kotlin `PremiumizeConfig.CLIENT_ID` (public default from composeApp/build.gradle.kts).
        let client_id = option_env!("NUVIO_CFG_PREMIUMIZE_CLIENT_ID").filter(|v| !v.is_empty()).unwrap_or("350574336");
        Self { core, premiumize_client_id: client_id.to_string() }
    }

    /// Whether Kotlin `apiFor(providerId)` has an implementation; returns the canonical id.
    pub fn api_for(provider_id: Option<&str>) -> Option<String> {
        DebridProviders::by_id(provider_id)
            .map(|p| p.id)
            .filter(|id| id == DebridProviders::TORBOX_ID || id == DebridProviders::PREMIUMIZE_ID)
    }

    pub async fn validate_api_key(&self, provider_id: &str, api_key: &str) -> bool {
        let app = self.core.app();
        match Self::api_for(Some(provider_id)).as_deref() {
            Some(DebridProviders::TORBOX_ID) => app.debrid.torbox_api_client.validate_api_key(api_key).await,
            Some(DebridProviders::PREMIUMIZE_ID) => app.debrid.premiumize_api_client.validate_api_key(api_key).await,
            _ => false,
        }
    }

    fn premiumize_client_id_or_error(&self) -> anyhow::Result<String> {
        let id = self.premiumize_client_id.trim();
        if id.is_empty() {
            anyhow::bail!("Premiumize sign-in is missing PREMIUMIZE_CLIENT_ID.");
        }
        Ok(id.to_string())
    }

    pub async fn start_device_authorization(&self, provider_id: &str, app_name: &str) -> anyhow::Result<Option<DebridDeviceAuthorization>> {
        let app = self.core.app();
        match Self::api_for(Some(provider_id)).as_deref() {
            Some(DebridProviders::TORBOX_ID) => {
                let response = app.debrid.torbox_api_client.start_device_authorization(app_name).await?;
                let successful = response.is_successful;
                let Some(data) = response.body.filter(|b| successful && b.success != Some(false)).and_then(|b| b.data) else {
                    return Ok(None);
                };
                let (Some(device_code), Some(user_code), Some(verification_url)) =
                    (non_blank(data.device_code), non_blank(data.code), non_blank(data.verification_url))
                else {
                    return Ok(None);
                };
                Ok(Some(DebridDeviceAuthorization {
                    provider_id: DebridProviders::TORBOX_ID.to_string(),
                    device_code,
                    user_code,
                    friendly_verification_url: non_blank(data.friendly_verification_url).unwrap_or_else(|| verification_url.clone()),
                    verification_url,
                    interval_seconds: data.interval.map(|i| i.max(1)).unwrap_or(5),
                    expires_at: non_blank(data.expires_at),
                }))
            }
            Some(DebridProviders::PREMIUMIZE_ID) => {
                let client_id = self.premiumize_client_id_or_error()?;
                let response = app.debrid.premiumize_api_client.start_device_authorization(&client_id).await?;
                Ok(premiumize_device_authorization_from_response(response, DebridProviders::PREMIUMIZE_ID))
            }
            _ => Ok(None),
        }
    }

    /// As `redeem_device_authorization`, but a failed request is an error (Kotlin throws).
    pub async fn try_redeem_device_authorization(&self, provider_id: &str, device_code: &str) -> anyhow::Result<DebridDeviceAuthorizationTokenResult> {
        use DebridDeviceAuthorizationTokenResult as R;
        let app = self.core.app();
        let normalized = device_code.trim();
        match Self::api_for(Some(provider_id)).as_deref() {
            Some(DebridProviders::TORBOX_ID) => {
                if normalized.is_empty() {
                    return Ok(R::Failed { message: None });
                }
                let response = app.debrid.torbox_api_client.redeem_device_authorization(normalized).await?;
                Ok(torbox_device_authorization_token_result(response))
            }
            Some(DebridProviders::PREMIUMIZE_ID) => {
                let client_id = self.premiumize_client_id_or_error()?;
                if normalized.is_empty() {
                    return Ok(R::Failed { message: None });
                }
                let response = app.debrid.premiumize_api_client.redeem_device_authorization(&client_id, normalized).await?;
                Ok(premiumize_device_authorization_token_result(response))
            }
            _ => Ok(R::Unsupported),
        }
    }

    pub async fn redeem_device_authorization(&self, provider_id: &str, device_code: &str) -> DebridDeviceAuthorizationTokenResult {
        self.try_redeem_device_authorization(provider_id, device_code)
            .await
            .unwrap_or(DebridDeviceAuthorizationTokenResult::Failed { message: None })
    }
}

fn build_magnet_uri(resolve: &StreamClientResolve) -> Option<String> {
    let hash = resolve.info_hash.as_deref().filter(|h| !h.trim().is_empty())?;
    Some(DebridMagnetBuilder::build(hash, &resolve.sources, None))
}

#[allow(clippy::too_many_arguments)]
async fn resolve_torbox_torrent(
    core: &Core,
    api_key: &str,
    magnet: &str,
    resolve: &StreamClientResolve,
    season: Option<i32>,
    episode: Option<i32>,
    fallback_filename: Option<String>,
    fallback_size: Option<i64>,
) -> DirectDebridResolveResult {
    use DirectDebridResolveResult as R;
    let app = core.app();
    let client = &app.debrid.torbox_api_client;
    let result: anyhow::Result<R> = async {
        let create = client.create_torrent(api_key, magnet).await?;
        let torrent_id = create
            .body
            .as_ref()
            .filter(|b| b.success != Some(false))
            .and_then(|b| b.data.as_ref())
            .and_then(|d| d.resolved_torrent_id());
        let Some(torrent_id) = torrent_id else {
            return anyhow::Ok(match create.status {
                401 | 403 => R::Error,
                409 => R::NotCached,
                _ => R::Stale,
            });
        };
        let torrent = client.get_torrent(api_key, torrent_id).await?;
        if !torrent.is_successful {
            return Ok(R::Stale);
        }
        let files = torrent.body.and_then(|b| b.data).and_then(|d| d.files).unwrap_or_default();
        let Some(file) = TorboxFileSelector.select_file(&files, resolve, season, episode) else { return Ok(R::Stale) };
        let Some(file_id) = file.id else { return Ok(R::Stale) };
        let link = client.request_download_link(api_key, torrent_id, Some(file_id)).await?;
        if !link.is_successful {
            return Ok(R::Stale);
        }
        let Some(url) = non_blank(link.body.and_then(|b| b.data)) else { return Ok(R::Stale) };
        Ok(R::Success {
            url,
            filename: non_blank(Some(file.display_name())).or(fallback_filename),
            video_size: file.size.or(fallback_size),
        })
    }
    .await;
    result.unwrap_or(R::Error)
}

#[allow(clippy::too_many_arguments)]
async fn resolve_premiumize_direct_download(
    core: &Core,
    api_key: &str,
    source: &str,
    resolve: &StreamClientResolve,
    season: Option<i32>,
    episode: Option<i32>,
    fallback_filename: Option<String>,
    fallback_size: Option<i64>,
) -> DirectDebridResolveResult {
    use DirectDebridResolveResult as R;
    let source = source.trim();
    if source.is_empty() {
        return R::Stale;
    }
    let app = core.app();
    let Ok(response) = app.debrid.premiumize_api_client.direct_download(api_key, source).await else { return R::Error };
    if !response.is_successful {
        return if matches!(response.status, 401 | 403) { R::Error } else { R::Stale };
    }
    let Some(body) = response.body else { return R::Stale };
    if body.status.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("error")) {
        let message = [body.message.as_deref(), body.code.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ").to_lowercase();
        return if message.contains("cache") || message.contains("not found") { R::NotCached } else { R::Stale };
    }
    let files = body.content.unwrap_or_default();
    let Some(file) = PremiumizeDirectDownloadFileSelector.select_file(&files, resolve, season, episode) else { return R::Stale };
    let Some(url) = non_blank(file.link.clone()) else { return R::Stale };
    R::Success {
        url,
        filename: non_blank(Some(file.display_name())).or(fallback_filename),
        video_size: file.size.or(fallback_size),
    }
}

/// Kotlin `LocalDebridAddonStreamResolver`.
async fn resolve_local_addon_stream(core: &Core, stream: &StreamItem, season: Option<i32>, episode: Option<i32>) -> DirectDebridResolveResult {
    use DirectDebridResolveResult as R;
    let settings = core.app().debrid.debrid_settings_repository.snapshot();
    let Some(account) = local_torrent_resolve_credential(&settings) else { return R::MissingApiKey };
    let api_key = account.api_key.trim().to_string();

    let hash = stream.info_hash.as_deref().map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty());
    let state = stream.debrid_cache_status.as_ref().map(|s| s.state);
    if state == Some(StreamDebridCacheState::NOT_CACHED) {
        return R::NotCached;
    }
    if let Some(hash) = hash {
        if state != Some(StreamDebridCacheState::CACHED)
            && account.provider.supports(DebridProviderCapability::LocalTorrentCacheCheck)
            && LocalDebridService::is_cached(core, &account, &hash).await == Some(false)
        {
            return R::NotCached;
        }
    }

    let Some(magnet) = DebridMagnetBuilder::from_stream(stream) else { return R::Stale };
    let resolve = StreamClientResolve {
        type_: Some("torrent".to_string()),
        info_hash: stream.info_hash.clone(),
        file_idx: stream.file_idx,
        magnet_uri: stream.torrent_magnet_uri(),
        sources: stream.sources.clone(),
        filename: stream.behavior_hints.filename.clone(),
        season,
        episode,
        service: Some(account.provider.id.clone()),
        is_cached: Some(state == Some(StreamDebridCacheState::CACHED)),
        ..Default::default()
    };
    let size = stream.behavior_hints.video_size;
    match account.provider.id.as_str() {
        DebridProviders::TORBOX_ID => {
            let filename = non_blank(stream.behavior_hints.filename.clone());
            resolve_torbox_torrent(core, &api_key, &magnet, &resolve, season, episode, filename, size).await
        }
        DebridProviders::PREMIUMIZE_ID => {
            let filename = stream.behavior_hints.filename.clone();
            resolve_premiumize_direct_download(core, &api_key, &magnet, &resolve, season, episode, filename, size).await
        }
        _ => R::Error,
    }
}

/// Kotlin `DebridProviderApi.resolveClientStream`.
async fn resolve_client_stream(
    core: &Core,
    provider_id: &str,
    stream: &StreamItem,
    api_key: &str,
    season: Option<i32>,
    episode: Option<i32>,
) -> DirectDebridResolveResult {
    use DirectDebridResolveResult as R;
    let Some(resolve) = stream.client_resolve.as_ref() else { return R::Error };
    let magnet = non_blank(resolve.magnet_uri.clone()).or_else(|| build_magnet_uri(resolve));
    match provider_id {
        DebridProviders::TORBOX_ID => {
            let Some(magnet) = magnet else { return R::Stale };
            resolve_torbox_torrent(core, api_key, &magnet, resolve, season, episode, None, None).await
        }
        DebridProviders::PREMIUMIZE_ID => {
            let Some(source) = magnet.or_else(|| non_blank(stream.playable_direct_url())) else { return R::Stale };
            let filename = stream.behavior_hints.filename.clone();
            let size = stream.behavior_hints.video_size;
            resolve_premiumize_direct_download(core, api_key, &source, resolve, season, episode, filename, size).await
        }
        _ => R::Error,
    }
}

const DEBRID_RESOLVE_CACHE_TTL_MS: i64 = 15 * 60 * 1000;

type InFlight = Shared<BoxFuture<'static, DirectDebridResolveResult>>;

#[derive(Default)]
struct ResolveState {
    cache: HashMap<String, (DirectDebridResolveResult, i64)>,
    in_flight: HashMap<String, (u64, InFlight)>,
    next_id: u64,
}

impl ResolveState {
    fn cached(&mut self, key: &str) -> Option<DirectDebridResolveResult> {
        let (result, cached_at) = self.cache.get(key)?;
        let age = crate::core::time::now_millis() - cached_at;
        if (0..=DEBRID_RESOLVE_CACHE_TTL_MS).contains(&age) {
            Some(result.clone())
        } else {
            self.cache.remove(key);
            None
        }
    }
}

/// The owner's `finally`: takes its request out of the in-flight list, also when it is dropped.
struct Owned<'a> { state: &'a Mutex<ResolveState>, key: String, id: u64 }
impl Drop for Owned<'_> {
    fn drop(&mut self) {
        let mut state = self.state.lock();
        if state.in_flight.get(&self.key).is_some_and(|(id, _)| *id == self.id) {
            state.in_flight.remove(&self.key);
        }
    }
}

/// Kotlin `object DirectDebridPlaybackResolver`.
pub struct DirectDebridPlaybackResolver { core: Arc<Core>, state: Mutex<ResolveState> }
impl DirectDebridPlaybackResolver {
    pub fn new(core: Arc<Core>) -> Self { Self { core, state: Mutex::new(ResolveState::default()) } }

    /// `force_refresh` drops the in-memory resolved link first, so a new one is requested.
    pub async fn resolve(&self, stream: &StreamItem, season: Option<i32>, episode: Option<i32>, force_refresh: bool) -> DirectDebridResolveResult {
        if !self.should_resolve_to_playable_stream(stream) {
            return DirectDebridResolveResult::Stale;
        }
        let Some(key) = self.cache_key(stream, season, episode) else {
            return resolve_uncached(&self.core, stream, season, episode).await;
        };
        let (pending, owned) = {
            let mut state = self.state.lock();
            if force_refresh {
                state.cache.remove(&key);
            }
            if let Some(result) = state.cached(&key) {
                return result;
            }
            match state.in_flight.get(&key).map(|(_, existing)| existing.clone()) {
                Some(existing) => (existing, None),
                None => {
                    let core = self.core.clone();
                    let stream = stream.clone();
                    // Its own task: it finishes even when every caller stops waiting.
                    let task = tokio::spawn(async move { resolve_uncached(&core, &stream, season, episode).await });
                    let shared = async move { task.await.unwrap_or(DirectDebridResolveResult::Error) }.boxed().shared();
                    state.next_id += 1;
                    let id = state.next_id;
                    state.in_flight.insert(key.clone(), (id, shared.clone()));
                    (shared, Some(Owned { state: &self.state, key: key.clone(), id }))
                }
            }
        };
        let result = pending.await;
        if owned.is_some() && matches!(result, DirectDebridResolveResult::Success { .. }) {
            self.state.lock().cache.insert(key, (result.clone(), crate::core::time::now_millis()));
        }
        drop(owned);
        result
    }

    pub async fn cached_playable_stream(&self, stream: &StreamItem, season: Option<i32>, episode: Option<i32>) -> Option<StreamItem> {
        if !self.should_resolve_to_playable_stream(stream) {
            return None;
        }
        let key = self.cache_key(stream, season, episode)?;
        let result = self.state.lock().cached(&key)?;
        Some(with_resolved_debrid_url(stream, &result))
    }

    pub fn should_resolve_to_playable_stream(&self, stream: &StreamItem) -> bool {
        let settings = self.core.app().debrid.debrid_settings_repository.snapshot();
        if !settings.can_resolve_playable_links() {
            return false;
        }
        if stream.needs_local_debrid_resolve() {
            return stream.is_installed_addon_stream() && local_torrent_resolve_credential(&settings).is_some();
        }
        if !stream.is_installed_addon_stream() || !stream.is_direct_debrid_stream() || stream.playable_direct_url().is_some() {
            return false;
        }
        let service = stream.client_resolve.as_ref().and_then(|r| r.service.as_deref());
        let Some(provider_id) = DebridProviders::by_id(service).map(|p| p.id) else { return false };
        Some(&provider_id) == settings.active_resolver_provider_id().as_ref()
            && !settings.api_key_for(Some(&provider_id)).trim().is_empty()
            && DebridProviderApis::api_for(Some(&provider_id)).is_some()
    }

    pub async fn resolve_to_playable_stream(&self, stream: &StreamItem, season: Option<i32>, episode: Option<i32>, force_refresh: bool) -> DirectDebridPlayableResult {
        if !self.should_resolve_to_playable_stream(stream) {
            return DirectDebridPlayableResult::Success(stream.clone());
        }
        match self.resolve(stream, season, episode, force_refresh).await {
            result @ DirectDebridResolveResult::Success { .. } => {
                DirectDebridPlayableResult::Success(with_resolved_debrid_url(stream, &result))
            }
            DirectDebridResolveResult::MissingApiKey => DirectDebridPlayableResult::MissingApiKey,
            DirectDebridResolveResult::NotCached => DirectDebridPlayableResult::NotCached,
            DirectDebridResolveResult::Stale => DirectDebridPlayableResult::Stale,
            DirectDebridResolveResult::Error => DirectDebridPlayableResult::Error,
        }
    }

    fn cache_key(&self, stream: &StreamItem, season: Option<i32>, episode: Option<i32>) -> Option<String> {
        let settings = self.core.app().debrid.debrid_settings_repository.snapshot();
        let number = |v: Option<i32>| v.map(|i| i.to_string()).unwrap_or_default();
        let lower = |v: &str| v.trim().to_lowercase();
        let Some(resolve) = stream.client_resolve.as_ref() else {
            if !stream.needs_local_debrid_resolve() {
                return None;
            }
            let account = local_torrent_resolve_credential(&settings)?;
            let api_key = non_blank(Some(account.api_key.trim().to_string()))?;
            let identity = stream
                .info_hash
                .clone()
                .or_else(|| stream.torrent_magnet_uri())
                .or_else(|| stream.behavior_hints.filename.clone())?;
            return Some(
                [
                    account.provider.id,
                    stable_fingerprint(&api_key),
                    lower(&identity),
                    number(stream.file_idx),
                    lower(stream.behavior_hints.filename.as_deref().unwrap_or("")),
                    number(season),
                    number(episode),
                ]
                .join("|"),
            );
        };
        let provider_id = DebridProviders::by_id(resolve.service.as_deref())?.id;
        if Some(&provider_id) != settings.active_resolver_provider_id().as_ref() {
            return None;
        }
        let api_key = non_blank(Some(settings.api_key_for(Some(&provider_id)).trim().to_string()))?;
        let identity = resolve
            .info_hash
            .as_ref()
            .or(resolve.magnet_uri.as_ref())
            .or(resolve.torrent_name.as_ref())
            .or(resolve.filename.as_ref())?;
        let filename = resolve.filename.as_ref().or(stream.behavior_hints.filename.as_ref());
        Some(
            [
                provider_id,
                stable_fingerprint(&api_key),
                lower(identity),
                number(resolve.file_idx),
                lower(filename.map(String::as_str).unwrap_or("")),
                number(season.or(resolve.season)),
                number(episode.or(resolve.episode)),
            ]
            .join("|"),
        )
    }
}

async fn resolve_uncached(core: &Core, stream: &StreamItem, season: Option<i32>, episode: Option<i32>) -> DirectDebridResolveResult {
    use DirectDebridResolveResult as R;
    if stream.needs_local_debrid_resolve() {
        return resolve_local_addon_stream(core, stream, season, episode).await;
    }
    let service = stream.client_resolve.as_ref().and_then(|r| r.service.as_deref());
    let Some(provider_id) = DebridProviders::by_id(service).map(|p| p.id) else { return R::Error };
    let settings = core.app().debrid.debrid_settings_repository.snapshot();
    if Some(&provider_id) != settings.active_resolver_provider_id().as_ref() {
        return R::Stale;
    }
    let api_key = settings.api_key_for(Some(&provider_id)).trim().to_string();
    if api_key.is_empty() {
        return R::MissingApiKey;
    }
    if DebridProviderApis::api_for(Some(&provider_id)).is_none() {
        return R::Error;
    }
    resolve_client_stream(core, &provider_id, stream, &api_key, season, episode).await
}

fn local_torrent_resolve_credential(settings: &DebridSettings) -> Option<DebridServiceCredential> {
    settings
        .active_resolver_credential()
        .filter(|c| c.provider.supports(DebridProviderCapability::LocalTorrentResolve))
}

fn stable_fingerprint(value: &str) -> String {
    let hash = value
        .encode_utf16()
        .fold(1125899906842597i64, |acc, unit| acc.wrapping_mul(31).wrapping_add(unit as i64));
    format!("{:x}", hash as u64)
}

fn with_resolved_debrid_url(stream: &StreamItem, result: &DirectDebridResolveResult) -> StreamItem {
    let mut out = stream.clone();
    if let DirectDebridResolveResult::Success { url, filename, video_size } = result {
        out.url = Some(url.clone());
        out.external_url = None;
        out.behavior_hints.filename = filename.clone().or(out.behavior_hints.filename);
        out.behavior_hints.video_size = video_size.or(out.behavior_hints.video_size);
        out.debrid_resolved = true;
    }
    out
}

/// PremiumizeDeviceAuthTest.kt: the missing client id case.
#[cfg(test)]
mod premiumize_client_id_tests {
    use super::*;

    #[tokio::test]
    async fn a_missing_client_id_fails_before_the_device_flow_starts() {
        let app = crate::testing::test_app(None);
        let mut apis = DebridProviderApis::new(app.core.clone());
        apis.premiumize_client_id = String::new();
        let failed = apis.start_device_authorization("premiumize", "Nuvio").await;
        assert!(failed.is_err_and(|e| e.to_string().contains("PREMIUMIZE_CLIENT_ID")));
    }
}
