//! Shared foundation: storage, config, HTTP, the Nuvio server client, state, time, logging.
//! Areas receive an `Arc<Core>` in `Service::new` and never build these themselves.

pub mod build;
pub mod config;
pub mod diagnostics;
pub mod format;
pub mod http;
pub mod log;
pub mod mac_prefs;
pub mod network;
pub mod state;
pub mod storage;
pub mod supabase;
pub mod test_account;
pub mod time;

use std::any::Any;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, Weak};

use crate::bridge::Bridge;
use config::ServerEndpoint;
pub use http::{HttpClient, HttpError};
pub use state::StateFlow;
pub use storage::{Storage, Store};
pub use supabase::{Session, SupabaseClient, SupabaseError};

/// How the engine is started. `Default` is the safe, throwaway setup.
#[derive(Default, Clone)]
pub struct CoreOptions {
    /// Real mode: the user's data folder, saved sign-in and the official server. Only from NUVIO_ENGINE_REAL=1.
    pub real: bool,
    /// A throwaway account on the official server, only from NUVIO_ENGINE_TEST_ACCOUNT=1. See `test_account`.
    pub test_account: bool,
    pub data_dir: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    /// Server address and key overrides (tests point these at a local fake server).
    pub supabase_url: Option<String>,
    pub supabase_key: Option<String>,
}

pub struct Core {
    /// True only with NUVIO_ENGINE_REAL=1.
    pub real: bool,
    test_account: bool,
    pub storage: Storage,
    pub http: HttpClient,
    pub supabase: SupabaseClient,
    /// Kotlin `ServerConfigurationRepository`.
    pub server_configuration: network::server_configuration::ServerConfigurationRepository,
    /// Kotlin `NetworkStatusRepository`.
    pub network_status: network::status::NetworkStatusRepository,
    /// Kotlin `DesktopDnsSettings`.
    pub dns_settings: network::dns::DesktopDnsSettings,
    /// Where areas register methods and publish topic events.
    pub bridge: Bridge,
    /// Kotlin `NuvioToastController`: pop-up messages raised anywhere. As on the Kotlin desktop, only a
    /// running player shows them; the screens have no topic for them.
    pub toasts: tokio::sync::broadcast::Sender<String>,
    /// Type-erased on purpose: a `Weak<App>` here makes the compiler re-prove the whole app `Send + Sync`
    /// in every async method that touches a `Core` (about 25 s each, 54 of them).
    app: OnceLock<Weak<dyn Any + Send + Sync>>,
}

impl Core {
    /// Kotlin `ProfileScopedKey.of(baseKey)`: the key for the active profile. Not inside `Service::new`.
    /// With an explicit profile use `storage::profile_key`.
    pub fn profile_scoped_key(&self, base_key: &str) -> String {
        storage::profile_key(base_key, self.app().account.profile_repository.active_profile_id())
    }

    /// The App this core belongs to, for calling another area: `self.core.app().account...`.
    /// Never call it inside `Service::new` (the App does not exist yet). Panics for a bare `Core::for_tests`
    /// with no App: tests that cross areas use `testing::test_app`.
    pub fn app(&self) -> Arc<crate::app::App> {
        self.app.get().and_then(Weak::upgrade).and_then(|app| app.downcast().ok()).expect("core.app() used before App::new finished")
    }

    #[doc(hidden)]
    pub fn attach_app(&self, app: Weak<crate::app::App>) {
        let _ = self.app.set(app);
    }

    /// Reads NUVIO_ENGINE_REAL, NUVIO_ENGINE_TEST_ACCOUNT, NUVIO_ENGINE_DATA_DIR, NUVIO_ENGINE_CACHE_DIR,
    /// NUVIO_ENGINE_SUPABASE_URL and NUVIO_ENGINE_SUPABASE_ANON_KEY. This is what the binary uses.
    pub fn from_env() -> anyhow::Result<Arc<Self>> {
        let var = |name: &str| std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        Self::new(CoreOptions {
            real: var(config::ENV_REAL).as_deref() == Some("1"),
            test_account: var(config::ENV_TEST_ACCOUNT).as_deref() == Some("1"),
            data_dir: var(config::ENV_DATA_DIR).map(PathBuf::from),
            cache_dir: var(config::ENV_CACHE_DIR).map(PathBuf::from),
            supabase_url: var(config::ENV_SUPABASE_URL),
            supabase_key: var(config::ENV_SUPABASE_KEY),
        })
    }

