//! Kotlin `ServerConfiguration.kt` and `ServerConfigurationStorage(.desktop).kt`.

use std::sync::Arc;

use crate::core::config;
use crate::core::state::StateFlow;
use crate::core::storage::Store;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ServerCapabilities {
    pub email_password_auth: bool,
    pub tv_login: bool,
    pub watch_party: bool,
    /// Opt in only when sync_pull_media_servers/sync_push_media_servers are deployed.
    pub media_server_sync: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerConfiguration {
    pub backend_url: String,
    pub publishable_key: String,
    pub capabilities: ServerCapabilities,
    pub is_custom: bool,
    pub discovery_url: Option<String>,
    pub fallback_backend_url: Option<String>,
}

impl ServerConfiguration {
    pub fn is_secure(&self) -> bool {
        self.backend_url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    }
}

pub fn official_configuration() -> ServerConfiguration {
    let fallback = config::SUPABASE_FALLBACK_URL.trim().trim_end_matches('/');
    ServerConfiguration {
        backend_url: config::SUPABASE_URL.trim().trim_end_matches('/').to_string(),
        publishable_key: config::SUPABASE_ANON_KEY.trim().to_string(),
        capabilities: ServerCapabilities {
            email_password_auth: true,
            // TV/device-link sign-in is switched off here, so its UI stays hidden.
            tv_login: false,
            watch_party: true,
            media_server_sync: false,
        },
        is_custom: false,
        discovery_url: None,
        fallback_backend_url: (!fallback.is_empty()).then(|| fallback.to_string()),
    }
}

const CUSTOM_ENABLED: &str = "custom_enabled";
const BACKEND_URL: &str = "backend_url";
const PUBLISHABLE_KEY: &str = "publishable_key";
const EMAIL_PASSWORD_AUTH: &str = "email_password_auth";
const TV_LOGIN: &str = "tv_login";
const WATCH_PARTY: &str = "watch_party";
const DISCOVERY_URL: &str = "discovery_url";

pub fn load_custom(store: &Store) -> Option<ServerConfiguration> {
    if store.get_boolean(CUSTOM_ENABLED) != Some(true) {
        return None;
    }
    let backend_url = store.get_string(BACKEND_URL).unwrap_or_default().trim().to_string();
    let key = store.get_string(PUBLISHABLE_KEY).unwrap_or_default().trim().to_string();
    let email_password_auth = store.get_boolean(EMAIL_PASSWORD_AUTH).unwrap_or(false);
    let tv_login = store.get_boolean(TV_LOGIN).unwrap_or(false);
    if backend_url.is_empty() || key.is_empty() || !email_password_auth {
        return None;
    }
    Some(ServerConfiguration {
        backend_url,
        publishable_key: key,
        capabilities: ServerCapabilities {
            email_password_auth,
            tv_login,
            watch_party: store.get_boolean(WATCH_PARTY).unwrap_or(false),
            media_server_sync: false,
        },
        is_custom: true,
        discovery_url: store.get_string(DISCOVERY_URL),
        fallback_backend_url: None,
    })
}

/// Kotlin `ServerConfigurationRepository` (`core.server_configuration`). After `save_custom` or
/// `use_official`, call `core.apply_server_configuration()` (Kotlin `SupabaseProvider.reset()`).
pub struct ServerConfigurationRepository {
    store: Arc<Store>,
    pub active: StateFlow<ServerConfiguration>,
}

impl ServerConfigurationRepository {
    pub fn new(store: Arc<Store>) -> Self {
        let initial = load_custom(&store).unwrap_or_else(official_configuration);
        Self { store, active: StateFlow::new(initial) }
    }

    /// False when it could not be saved: the old server stays active.
    #[must_use]
    pub fn save_custom(&self, configuration: ServerConfiguration) -> bool {
        let flag = |value: bool| Some(if value { "true" } else { "false" });
        let saved = self.store.try_put_strings(&[
            (CUSTOM_ENABLED, flag(true)),
            (BACKEND_URL, Some(&configuration.backend_url)),
            (PUBLISHABLE_KEY, Some(&configuration.publishable_key)),
            (EMAIL_PASSWORD_AUTH, flag(configuration.capabilities.email_password_auth)),
            (TV_LOGIN, flag(configuration.capabilities.tv_login)),
            (WATCH_PARTY, flag(configuration.capabilities.watch_party)),
            (DISCOVERY_URL, configuration.discovery_url.as_deref()),
        ]);
        if saved {
            self.active.set(configuration);
        }
        saved
    }

    /// False when it could not be saved: the old server stays active.
    #[must_use]
    pub fn use_official(&self) -> bool {
        let saved = self.store.try_put_strings(
            &[CUSTOM_ENABLED, BACKEND_URL, PUBLISHABLE_KEY, EMAIL_PASSWORD_AUTH, TV_LOGIN, WATCH_PARTY, DISCOVERY_URL].map(|key| (key, None)),
        );
        if saved {
            self.active.set(official_configuration());
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Port of the first case of `UpstreamServiceGatesTest.kt`.
    #[test]
    fn undeployed_services_are_off_by_default_and_watch_party_is_on_for_this_backend() {
        let defaults = ServerCapabilities::default();
        let official = official_configuration().capabilities;
        assert!(!defaults.watch_party);
        assert!(!defaults.media_server_sync);
        assert!(official.watch_party);
        assert!(!official.media_server_sync);
        assert!(!official.tv_login);
    }

    #[test]
    fn a_server_that_could_not_be_saved_leaves_the_old_one_active() {
        let storage = crate::core::storage::Storage::temporary().unwrap();
        let file = storage.root_dir().join("server_configuration.properties");
        let block_saves = || std::fs::create_dir_all(file.join("in-the-way")).unwrap();
        let custom = ServerConfiguration {
            backend_url: "https://example.invalid".into(),
            publishable_key: "key".into(),
            is_custom: true,
            ..official_configuration()
        };
        let repository = ServerConfigurationRepository::new(storage.store("server_configuration"));
        let official = repository.active.value();

        block_saves();
        assert!(!repository.save_custom(custom.clone()));
        assert_eq!(repository.active.value(), official);

        std::fs::remove_dir_all(&file).unwrap();
        assert!(repository.save_custom(custom.clone()));
        assert_eq!(repository.active.value(), custom);

        std::fs::remove_file(&file).unwrap();
        block_saves();
        assert!(!repository.use_official());
        assert_eq!(repository.active.value(), custom);

        std::fs::remove_dir_all(&file).unwrap();
        assert!(repository.use_official());
        assert_eq!(repository.active.value(), official);
    }
}
