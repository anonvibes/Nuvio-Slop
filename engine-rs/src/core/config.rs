//! Runtime configuration: the values Kotlin gets from the generated SupabaseConfig / SentryConfig /
//! TmdbConfig / AppVersionConfig objects, compiled in by build.rs. Never log these values.

/// Kotlin `SupabaseConfig.URL` (the official server). Use only through `Core`/`SupabaseClient`.
pub const SUPABASE_URL: &str = env!("NUVIO_CFG_NUVIO_SUPABASE_URL");
pub const SUPABASE_ANON_KEY: &str = env!("NUVIO_CFG_NUVIO_SUPABASE_ANON_KEY");
pub const SUPABASE_FALLBACK_URL: &str = env!("NUVIO_CFG_NUVIO_SUPABASE_FALLBACK_URL");
pub const SENTRY_DSN: &str = env!("NUVIO_CFG_SENTRY_DSN");
pub const SENTRY_DESKTOP_DSN: &str = env!("NUVIO_CFG_SENTRY_DESKTOP_DSN");
/// Kotlin `TmdbConfig.API_KEY`.
pub const TMDB_API_KEY: &str = env!("NUVIO_CFG_TMDB_API_KEY");
/// Kotlin `AppVersionConfig.VERSION_NAME` (MARKETING_VERSION in iosApp/Configuration/Version.xcconfig).
pub const VERSION_NAME: &str = env!("NUVIO_CFG_VERSION_NAME");
pub const VERSION_CODE: &str = env!("NUVIO_CFG_VERSION_CODE");

/// Environment switches read by `Core::from_env`.
pub const ENV_REAL: &str = "NUVIO_ENGINE_REAL";
pub const ENV_TEST_ACCOUNT: &str = "NUVIO_ENGINE_TEST_ACCOUNT";
pub const ENV_DATA_DIR: &str = "NUVIO_ENGINE_DATA_DIR";
pub const ENV_CACHE_DIR: &str = "NUVIO_ENGINE_CACHE_DIR";
pub const ENV_SUPABASE_URL: &str = "NUVIO_ENGINE_SUPABASE_URL";
pub const ENV_SUPABASE_KEY: &str = "NUVIO_ENGINE_SUPABASE_ANON_KEY";

/// Kotlin: `"NuvioMobile/${VERSION_NAME.ifBlank { "dev" }}"`, sent to the Nuvio server.
pub fn backend_user_agent() -> String {
    format!("NuvioMobile/{}", if VERSION_NAME.trim().is_empty() { "dev" } else { VERSION_NAME })
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url.trim()).ok().and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
}

/// True when `url` points at the official Nuvio server (or its fallback address).
pub fn is_official_server(url: &str) -> bool {
    let Some(host) = host_of(url) else { return false };
    [SUPABASE_URL, SUPABASE_FALLBACK_URL].iter().filter_map(|u| host_of(u)).any(|official| official == host)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEndpoint {
    /// No trailing slash.
    pub url: String,
    pub key: String,
}

impl ServerEndpoint {
    pub fn new(url: &str, key: &str) -> Self {
        Self { url: url.trim().trim_end_matches('/').to_string(), key: key.trim().to_string() }
    }
}