    /// For tests: throwaway storage, in-memory session, no server unless `supabase_url` is given
    /// (the address of a local fake server from `crate::testing`).
    pub fn for_tests(supabase_url: Option<&str>) -> Arc<Self> {
        Self::new(CoreOptions {
            supabase_url: supabase_url.map(str::to_string),
            supabase_key: Some("test-key".into()),
            ..CoreOptions::default()
        })
        .expect("test core")
    }

    pub fn new(options: CoreOptions) -> anyhow::Result<Arc<Self>> {
        let real = options.real;
        let test_account = options.test_account;
        if test_account {
            test_account::check(&options)?;
        }
        // A server override gets an in-memory sign-in, which must never be paired with the real data folder.
        if real && options.supabase_url.is_some() {
            anyhow::bail!("{}=1 cannot be combined with {}", config::ENV_REAL, config::ENV_SUPABASE_URL);
        }
        // Outside real mode the user's own folders are off limits even when asked for by path.
        if !real {
            for dir in [&options.data_dir, &options.cache_dir].into_iter().flatten() {
                test_account::refuse_owner_folder(dir)?;
            }
        }
        let storage = match (&options.data_dir, real) {
            (Some(dir), _) => Storage::at(dir.clone(), options.cache_dir.clone().or_else(|| real.then(storage::real_cache_dir)))?,
            (None, true) => Storage::at(storage::real_data_dir(), Some(options.cache_dir.clone().unwrap_or_else(storage::real_cache_dir)))?,
            (None, false) => Storage::temporary()?,
        };
        if !real && options.data_dir.is_some() {
            claim_test_folder(&storage)?;
        }

        let server_configuration =
            network::server_configuration::ServerConfigurationRepository::new(storage.store("server_configuration"));
        // A server picked earlier in this folder would be a server override: this mode starts on the official one.
        if test_account {
            server_configuration.use_official();
            test_account::keep_web_view_in(storage.cache_dir());
        }
        let custom = Some(server_configuration.active.value()).filter(|c| c.is_custom);
        let endpoint = match (&options.supabase_url, real) {
            (Some(url), _) => Some(ServerEndpoint::new(
                url,
                options.supabase_key.as_deref().unwrap_or(if real { config::SUPABASE_ANON_KEY } else { "" }),
            )),
            (None, true) if custom.is_some() => custom.as_ref().map(|c| ServerEndpoint::new(&c.backend_url, &c.publishable_key)),
            (None, _) if (real || test_account) && !config::SUPABASE_URL.trim().is_empty() => {
                Some(ServerEndpoint::new(config::SUPABASE_URL, options.supabase_key.as_deref().unwrap_or(config::SUPABASE_ANON_KEY)))
            }
            _ => None,
        };
        if let Some(endpoint) = &endpoint {
            log::add_secret(&endpoint.key);
        }
        let server_url = endpoint.as_ref().map(|e| e.url.as_str()).unwrap_or(config::SUPABASE_URL);
        let store: Box<dyn supabase::SessionStore> = if test_account {
            test_account::session_store(&storage, server_url)
        } else if real && options.supabase_url.is_none() {
            real_session_store(&storage, server_url)
        } else {
            Box::<supabase::MemorySessionStore>::default()
        };
        // The client's flag only decides whether the official address is allowed.
        let supabase = SupabaseClient::new(real || test_account, endpoint, store).map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let dns_settings = network::dns::DesktopDnsSettings::new(storage.store("nuvio_desktop_dns"));
        let http = HttpClient::with_resolver(dns_settings.resolver());
        let network_status = network::status::NetworkStatusRepository::new(real, http.clone(), supabase.clone());
        diagnostics::set_root_dir(storage.root_dir());
        Ok(Arc::new(Self {
            real,
            test_account,
            storage,
            http,
            supabase,
            server_configuration,
            network_status,
            dns_settings,
            bridge: Bridge::new(),
            toasts: tokio::sync::broadcast::channel(8).0,
            app: OnceLock::new(),
        }))
    }
}

impl Core {
    /// Kotlin `SupabaseProvider.reset()`: call after `server_configuration.save_custom` / `use_official`
    /// to move the server client (and the saved sign-in) over to the chosen server.
    pub fn apply_server_configuration(&self) -> Result<(), SupabaseError> {
        let active = self.server_configuration.active.value();
        let store = if self.test_account {
            Some(test_account::session_store(&self.storage, &active.backend_url))
        } else {
            self.real.then(|| real_session_store(&self.storage, &active.backend_url))
        };
        self.supabase.reset(Some(ServerEndpoint::new(&active.backend_url, &active.publishable_key)), store)
    }
}

