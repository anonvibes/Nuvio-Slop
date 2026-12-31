//! Desktop storage, file-compatible with Kotlin `DesktopStorage`:
//! `<root>/<name>.properties` in java.util.Properties format, profile data in keys ending `_<profileId>`.

pub mod cache;
pub mod local_account_data_cleaner;
pub mod synced_settings;

use std::sync::atomic::{AtomicBool, Ordering};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{de::DeserializeOwned, Serialize};

tokio::task_local! {
    /// Set while a bridge call runs: did one of its writes not reach the disk?
    static SAVE_FAILED: Cell<bool>;
}

/// What a bridge call answers when something it saved did not reach the disk (Kotlin throws there).
pub const SAVE_FAILED_MESSAGE: &str = "Could not save on this computer";

/// Runs `work` and says whether a write it made (not one made by a task it spawned) failed.
pub async fn watch_writes<F: Future>(work: F) -> (F::Output, bool) {
    SAVE_FAILED
        .scope(Cell::new(false), async move {
            let output = work.await;
            (output, SAVE_FAILED.with(Cell::get))
        })
        .await
}

/// For writes Kotlin wraps in `runCatching`: a failure inside `work` is logged, not reported to the screens.
pub fn quietly<R>(work: impl FnOnce() -> R) -> R {
    let before = SAVE_FAILED.try_with(Cell::get).ok();
    let result = work();
    if let Some(before) = before {
        let _ = SAVE_FAILED.try_with(|failed| failed.set(before));
    }
    result
}

/// Stores whose keys end in "_<profile>" (same list as Kotlin, Trakt names kept only so old data is wiped).
pub const PROFILE_STORES: &[&str] = &[
    "episode_shuffle", "torrent_settings", "nuvio_addons", "nuvio_autosync_settings", "nuvio_binge_group_cache",
    "nuvio_calendar", "nuvio_card_depth_style", "nuvio_collection_mobile_settings", "nuvio_collections",
    "nuvio_continue_watching_enrichment", "nuvio_continue_watching_preferences", "nuvio_custom_poster_url",
    "nuvio_data_saver_settings", "nuvio_debrid_settings", "nuvio_discover_selection",
    "nuvio_download_filter_settings", "nuvio_downloads", "nuvio_episode_release_notifications",
    "nuvio_home_catalog_settings", "nuvio_library", "nuvio_library_display_settings", "nuvio_mdblist_auth",
    "nuvio_mdblist_settings", "nuvio_mdblist_sync", "nuvio_meta_screen_settings",
    "nuvio_pending_provider_credentials", "nuvio_player_settings", "nuvio_player_track_preferences",
    "nuvio_plugins", "nuvio_poster_card_style", "nuvio_profile_pin_cache", "nuvio_search_history",
    "nuvio_season_view_mode", "nuvio_simkl_auth", "nuvio_simkl_sync", "nuvio_stream_badge_settings",
    "nuvio_stream_link_cache", "nuvio_theme_settings", "nuvio_tmdb_settings", "nuvio_trakt_auth",
    "nuvio_trakt_comments", "nuvio_trakt_library", "nuvio_trakt_settings", "nuvio_watch_progress",
    "nuvio_watched",
];

/// The folder the Kotlin app uses for its data (`DesktopStorage.resolveAppDataDir`). Not created here.
pub fn real_data_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap_or_default());
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Nuvio")
    } else if cfg!(windows) {
        match std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            Some(appdata) => PathBuf::from(appdata).join("Nuvio"),
            None => home.join("AppData/Roaming").join("Nuvio"),
        }
    } else {
        match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            Some(dir) => PathBuf::from(dir).join("nuvio"),
            None => home.join(".config").join("nuvio"),
        }
    }
}

