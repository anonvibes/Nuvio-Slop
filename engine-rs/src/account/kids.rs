//! Port of features/profiles/KidsCatalogPolicy.kt and desktop-bridge KidsBridge.kt.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use once_cell::sync::Lazy;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::app::App;
use crate::bridge::BridgeError;
use crate::content::{is_kids_conflicting_addon, AddonRow};

use super::{put_sync_origin_client_id, NuvioProfile};

/// Kotlin `NuvioProfile.kidsManifestUrl()`.
pub fn kids_manifest_url(profile: &NuvioProfile) -> Option<String> {
    if !profile.kids_enabled {
        return None;
    }
    let service = profile.kids_service_url.as_deref()?;
    let config = profile.kids_config_id.as_deref()?;
    Some(format!("{}/{config}/manifest.json", service.trim_end_matches('/')))
}

/// Kotlin `kidsOwnerSessionToken`: session credentials go only to the trusted service used for enrichment.
pub fn kids_owner_session_token(
    profile: &NuvioProfile,
    service_url: &str,
    session_token: Option<&str>,
) -> Option<String> {
    let token = session_token.filter(|t| !t.trim().is_empty())?;
    crate::metadata::tmdb_settings::kids_tmdb_proxy_url(Some(profile))?;
    let own = profile.kids_service_url.as_deref()?;
    (own.trim_end_matches('/') == service_url.trim_end_matches('/')).then(|| token.to_string())
}

/// Kotlin `List<ManagedAddon>.forKidsCatalogs(profile)`.
pub fn for_kids_catalogs(
    addons: &[crate::content::ManagedAddon],
    profile: Option<&NuvioProfile>,
) -> Vec<crate::content::ManagedAddon> {
    let Some(profile) = profile.filter(|p| p.kids_enabled) else { return addons.to_vec() };
    let Some(manifest) = kids_manifest_url(profile) else { return Vec::new() };
    addons.iter().filter(|a| a.manifest_url == manifest).cloned().collect()
}

// Ratings rarely change and the server caches decisions for a day; a denial expires sooner so a
// title that gains a certification appears without a restart.
const ALLOWED_TTL_MS: i64 = 12 * 60 * 60_000;
const DENIED_TTL_MS: i64 = 10 * 60_000;
const UNAVAILABLE_TTL_MS: i64 = 5_000;
const MAX_VERDICTS: usize = 4000;
const VERDICT_STORE: &str = "kidsscreen_verdicts";

#[derive(Clone, Copy)]
struct Verdict {
    allowed: bool,
    expires: i64,
    /// A failed check: hides the title briefly but is never treated as a rating decision.
    unavailable: bool,
}

#[derive(Default)]
struct Cache {
    verdicts: HashMap<String, Verdict>,
    loaded_policies: HashSet<String>,
}

static CACHE: Lazy<parking_lot::Mutex<Cache>> = Lazy::new(Default::default);

/// (type, id)
type Ref = (String, String);

fn now() -> i64 {
    crate::core::time::now_millis()
}

fn active(app: &App) -> Option<NuvioProfile> {
    app.account.profile_repository.state.with(|s| s.active_profile.clone()).filter(|p| p.kids_enabled)
}

fn policy_key(profile: &NuvioProfile) -> String {
    format!(
        "{}|{}|{}|{}",
        profile.user_id,
        profile.kids_service_url.as_deref().unwrap_or("null"),
        profile.kids_config_id.as_deref().unwrap_or("null"),
        profile.kids_max_rating
    )
}

fn verdict_key(profile: &NuvioProfile, r: &Ref) -> String {
    format!("{}|{}|{}", policy_key(profile), r.0, r.1)
}

/// The disk copy is keyed by a hash so the configuration id (a capability) is not written in another file.
fn stored_policy(profile: &NuvioProfile) -> String {
    hex::encode(Sha256::digest(policy_key(profile).as_bytes()))
}

/// Loads this policy's saved verdicts into memory once per process.
fn restore_verdicts(app: &App, profile: &NuvioProfile) {
    let policy = policy_key(profile);
    let mut cache = CACHE.lock();
    if !cache.loaded_policies.insert(policy.clone()) {
        return;
    }
    let saved = app
        .core
        .storage
        .store(VERDICT_STORE)
        .get_string(&stored_policy(profile))
        .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok());
    let Some(saved) = saved else { return };
    let now = now();
    for (r, value) in saved {
        let allowed = value.get(0).and_then(Value::as_bool);
        let expires = value.get(1).and_then(Value::as_i64);
        if let (Some(allowed), Some(expires)) = (allowed, expires) {
            if expires > now {
                cache
                    .verdicts
                    .entry(format!("{policy}|{r}"))
                    .or_insert(Verdict { allowed, expires, unavailable: false });
            }
        }
    }
}

fn save_verdicts(app: &App, profile: &NuvioProfile) {
    let prefix = format!("{}|", policy_key(profile));
    let now = now();
    let mut entries: Vec<(String, Verdict)> = CACHE
        .lock()
        .verdicts
        .iter()
        .filter(|(key, v)| key.starts_with(&prefix) && !v.unavailable && v.expires > now)
        .map(|(key, v)| (key[prefix.len()..].to_string(), *v))
        .collect();
    entries.sort_by_key(|(_, v)| std::cmp::Reverse(v.expires));
    let payload: Map<String, Value> = entries
        .into_iter()
        .take(MAX_VERDICTS)
        .map(|(key, v)| (key, json!([v.allowed, v.expires])))
        .collect();
    app.core
        .storage
        .store(VERDICT_STORE)
        .put_string(&stored_policy(profile), Some(&Value::Object(payload).to_string()));
}

