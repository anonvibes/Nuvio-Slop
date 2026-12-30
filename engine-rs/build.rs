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
    let version = root.join("iosApp/Configuration/Version.xcconfig");
    println!("cargo:rerun-if-changed={}", version.display());
    let version = fs::read_to_string(&version).map(|t| parse(&t)).unwrap_or_default();
    println!("cargo:rustc-env=NUVIO_CFG_VERSION_NAME={}", version.get("MARKETING_VERSION").cloned().unwrap_or_default());
    println!("cargo:rustc-env=NUVIO_CFG_VERSION_CODE={}", version.get("CURRENT_PROJECT_VERSION").cloned().unwrap_or_default());
}