/// The Kotlin cache folder (`DesktopStorage.resolveCacheDir`). Not created here.
pub fn real_cache_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap_or_default());
    if cfg!(target_os = "macos") {
        home.join("Library/Caches/Nuvio")
    } else if cfg!(windows) {
        match std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            Some(dir) => PathBuf::from(dir).join("Nuvio/Cache"),
            None => home.join("AppData/Local").join("Nuvio/Cache"),
        }
    } else {
        match std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
            Some(dir) => PathBuf::from(dir).join("nuvio"),
            None => home.join(".cache").join("nuvio"),
        }
    }
}

pub struct Storage {
    root: PathBuf,
    cache: PathBuf,
    stores: Mutex<HashMap<String, Arc<Store>>>,
    /// Set once the folder turns out to be another account's: nothing more is written to it.
    frozen: Arc<AtomicBool>,
    _temp: Option<tempfile::TempDir>,
}

impl Storage {
    /// Storage rooted at `root` (created). `cache` defaults to `<root>/_cache`.
    pub fn at(root: impl Into<PathBuf>, cache: Option<PathBuf>) -> std::io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        let cache = cache.unwrap_or_else(|| root.join("_cache"));
        fs::create_dir_all(&cache)?;
        Ok(Self { root, cache, stores: Mutex::new(HashMap::new()), frozen: Default::default(), _temp: None })
    }

    /// A throwaway folder deleted when the Storage is dropped. The default outside real mode, and for tests.
    pub fn temporary() -> std::io::Result<Self> {
        let temp = tempfile::Builder::new().prefix("nuvio-engine-").tempdir()?;
        let mut storage = Self::at(temp.path().join("data"), Some(temp.path().join("cache")))?;
        storage._temp = Some(temp);
        Ok(storage)
    }

    /// Kotlin `DesktopStorage.rootDir`.
    pub fn root_dir(&self) -> &Path {
        &self.root
    }

    /// Kotlin `DesktopStorage.cacheDir`.
    pub fn cache_dir(&self) -> &Path {
        &self.cache
    }

    /// Kotlin `DesktopStorage.store(name)`: one shared instance per `<name>.properties`.
    pub fn store(&self, name: &str) -> Arc<Store> {
        self.stores
            .lock()
            .entry(name.to_string())
            .or_insert_with(|| {
                let file = self.root.join(format!("{name}.properties"));
                Arc::new(Store { frozen: self.frozen.clone(), ..Store::new(file) })
            })
            .clone()
    }

    /// Until the app restarts: settings changes stay in memory and nothing is deleted.
    pub fn freeze(&self) {
        self.frozen.store(true, Ordering::SeqCst);
    }

    /// A deleted profile index can be reused; never leave its saved data or secrets behind.
    pub fn clear_profile_data(&self, profile_id: i32) {
        let suffix = format!("_{profile_id}");
        for name in PROFILE_STORES {
            self.store(name).remove_profile_keys(&suffix);
        }
    }

    /// Kotlin `DesktopStorage.wipe()`: forgets everything in memory and deletes everything under the root.
    pub fn wipe(&self) {
        if self.frozen.load(Ordering::SeqCst) {
            return;
        }
        for store in self.stores.lock().values() {
            store.clear_in_memory();
        }
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                let path = entry.path();
                // Practice mode's own marker: without it the folder is refused after the next sign-in.
                if entry.file_name() == "engine_test_folder" {
                    continue;
                }
                let _ = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
            }
        }
    }
}

/// The key a profile-scoped value is saved under: `"<base>_<profileId>"`.
pub fn profile_key(base: &str, profile_id: i32) -> String {
    format!("{base}_{profile_id}")
}

#[derive(Default)]
struct StoreState {
    properties: BTreeMap<String, String>,
    loaded: bool,
}

/// One `.properties` file. Every write is saved at once (atomically); use `update` to batch.
pub struct Store {
    file: PathBuf,
    state: Mutex<StoreState>,
    frozen: Arc<AtomicBool>,
}

/// The view handed to `Store::update`: edits are held in memory and saved together.
pub struct StoreEdit<'a> {
    properties: &'a mut BTreeMap<String, String>,
}

