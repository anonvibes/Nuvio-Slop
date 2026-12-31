//! NUVIO_ENGINE_TEST_ACCOUNT=1: a throwaway account on the official server, kept apart from everything
//! the owner uses. `Core::real` stays false. Also the folder rules of every mode that is not real.

use std::path::{Component, Path, PathBuf};

use super::supabase::{FileSessionStore, SessionStore};
use super::{config, java_prefs_session_key, storage, CoreOptions, Storage, TEST_FOLDER_MARKER};

/// Everything the mode demands. Writes nothing.
pub(super) fn check(options: &CoreOptions) -> anyhow::Result<()> {
    let mode = config::ENV_TEST_ACCOUNT;
    if options.real {
        anyhow::bail!("{mode}=1 cannot be combined with {}=1", config::ENV_REAL);
    }
    if options.supabase_url.is_some() || options.supabase_key.is_some() {
        anyhow::bail!("{mode}=1 cannot be combined with {} or {}", config::ENV_SUPABASE_URL, config::ENV_SUPABASE_KEY);
    }
    let (Some(data), Some(cache)) = (&options.data_dir, &options.cache_dir) else {
        anyhow::bail!("{mode}=1 needs both {} and {}", config::ENV_DATA_DIR, config::ENV_CACHE_DIR);
    };
    for dir in [data, cache] {
        // WebView2 reads a relative path from the program's folder, not the working folder.
        if !dir.is_absolute() {
            anyhow::bail!("{mode}=1 needs full folder paths");
        }
        refuse_owner_folder(dir)?;
    }
    // Signing out deletes everything in the data folder, and a copy of a real one holds real sign-ins.
    if !is_new_or_test_folder(data) {
        anyhow::bail!("{mode}=1 needs an empty data folder, or one holding a file named {TEST_FOLDER_MARKER}");
    }
    if config::SUPABASE_URL.trim().is_empty() || config::SUPABASE_ANON_KEY.trim().is_empty() {
        anyhow::bail!("This build has no Nuvio server address and key");
    }
    Ok(())
}

fn is_new_or_test_folder(dir: &Path) -> bool {
    if dir.join(TEST_FOLDER_MARKER).exists() {
        return true;
    }
    match std::fs::read_dir(dir) {
        Ok(mut entries) => entries.next().is_none(),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Refuses the owner's folders, anything inside them and anything that holds them.
pub(super) fn refuse_owner_folder(dir: &Path) -> anyhow::Result<()> {
    if dir.components().any(|part| part == Component::ParentDir) {
        anyhow::bail!("A data or cache folder path must not contain '..'");
    }
    if owner_folders().iter().any(|own| overlaps(dir, own)) {
        anyhow::bail!("The real Nuvio data folder is not allowed without {}=1", config::ENV_REAL);
    }
    Ok(())
}

/// Where the owner's app keeps things, also when a launcher replaced APPDATA or LOCALAPPDATA.
fn owner_folders() -> Vec<PathBuf> {
    let mut folders = vec![storage::real_data_dir(), storage::real_cache_dir()];
    if cfg!(windows) {
        // %LOCALAPPDATA%\Nuvio, not only its Cache: the player's web view data sits next to it.
        folders.extend(storage::real_cache_dir().parent().map(Path::to_path_buf));
        for (variable, below) in [
            ("NUVIO_USER_APPDATA", "Nuvio"),
            ("NUVIO_USER_LOCALAPPDATA", "Nuvio"),
            ("USERPROFILE", "AppData/Roaming/Nuvio"),
            ("USERPROFILE", "AppData/Local/Nuvio"),
        ] {
            let value = std::env::var_os(variable).filter(|v| !v.is_empty());
            folders.extend(value.map(|v| PathBuf::from(v).join(below)));
        }
    }
    folders
}

/// The path as the file system sees it: full, with links and short names followed as far as it exists.
fn resolved(path: &Path) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = full.as_path();
    let mut missing = Vec::new();
    let mut found = loop {
        if let Ok(found) = std::fs::canonicalize(existing) {
            break found;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name);
                existing = parent;
            }
            _ => break existing.to_path_buf(),
        }
    };
    for name in missing.into_iter().rev() {
        found.push(name);
    }
    found.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// One folder is the other, or lies inside it.
pub(super) fn overlaps(a: &Path, b: &Path) -> bool {
    let (a, b) = (resolved(a), resolved(b));
    a == b || a.starts_with(&format!("{b}\\")) || b.starts_with(&format!("{a}\\"))
}