fn normalize_service(raw: &str) -> Option<String> {
    let text = raw.trim().trim_end_matches('/');
    let url = url::Url::parse(text).ok()?;
    let host = url.host_str()?;
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1");
    let secure = url.scheme() == "https" || (url.scheme() == "http" && local);
    let bare = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path(), "" | "/");
    (secure && bare).then(|| text.to_string())
}

/// Allowed/denied per title, omitting titles the service could not decide; None when the request failed.
async fn request_verdicts(profile: &NuvioProfile, batch: &[Ref]) -> Option<HashMap<Ref, bool>> {
    let base = normalize_service(profile.kids_service_url.as_deref()?)?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let items: Vec<Value> = batch.iter().map(|(t, id)| json!({ "type": t, "id": id })).collect();
    let response = client
        .post(format!("{base}/{}/check", profile.kids_config_id.as_deref()?))
        .timeout(Duration::from_secs(50))
        .header("Content-Type", "application/json")
        .body(json!({ "items": items }).to_string())
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let result: Value = serde_json::from_str(&response.text().await.ok()?).ok()?;
    let rows = result.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    Some(
        rows.iter()
            .filter_map(|row| {
                let r = media_ref(row.get("type").and_then(Value::as_str), row.get("id").and_then(Value::as_str))?;
                if row.get("unavailable").and_then(Value::as_bool) == Some(true) {
                    return None;
                }
                Some((r, row.get("allowed").and_then(Value::as_bool) == Some(true)))
            })
            .collect(),
    )
}

/// The callers are synchronous, so the check blocks this worker. Anywhere it cannot (a single-threaded
/// runtime) every unchecked title counts as unavailable.
fn fetch_verdicts(profile: &NuvioProfile, missing: &[Ref]) -> Vec<Option<HashMap<Ref, bool>>> {
    let batches: Vec<&[Ref]> = missing.chunks(200).collect();
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(|| {
                handle.block_on(futures::future::join_all(batches.iter().map(|b| request_verdicts(profile, b))))
            })
        }
        _ => batches.iter().map(|_| None).collect(),
    }
}

struct CheckResult {
    allowed: HashSet<Ref>,
    unavailable: HashSet<Ref>,
}

/// Fails closed: only titles the service explicitly allowed are returned as allowed.
fn check(app: &App, profile: &NuvioProfile, refs: &[Ref]) -> CheckResult {
    restore_verdicts(app, profile);
    let started = now();
    let missing: Vec<Ref> = {
        let cache = CACHE.lock();
        refs.iter()
            .filter(|r| r.0 == "movie" || r.0 == "series")
            .filter(|r| !cache.verdicts.get(&verdict_key(profile, r)).is_some_and(|v| v.expires > started))
            .cloned()
            .collect()
    };
    if !missing.is_empty() {
        let outcomes = fetch_verdicts(profile, &missing);
        let mut decided = false;
        {
            let mut cache = CACHE.lock();
            if cache.verdicts.len() > MAX_VERDICTS {
                cache.verdicts.clear();
            }
            let at = now();
            for (batch, rows) in missing.chunks(200).zip(outcomes) {
                for r in batch {
                    let verdict = match rows.as_ref().and_then(|rows| rows.get(r)) {
                        Some(&allowed) => {
                            decided = true;
                            let ttl = if allowed { ALLOWED_TTL_MS } else { DENIED_TTL_MS };
                            Verdict { allowed, expires: at + ttl, unavailable: false }
                        }
                        None => Verdict { allowed: false, expires: at + UNAVAILABLE_TTL_MS, unavailable: true },
                    };
                    cache.verdicts.insert(verdict_key(profile, r), verdict);
                }
            }
        }
        if decided {
            save_verdicts(app, profile);
        }
    }
    let current = now();
    let cache = CACHE.lock();
    let mut result = CheckResult { allowed: HashSet::new(), unavailable: HashSet::new() };
    for r in refs {
        if let Some(v) = cache.verdicts.get(&verdict_key(profile, r)).filter(|v| v.expires > current) {
            if v.allowed {
                result.allowed.insert(r.clone());
            }
            if v.unavailable {
                result.unavailable.insert(r.clone());
            }
        }
    }
    result
}

fn media_ref(kind: Option<&str>, id: Option<&str>) -> Option<Ref> {
    let kind = kind.filter(|k| *k == "movie" || *k == "series")?;
    let id = id.filter(|i| !i.trim().is_empty())?;
    Some((kind.to_string(), id.to_string()))
}

fn reference(value: &Map<String, Value>) -> Option<Ref> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    if let (Some(id), Some(kind)) = (text("parentMetaId"), text("parentMetaType")) {
        return Some((kind, id));
    }
    if !["poster", "background", "genres"].iter().any(|key| value.contains_key(*key)) {
        return None;
    }
    let id = text("id")?;
    Some((text("type")?, id))
}