impl StoreEdit<'_> {
    pub fn get_string(&self, key: &str) -> Option<String> {
        self.properties.get(key).cloned()
    }
    pub fn contains(&self, key: &str) -> bool {
        self.properties.contains_key(key)
    }
    pub fn put_string(&mut self, key: &str, value: Option<&str>) {
        match value {
            Some(value) => {
                self.properties.insert(key.to_string(), value.to_string());
            }
            None => {
                self.properties.remove(key);
            }
        }
    }
    pub fn put_boolean(&mut self, key: &str, value: bool) {
        self.put_string(key, Some(if value { "true" } else { "false" }));
    }
    pub fn put_int(&mut self, key: &str, value: i32) {
        self.put_string(key, Some(&value.to_string()));
    }
    pub fn put_long(&mut self, key: &str, value: i64) {
        self.put_string(key, Some(&value.to_string()));
    }
    pub fn put_float(&mut self, key: &str, value: f32) {
        self.put_string(key, Some(&kotlin_float_to_string(value)));
    }
    pub fn remove(&mut self, key: &str) {
        self.properties.remove(key);
    }
    pub fn keys(&self) -> Vec<String> {
        self.properties.keys().cloned().collect()
    }
}

impl Store {
    pub fn new(file: PathBuf) -> Self {
        Self { file, state: Mutex::new(StoreState::default()), frozen: Default::default() }
    }

