//! The Nuvio server client: what supabase-kt (Auth, Postgrest, Functions, Storage) is used for.
//! Realtime is in `core::realtime`. Requests follow `SupabaseProvider`: 10 s timeout, one retry for reads,
//! the fallback address and the rate-limit cooldown. All calls refuse the official server unless the engine runs in real or test account mode.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::RwLock;
use serde_json::{json, Map, Value};

use super::config::{self, ServerEndpoint};
use super::network::rate_limit::{self, BackendRateLimitCoordinator};
use super::network::supabase_endpoint;
use super::state::StateFlow;
use super::time;

#[derive(Debug, Clone, thiserror::Error)]
pub enum SupabaseError {
    /// No server address is set (the default outside real mode until a test sets one).
    #[error("The server is not configured")]
    NotConfigured,
    /// The official server was asked for without NUVIO_ENGINE_REAL=1 or NUVIO_ENGINE_TEST_ACCOUNT=1.
    #[error("The official server is not allowed outside real mode")]
    Refused,
    #[error("Not signed in")]
    NoSession,
    /// Non-2xx answer. `code`/`message` come from the server's JSON error body when present.
    #[error("{message}")]
    Http { status: u16, code: Option<String>, message: String, body: Value },
    #[error("network error: {0}")]
    Network(String),
    #[error("invalid response: {0}")]
    Decode(String),
}

impl SupabaseError {
    pub fn status(&self) -> Option<u16> {
        match self {
            SupabaseError::Http { status, .. } => Some(*status),
            _ => None,
        }
    }
}

pub type SupabaseResult<T> = Result<T, SupabaseError>;

/// A signed-in session, in the JSON shape supabase-kt saves (`UserSession`):
/// access_token, refresh_token, expires_in, token_type, user, expiresAt (ISO instant), plus anything else
/// the server sent. `to_json` writes only the fields the Kotlin classes know.
#[derive(Debug, Clone, PartialEq)]
pub struct Session(pub Map<String, Value>);

