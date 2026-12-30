//! Compiles the runtime configuration in, the way GenerateRuntimeConfigsTask does for Kotlin:
//! ../local.properties first, then the environment. Values are never printed.
use std::{collections::HashMap, env, fs, path::Path};

fn parse(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        if let Some(index) = line.find(|c| c == '=' || c == ':') {
            let value = line[index + 1..].trim().replace("\\:", ":").replace("\\=", "=").replace("\\\\", "\\");
            map.insert(line[..index].trim().to_string(), value);
        }
    }
    map
}

fn main() {
    let manifest = env::var("CARGO_MANIFEST_DIR").unwrap();
    let root = Path::new(&manifest).join("..");
    let local = root.join("local.properties");
    println!("cargo:rerun-if-changed={}", local.display());
    let props = fs::read_to_string(&local).map(|t| parse(&t)).unwrap_or_default();
    for key in [
        "NUVIO_SUPABASE_URL",
        "NUVIO_SUPABASE_ANON_KEY",
        "NUVIO_SUPABASE_FALLBACK_URL",
        "SENTRY_DSN",
        "SENTRY_DESKTOP_DSN",
        "TMDB_API_KEY",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
        let value = props
            .get(key)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| env::var(key).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
            .unwrap_or_default();
        println!("cargo:rustc-env=NUVIO_CFG_{key}={value}");
    }
    // Keys the Kotlin task reads only from local.properties (props.getProperty(key, default)), never from the
    // environment. Passed on only when present, so option_env! falls back to the Kotlin default when absent.
    for key in [
        "SIMKL_CLIENT_ID",
        "SIMKL_REDIRECT_URI",
        "SIMKL_APP_NAME",
        "NUVIO_DISCORD_CLIENT_ID",
        "MDBLIST_CLIENT_ID",
        "INTRODB_API_URL",
        "IMDB_RATINGS_API_BASE_URL",
        "IMDB_TAPFRAME_API_BASE_URL",
        "PREMIUMIZE_CLIENT_ID",
        "CONTRIBUTIONS_URL",
        "SUPPORTERS_WALL_URL",
        "DONATIONS_BASE_URL",
        "DONATIONS_DONATE_URL",
    ] {
        if let Some(value) = props.get(key) {
            println!("cargo:rustc-env=NUVIO_CFG_{key}={value}");
        }
    }
    // Desktop version, in the Gradle order: environment, local.properties, DesktopVersion.properties.
    let desktop = root.join("composeApp/Configuration/DesktopVersion.properties");
    println!("cargo:rerun-if-changed={}", desktop.display());
    let desktop = fs::read_to_string(&desktop).map(|t| parse(&t)).unwrap_or_default();
    for (key, file_key) in [("NUVIO_DESKTOP_VERSION_NAME", "VERSION_NAME"), ("NUVIO_DESKTOP_VERSION_CODE", "VERSION_CODE")] {
        println!("cargo:rerun-if-env-changed={key}");
        let value = env::var(key)
            .ok()
            .or_else(|| props.get(key).cloned())
            .or_else(|| desktop.get(file_key).cloned())
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
        println!("cargo:rustc-env=NUVIO_CFG_{key}={value}");
    }
    let version = root.join("iosApp/Configuration/Version.xcconfig");
    println!("cargo:rerun-if-changed={}", version.display());
    let version = fs::read_to_string(&version).map(|t| parse(&t)).unwrap_or_default();
    println!("cargo:rustc-env=NUVIO_CFG_VERSION_NAME={}", version.get("MARKETING_VERSION").cloned().unwrap_or_default());
    println!("cargo:rustc-env=NUVIO_CFG_VERSION_CODE={}", version.get("CURRENT_PROJECT_VERSION").cloned().unwrap_or_default());
}