    fn locked(&self) -> parking_lot::MutexGuard<'_, StoreState> {
        let mut state = self.state.lock();
        if !state.loaded {
            state.loaded = true;
            state.properties = fs::read(&self.file).map(|bytes| parse_properties(&bytes)).unwrap_or_default();
        }
        state
    }

    /// Saves the file; a failure is also noted on the running bridge call.
    fn persist(&self, state: &StoreState) -> bool {
        let saved = self.write_file(state);
        if !saved {
            let _ = SAVE_FAILED.try_with(|failed| failed.set(true));
        }
        saved
    }

    fn write_file(&self, state: &StoreState) -> bool {
        if self.frozen.load(Ordering::SeqCst) {
            return true;
        }
        let Some(parent) = self.file.parent() else { return false };
        let _ = fs::create_dir_all(parent);
        let name = self.file.file_name().and_then(|n| n.to_str()).unwrap_or("store");
        let pending = parent.join(format!("{name}{:016x}.tmp", rand::random::<u64>()));
        let written = fs::File::create(&pending)
            .and_then(|mut file| {
                file.write_all(&format_properties(&state.properties, "Nuvio desktop preferences"))?;
                file.sync_all()
            })
            .and_then(|_| fs::rename(&pending, &self.file));
        if written.is_err() {
            let _ = fs::remove_file(&pending);
            crate::core::log::line("Storage", "could not save a settings file");
        }
        written.is_ok()
    }

    /// Commit a complete settings replacement as one file write. If `block` returns Err nothing changes,
    /// and nothing changes either if the file cannot be saved.
    pub fn update<R, E>(&self, block: impl FnOnce(&mut StoreEdit<'_>) -> Result<R, E>) -> Result<R, E> {
        let mut state = self.locked();
        let previous = state.properties.clone();
        match block(&mut StoreEdit { properties: &mut state.properties }) {
            Ok(result) => {
                if state.properties != previous && !self.persist(&state) {
                    state.properties = previous;
                }
                Ok(result)
            }
            Err(error) => {
                state.properties = previous;
                Err(error)
            }
        }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.locked().properties.contains_key(key)
    }

    pub fn keys(&self) -> Vec<String> {
        self.locked().properties.keys().cloned().collect()
    }

    pub fn get_string(&self, key: &str) -> Option<String> {
        self.locked().properties.get(key).cloned()
    }

    /// `None` removes the key.
    pub fn put_string(&self, key: &str, value: Option<&str>) {
        let mut state = self.locked();
        let changed = match value {
            None => state.properties.remove(key).is_some(),
            Some(value) => state.properties.insert(key.to_string(), value.to_string()).as_deref() != Some(value),
        };
        if changed {
            self.persist(&state);
        }
    }

    /// `put_string` for callers that handle a failed save themselves: false, with the old value kept.
    pub fn try_put_string(&self, key: &str, value: Option<&str>) -> bool {
        let mut state = self.locked();
        let previous = state.properties.get(key).cloned();
        if previous.as_deref() == value {
            return true;
        }
        match value {
            Some(value) => state.properties.insert(key.to_string(), value.to_string()),
            None => state.properties.remove(key),
        };
        let saved = self.write_file(&state);
        if !saved {
            match previous {
                Some(previous) => state.properties.insert(key.to_string(), previous),
                None => state.properties.remove(key),
            };
        }
        saved
    }

    /// Several keys in one file write (`None` removes).
    pub fn put_strings(&self, values: &[(&str, Option<&str>)]) {
        let mut state = self.locked();
        for (key, value) in values {
            match value {
                None => {
                    state.properties.remove(*key);
                }
                Some(value) => {
                    state.properties.insert(key.to_string(), value.to_string());
                }
            }
        }
        self.persist(&state);
    }

    /// Kotlin `toBooleanStrictOrNull`: only exactly "true"/"false".
    pub fn get_boolean(&self, key: &str) -> Option<bool> {
        match self.get_string(key)?.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }
    pub fn put_boolean(&self, key: &str, value: bool) {
        self.put_string(key, Some(if value { "true" } else { "false" }));
    }
    pub fn get_int(&self, key: &str) -> Option<i32> {
        self.get_string(key)?.parse().ok()
    }
    pub fn put_int(&self, key: &str, value: i32) {
        self.put_string(key, Some(&value.to_string()));
    }
    pub fn get_long(&self, key: &str) -> Option<i64> {
        self.get_string(key)?.parse().ok()
    }
    pub fn put_long(&self, key: &str, value: i64) {
        self.put_string(key, Some(&value.to_string()));
    }
    pub fn get_float(&self, key: &str) -> Option<f32> {
        self.get_string(key)?.trim().parse().ok()
    }
    pub fn put_float(&self, key: &str, value: f32) {
        self.put_string(key, Some(&kotlin_float_to_string(value)));
    }

    /// Saved as a JSON array of strings, like Kotlin.
    pub fn get_string_set(&self, key: &str) -> Option<Vec<String>> {
        let mut values: Vec<String> = serde_json::from_str(&self.get_string(key)?).ok()?;
        let mut seen = std::collections::HashSet::new();
        values.retain(|v| seen.insert(v.clone()));
        Some(values)
    }
    pub fn put_string_set(&self, key: &str, values: &[String]) {
        self.put_string(key, Some(&serde_json::to_string(values).unwrap_or_else(|_| "[]".into())));
    }

    /// A JSON payload saved under one key (what most Kotlin `*Storage` objects do with kotlinx.serialization).
    /// Unknown fields are ignored by serde by default, like `ignoreUnknownKeys = true`.
    pub fn get_json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        serde_json::from_str(&self.get_string(key)?).ok()
    }
    pub fn put_json<T: Serialize>(&self, key: &str, value: &T) {
        if let Ok(text) = serde_json::to_string(value) {
            self.put_string(key, Some(&text));
        }
    }

    pub fn remove(&self, key: &str) {
        self.put_string(key, None);
    }

    pub fn remove_all<'a>(&self, keys: impl IntoIterator<Item = &'a str>) {
        let mut state = self.locked();
        let mut changed = false;
        for key in keys {
            changed |= state.properties.remove(key).is_some();
        }
        if changed {
            self.persist(&state);
        }
    }

    pub fn remove_profile_keys(&self, suffix: &str) {
        let mut state = self.locked();
        let before = state.properties.len();
        state.properties.retain(|key, _| !key.ends_with(suffix));
        if state.properties.len() != before {
            self.persist(&state);
        }
    }

    pub fn clear_in_memory(&self) {
        let mut state = self.state.lock();
        state.properties.clear();
        state.loaded = false;
    }
}