impl Session {
    pub fn access_token(&self) -> &str {
        self.0.get("access_token").and_then(Value::as_str).unwrap_or("")
    }
    pub fn refresh_token(&self) -> &str {
        self.0.get("refresh_token").and_then(Value::as_str).unwrap_or("")
    }
    pub fn user(&self) -> Option<&Value> {
        self.0.get("user").filter(|v| v.is_object())
    }
    pub fn user_id(&self) -> Option<&str> {
        self.user()?.get("id")?.as_str()
    }
    pub fn email(&self) -> Option<&str> {
        self.user()?.get("email")?.as_str().filter(|e| !e.is_empty())
    }
    pub fn is_anonymous(&self) -> bool {
        self.user().and_then(|u| u.get("is_anonymous")).and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn expires_at_millis(&self) -> Option<i64> {
        match self.0.get("expiresAt").or_else(|| self.0.get("expires_at"))? {
            Value::String(text) => time::iso_to_millis(text),
            Value::Number(n) => n.as_i64().map(|s| s * 1000),
            _ => None,
        }
    }
    /// The saved form. supabase-kt reads it back without ignoring unknown keys, so only the fields of
    /// `UserSession`, `UserInfo`, `Identity` and `UserMfaFactor` are written.
    pub fn to_json(&self) -> String {
        let mut saved = keep(&self.0, SESSION_FIELDS);
        if let Some(Value::Object(user)) = saved.get_mut("user") {
            *user = keep(user, USER_FIELDS);
            for (name, fields) in [("identities", IDENTITY_FIELDS), ("factors", FACTOR_FIELDS)] {
                if let Some(Value::Array(items)) = user.get_mut(name) {
                    for item in items {
                        if let Value::Object(map) = item {
                            *map = keep(map, fields);
                        }
                    }
                }
            }
        }
        saved.entry("user").or_insert(Value::Null);
        saved.entry("type").or_insert_with(|| Value::String(String::new()));
        if !saved.contains_key("expiresAt") {
            if let Some(at) = self.expires_at_millis() {
                saved.insert("expiresAt".into(), Value::String(time::millis_to_iso(at)));
            }
        }
        Value::Object(saved).to_string()
    }
    pub fn from_json(text: &str) -> Option<Self> {
        match serde_json::from_str(text).ok()? {
            Value::Object(map) if map.get("access_token").and_then(Value::as_str).is_some() => Some(Session(map)),
            _ => None,
        }
    }
    /// Turns a token answer from the auth server into the saved shape.
    fn from_server(mut map: Map<String, Value>) -> Option<Self> {
        map.get("access_token").and_then(Value::as_str)?;
        let expires_in = map.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
        map.remove("expires_at");
        map.insert("expiresAt".into(), Value::String(time::millis_to_iso(time::now_millis() + expires_in * 1000)));
        map.entry("type").or_insert_with(|| Value::String(String::new()));
        Some(Session(map))
    }
}

const SESSION_FIELDS: &[&str] = &[
    "access_token", "refresh_token", "provider_refresh_token", "provider_token", "expires_in", "token_type", "user", "type", "expiresAt",
];
const USER_FIELDS: &[&str] = &[
    "app_metadata", "aud", "confirmation_sent_at", "confirmed_at", "created_at", "email", "email_confirmed_at", "factors", "id",
    "identities", "last_sign_in_at", "phone", "role", "updated_at", "user_metadata", "phone_change_sent_at", "new_phone",
    "email_change_sent_at", "new_email", "invited_at", "recovery_sent_at", "phone_confirmed_at", "action_link", "is_anonymous",
    "is_sso_user", "banned_until", "deleted_at",
];
const IDENTITY_FIELDS: &[&str] =
    &["id", "identity_data", "identity_id", "last_sign_in_at", "updated_at", "created_at", "provider", "user_id"];
const FACTOR_FIELDS: &[&str] = &["id", "created_at", "updated_at", "status", "friendly_name", "factor_type", "last_challenged_at"];

fn keep(map: &Map<String, Value>, fields: &[&str]) -> Map<String, Value> {
    map.iter().filter(|(name, _)| fields.contains(&name.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Where the session JSON is kept between runs.
pub trait SessionStore: Send + Sync {
    fn load(&self) -> Option<String>;
    fn save(&self, session_json: &str);
    fn clear(&self);
}

/// The default: nothing survives the process. Used outside real mode and in tests.
#[derive(Default)]
pub struct MemorySessionStore(parking_lot::Mutex<Option<String>>);

impl SessionStore for MemorySessionStore {
    fn load(&self) -> Option<String> {
        self.0.lock().clone()
    }
    fn save(&self, session_json: &str) {
        *self.0.lock() = Some(session_json.to_string());
    }
    fn clear(&self) {
        *self.0.lock() = None;
    }
}

/// A plain file (real mode on systems without the Windows registry).
pub struct FileSessionStore(pub std::path::PathBuf);

impl SessionStore for FileSessionStore {
    fn load(&self) -> Option<String> {
        std::fs::read_to_string(&self.0).ok().filter(|t| !t.trim().is_empty())
    }
    fn save(&self, session_json: &str) {
        let _ = std::fs::write(&self.0, session_json);
    }
    fn clear(&self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// java.util.prefs name encoding on Windows (`WindowsPreferences.toWindowsName`), used for keys and values.
pub fn java_prefs_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for unit in text.encode_utf16() {
        match unit {
            0x5c => out.push_str("//"),
            0x2f => out.push('\\'),
            u if (0x41..=0x5a).contains(&u) => {
                out.push('/');
                out.push(u as u8 as char);
            }
            u if !(0x20..=0x7f).contains(&u) => out.push_str(&format!("/u{u:04x}")),
            u => out.push(u as u8 as char),
        }
    }
    out
}

/// The reverse of `java_prefs_encode` (`WindowsPreferences.toJavaName` / `toJavaValueString`).
pub fn java_prefs_decode(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut units: Vec<u16> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if c == '\\' {
            units.push('/' as u16);
        } else if c == '/' && i < chars.len() {
            let next = chars[i];
            i += 1;
            if next == '/' {
                units.push('\\' as u16);
            } else if next == 'u' && i + 4 <= chars.len() {
                let hex: String = chars[i..i + 4].iter().collect();
                if let Ok(unit) = u16::from_str_radix(&hex, 16) {
                    units.push(unit);
                    i += 4;
                } else {
                    units.push('u' as u16);
                }
            } else {
                units.push(next.to_ascii_uppercase() as u16);
            }
        } else {
            let mut buffer = [0u16; 2];
            units.extend_from_slice(c.encode_utf16(&mut buffer));
        }
    }
    String::from_utf16_lossy(&units)
}

/// Java writes values (`toWindowsValueString`) in the same single pass as names: a character
/// outside 0x20..0x7f becomes a literal `/uXXXX`.
pub fn java_prefs_encode_value(text: &str) -> String {
    java_prefs_encode(text)
}

/// The reverse (`toJavaValueString`).
pub fn java_prefs_decode_value(raw: &str) -> String {
    java_prefs_decode(raw)
}

/// The Java Preferences store supabase-kt writes on Windows (registry, current user).
/// Real mode only; `Core` never builds it otherwise and tests must not.
#[cfg(windows)]
pub struct RegistrySessionStore {
    /// Preferences node path below the user root, '/'-separated, e.g. "com/russhwolf/settings".
    pub node: String,
    pub key: String,
}

#[cfg(windows)]
impl RegistrySessionStore {
    fn path(&self) -> String {
        let mut path = String::from("Software\\JavaSoft\\Prefs");
        for part in self.node.split('/').filter(|p| !p.is_empty()) {
            path.push('\\');
            path.push_str(&java_prefs_encode(part));
        }
        path
    }
}

#[cfg(windows)]
impl SessionStore for RegistrySessionStore {
    fn load(&self) -> Option<String> {
        let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let node = root.open_subkey(self.path()).ok()?;
        let raw: String = match node.get_value(java_prefs_encode(&self.key)) {
            Ok(raw) => raw,
            Err(_) => {
                // `SettingsSessionManager.checkForOldSession`: move the old "session" value to the new key.
                let old: String = node.get_value(java_prefs_encode("session")).ok()?;
                self.save(&java_prefs_decode_value(&old));
                if let Ok(writable) = root.open_subkey_with_flags(self.path(), winreg::enums::KEY_SET_VALUE) {
                    let _ = writable.delete_value(java_prefs_encode("session"));
                }
                old
            }
        };
        Some(java_prefs_decode_value(&raw)).filter(|t| !t.trim().is_empty())
    }
    fn save(&self, session_json: &str) {
        let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        if let Ok((node, _)) = root.create_subkey(self.path()) {
            let _ = node.set_value(java_prefs_encode(&self.key), &java_prefs_encode_value(session_json));
        }
    }
    fn clear(&self) {
        let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        if let Ok(node) = root.open_subkey_with_flags(self.path(), winreg::enums::KEY_SET_VALUE) {
            let _ = node.delete_value(java_prefs_encode(&self.key));
        }
    }
}

/// Under a minute of life left.
fn expires_soon(session: &Session) -> bool {
    session.expires_at_millis().is_some_and(|at| at - time::now_millis() < 60_000)
}

/// supabase-kt's request timeout, and the Storage plugin's transfer timeout.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(120);
/// supabase-kt refreshes when this much of the token's life is over, and retries this often when offline.
const SESSION_REFRESH_THRESHOLD: f64 = 0.9;
const REFRESH_RETRY_DELAY: Duration = Duration::from_secs(10);

struct Inner {
    fallback: RwLock<Option<String>>,
    rate_limit: BackendRateLimitCoordinator,
    auto_refresh: std::sync::atomic::AtomicBool,
    real: bool,
    endpoint: RwLock<Option<ServerEndpoint>>,
    http: reqwest::Client,
    session: StateFlow<Option<Session>>,
    store: RwLock<Arc<dyn SessionStore>>,
    refresh_lock: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
pub struct SupabaseClient {
    inner: Arc<Inner>,
}

/// How a request is authorised.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AuthMode {
    /// The signed-in user's token when there is one, otherwise the publishable key (supabase-kt's default).
    UserOrKey,
    /// Only the publishable key (sign-in, sign-up, refresh).
    KeyOnly,
}

impl SupabaseClient {
    /// `endpoint` None = not configured. Errors with `Refused` for the official server outside real mode.
    pub fn new(real: bool, endpoint: Option<ServerEndpoint>, store: Box<dyn SessionStore>) -> SupabaseResult<Self> {
        if let Some(endpoint) = &endpoint {
            if !real && config::is_official_server(&endpoint.url) {
                return Err(SupabaseError::Refused);
            }
        }
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .user_agent(config::backend_user_agent())
            .use_rustls_tls()
            .build()
            .map_err(|_| SupabaseError::Network("client".into()))?;
        let session = store.load().and_then(|text| Session::from_json(&text));
        if let Some(session) = &session {
            super::log::add_secret(session.access_token());
            super::log::add_secret(session.refresh_token());
        }
        let fallback = fallback_for(endpoint.as_ref());
        let client = Self {
            inner: Arc::new(Inner {
                fallback: RwLock::new(fallback),
                rate_limit: BackendRateLimitCoordinator::default(),
                auto_refresh: Default::default(),
                real,
                endpoint: RwLock::new(endpoint),
                http,
                session: StateFlow::new(session),
                store: RwLock::new(Arc::from(store)),
                refresh_lock: tokio::sync::Mutex::new(()),
            }),
        };
        client.start_auto_refresh();
        Ok(client)
    }

    /// supabase-kt `alwaysAutoRefresh`: renew the session before it runs out, and sign out when the server
    /// no longer accepts it. Started once; needs a tokio runtime.
    pub fn start_auto_refresh(&self) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        if self.inner.auto_refresh.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        let mut sessions = self.inner.session.subscribe();
        runtime.spawn(async move {
            loop {
                let session = sessions.borrow_and_update().clone();
                let due = session.as_ref().and_then(|s| {
                    let lifetime = s.0.get("expires_in").and_then(Value::as_i64).filter(|v| *v != 0)?;
                    if s.refresh_token().is_empty() {
                        return None;
                    }
                    Some(s.expires_at_millis()? - (lifetime as f64 * 1000.0 * (1.0 - SESSION_REFRESH_THRESHOLD)) as i64)
                });
                let (Some(session), Some(due)) = (session, due) else {
                    if sessions.changed().await.is_err() {
                        return;
                    }
                    continue;
                };
                let wait = Duration::from_millis((due - time::now_millis()).max(0) as u64);
                tokio::select! {
                    changed = sessions.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        continue;
                    }
                    _ = tokio::time::sleep(wait) => {}
                }
                let Some(inner) = weak.upgrade() else { return };
                let client = SupabaseClient { inner };
                let result = {
                    let _guard = client.inner.refresh_lock.lock().await;
                    if client.current_session().map(|s| s.access_token().to_string()).as_deref() != Some(session.access_token()) {
                        continue;
                    }
                    client.refresh_with(session.refresh_token()).await
                };
                match result {
                    Ok(_) => {}
                    Err(error) if error.status().is_some_and(|s| (400..500).contains(&s) && s != 429) => client.clear_session(),
                    Err(_) => {
                        drop(client);
                        tokio::select! {
                            changed = sessions.changed() => {
                                if changed.is_err() {
                                    return;
                                }
                            }
                            _ = tokio::time::sleep(REFRESH_RETRY_DELAY) => {}
                        }
                    }
                }
            }
        });
    }

    /// The fallback address of the active server (only the official one has it).
    pub fn fallback_url(&self) -> Option<String> {
        self.inner.fallback.read().clone()
    }

    pub fn set_fallback_url(&self, url: Option<&str>) {
        *self.inner.fallback.write() = url.map(str::to_string);
    }

    /// Kotlin `SupabaseProvider.reset()` after the server changed: forget the cooldown, point at `endpoint`
    /// and load the session saved for it.
    pub fn reset(&self, endpoint: Option<ServerEndpoint>, store: Option<Box<dyn SessionStore>>) -> SupabaseResult<()> {
        self.set_endpoint(endpoint)?;
        self.inner.rate_limit.clear();
        if let Some(store) = store {
            *self.inner.store.write() = Arc::from(store);
        }
        let session = self.session_store().load().and_then(|text| Session::from_json(&text));
        self.inner.session.force_set(session);
        Ok(())
    }

    fn session_store(&self) -> Arc<dyn SessionStore> {
        self.inner.store.read().clone()
    }

    /// Kotlin `ServerConfigurationRepository.active` changing: point at another server. Same gate as `new`.
    pub fn set_endpoint(&self, endpoint: Option<ServerEndpoint>) -> SupabaseResult<()> {
        if let Some(endpoint) = &endpoint {
            if !self.inner.real && config::is_official_server(&endpoint.url) {
                return Err(SupabaseError::Refused);
            }
        }
        *self.inner.fallback.write() = fallback_for(endpoint.as_ref());
        *self.inner.endpoint.write() = endpoint;
        Ok(())
    }

    pub fn endpoint(&self) -> SupabaseResult<ServerEndpoint> {
        let endpoint = self.inner.endpoint.read().clone().filter(|e| !e.url.is_empty()).ok_or(SupabaseError::NotConfigured)?;
        if !self.inner.real && config::is_official_server(&endpoint.url) {
            return Err(SupabaseError::Refused);
        }
        Ok(endpoint)
    }

    // ---- session -------------------------------------------------------------------------

    /// Kotlin `auth.sessionStatus` / `currentSessionOrNull()`: None = signed out.
    pub fn session(&self) -> &StateFlow<Option<Session>> {
        &self.inner.session
    }

    pub fn current_session(&self) -> Option<Session> {
        self.inner.session.value()
    }

    pub fn current_user_id(&self) -> Option<String> {
        self.current_session().and_then(|s| s.user_id().map(str::to_string))
    }

    fn store_session(&self, session: Option<Session>) {
        match &session {
            Some(session) => {
                super::log::add_secret(session.access_token());
                super::log::add_secret(session.refresh_token());
                self.session_store().save(&session.to_json());
            }
            // Never delete another account's sign-in, saved by the Kotlin app since this one was loaded.
            None => {
                let current = self.current_user_id();
                let other = self.saved_session().is_some_and(|saved| current.is_some() && saved.user_id() != current.as_deref());
                if !other {
                    self.session_store().clear();
                }
            }
        }
        self.inner.session.force_set(session);
    }

    fn saved_session(&self) -> Option<Session> {
        self.session_store().load().and_then(|text| Session::from_json(&text))
    }

    /// Test hook: what the Kotlin app does when it signs in, writing the store without this one loading it.
    #[cfg(test)]
    pub(crate) fn save_session_elsewhere(&self, session: &Session) {
        self.session_store().save(&session.to_json());
    }

    #[cfg(test)]
    pub(crate) fn saved_user_id(&self) -> Option<String> {
        self.saved_session()?.user_id().map(str::to_string)
    }

    /// The other account whose sign-in is saved now, when the Kotlin app has replaced this one's.
    pub fn other_saved_account(&self) -> Option<String> {
        let current = self.current_user_id()?;
        let saved = self.saved_session()?.user_id()?.to_string();
        (saved != current).then_some(saved)
    }

    /// Takes over the saved sign-in when the Kotlin app (which shares it) has renewed it since this one
    /// was loaded. A refresh token works once, so using the old one again would sign both apps out.
    fn adopt_renewed(&self, used: &str) -> Option<Session> {
        let saved = self.saved_session()?;
        let current = self.current_session()?;
        let renewed = saved.user_id() == current.user_id()
            && !saved.refresh_token().is_empty()
            && saved.refresh_token() != used
            && saved.expires_at_millis()? > current.expires_at_millis().unwrap_or(0);
        if !renewed {
            return None;
        }
        super::log::add_secret(saved.access_token());
        super::log::add_secret(saved.refresh_token());
        self.inner.session.force_set(Some(saved.clone()));
        Some(saved)
    }

    /// Kotlin `auth.importSession(session)`.
    pub fn import_session(&self, session: Session) {
        self.store_session(Some(session));
    }

    /// Forget the session locally without telling the server.
    pub fn clear_session(&self) {
        self.store_session(None);
    }

    /// A valid access token, refreshed first when it expires within 60 s. None when signed out.
    pub async fn access_token(&self) -> SupabaseResult<Option<String>> {
        let Some(session) = self.current_session() else { return Ok(None) };
        if !expires_soon(&session) {
            return Ok(Some(session.access_token().to_string()));
        }
        let _guard = self.inner.refresh_lock.lock().await;
        // Someone else may have refreshed while we waited.
        if let Some(current) = self.current_session() {
            if current.access_token() != session.access_token() {
                return Ok(Some(current.access_token().to_string()));
            }
        }
        match Box::pin(self.refresh_with(session.refresh_token())).await {
            Ok(session) => Ok(Some(session.access_token().to_string())),
            // Offline: keep using the old token, as supabase-kt keeps the session.
            Err(SupabaseError::Network(_)) => Ok(Some(session.access_token().to_string())),
            Err(error) => Err(error),
        }
    }

    async fn token_request(&self, path_and_query: &str, body: Value) -> SupabaseResult<Session> {
        let session = self.token_answer(path_and_query, body).await?;
        self.store_session(Some(session.clone()));
        Ok(session)
    }

    /// The session a token call answers with, not yet saved.
    async fn token_answer(&self, path_and_query: &str, body: Value) -> SupabaseResult<Session> {
        let answer = self.request(reqwest::Method::POST, &format!("/auth/v1/{path_and_query}"), &[], Some(body), &[], AuthMode::KeyOnly).await?;
        let Value::Object(map) = answer else { return Err(SupabaseError::Decode("auth answer".into())) };
        Session::from_server(map).ok_or_else(|| SupabaseError::Decode("auth answer has no session".into()))
    }

    /// Kotlin `auth.signInWith(Email) { email; password }`.
    pub async fn sign_in_with_password(&self, email: &str, password: &str) -> SupabaseResult<Session> {
        self.token_request("token?grant_type=password", json!({ "email": email, "password": password })).await
    }

    /// Kotlin `auth.signUpWith(Email)`. Ok(None) when the server wants the e-mail confirmed first (no session yet).
    pub async fn sign_up(&self, email: &str, password: &str, data: Option<Value>) -> SupabaseResult<Option<Session>> {
        let mut body = json!({ "email": email, "password": password });
        if let Some(data) = data {
            body["data"] = data;
        }
        let answer = self.request(reqwest::Method::POST, "/auth/v1/signup", &[], Some(body), &[], AuthMode::KeyOnly).await?;
        let Value::Object(map) = answer else { return Ok(None) };
        let session = Session::from_server(map);
        if let Some(session) = &session {
            self.store_session(Some(session.clone()));
        }
        Ok(session)
    }

    /// Kotlin `auth.signInAnonymously()`.
    pub async fn sign_in_anonymously(&self) -> SupabaseResult<Session> {
        self.token_request("signup", json!({ "data": {} })).await
    }

    /// Kotlin `auth.refreshCurrentSession()`.
    pub async fn refresh_session(&self) -> SupabaseResult<Session> {
        let session = self.current_session().ok_or(SupabaseError::NoSession)?;
        self.refresh_with(session.refresh_token()).await
    }

    async fn refresh_with(&self, refresh_token: &str) -> SupabaseResult<Session> {
        let mut token = refresh_token.to_string();
        if let Some(renewed) = self.adopt_renewed(&token) {
            if !expires_soon(&renewed) {
                return Ok(renewed);
            }
            token = renewed.refresh_token().to_string();
        }
        let answer = self.token_answer("token?grant_type=refresh_token", json!({ "refresh_token": token })).await;
        // Signed out, switched or renewed while the server was answering: the answer is out of date.
        match self.current_session() {
            Some(current) if current.refresh_token() == token => {}
            current => return current.ok_or(SupabaseError::NoSession),
        }
        match answer {
            Ok(session) => {
                self.store_session(Some(session.clone()));
                Ok(session)
            }
            Err(error) => match self.adopt_renewed(&token) {
                Some(renewed) => Ok(renewed),
                None => Err(error),
            },
        }
    }

    /// Kotlin `auth.signOut()`: tells the server (best effort) and always forgets the session locally.
    pub async fn sign_out(&self) {
        if self.current_session().is_some() {
            let _ = self.request(reqwest::Method::POST, "/auth/v1/logout", &[("scope".to_string(), "local".to_string())], None, &[], AuthMode::UserOrKey).await;
        }
        self.store_session(None);
    }

    /// Kotlin `auth.retrieveUserForCurrentSession()`: GET /auth/v1/user.
    pub async fn retrieve_user(&self) -> SupabaseResult<Value> {
        self.request(reqwest::Method::GET, "/auth/v1/user", &[], None, &[], AuthMode::UserOrKey).await
    }

    /// GET /auth/v1/user for a token that is not the stored session yet.
    pub async fn retrieve_user_with(&self, access_token: &str) -> SupabaseResult<Value> {
        let endpoint = self.endpoint()?;
        let request = self
            .inner
            .http
            .get(format!("{}/auth/v1/user", endpoint.url))
            .header("X-Client-Info", "supabase-kt/3.4.1")
            .header("apikey", &endpoint.key)
            .bearer_auth(access_token);
        self.finish(request).await.and_then(decode)
    }

    /// Any other auth endpoint (`PUT user`, `recover`, `otp`, ...): path below /auth/v1/.
    pub async fn auth_request(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> SupabaseResult<Value> {
        self.request(method, &format!("/auth/v1/{}", path.trim_start_matches('/')), &[], body, &[], AuthMode::UserOrKey).await
    }

    // ---- PostgREST, RPC, functions, storage ------------------------------------------------

    /// Kotlin `client.postgrest.from("table")` / `client.from("table")`.
    pub fn from(&self, table: &str) -> PostgrestQuery {
        PostgrestQuery {
            client: self.clone(),
            table: table.to_string(),
            method: reqwest::Method::GET,
            query: Vec::new(),
            body: None,
            prefer: Vec::new(),
            headers: Vec::new(),
        }
    }

    /// Kotlin `client.postgrest.rpc("name", params)`: POST /rest/v1/rpc/name. Returns the decoded JSON (Null when empty).
    pub async fn rpc(&self, function: &str, params: Value) -> SupabaseResult<Value> {
        let body = if params.is_null() { json!({}) } else { params };
        self.request(reqwest::Method::POST, &format!("/rest/v1/rpc/{function}"), &[], Some(body), &[], AuthMode::UserOrKey).await
    }

    /// Kotlin `client.functions.invoke("name", body)`: POST /functions/v1/name. Returns the decoded JSON.
    pub async fn invoke_function(&self, function: &str, body: Value) -> SupabaseResult<Value> {
        self.request(reqwest::Method::POST, &format!("/functions/v1/{function}"), &[], Some(body), &[], AuthMode::UserOrKey).await
    }

    /// Kotlin `storage.from(bucket).upload(path, bytes) { upsert = .. }`.
    pub async fn storage_upload(&self, bucket: &str, path: &str, bytes: Vec<u8>, content_type: &str, upsert: bool) -> SupabaseResult<Value> {
        let endpoint = self.endpoint()?;
        let url = format!("{}/storage/v1/object/{bucket}/{}", endpoint.url, path.trim_start_matches('/'));
        let request = self
            .inner
            .http
            .post(url)
            .header("Content-Type", content_type)
            .header("x-upsert", if upsert { "true" } else { "false" })
            .timeout(TRANSFER_TIMEOUT)
            .body(bytes);
        self.finish(self.authorise(request, &endpoint, AuthMode::UserOrKey).await?).await.and_then(decode)
    }

    /// Kotlin `storage.from(bucket).downloadAuthenticated(path)`.
    pub async fn storage_download(&self, bucket: &str, path: &str) -> SupabaseResult<bytes::Bytes> {
        let endpoint = self.endpoint()?;
        let url = format!("{}/storage/v1/object/{bucket}/{}", endpoint.url, path.trim_start_matches('/'));
        let request = self.inner.http.get(url).timeout(TRANSFER_TIMEOUT);
        self.finish(self.authorise(request, &endpoint, AuthMode::UserOrKey).await?).await
    }

    /// Kotlin `storage.from(bucket).delete(paths)`.
    pub async fn storage_delete(&self, bucket: &str, paths: &[String]) -> SupabaseResult<Value> {
        self.request(reqwest::Method::DELETE, &format!("/storage/v1/object/{bucket}"), &[], Some(json!({ "prefixes": paths })), &[], AuthMode::UserOrKey).await
    }

    /// Kotlin `storage.from(bucket).publicUrl(path)`.
    pub fn storage_public_url(&self, bucket: &str, path: &str) -> SupabaseResult<String> {
        Ok(format!("{}/storage/v1/object/public/{bucket}/{}", self.endpoint()?.url, path.trim_start_matches('/')))
    }

    /// Any request to the server: `path` starts with '/', e.g. "/rest/v1/table". JSON in, JSON out (Null when empty).
    pub async fn raw_request(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(String, String)],
        body: Option<Value>,
        headers: &[(String, String)],
    ) -> SupabaseResult<Value> {
        self.request(method, path, query, body, headers, AuthMode::UserOrKey).await
    }

    async fn authorise(&self, request: reqwest::RequestBuilder, endpoint: &ServerEndpoint, mode: AuthMode) -> SupabaseResult<reqwest::RequestBuilder> {
        let bearer = match mode {
            AuthMode::KeyOnly => None,
            AuthMode::UserOrKey => self.access_token().await?,
        };
        Ok(request.header("X-Client-Info", "supabase-kt/3.4.1").header("apikey", &endpoint.key).bearer_auth(bearer.as_deref().unwrap_or(&endpoint.key)))
    }

    async fn finish(&self, request: reqwest::RequestBuilder) -> SupabaseResult<bytes::Bytes> {
        let response = self.send_with_policy(request).await?;
        let status = response.status().as_u16();
        let bytes = response.bytes().await.map_err(network)?;
        if (200..300).contains(&status) {
            return Ok(bytes);
        }
        let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let pick = |names: &[&str]| names.iter().find_map(|n| body.get(*n).and_then(Value::as_str)).map(str::to_string);
        Err(SupabaseError::Http {
            status,
            code: pick(&["error_code", "code", "error"]),
            message: pick(&["msg", "message", "error_description", "error"]).unwrap_or_else(|| format!("HTTP {status}")),
            body,
        })
    }

    /// `BackendRateLimitPlugin` + `HttpRequestRetry`: one retry, only for reads.
    async fn send_with_policy(&self, builder: reqwest::RequestBuilder) -> SupabaseResult<reqwest::Response> {
        let mut request = builder.build().map_err(network)?;
        if request.timeout().is_none() {
            *request.timeout_mut() = Some(REQUEST_TIMEOUT);
        }
        let safe = rate_limit::is_safe_backend_retry_request(request.method().as_str(), request.url().path());
        let primary = self.endpoint()?.url;
        let fallback = self.fallback_url().unwrap_or_default();
        let fallback_url = supabase_endpoint::fallback_url_for(&primary, &fallback, request.url().as_str())
            .and_then(|url| reqwest::Url::parse(&url).ok());
        self.inner.rate_limit.await_permission().await;
        let mut retried = false;
        loop {
            let spare = if retried { None } else { request.try_clone() };
            match self.inner.http.execute(request).await {
                Ok(response) => {
                    let status = response.status().as_u16();
                    let retry_after = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
                    let cooldown = rate_limit::should_apply_backend_cooldown(status, retry_after.as_deref());
                    if cooldown {
                        self.inner.rate_limit.record(retry_after.as_deref());
                    }
                    let retryable = rate_limit::is_retryable_backend_response(status);
                    let use_fallback = fallback_url.is_some() && supabase_endpoint::is_origin_failure_status(status);
                    let Some(mut next) = spare.filter(|_| safe && (retryable || use_fallback)) else { return Ok(response) };
                    let delay = if retryable {
                        rate_limit::backend_retry_delay_millis(1, retry_after.as_deref(), time::now_millis(), rate_limit::random_jitter_ms())
                    } else {
                        100
                    };
                    if let Some(url) = fallback_url.as_ref().filter(|_| use_fallback && !cooldown) {
                        *next.url_mut() = url.clone();
                    }
                    tokio::time::sleep(Duration::from_millis(delay as u64)).await;
                    request = next;
                }
                Err(error) => {
                    let eligible = safe && fallback_url.is_some() && supabase_endpoint::is_origin_failure(&error);
                    let Some(mut next) = spare.filter(|_| eligible) else { return Err(network(error)) };
                    if let Some(url) = &fallback_url {
                        *next.url_mut() = url.clone();
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    request = next;
                }
            }
            retried = true;
        }
    }

    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(String, String)],
        body: Option<Value>,
        headers: &[(String, String)],
        mode: AuthMode,
    ) -> SupabaseResult<Value> {
        let endpoint = self.endpoint()?;
        let mut request = self.inner.http.request(method, format!("{}{path}", endpoint.url));
        if !query.is_empty() {
            request = request.query(query);
        }
        for (name, value) in headers {
            request = request.header(name, value);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        self.finish(self.authorise(request, &endpoint, mode).await?).await.and_then(decode)
    }
}

fn fallback_for(endpoint: Option<&ServerEndpoint>) -> Option<String> {
    let official = super::network::server_configuration::official_configuration();
    endpoint.filter(|e| !official.backend_url.is_empty() && e.url.eq_ignore_ascii_case(&official.backend_url))?;
    official.fallback_backend_url
}

fn network(error: reqwest::Error) -> SupabaseError {
    SupabaseError::Network(if error.is_timeout() { "timeout" } else if error.is_connect() { "connect" } else { "request" }.to_string())
}

fn decode(bytes: bytes::Bytes) -> SupabaseResult<Value> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes).map_err(|e| SupabaseError::Decode(e.to_string()))
}