/// supabase-kt 3.4.1 keeps its session with `SettingsSessionManager` in the no-argument
/// multiplatform-settings store, which on the JVM is `Preferences.userRoot()`: on Windows a value directly
/// under HKCU\\Software\\JavaSoft\\Prefs. Its name is `createDefaultSettingsKey(supabaseUrl)`:
/// "sb-" + the address without scheme and trailing slash, with '/' and '.' replaced by '-', then "-session". (Older versions used
/// the plain key "session".) Checked against the auth-kt 3.4.1 and
/// multiplatform-settings classes (the saved field is "expiresAt"); not tried against a real sign-in.
pub const JAVA_PREFS_SESSION_NODE: &str = "";
pub const JAVA_PREFS_LEGACY_SESSION_KEY: &str = "session";

pub fn java_prefs_session_key(server_url: &str) -> String {
    let address = server_url.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
    format!("sb-{}-session", address.replace(['/', '.'], "-"))
}

#[cfg(windows)]
fn real_session_store(_storage: &Storage, server_url: &str) -> Box<dyn supabase::SessionStore> {
    Box::new(supabase::RegistrySessionStore { node: JAVA_PREFS_SESSION_NODE.into(), key: java_prefs_session_key(server_url) })
}

#[cfg(target_os = "macos")]
fn real_session_store(_storage: &Storage, server_url: &str) -> Box<dyn supabase::SessionStore> {
    Box::new(mac_prefs::JavaPlistSessionStore::new(java_prefs_session_key(server_url), JAVA_PREFS_LEGACY_SESSION_KEY))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn real_session_store(storage: &Storage, _server_url: &str) -> Box<dyn supabase::SessionStore> {
    Box::new(supabase::FileSessionStore(storage.root_dir().join("engine_session.json")))
}

const TEST_FOLDER_MARKER: &str = "engine_test_folder";

/// A copy of a real data folder still holds the sign-ins for trackers, debrid services and media
/// servers, which test mode would write to. So test mode refuses a folder with a signed-in account
/// that it did not first open itself.
fn claim_test_folder(storage: &Storage) -> anyhow::Result<()> {
    let marker = storage.root_dir().join(TEST_FOLDER_MARKER);
    if marker.exists() {
        return Ok(());
    }
    if storage.store("nuvio_auth").get_boolean("had_account_session") == Some(true) {
        anyhow::bail!(
            "This folder holds a signed-in account, so test mode does not open it. For a deliberate test folder, create a file named {TEST_FOLDER_MARKER} in it"
        );
    }
    std::fs::write(marker, b"")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_key_matches_supabase_kt() {
        assert_eq!(java_prefs_session_key("https://abc.example.co/"), "sb-abc-example-co-session");
    }

    #[test]
    fn test_mode_refuses_a_copy_of_a_signed_in_folder() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("nuvio_auth.properties"), "had_account_session=true\n").unwrap();
        let options = || CoreOptions { data_dir: Some(folder.path().to_path_buf()), ..CoreOptions::default() };
        assert!(Core::new(options()).is_err());
        std::fs::write(folder.path().join(TEST_FOLDER_MARKER), "").unwrap();
        assert!(Core::new(options()).is_ok());
        Core::new(options()).unwrap().storage.wipe();
        assert!(folder.path().join(TEST_FOLDER_MARKER).exists());
    }

    #[test]
    fn default_core_is_throwaway_and_refuses_real_places() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let core = Core::new(CoreOptions::default()).unwrap();
        assert!(!core.real);
        assert!(!test_account::overlaps(core.storage.root_dir(), &storage::real_data_dir()));
        assert!(matches!(core.supabase.endpoint(), Err(SupabaseError::NotConfigured)));
        let refused = Core::new(CoreOptions { data_dir: Some(storage::real_data_dir()), ..CoreOptions::default() });
        assert!(refused.is_err());
        if !config::SUPABASE_URL.is_empty() {
            let refused = Core::new(CoreOptions { supabase_url: Some(config::SUPABASE_URL.into()), ..CoreOptions::default() });
            assert!(refused.is_err());
            assert!(core.supabase.set_endpoint(Some(ServerEndpoint::new(config::SUPABASE_URL, "k"))).is_err());
        }
    }
}