/// Kotlin/Java `Float.toString` for ordinary values ("1.0", "0.5"). Very large or tiny values differ (no exponent form).
pub fn kotlin_float_to_string(value: f32) -> String {
    if value.is_nan() {
        "NaN".into()
    } else if value.is_infinite() {
        if value > 0.0 { "Infinity".into() } else { "-Infinity".into() }
    } else if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

/// Reads java.util.Properties text (ISO-8859-1 with \uXXXX escapes).
pub fn parse_properties(bytes: &[u8]) -> BTreeMap<String, String> {
    let text: Vec<char> = bytes.iter().map(|b| *b as char).collect();
    let mut map = BTreeMap::new();
    let is_ws = |c: char| c == ' ' || c == '\t' || c == '\x0c';
    let mut logical: Vec<char> = Vec::new();
    let mut continuing = false;
    let mut index = 0;
    let flush = |line: &mut Vec<char>, map: &mut BTreeMap<String, String>| {
        if line.is_empty() {
            return;
        }
        let mut key_end = line.len();
        let mut i = 0;
        while i < line.len() {
            let c = line[i];
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == '=' || c == ':' || is_ws(c) {
                key_end = i;
                break;
            }
            i += 1;
        }
        let key_end = key_end.min(line.len());
        let mut value_start = key_end;
        while value_start < line.len() && is_ws(line[value_start]) {
            value_start += 1;
        }
        if value_start < line.len() && (line[value_start] == '=' || line[value_start] == ':') {
            value_start += 1;
            while value_start < line.len() && is_ws(line[value_start]) {
                value_start += 1;
            }
        }
        map.insert(unescape(&line[..key_end]), unescape(&line[value_start..]));
        line.clear();
    };
    while index <= text.len() {
        let end = text[index.min(text.len())..].iter().position(|c| *c == '\n' || *c == '\r').map(|p| index + p).unwrap_or(text.len());
        let mut natural = &text[index.min(text.len())..end];
        index = if end < text.len() && text[end] == '\r' && text.get(end + 1) == Some(&'\n') { end + 2 } else { end + 1 };
        while let Some(first) = natural.first() {
            if is_ws(*first) { natural = &natural[1..]; } else { break; }
        }
        if !continuing && (natural.is_empty() || natural[0] == '#' || natural[0] == '!') {
            continue;
        }
        let trailing = natural.iter().rev().take_while(|c| **c == '\\').count();
        if trailing % 2 == 1 {
            logical.extend_from_slice(&natural[..natural.len() - 1]);
            continuing = true;
        } else {
            logical.extend_from_slice(natural);
            continuing = false;
            flush(&mut logical, &mut map);
        }
    }
    flush(&mut logical, &mut map);
    map
}

fn unescape(chars: &[char]) -> String {
    let mut units: Vec<u16> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if c != '\\' || i >= chars.len() {
            if c != '\\' {
                units.push(c as u16);
            }
            continue;
        }
        let e = chars[i];
        i += 1;
        match e {
            'u' if i + 4 <= chars.len() => {
                let hex: String = chars[i..i + 4].iter().collect();
                match u16::from_str_radix(&hex, 16) {
                    Ok(unit) => {
                        units.push(unit);
                        i += 4;
                    }
                    Err(_) => units.push('u' as u16),
                }
            }
            't' => units.push(9),
            'n' => units.push(10),
            'r' => units.push(13),
            'f' => units.push(12),
            other => units.push(other as u16),
        }
    }
    String::from_utf16_lossy(&units)
}

