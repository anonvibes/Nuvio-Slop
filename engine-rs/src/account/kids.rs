//! Port of features/profiles/KidsCatalogPolicy.kt and desktop-bridge KidsBridge.kt.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use once_cell::sync::Lazy;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::app::App;
use crate::bridge::BridgeError;

use super::NuvioProfile;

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