/// The throwaway account's sign-in: a file in its own data folder, one for each server address.
pub(super) fn session_store(storage: &Storage, server_url: &str) -> Box<dyn SessionStore> {
    let name: String = java_prefs_session_key(server_url)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    Box::new(FileSessionStore(storage.root_dir().join(format!("test_account_{name}.json"))))
}

/// The player's DLL puts its web view data in %LOCALAPPDATA%\Nuvio. WebView2 lets this variable
/// replace that folder.
pub(super) fn keep_web_view_in(cache: &Path) {
    if cfg!(windows) {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", cache.join("webview2"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Core, Session};

    fn options(data: &Path, cache: &Path) -> CoreOptions {
        CoreOptions { test_account: true, data_dir: Some(data.into()), cache_dir: Some(cache.into()), ..CoreOptions::default() }
    }

    fn built_with_a_server() -> bool {
        !config::SUPABASE_URL.trim().is_empty() && !config::SUPABASE_ANON_KEY.trim().is_empty()
    }

    // Only `check` and the folder rule: a wrong answer must not build a Core near the owner's things.
    #[test]
    fn unsafe_setups_are_refused() {
        let work = tempfile::tempdir().unwrap();
        let (data, cache) = (work.path().join("data"), work.path().join("cache"));
        fn refused_after(mut changed: CoreOptions, change: impl FnOnce(&mut CoreOptions)) -> bool {
            change(&mut changed);
            check(&changed).is_err()
        }
        let base = || options(&data, &cache);
        assert!(refused_after(base(), |o| o.real = true));
        assert!(refused_after(base(), |o| o.supabase_url = Some("http://127.0.0.1:1".into())));
        assert!(refused_after(base(), |o| o.supabase_key = Some("k".into())));
        assert!(refused_after(base(), |o| o.data_dir = None));
        assert!(refused_after(base(), |o| o.cache_dir = None));
        assert!(refused_after(base(), |o| o.data_dir = Some("relative".into())));
        assert!(refused_after(base(), |o| o.data_dir = Some(storage::real_data_dir())));
        assert!(refused_after(base(), |o| o.cache_dir = Some(storage::real_cache_dir())));

        for own in [storage::real_data_dir(), storage::real_cache_dir()] {
            assert!(refuse_owner_folder(&own).is_err());
            assert!(refuse_owner_folder(&own.join("not-made-yet")).is_err());
            assert!(refuse_owner_folder(own.parent().unwrap()).is_err());
        }
        if cfg!(windows) {
            assert!(refuse_owner_folder(&storage::real_cache_dir().parent().unwrap().join("WebView2")).is_err());
        }
        assert!(refuse_owner_folder(&data).is_ok());

        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("something.properties"), "a=b\n").unwrap();
        assert!(check(&options(&data, &cache)).is_err());
        std::fs::write(data.join(TEST_FOLDER_MARKER), "").unwrap();
        assert_eq!(check(&options(&data, &cache)).is_ok(), built_with_a_server());
    }

    // Holds the official address, so nothing here may send a request: no App, and a made-up sign-in
    // without a refresh token.
    #[test]
    fn the_sign_in_stays_in_the_data_folder() {
        if !built_with_a_server() {
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let work = tempfile::tempdir().unwrap();
        let (data, cache) = (work.path().join("data"), work.path().join("cache"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join(TEST_FOLDER_MARKER), "").unwrap();
        std::fs::write(
            data.join("server_configuration.properties"),
            "custom_enabled=true\nbackend_url=http://127.0.0.1:1\npublishable_key=k\nemail_password_auth=true\n",
        )
        .unwrap();
        let saved_files = || {
            std::fs::read_dir(&data)
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("test_account_"))
                .count()
        };

        let core = Core::new(options(&data, &cache)).unwrap();
        assert!(!core.real);
        assert!(!core.server_configuration.active.value().is_custom);
        assert_eq!(core.supabase.endpoint().unwrap().url, config::SUPABASE_URL.trim().trim_end_matches('/'));
        assert!(core.supabase.current_session().is_none());
        let session = Session::from_json(r#"{"access_token":"made-up-token","user":{"id":"made-up-user"}}"#).unwrap();
        core.supabase.import_session(session);
        assert_eq!(saved_files(), 1);
        drop(core);

        let again = Core::new(options(&data, &cache)).unwrap();
        assert_eq!(again.supabase.current_session().unwrap().access_token(), "made-up-token");
        again.supabase.clear_session();
        assert_eq!(saved_files(), 0);
        if cfg!(windows) {
            assert_eq!(std::env::var_os("WEBVIEW2_USER_DATA_FOLDER"), Some(cache.join("webview2").into_os_string()));
        }
    }
}