fn escape(text: &str, escape_space: bool, out: &mut String) {
    for (i, unit) in text.encode_utf16().enumerate() {
        match unit {
            0x5c => out.push_str("\\\\"),
            0x20 => out.push_str(if i == 0 || escape_space { "\\ " } else { " " }),
            9 => out.push_str("\\t"),
            10 => out.push_str("\\n"),
            13 => out.push_str("\\r"),
            12 => out.push_str("\\f"),
            0x3d | 0x3a | 0x23 | 0x21 => {
                out.push('\\');
                out.push(unit as u8 as char);
            }
            u if !(0x20..=0x7e).contains(&u) => out.push_str(&format!("\\u{u:04X}")),
            u => out.push(u as u8 as char),
        }
    }
}

/// Writes java.util.Properties text exactly as `Properties.store` escapes it (keys sorted).
pub fn format_properties(properties: &BTreeMap<String, String>, comment: &str) -> Vec<u8> {
    let newline = if cfg!(windows) { "\r\n" } else { "\n" };
    let mut out = String::new();
    out.push('#');
    out.push_str(comment);
    out.push_str(newline);
    out.push('#');
    out.push_str(&chrono::Local::now().format("%a %b %d %H:%M:%S %Z %Y").to_string());
    out.push_str(newline);
    for (key, value) in properties {
        escape(key, true, &mut out);
        out.push('=');
        escape(value, false, &mut out);
        out.push_str(newline);
    }
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_java_writes() {
        let java = b"#Nuvio desktop preferences\r\n#Tue Dec 30 10:00:00 CET 2026\r\nplain=value\r\nwith\\ space=\\ lead and trail \r\njson_1={\"a\"\\:\"b\\=c\",\"u\"\\:\"\\u00E9\\uD83D\\uDE00\"}\r\npath=C\\:\\\\Users\\\\x\r\nmulti=one\\\r\n   two\r\nempty=\r\ncolon : spaced\r\n! comment\r\nnl=a\\nb\r\n";
        let map = parse_properties(java);
        assert_eq!(map["plain"], "value");
        assert_eq!(map["with space"], " lead and trail ");
        assert_eq!(map["json_1"], "{\"a\":\"b=c\",\"u\":\"\u{e9}\u{1F600}\"}");
        assert_eq!(map["path"], "C:\\Users\\x");
        assert_eq!(map["multi"], "onetwo");
        assert_eq!(map["empty"], "");
        assert_eq!(map["colon"], "spaced");
        assert_eq!(map["nl"], "a\nb");
        assert_eq!(map.len(), 8);
    }

    #[test]
    fn writes_java_escapes_and_round_trips() {
        let mut map = BTreeMap::new();
        map.insert("key one_2".to_string(), " {\"a\":\"\u{e9}\u{1F600}\"}\n#!=\\ end ".to_string());
        let text = String::from_utf8(format_properties(&map, "Nuvio desktop preferences")).unwrap();
        assert!(text.starts_with("#Nuvio desktop preferences"));
        assert!(text.contains("key\\ one_2=\\ {\"a\"\\:\"\\u00E9\\uD83D\\uDE00\"}\\n\\#\\!\\=\\\\ end "));
        assert_eq!(parse_properties(text.as_bytes()), map);
    }

    #[test]
    fn store_persists_scopes_profiles_and_rolls_back() {
        let storage = Storage::temporary().unwrap();
        let store = storage.store("nuvio_library");
        store.put_string(&profile_key("items", 1), Some("[1]"));
        store.put_string(&profile_key("items", 2), Some("[2]"));
        store.put_boolean("flag", true);
        store.put_float("volume", 1.0);
        store.put_string_set("set", &["a".to_string(), "b".to_string()]);
        let failed: Result<(), &str> = store.update(|edit| {
            edit.put_string("flag", Some("false"));
            Err("no")
        });
        assert!(failed.is_err());
        // A second instance reads the same file from disk.
        let reread = Store::new(storage.root_dir().join("nuvio_library.properties"));
        assert_eq!(reread.get_string("items_1").as_deref(), Some("[1]"));
        assert_eq!(reread.get_boolean("flag"), Some(true));
        assert_eq!(reread.get_string("volume").as_deref(), Some("1.0"));
        assert_eq!(reread.get_string_set("set"), Some(vec!["a".to_string(), "b".to_string()]));
        storage.clear_profile_data(1);
        assert_eq!(store.get_string("items_1"), None);
        assert_eq!(store.get_string("items_2").as_deref(), Some("[2]"));
        storage.wipe();
        assert_eq!(store.get_string("items_2"), None);
    }

    #[test]
    fn a_replacement_never_shows_the_cleared_file_and_rolls_back() {
        let storage = Storage::temporary().unwrap();
        let file = storage.root_dir().join("preferences.properties");
        let store = Store::new(file.clone());
        store.put_strings(&[("enabled_1", Some("true")), ("api_key_1", Some("saved"))]);
        let replaced: Result<(), ()> = store.update(|edit| {
            edit.remove("enabled_1");
            edit.remove("api_key_1");
            // Until the whole replacement is committed the file keeps the old values.
            assert_eq!(Store::new(file.clone()).get_string("api_key_1").as_deref(), Some("saved"));
            edit.put_string("enabled_1", Some("false"));
            edit.put_string("api_key_1", Some("saved"));
            Ok(())
        });
        assert!(replaced.is_ok());
        assert_eq!(Store::new(file.clone()).get_boolean("enabled_1"), Some(false));
        let failed: Result<(), &str> = store.update(|edit| {
            edit.remove("api_key_1");
            Err("Interrupted replacement")
        });
        assert!(failed.is_err());
        assert_eq!(store.get_string("api_key_1").as_deref(), Some("saved"));
        assert_eq!(Store::new(file).get_string("api_key_1").as_deref(), Some("saved"));
    }

    #[test]
    fn integration_keys_and_switches_survive_profile_round_trips_and_fresh_instances() {
        let storage = Storage::temporary().unwrap();
        let file = storage.root_dir().join("preferences.properties");
        let credentials = [
            "tmdb_api_key", "mdblist_api_key", "debrid_torbox_api_key", "debrid_premiumize_api_key",
            "debrid_real_debrid_api_key", "animeskip_client_id", "introdb_api_key",
        ];
        let switches = [
            "tmdb_enabled", "tmdb_use_credits", "mdblist_enabled", "mdblist_use_tomatoes", "debrid_enabled",
            "debrid_cloud_library_enabled", "animeskip_enabled", "skip_intro_enabled",
        ];
        let first = Store::new(file.clone());
        for key in credentials {
            first.put_string(&profile_key(key, 1), Some(&format!("profile-1-{key}")));
        }
        for key in switches {
            first.put_boolean(&profile_key(key, 1), true);
            // Profile 2 has no keys and explicitly disabled switches.
            first.put_boolean(&profile_key(key, 2), false);
        }
        for version in 0..3 {
            let next = Store::new(file.clone());
            for key in credentials {
                assert_eq!(next.get_string(&profile_key(key, 1)), Some(format!("profile-1-{key}")));
                assert_eq!(next.get_string(&profile_key(key, 2)), None);
            }
            for key in switches {
                assert_eq!(next.get_boolean(&profile_key(key, 1)), Some(true));
                assert_eq!(next.get_boolean(&profile_key(key, 2)), Some(false));
            }
            next.put_string("new_option_from_updated_app", Some(&format!("version-{version}")));
        }
        assert_eq!(fs::read_dir(storage.root_dir()).unwrap().count(), 1);
    }

    /// A folder where the file belongs makes every later save fail.
    fn block_saves(file: &Path) {
        let _ = fs::remove_file(file);
        fs::create_dir_all(file.join("in-the-way")).unwrap();
    }

    #[tokio::test]
    async fn a_failed_save_is_noted_and_an_update_is_taken_back() {
        let storage = Storage::temporary().unwrap();
        let store = storage.store("s");
        store.put_string("key", Some("old"));
        block_saves(&storage.root_dir().join("s.properties"));

        let (result, failed) = watch_writes(async {
            store.update(|edit| {
                edit.put_string("key", Some("new"));
                Ok::<_, ()>(())
            })
        })
        .await;
        assert_eq!((result, failed), (Ok(()), true));
        assert_eq!(store.get_string("key").as_deref(), Some("old"));

        let (_, failed) = watch_writes(async { store.put_string("other", Some("x")) }).await;
        assert!(failed);

        // Handled failures report nothing to the bridge call.
        let (saved, failed) = watch_writes(async { store.try_put_string("key", Some("new")) }).await;
        assert_eq!((saved, failed), (false, false));
        assert_eq!(store.get_string("key").as_deref(), Some("old"));
        let (_, failed) = watch_writes(async { quietly(|| store.remove("key")) }).await;
        assert!(!failed);
    }

    #[tokio::test]
    async fn a_bridge_call_that_could_not_save_answers_with_an_error() {
        let storage = Arc::new(Storage::temporary().unwrap());
        block_saves(&storage.root_dir().join("s.properties"));
        let bridge = crate::bridge::Bridge::new();
        let held = storage.clone();
        bridge.register("test.save", crate::bridge::MethodOptions::SERIAL, move |_, context| {
            let storage = held.clone();
            async move {
                // A new value each time: writing the same one again would not touch the disk.
                storage.store("s").put_string("key", Some(&context.id));
                Ok(serde_json::json!({}))
            }
        });
        let error = bridge.call("test.save", serde_json::json!({})).await.unwrap_err();
        assert_eq!((error.code.as_str(), error.message.as_str()), ("operation_failed", SAVE_FAILED_MESSAGE));

        let token = "0123456789abcdef0123456789abcdef";
        let port = bridge.start(token).await.unwrap();
        let answer: serde_json::Value = reqwest::Client::new()
            .post(format!("http://127.0.0.1:{port}/rpc"))
            .bearer_auth(token)
            .json(&serde_json::json!({ "id": "1", "method": "test.save", "params": {}, "epoch": bridge.epoch() }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(answer["error"]["message"], SAVE_FAILED_MESSAGE);
    }

    #[test]
    fn unchanged_operations_do_not_rewrite_the_store() {
        let storage = Storage::temporary().unwrap();
        let store = storage.store("s");
        let file = storage.root_dir().join("s.properties");
        store.put_string("key", Some("value"));
        fs::write(&file, "key=value\nsentinel=1\n").unwrap();
        store.put_string("key", Some("value"));
        store.remove("missing");
        store.remove_all(["also-missing"]);
        assert!(fs::read_to_string(&file).unwrap().contains("sentinel"));
        store.put_string("key", Some("updated"));
        assert!(!fs::read_to_string(&file).unwrap().contains("sentinel"));
    }

    #[test]
    fn profile_removal_keeps_other_profiles_and_wipe_keeps_one_store_per_file() {
        let storage = Storage::temporary().unwrap();
        let names = [
            "nuvio_library", "nuvio_watch_progress", "nuvio_search_history", "nuvio_autosync_settings", "nuvio_simkl_auth",
            "nuvio_mdblist_auth",
        ];
        for name in names {
            storage.store(name).put_strings(&[("key_3", Some("deleted")), ("key_2", Some("kept")), ("key_13", Some("kept"))]);
            storage.clear_profile_data(3);
            assert_eq!(storage.store(name).get_string("key_3"), None);
            assert_eq!(storage.store(name).get_string("key_2").as_deref(), Some("kept"));
            assert_eq!(storage.store(name).get_string("key_13").as_deref(), Some("kept"));
        }
        let before = storage.store("nuvio_wipe_test");
        storage.wipe();
        assert!(Arc::ptr_eq(&before, &storage.store("nuvio_wipe_test")));
    }
}