/// A PostgREST call under construction. Filters take PostgREST text values (`eq("id", "5")`).
#[must_use]
pub struct PostgrestQuery {
    client: SupabaseClient,
    table: String,
    method: reqwest::Method,
    query: Vec<(String, String)>,
    body: Option<Value>,
    prefer: Vec<String>,
    headers: Vec<(String, String)>,
}

impl PostgrestQuery {
    /// Kotlin `.select(Columns.raw("a,b"))`; "*" for all.
    pub fn select(mut self, columns: &str) -> Self {
        self.query.push(("select".into(), columns.to_string()));
        if self.method != reqwest::Method::GET {
            self.prefer.push("return=representation".into());
        }
        self
    }
    /// Kotlin `.insert(value)`; `rows` is an object or an array of objects. Chain `.select("*")` to get rows back.
    pub fn insert(mut self, rows: Value) -> Self {
        self.method = reqwest::Method::POST;
        self.body = Some(rows);
        self
    }
    /// Kotlin `.upsert(value) { onConflict = "a,b" }`.
    pub fn upsert(mut self, rows: Value, on_conflict: Option<&str>) -> Self {
        self.method = reqwest::Method::POST;
        self.body = Some(rows);
        self.prefer.push("resolution=merge-duplicates".into());
        if let Some(columns) = on_conflict {
            self.query.push(("on_conflict".into(), columns.to_string()));
        }
        self
    }
    /// Kotlin `.update(value) { filter { } }`.
    pub fn update(mut self, changes: Value) -> Self {
        self.method = reqwest::Method::PATCH;
        self.body = Some(changes);
        self
    }
    /// Kotlin `.delete { filter { } }`.
    pub fn delete(mut self) -> Self {
        self.method = reqwest::Method::DELETE;
        self
    }
    /// Any PostgREST filter: `filter("age", "gte", "18")` sends `age=gte.18`.
    pub fn filter(mut self, column: &str, operator: &str, value: &str) -> Self {
        self.query.push((column.to_string(), format!("{operator}.{value}")));
        self
    }
    pub fn eq(self, column: &str, value: impl ToString) -> Self {
        let value = value.to_string();
        self.filter(column, "eq", &value)
    }
    pub fn neq(self, column: &str, value: impl ToString) -> Self {
        let value = value.to_string();
        self.filter(column, "neq", &value)
    }
    pub fn gt(self, column: &str, value: impl ToString) -> Self {
        let value = value.to_string();
        self.filter(column, "gt", &value)
    }
    pub fn gte(self, column: &str, value: impl ToString) -> Self {
        let value = value.to_string();
        self.filter(column, "gte", &value)
    }
    pub fn lt(self, column: &str, value: impl ToString) -> Self {
        let value = value.to_string();
        self.filter(column, "lt", &value)
    }
    pub fn lte(self, column: &str, value: impl ToString) -> Self {
        let value = value.to_string();
        self.filter(column, "lte", &value)
    }
    /// Kotlin `isIn(column, values)`.
    pub fn is_in(self, column: &str, values: &[String]) -> Self {
        let list = values.iter().map(|v| format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))).collect::<Vec<_>>().join(",");
        self.filter(column, "in", &format!("({list})"))
    }
    /// `is("col", "null")`, `is("col", "true")`.
    pub fn is(self, column: &str, value: &str) -> Self {
        self.filter(column, "is", value)
    }
    /// Kotlin `order(column, Order.ASCENDING/DESCENDING)`.
    pub fn order(mut self, column: &str, ascending: bool) -> Self {
        let term = format!("{column}.{}", if ascending { "asc" } else { "desc" });
        match self.query.iter_mut().find(|(name, _)| name == "order") {
            Some((_, value)) => {
                value.push(',');
                value.push_str(&term);
            }
            None => self.query.push(("order".into(), term)),
        }
        self
    }
    pub fn limit(mut self, count: u64) -> Self {
        self.query.push(("limit".into(), count.to_string()));
        self
    }
    pub fn offset(mut self, count: u64) -> Self {
        self.query.push(("offset".into(), count.to_string()));
        self
    }
    /// Any other query parameter.
    pub fn param(mut self, name: &str, value: &str) -> Self {
        self.query.push((name.to_string(), value.to_string()));
        self
    }
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
    /// Runs the call. Returns the decoded JSON: an array of rows for selects, Null when the server sends nothing.
    pub async fn execute(mut self) -> SupabaseResult<Value> {
        if !self.prefer.is_empty() {
            self.headers.push(("Prefer".into(), self.prefer.join(",")));
        }
        self.client
            .request(self.method, &format!("/rest/v1/{}", self.table), &self.query, self.body, &self.headers, AuthMode::UserOrKey)
            .await
    }
    /// Runs the call and decodes the rows (Kotlin `.decodeList<T>()`).
    pub async fn decode_list<T: serde::de::DeserializeOwned>(self) -> SupabaseResult<Vec<T>> {
        match self.execute().await? {
            Value::Null => Ok(Vec::new()),
            value => serde_json::from_value(value).map_err(|e| SupabaseError::Decode(e.to_string())),
        }
    }
    /// Kotlin `.decodeSingleOrNull<T>()`: the first row, if any.
    pub async fn decode_single_or_none<T: serde::de::DeserializeOwned>(self) -> SupabaseResult<Option<T>> {
        Ok(self.decode_list::<T>().await?.into_iter().next())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_prefs_encoding_round_trips() {
        let text = "{\"access_token\":\"aB/c\\d\",\"n\":\"\u{e9}\"}";
        let encoded = java_prefs_encode(text);
        assert!(encoded.contains("a/B\\c//d"));
        assert!(encoded.contains("/u00e9"));
        assert_eq!(java_prefs_decode(&encoded), text);
        let value = java_prefs_encode_value(text);
        assert!(value.contains("/u00e9") && !value.contains("\\u00e9") && value.is_ascii());
        assert_eq!(java_prefs_decode_value(&value), text);
    }

    #[test]
    fn official_server_is_refused_outside_real_mode() {
        if config::SUPABASE_URL.is_empty() {
            return;
        }
        let endpoint = ServerEndpoint::new(config::SUPABASE_URL, "k");
        assert!(matches!(SupabaseClient::new(false, Some(endpoint), Box::<MemorySessionStore>::default()), Err(SupabaseError::Refused)));
    }

    #[test]
    fn saved_session_holds_only_what_kotlin_reads() {
        let session = Session::from_server(
            json!({ "access_token": "a", "refresh_token": "r", "expires_in": 3600, "expires_at": 1, "token_type": "bearer",
                    "weak_password": {}, "user": { "id": "u", "aud": "x", "extra": 1, "identities": [{ "id": "i", "email": "e" }] } })
            .as_object()
            .unwrap()
            .clone(),
        )
        .unwrap();
        let saved: Value = serde_json::from_str(&session.to_json()).unwrap();
        assert!(saved.get("expiresAt").is_some_and(Value::is_string));
        assert!(saved.get("expires_at").is_none() && saved.get("weak_password").is_none());
        assert_eq!(saved["user"], json!({ "id": "u", "aud": "x", "identities": [{ "id": "i" }] }));
        assert_eq!(saved["type"], "");
    }

    /// One saved sign-in read by two apps.
    struct SharedSessionStore(Arc<MemorySessionStore>);
    impl SessionStore for SharedSessionStore {
        fn load(&self) -> Option<String> {
            self.0.load()
        }
        fn save(&self, session_json: &str) {
            self.0.save(session_json)
        }
        fn clear(&self) {
            self.0.clear()
        }
    }

    fn saved_session(user: &str, token: &str, expires_at_seconds: i64) -> String {
        json!({ "access_token": format!("access-{token}"), "refresh_token": format!("refresh-{token}"),
            "expires_in": 3600, "expires_at": expires_at_seconds, "token_type": "bearer", "user": { "id": user } })
        .to_string()
    }

    fn shared_client(server_url: &str) -> (SupabaseClient, Arc<MemorySessionStore>) {
        let shared = Arc::new(MemorySessionStore::default());
        // Not yet due for renewal, so the automatic refresh stays out of the way.
        shared.save(&saved_session("u", "old", time::now_millis() / 1000 + 600));
        let client = SupabaseClient::new(false, Some(ServerEndpoint::new(server_url, "k")), Box::new(SharedSessionStore(shared.clone()))).unwrap();
        (client, shared)
    }

    #[tokio::test]
    async fn a_sign_in_renewed_by_the_other_app_is_used_instead_of_the_old_refresh_token() {
        let server = crate::testing::FakeServer::start(|_| (400, json!({ "error": "invalid_grant" }))).await;
        let (client, shared) = shared_client(&server.url);
        let renewed = saved_session("u", "new", time::now_millis() / 1000 + 3600);
        shared.save(&renewed);
        assert_eq!(client.refresh_session().await.unwrap().refresh_token(), "refresh-new");
        assert_eq!(client.access_token().await.unwrap().as_deref(), Some("access-new"));
        assert!(server.requests().is_empty());
        assert_eq!(shared.load(), Some(renewed));
    }

    #[tokio::test]
    async fn a_refresh_answered_after_signing_out_does_not_sign_in_again() {
        let slot: Arc<std::sync::OnceLock<SupabaseClient>> = Arc::default();
        let signing_out = slot.clone();
        let server = crate::testing::FakeServer::start(move |_| {
            signing_out.get().expect("client").clear_session();
            (200, crate::testing::fake_session_json("u", "u@example.test"))
        })
        .await;
        let (client, shared) = shared_client(&server.url);
        let _ = slot.set(client.clone());
        assert!(client.refresh_session().await.is_err());
        assert!(client.current_session().is_none());
        assert!(shared.load().is_none());
    }

    #[tokio::test]
    async fn forgetting_a_sign_in_never_deletes_another_accounts() {
        let server = crate::testing::FakeServer::start(|_| (200, json!({}))).await;
        let (client, shared) = shared_client(&server.url);
        let other = saved_session("someone-else", "other", time::now_millis() / 1000 + 3600);
        shared.save(&other);
        client.clear_session();
        assert!(client.current_session().is_none());
        assert_eq!(shared.load(), Some(other));
    }

    #[tokio::test]
    async fn a_read_moves_to_the_fallback_address_and_a_write_does_not() {
        let primary = crate::testing::FakeServer::start(|_| (502, json!({}))).await;
        let fallback = crate::testing::FakeServer::start(|_| (200, json!([1]))).await;
        let client = SupabaseClient::new(false, Some(ServerEndpoint::new(&primary.url, "k")), Box::<MemorySessionStore>::default()).unwrap();
        client.set_fallback_url(Some(&fallback.url));
        assert_eq!(client.from("t").select("*").execute().await.unwrap(), json!([1]));
        assert_eq!(client.rpc("sync_push_x", json!({})).await.unwrap_err().status(), Some(502));
        assert_eq!(primary.requests().len(), 2);
        assert_eq!(fallback.requests().len(), 1);
    }
}