/// Every title referenced anywhere in `data`, in the order found.
fn references(data: &Value) -> Vec<Ref> {
    fn collect(node: &Value, seen: &mut HashSet<Ref>, out: &mut Vec<Ref>) {
        match node {
            Value::Object(map) => {
                if let Some(r) = reference(map) {
                    if seen.insert(r.clone()) {
                        out.push(r);
                    }
                }
                map.values().for_each(|v| collect(v, seen, out));
            }
            Value::Array(items) => items.iter().for_each(|v| collect(v, seen, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    collect(data, &mut HashSet::new(), &mut out);
    out
}

/// A blocked root becomes None; blocked list entries disappear without placeholders.
fn filter(value: Value, allowed: &HashSet<Ref>) -> Option<Value> {
    match value {
        Value::Array(items) => Some(Value::Array(items.into_iter().filter_map(|v| filter(v, allowed)).collect())),
        Value::Object(map) => {
            if reference(&map).is_some_and(|r| !allowed.contains(&r)) {
                return None;
            }
            Some(Value::Object(
                map.into_iter().map(|(k, v)| (k, filter(v, allowed).unwrap_or(Value::Null))).collect(),
            ))
        }
        other => Some(other),
    }
}

fn sanitize_details(filtered: Option<Value>) -> Value {
    let mut value = filtered.unwrap_or(Value::Null);
    if let Value::Object(map) = &mut value {
        if map.get("media").is_some_and(Value::is_null) {
            for key in ["episodes", "cast", "related"] {
                map.insert(key.into(), json!([]));
            }
        }
    }
    value
}

fn sanitize(app: &App, profile: &NuvioProfile, value: Value) -> Value {
    let refs = references(&value);
    let allowed = check(app, profile, &refs).allowed;
    sanitize_details(filter(value, &allowed))
}

/// The home screen shows what is already decided and stays "loading" while anything is not.
fn cached_home(app: &App, profile: &NuvioProfile, data: Value) -> Value {
    restore_verdicts(app, profile);
    let refs = references(&data);
    let now = now();
    let mut allowed = HashSet::new();
    let mut pending = false;
    {
        let cache = CACHE.lock();
        for r in refs {
            match cache.verdicts.get(&verdict_key(profile, &r)).filter(|v| v.expires > now) {
                Some(v) if v.allowed => {
                    allowed.insert(r);
                }
                Some(_) => {}
                None => pending = true,
            }
        }
    }
    let loading = pending || data.get("loading").and_then(Value::as_bool) == Some(true);
    let mut map = match filter(data, &allowed) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    map.insert("loading".into(), Value::Bool(loading));
    Value::Object(map)
}

fn filtered_topic(app: &App, profile: &NuvioProfile, topic: &str, mut data: Value) -> Value {
    if topic == "cloud" || topic == "searchHistory" {
        if let Value::Object(map) = &mut data {
            for value in map.values_mut().filter(|v| v.is_array()) {
                *value = json!([]);
            }
        }
    }
    match sanitize(app, profile, data) {
        Value::Object(map) => Value::Object(map),
        _ => json!({}),
    }
}

fn require_media(app: &App, profile: &NuvioProfile, kind: Option<&str>, id: Option<&str>) -> Result<(), BridgeError> {
    let Some(r) = media_ref(kind, id) else {
        return Err(BridgeError::new("KIDS_TITLE_BLOCKED", "This title is unavailable in this kids profile"));
    };
    let result = check(app, profile, std::slice::from_ref(&r));
    if result.allowed.contains(&r) {
        return Ok(());
    }
    if result.unavailable.contains(&r) {
        return Err(BridgeError::new(
            "KIDSSCREEN_UNAVAILABLE",
            "KidsScreen could not check this title right now. Try again in a moment",
        ));
    }
    Err(BridgeError::new("KIDS_TITLE_BLOCKED", "This title could not be verified for this kids profile"))
}

/// KidsBridge: filtering every area applies to bridge calls/events while a kids profile is active.
pub struct KidsBridge;
impl KidsBridge {
    /// Err = refused for a kids profile. Feature access is unrestricted; title operations are rating checked.
    pub fn authorize(app: &App, method: &str, params: &Value) -> Result<(), BridgeError> {
        let Some(profile) = active(app) else { return Ok(()) };
        let text = |key: &str| params.get(key).and_then(Value::as_str);
        let id_key = if method == "streams.load" {
            if text("parentMetaId").is_some() { "parentMetaId" } else { "videoId" }
        } else if (method.starts_with("details.")
            && !matches!(method, "details.person" | "details.entity" | "details.entity.page"))
            || matches!(method, "library.add" | "library.remove")
        {
            "id"
        } else {
            return Ok(());
        };
        require_media(app, &profile, text("type"), text(id_key))
    }

    pub fn sanitize_reply(app: &App, method: &str, result: Value) -> Value {
        let Some(profile) = active(app) else { return result };
        if result.is_object() {
            if method == "home.snapshot" {
                return cached_home(app, &profile, result);
            }
            if method.starts_with("cloud.") {
                return filtered_topic(app, &profile, "cloud", result);
            }
            if method == "search.historySnapshot" {
                return filtered_topic(app, &profile, "searchHistory", result);
            }
        }
        sanitize(app, &profile, result)
    }

    pub fn sanitize_topic(app: &App, topic: &str, data: Value) -> Option<Value> {
        let Some(profile) = active(app) else { return Some(data) };
        Some(filtered_topic(app, &profile, topic, data))
    }
}

// ---- KidsBridge.configure --------------------------------------------------------------------

const DEFAULT_SERVICE: &str = "https://kids-screen.vercel.app";
/// Manager tokens of the configurations this device created, keyed by configuration id.
const MANAGEMENT_STORE: &str = "kidsscreen_management";

fn service_base(raw: &str) -> Result<String, BridgeError> {
    let text = raw.trim().trim_end_matches('/');
    let url = url::Url::parse(text)
        .map_err(|_| BridgeError::new("INVALID_KIDS_SERVER", "Enter a valid KidsScreen server address"))?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]" | "::1"));
    let secure = url.scheme() == "https" || (url.scheme() == "http" && local);
    if url.host_str().is_none()
        || !secure
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(BridgeError::failed("KidsScreen needs HTTPS, or localhost for development"));
    }
    if !matches!(url.path(), "" | "/") {
        return Err(BridgeError::failed("Use the KidsScreen server address without a path"));
    }
    Ok(text.to_string())
}

/// A POST when there is a body, a DELETE when `delete`. Neither the address nor the answer is logged.
async fn service_request(
    base: &str,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
    delete: bool,
) -> Result<Value, BridgeError> {
    let unavailable =
        || BridgeError::new("KIDSSCREEN_UNAVAILABLE", "KidsScreen is unavailable. Start the server and try again");
    let rejected = || {
        BridgeError::new(
            "KIDSSCREEN_REQUEST_FAILED",
            if path.ends_with("/clone-owned") {
                "Could not update the saved kids configuration. Check your Nuvio sign-in and connection."
            } else {
                "KidsScreen rejected the request. Check the server and TMDB API key"
            },
        )
    };
    let url = format!("{}{path}", service_base(base)?);
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| unavailable())?;
    let mut request = if delete {
        client.delete(url)
    } else if let Some(body) = body {
        client.post(url).header("Content-Type", "application/json").body(body.to_string())
    } else {
        client.get(url)
    };
    request = request.timeout(Duration::from_secs(50));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.map_err(|_| unavailable())?;
    if !response.status().is_success() {
        return Err(rejected());
    }
    if delete {
        return Ok(Value::Null);
    }
    let text = response.text().await.map_err(|_| unavailable())?;
    serde_json::from_str::<Value>(&text).ok().filter(Value::is_object).ok_or_else(rejected)
}

#[derive(Debug, PartialEq)]
enum Provision {
    Unchanged,
    Request { path: String, body: Value, token: Option<String> },
}

/// Reuses the server-held key without downloading it or changing the live policy before commit.
fn plan_configuration(
    profile: &NuvioProfile,
    rating: &str,
    base: &str,
    api_key: &str,
    manager_token: impl FnOnce() -> Option<String>,
    owner_session_token: impl FnOnce() -> Option<String>,
) -> Result<Provision, BridgeError> {
    let config = profile.kids_config_id.as_deref();
    let same_service = profile.kids_service_url.as_deref() == Some(base);
    if profile.kids_enabled && config.is_some() && profile.kids_max_rating == rating && same_service && api_key.is_empty() {
        return Ok(Provision::Unchanged);
    }
    if !api_key.is_empty() {
        return Ok(Provision::Request {
            path: "/v1/configurations".into(),
            body: json!({ "apiKey": api_key, "maxRating": rating }),
            token: None,
        });
    }
    if let Some(config) = config.filter(|_| profile.kids_enabled && same_service) {
        let filled = |t: &String| !t.trim().is_empty();
        let manager = manager_token().filter(filled);
        let action = if manager.is_some() { "clone" } else { "clone-owned" };
        let Some(token) = manager.or_else(|| owner_session_token().filter(filled)) else {
            return Err(BridgeError::new(
                "KIDS_CONFIGURATION_ACCESS_REQUIRED",
                "This device is missing access to manage the saved KidsScreen configuration. Reconnect it with your TMDB key once",
            ));
        };
        return Ok(Provision::Request {
            path: format!("/v1/configurations/{config}/{action}"),
            body: json!({ "maxRating": rating }),
            token: Some(token),
        });
    }
    Err(BridgeError::new("TMDB_KEY_REQUIRED", "Enter your TMDB API key to set up this kids profile"))
}

/// A configuration id or manager token: 43 base64url characters.
fn is_capability(value: &str) -> bool {
    value.len() == 43 && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn managed_url(profile: &NuvioProfile) -> Option<String> {
    let config = profile.kids_config_id.as_deref()?;
    Some(format!("{}/{config}/manifest.json", profile.kids_service_url.as_deref().unwrap_or("null")))
}

/// Best effort: an unused configuration left on the server does no harm.
async fn revoke(app: &App, profile: &NuvioProfile) {
    let (Some(config), Some(service)) = (profile.kids_config_id.as_deref(), profile.kids_service_url.as_deref()) else {
        return;
    };
    let store = app.core.storage.store(MANAGEMENT_STORE);
    let Some(token) = store.get_string(config) else { return };
    let path = format!("/v1/configurations/{config}");
    if service_request(service, &path, None, Some(&token), true).await.is_ok() {
        store.put_string(config, None);
    }
}

struct Setup {
    profile: NuvioProfile,
    enabled: bool,
    rating: String,
    base: String,
    api_key: String,
    config_id: Option<String>,
    /// The manager token of a configuration created by this call.
    created_token: Option<String>,
}

#[derive(Default)]
struct Progress {
    policy_saved: bool,
    original_rows: Option<Vec<AddonRow>>,
}

async fn apply_setup(app: &App, setup: &Setup, progress: &mut Progress) -> Result<(), BridgeError> {
    let profile = &setup.profile;
    let id = profile.profile_index;
    let addons = &app.content.addon_repository;
    let profiles = &app.account.profile_repository;
    let old_url = managed_url(profile);
    if setup.enabled {
        progress.original_rows = Some(addons.read_profile_addon_snapshot(id).await?);
        // Detach first so the managed catalog cannot alter the source profile.
        profiles.set_addon_profile_link(id, None).await?;
        let mut rows: Vec<AddonRow> = addons
            .read_profile_addon_snapshot(id)
            .await?
            .into_iter()
            .filter(|row| !is_kids_conflicting_addon(row) && old_url.as_deref() != Some(row.url.as_str()))
            .collect();
        rows.push(AddonRow {
            url: format!("{}/{}/manifest.json", setup.base, setup.config_id.as_deref().unwrap_or("null")),
            name: Some(format!("KidsScreen \u{b7} {}", setup.rating)),
            enabled: true,
            sort_order: 0,
        });
        addons.save_independent_profile_addons(id, &rows).await?;
    } else if profile.kids_enabled {
        let original = addons.read_profile_addon_snapshot(id).await?;
        progress.original_rows = Some(original.clone());
        let rows: Vec<AddonRow> =
            original.into_iter().filter(|row| old_url.as_deref() != Some(row.url.as_str())).collect();
        addons.save_independent_profile_addons(id, &rows).await?;
    }

    let mut params = Map::new();
    params.insert("p_profile_id".into(), json!(id));
    params.insert("p_enabled".into(), json!(setup.enabled));
    params.insert("p_max_rating".into(), json!(setup.rating));
    params.insert("p_service_url".into(), json!(setup.enabled.then_some(&setup.base)));
    params.insert("p_config_id".into(), json!(setup.config_id.as_ref().filter(|_| setup.enabled)));
    params.insert("p_guardian_pin".into(), Value::Null);
    put_sync_origin_client_id(app, &mut params);
    let not_saved = || BridgeError::new("KIDS_POLICY_SAVE_FAILED", "Kids profile settings were not saved");
    let answer = app
        .core
        .supabase
        .rpc("sync_set_kids_profile", Value::Object(params))
        .await
        .map_err(|_| BridgeError::new("KIDS_POLICY_SAVE_FAILED", "Kids profile settings could not be saved"))?;
    if answer.get("unlocked").and_then(Value::as_bool) != Some(true) {
        return Err(not_saved());
    }
    progress.policy_saved = true;
    if let (Some(token), Some(config)) = (&setup.created_token, &setup.config_id) {
        app.core.storage.store(MANAGEMENT_STORE).put_string(config, Some(token));
    }
    profiles.pull_profiles().await;
    let saved = profiles.state.with(|s| s.profiles.iter().find(|p| p.profile_index == id).map(|p| p.kids_enabled));
    if saved != Some(setup.enabled) {
        return Err(not_saved());
    }
    let mut tmdb_sync_failed = false;
    if setup.enabled && !setup.api_key.is_empty() {
        app.metadata.tmdb_settings_repository.configure_kids_profile(id, &setup.api_key, !profile.kids_enabled);
        tmdb_sync_failed = app.account.profile_settings_sync.sync_kids_tmdb_settings(id).await.is_err();
    }
    if (profile.kids_config_id.is_some() && profile.kids_config_id != setup.config_id) || !setup.enabled {
        revoke(app, profile).await;
    }
    {
        let mut cache = CACHE.lock();
        cache.verdicts.clear();
        cache.loaded_policies.clear();
    }
    app.core.storage.store(VERDICT_STORE).put_string(&stored_policy(profile), None);
    if tmdb_sync_failed {
        return Err(BridgeError::new("KIDS_TMDB_SYNC_FAILED", "Kids profile saved, but TMDB setup did not sync"));
    }
    Ok(())
}

/// Turns a profile's kids mode on, off or to another rating. The caller answers with the profiles snapshot.
pub(crate) async fn configure(app: &App, params: &Value) -> Result<(), BridgeError> {
    if app.account.auth_repository.state.value().is_anonymous() {
        return Err(BridgeError::new("SIGN_IN_REQUIRED", "Sign in to set up a kids profile"));
    }
    let text = |key: &str| {
        params.get(key).filter(|v| !v.is_null()).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
    };
    let id = text("id").and_then(|v| v.parse::<i32>().ok()).ok_or_else(|| BridgeError::failed("Profile is required"))?;
    let all = app.account.profile_repository.state.value().profiles;
    let profile = all
        .iter()
        .find(|p| p.profile_index == id)
        .cloned()
        .ok_or_else(|| BridgeError::failed("Profile not found"))?;
    if id == 1 {
        return Err(BridgeError::new("KIDS_SETUP_INVALID", "Keep the main profile as the parent profile"));
    }
    let enabled =
        text("enabled").and_then(|v| v.parse::<bool>().ok()).ok_or_else(|| BridgeError::failed("Enabled is required"))?;
    let rating = text("maxRating").unwrap_or_else(|| "G".into());
    if !["G", "PG", "PG-13"].contains(&rating.as_str()) {
        return Err(BridgeError::new("KIDS_SETUP_INVALID", "Choose G, PG or PG-13"));
    }
    let base = service_base(&text("serviceUrl").unwrap_or_else(|| DEFAULT_SERVICE.into()))?;
    let api_key = text("apiKey").unwrap_or_default().trim().to_string();

    let mut setup = Setup { config_id: profile.kids_config_id.clone(), created_token: None, profile, enabled, rating, base, api_key };
    if setup.enabled {
        if all.iter().any(|p| p.addon_sync_profile_id == Some(id)) {
            return Err(BridgeError::new("KIDS_ADDON_DEPENDENTS", "Unlink profiles sharing this profile's add-ons first"));
        }
        let plan = plan_configuration(
            &setup.profile,
            &setup.rating,
            &setup.base,
            &setup.api_key,
            || {
                let config = setup.profile.kids_config_id.as_deref()?;
                app.core.storage.store(MANAGEMENT_STORE).get_string(config)
            },
            || {
                let session = app.core.supabase.current_session();
                kids_owner_session_token(&setup.profile, &setup.base, session.as_ref().map(|s| s.access_token()))
            },
        )?;
        if let Provision::Request { path, body, token } = plan {
            let created = service_request(&setup.base, &path, Some(body), token.as_deref(), false).await?;
            let capability =
                |key: &str| created.get(key).and_then(Value::as_str).filter(|v| is_capability(v)).map(str::to_string);
            let (Some(config), Some(manager)) = (capability("id"), capability("managementToken")) else {
                return Err(BridgeError::new("KIDSSCREEN_REQUEST_FAILED", "KidsScreen returned an invalid configuration"));
            };
            setup.config_id = Some(config);
            setup.created_token = Some(manager);
        }
    }

    let mut progress = Progress::default();
    let result = apply_setup(app, &setup, &mut progress).await;
    if result.is_err() && !progress.policy_saved {
        // Put things back as they were; each step is best effort.
        if let Some(rows) = &progress.original_rows {
            let _ = app.content.addon_repository.save_independent_profile_addons(id, rows).await;
        }
        if let Some(source) = setup.profile.addon_sync_profile_id {
            let _ = app.account.profile_repository.set_addon_profile_link(id, Some(source)).await;
        }
        if let (Some(token), Some(config)) = (&setup.created_token, &setup.config_id) {
            let path = format!("/v1/configurations/{config}");
            let _ = service_request(&setup.base, &path, None, Some(token), true).await;
        }
    }
    result
}

/// Kotlin `KidsConfigurationTest` and `KidsProfileManagementTest`.
#[cfg(test)]
mod configure_tests {
    use super::*;
    use crate::testing::FakeServer;

    const BASE: &str = "https://kids.example";
    const TRUSTED: &str = "https://kids-screen.vercel.app";

    fn profile() -> NuvioProfile {
        NuvioProfile {
            kids_enabled: true,
            kids_config_id: Some("a".repeat(43)),
            kids_service_url: Some(BASE.into()),
            kids_max_rating: "G".into(),
            ..Default::default()
        }
    }
    fn request(path: String, body: Value, token: Option<&str>) -> Provision {
        Provision::Request { path, body, token: token.map(str::to_string) }
    }
    fn none() -> Option<String> {
        None
    }
    fn unused() -> Option<String> {
        panic!("unused")
    }

    #[test]
    fn rating_edit_on_a_second_device_uses_account_ownership_without_the_old_management_token() {
        let plan = plan_configuration(&profile(), "PG", BASE, "", none, || Some("verified-account-session".into())).unwrap();
        let path = format!("/v1/configurations/{}/clone-owned", "a".repeat(43));
        assert_eq!(plan, request(path, json!({ "maxRating": "PG" }), Some("verified-account-session")));
    }

    #[test]
    fn rating_edit_reuses_server_key_with_management_authorization() {
        let plan =
            plan_configuration(&profile(), "PG", BASE, "", || Some("private-management-token".into()), unused).unwrap();
        let path = format!("/v1/configurations/{}/clone", "a".repeat(43));
        assert_eq!(plan, request(path, json!({ "maxRating": "PG" }), Some("private-management-token")));
    }

    #[test]
    fn unchanged_policy_keeps_configuration_without_key_or_management_request() {
        assert_eq!(plan_configuration(&profile(), "G", BASE, "", unused, unused).unwrap(), Provision::Unchanged);
    }

    #[test]
    fn replacement_key_creates_a_new_configuration_without_using_the_old_token() {
        let plan = plan_configuration(&profile(), "PG", BASE, "replacement-key", unused, unused).unwrap();
        let body = json!({ "apiKey": "replacement-key", "maxRating": "PG" });
        assert_eq!(plan, request("/v1/configurations".into(), body, None));
    }

    #[test]
    fn missing_management_access_does_not_treat_placeholder_dots_as_a_key() {
        let error = plan_configuration(&profile(), "PG", BASE, "", none, none).unwrap_err();
        assert_eq!(error.code, "KIDS_CONFIGURATION_ACCESS_REQUIRED");
    }

    #[test]
    fn new_profiles_and_service_moves_still_require_their_own_key() {
        for target in [
            NuvioProfile { kids_enabled: false, ..profile() },
            NuvioProfile { kids_config_id: None, ..profile() },
            NuvioProfile { kids_service_url: Some("https://other.example".into()), ..profile() },
        ] {
            let error =
                plan_configuration(&target, "PG", BASE, "", || Some("must-not-send-to-another-service".into()), none)
                    .unwrap_err();
            assert_eq!(error.code, "TMDB_KEY_REQUIRED");
        }
    }

    #[tokio::test]
    async fn provisioning_failure_is_returned_instead_of_silently_keeping_the_old_rating() {
        let server = FakeServer::start(|_| (500, Value::Null)).await;
        let result =
            service_request(&server.url, "/v1/configurations/c/clone", Some(json!({ "maxRating": "PG" })), Some("token"), false)
                .await;
        assert_eq!(result.unwrap_err().code, "KIDSSCREEN_REQUEST_FAILED");
    }

    #[test]
    fn a_signed_in_second_device_can_authorize_management_for_the_trusted_configuration() {
        let trusted = NuvioProfile { kids_service_url: Some(TRUSTED.into()), ..profile() };
        assert_eq!(kids_owner_session_token(&trusted, TRUSTED, Some("session-token")).as_deref(), Some("session-token"));
        assert_eq!(kids_owner_session_token(&trusted, TRUSTED, None), None);
        assert_eq!(kids_owner_session_token(&trusted, TRUSTED, Some(" ")), None);
        let disabled = NuvioProfile { kids_enabled: false, ..trusted };
        assert_eq!(kids_owner_session_token(&disabled, TRUSTED, Some("session-token")), None);
    }

    #[test]
    fn custom_or_changed_servers_never_receive_the_nuvio_session() {
        let trusted = NuvioProfile { kids_service_url: Some(TRUSTED.into()), ..profile() };
        let other_path = format!("{TRUSTED}/other");
        for url in [
            "https://custom.example",
            "http://kids-screen.vercel.app",
            "https://kids-screen.vercel.app:444",
            "https://kids-screen.vercel.app.evil.example",
            other_path.as_str(),
        ] {
            let custom = NuvioProfile { kids_service_url: Some(url.into()), ..trusted.clone() };
            assert_eq!(kids_owner_session_token(&custom, url, Some("secret-session")), None, "{url}");
            assert_eq!(kids_owner_session_token(&trusted, url, Some("secret-session")), None, "{url}");
        }
    }

    #[test]
    fn a_service_address_needs_https_or_localhost() {
        assert!(service_base("http://kids.example").is_err());
        assert_eq!(service_base("http://localhost:3000/").unwrap(), "http://localhost:3000");
    }
}

/// Kotlin `KidsBridgeTest`. Its progressive details case belongs to `runtime::kids_publish`.
#[cfg(test)]
mod kids_bridge_tests {
    use std::sync::Arc;

    use super::*;
    use crate::account::ProfileState;
    use crate::content::ManagedAddon;
    use crate::testing::{test_app, FakeServer};

    fn movie(id: &str) -> Ref {
        ("movie".to_string(), id.to_string())
    }
    fn profile(service: &str, config: &str) -> NuvioProfile {
        NuvioProfile {
            user_id: "kids-bridge-user".into(),
            kids_enabled: true,
            kids_service_url: Some(service.to_string()),
            kids_config_id: Some(config.to_string()),
            ..Default::default()
        }
    }
    /// What a restart does to one policy's verdicts.
    fn forget_in_memory(profile: &NuvioProfile) {
        let policy = policy_key(profile);
        let prefix = format!("{policy}|");
        let mut cache = CACHE.lock();
        cache.verdicts.retain(|key, _| !key.starts_with(&prefix));
        cache.loaded_policies.remove(&policy);
    }
    fn saved(app: &App, profile: &NuvioProfile) -> String {
        app.core.storage.store(VERDICT_STORE).get_string(&stored_policy(profile)).expect("saved verdicts")
    }
    async fn verdict_server(items: Value) -> FakeServer {
        FakeServer::start(move |_| (200, json!({ "items": items }))).await
    }
    fn activate(app: &App, profile: &NuvioProfile) {
        app.account.profile_repository.state.set(ProfileState { active_profile: Some(profile.clone()), ..Default::default() });
    }

    #[test]
    fn kids_catalog_inputs_exclude_other_addons_and_missing_configuration() {
        let addon = |url: &str| ManagedAddon {
            manifest_url: url.to_string(),
            manifest: None,
            user_set_name: None,
            enabled: true,
            is_refreshing: false,
            error_message: None,
        };
        let managed = addon("http://127.0.0.1:7879/config/manifest.json");
        let addons = [managed.clone(), addon("https://other.example/manifest.json")];
        let profile = profile("http://127.0.0.1:7879", "config");
        assert_eq!(for_kids_catalogs(&addons, Some(&profile)), [managed]);
        let unconfigured = NuvioProfile { kids_config_id: None, ..profile.clone() };
        assert!(for_kids_catalogs(&addons, Some(&unconfigured)).is_empty());
        let adult = NuvioProfile { kids_enabled: false, ..profile };
        assert_eq!(for_kids_catalogs(&addons, Some(&adult)), addons);
    }

    #[test]
    fn filters_hero_shelves_related_and_continue_watching_before_serialization() {
        let source = json!({
            "hero": [{"type": "movie", "id": "tt1", "name": "Allowed", "poster": null},
                     {"type": "movie", "id": "tt2", "name": "Blocked", "poster": null}],
            "shelves": [{"items": [{"type": "movie", "id": "tt2", "name": "Blocked", "poster": null}]}],
            "related": [{"type": "series", "id": "tt3", "name": "Unrated", "poster": null}],
            "continueWatching": [{"parentMetaType": "movie", "parentMetaId": "tt2", "title": "Blocked"}]
        });
        let filtered = filter(source, &HashSet::from([movie("tt1")])).expect("filtered");
        assert_eq!(filtered["hero"].as_array().map(Vec::len), Some(1));
        assert!(!filtered.to_string().contains("Blocked"));
        assert!(!filtered.to_string().contains("Unrated"));
    }

    #[tokio::test]
    async fn kids_profiles_can_use_features_without_a_parent_profile_gate() {
        let app = test_app(None);
        // No service behind this profile: any title check would refuse.
        activate(&app, &profile("http://127.0.0.1:1", "features"));
        for method in [
            "appearance.setAmoled", "appearance.setAppIcon", "posters.setPattern",
            "homePreferences.setEnabled", "continueWatching.setStyle",
            "search.historyEnabled", "metadataSettings.set", "playbackSettings.set", "p2p.setEnabled",
            "about.setLanguage", "advanced.setSentry", "downloads.filter.reset",
            "streams.badges.setPlacement", "streams.filter.set", "tmdb.set", "mdblist.set", "debrid.set",
            "simkl.connect", "trackingSettings.set", "plugins.addRepository", "addons.install",
            "profiles.rememberLast.set", "session.signOut", "app.openExternal",
            "profiles.create", "profiles.delete", "profiles.kids.configure", "profiles.pin.set",
            "downloads.snapshot", "downloads.enqueue", "cloud.refresh", "collections.editor.save",
        ] {
            assert!(KidsBridge::authorize(&app, method, &json!({})).is_ok(), "{method} should not require a title");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn title_operations_still_require_the_rating_check() {
        let server = verdict_server(json!([{"type": "movie", "id": "tt1234567", "allowed": false}])).await;
        let app = test_app(None);
        let params = json!({"type": "movie", "id": "tt1234567", "parentMetaId": "tt1234567"});
        for method in ["details.load", "details.watched.toggle", "streams.load", "library.add", "library.remove"] {
            // Its own configuration, so each method has to ask.
            activate(&app, &profile(&server.url, method));
            let before = server.requests().len();
            let error = KidsBridge::authorize(&app, method, &params).expect_err(method);
            assert_eq!(error.code, "KIDS_TITLE_BLOCKED", "{method}");
            let requests = server.requests();
            assert_eq!(requests.len(), before + 1, "{method}");
            assert_eq!(requests[before].json()["items"], json!([{"type": "movie", "id": "tt1234567"}]), "{method}");
        }
    }

    #[test]
    fn download_snapshots_only_expose_verified_titles() {
        let source = json!({"items": [
            {"id": "download-1", "parentMetaType": "movie", "parentMetaId": "tt1", "title": "Allowed"},
            {"id": "download-2", "parentMetaType": "movie", "parentMetaId": "tt2", "title": "Blocked"}
        ]});
        let filtered = filter(source, &HashSet::from([movie("tt1")])).expect("filtered");
        assert_eq!(filtered["items"].as_array().map(Vec::len), Some(1));
        assert!(!filtered.to_string().contains("Blocked"));
    }

    #[test]
    fn service_address_requires_https_except_on_loopback() {
        assert_eq!(normalize_service("http://127.0.0.1:7879/").as_deref(), Some("http://127.0.0.1:7879"));
        assert_eq!(normalize_service("https://kids.example").as_deref(), Some("https://kids.example"));
        for url in ["http://kids.example", "file:///etc/passwd", "https://key@kids.example", "https://kids.example?key=secret"] {
            assert_eq!(normalize_service(url), None, "{url}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn decided_verdicts_survive_a_restart_without_another_request() {
        let server = verdict_server(json!([
            {"type": "movie", "id": "tmdb:11", "allowed": true},
            {"type": "movie", "id": "tmdb:12", "allowed": false}
        ]))
        .await;
        let app: Arc<App> = test_app(None);
        let config = "c".repeat(43);
        let profile = profile(&server.url, &config);
        let refs = [movie("tmdb:11"), movie("tmdb:12")];
        assert_eq!(check(&app, &profile, &refs).allowed, HashSet::from([movie("tmdb:11")]));
        assert!(!saved(&app, &profile).contains(&config), "the configuration id is not written into the verdict cache");
        forget_in_memory(&profile);
        assert_eq!(check(&app, &profile, &refs).allowed, HashSet::from([movie("tmdb:11")]));
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn service_outages_are_reported_apart_from_blocks_and_never_saved() {
        let server = verdict_server(json!([
            {"type": "movie", "id": "tmdb:21", "allowed": false, "unavailable": true},
            {"type": "movie", "id": "tmdb:22", "allowed": false}
        ]))
        .await;
        let app = test_app(None);
        let profile = profile(&server.url, &"d".repeat(43));
        let result = check(&app, &profile, &[movie("tmdb:21"), movie("tmdb:22")]);
        assert!(result.allowed.is_empty());
        assert_eq!(result.unavailable, HashSet::from([movie("tmdb:21")]));
        let stored = saved(&app, &profile);
        assert!(stored.contains("tmdb:22"));
        assert!(!stored.contains("tmdb:21"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn checks_local_addon_and_fails_closed_on_missing_or_failed_verdicts() {
        let server = verdict_server(json!([
            {"type": "movie", "id": "tmdb:1", "allowed": true},
            {"type": "movie", "id": "tmdb:2", "allowed": false}
        ]))
        .await;
        let app = test_app(None);
        let working = profile(&server.url, &"a".repeat(43));
        let refs = [movie("tmdb:1"), movie("tmdb:2"), movie("tmdb:3")];
        assert_eq!(check(&app, &working, &refs).allowed, HashSet::from([movie("tmdb:1")]));
        assert!(!server.requests()[0].json()["items"].as_array().expect("items").is_empty());
        // A port nothing listens on.
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind").local_addr().expect("address").port();
        let gone = profile(&format!("http://127.0.0.1:{port}"), &"b".repeat(43));
        assert!(check(&app, &gone, &refs).allowed.is_empty());
    }
}
