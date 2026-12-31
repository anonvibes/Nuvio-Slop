//! core/poster: CustomPosterScreen, CustomPosterUrlRepository, CustomPosterUrlResolver, CustomPosterUrlStorage, CustomPosterOverlay.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::content::{MetaDetails, PersonDetail};
use crate::core::storage::profile_key;
use crate::core::{Core, StateFlow};
use crate::home::{MetaPreview, PosterShape};
use crate::servers::ServerItemRef;
use crate::watch::ContinueWatchingItem;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CustomPosterScreen {
    Home,
    ContinueWatching,
    Collections,
    Library,
    Search,
    Details,
}

impl CustomPosterScreen {
    pub const ALL: [CustomPosterScreen; 6] = [
        CustomPosterScreen::Home,
        CustomPosterScreen::ContinueWatching,
        CustomPosterScreen::Collections,
        CustomPosterScreen::Library,
        CustomPosterScreen::Search,
        CustomPosterScreen::Details,
    ];
    pub fn key(&self) -> &'static str {
        match self {
            CustomPosterScreen::Home => "home",
            CustomPosterScreen::ContinueWatching => "continue_watching",
            CustomPosterScreen::Collections => "collections",
            CustomPosterScreen::Library => "library",
            CustomPosterScreen::Search => "search",
            CustomPosterScreen::Details => "details",
        }
    }
    pub fn from_keys(keys: Option<&[String]>) -> BTreeSet<CustomPosterScreen> {
        match keys {
            None => Self::ALL.into_iter().collect(),
            Some(keys) => Self::ALL.into_iter().filter(|s| keys.iter().any(|k| k == s.key())).collect(),
        }
    }
    pub fn to_keys(screens: &BTreeSet<CustomPosterScreen>) -> Vec<String> {
        screens.iter().map(|s| s.key().to_string()).collect()
    }
}

/// Kotlin `CustomPosterUrlStorage` (desktop: store from CustomPosterUrlStorage.desktop.kt).
pub struct CustomPosterUrlStorage {
    core: Arc<Core>,
}

impl CustomPosterUrlStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    fn key(&self, name: &str) -> String {
        profile_key(name, self.core.app().account.profile_repository.active_profile_id())
    }
    fn store(&self) -> Arc<crate::core::storage::Store> {
        self.core.storage.store("nuvio_custom_poster_url")
    }
    pub fn load_pattern(&self) -> Option<String> {
        self.store().get_string(&self.key("custom_poster_url_pattern"))
    }
    pub fn save_pattern(&self, pattern: Option<&str>) {
        let value = pattern.map(str::trim).filter(|p| !p.is_empty());
        self.store().put_string(&self.key("custom_poster_url_pattern"), value);
    }
    pub fn load_enabled_screens(&self) -> Option<Vec<String>> {
        self.store().get_string_set(&self.key("custom_poster_enabled_screens"))
    }
    pub fn save_enabled_screens(&self, keys: Option<&[String]>) {
        let key = self.key("custom_poster_enabled_screens");
        match keys {
            None => {
                self.store().remove(&key);
            }
            Some(keys) => {
                self.store().put_string_set(&key, keys);
            }
        }
    }
}

/// Kotlin `object CustomPosterUrlRepository`.
pub struct CustomPosterUrlRepository {
    core: Arc<Core>,
    has_loaded: AtomicBool,
    pub storage: CustomPosterUrlStorage,
    pub pattern: StateFlow<String>,
    pub enabled_screens: StateFlow<BTreeSet<CustomPosterScreen>>,
}

impl CustomPosterUrlRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core: core.clone(),
            has_loaded: AtomicBool::new(false),
            storage: CustomPosterUrlStorage::new(core),
            pattern: StateFlow::new(String::new()),
            enabled_screens: StateFlow::new(CustomPosterScreen::ALL.into_iter().collect()),
        }
    }
    pub fn ensure_loaded(&self) {
        if self.has_loaded.load(Ordering::SeqCst) {
            return;
        }
        self.load_from_disk();
    }
    pub fn on_profile_changed(&self) {
        self.load_from_disk();
    }
    pub fn clear_local_state(&self) {
        self.has_loaded.store(false, Ordering::SeqCst);
        self.pattern.set(String::new());
        self.enabled_screens.set(CustomPosterScreen::ALL.into_iter().collect());
    }
    pub fn set_pattern(&self, pattern: &str) {
        self.ensure_loaded();
        let trimmed = pattern.trim().to_string();
        if self.pattern.value() == trimmed {
            return;
        }
        self.pattern.set(trimmed.clone());
        self.storage.save_pattern(Some(trimmed.as_str()).filter(|p| !p.is_empty()));
        self.core.app().home.home_repository.apply_current_settings();
    }
    pub fn clear_pattern(&self) {
        self.ensure_loaded();
        if self.pattern.value().trim().is_empty() {
            return;
        }
        self.pattern.set(String::new());
        self.storage.save_pattern(None);
        self.core.app().home.home_repository.apply_current_settings();
    }
    pub fn pattern_for_screen(&self, screen: CustomPosterScreen) -> String {
        self.ensure_loaded();
        if self.enabled_screens.with(|s| s.contains(&screen)) {
            self.pattern.value()
        } else {
            String::new()
        }
    }
    pub fn set_screen_enabled(&self, screen: CustomPosterScreen, enabled: bool) {
        self.ensure_loaded();
        let current = self.enabled_screens.value();
        let mut updated = current.clone();
        if enabled {
            updated.insert(screen);
        } else {
            updated.remove(&screen);
        }
        if updated == current {
            return;
        }
        self.enabled_screens.set(updated.clone());
        self.storage.save_enabled_screens(Some(&CustomPosterScreen::to_keys(&updated)));
        self.core.app().home.home_repository.apply_current_settings();
    }
    fn load_from_disk(&self) {
        self.has_loaded.store(true, Ordering::SeqCst);
        self.pattern.set(self.storage.load_pattern().unwrap_or_default().trim().to_string());
        self.enabled_screens.set(CustomPosterScreen::from_keys(self.storage.load_enabled_screens().as_deref()));
    }
}

/// Kotlin `CustomPosterUrlResolver.ContentIds`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContentIds {
    pub id: String,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<String>,
    pub tvdb_id: Option<String>,
    pub kitsu_id: Option<String>,
    pub anilist_id: Option<String>,
    pub mal_id: Option<String>,
    pub anidb_id: Option<String>,
}

struct Token {
    start: usize,
    end: usize,
    optional: bool,
    keys: Vec<String>,
}

const RPDB_DOMAINS: [&str; 4] = ["ratingposterdb.com", "aioratings.com", "top-posters.com", "btttr.cc"];

/// Kotlin `object CustomPosterUrlResolver`. (Kotlin also caches the parsed pattern; parsing is cheap here.)
pub struct CustomPosterUrlResolver;

impl CustomPosterUrlResolver {
    /// `shape` defaults to "poster" in Kotlin.
    pub fn resolve(pattern: &str, ids: &ContentIds, r#type: &str, shape: &str) -> Option<String> {
        if pattern.trim().is_empty() || ServerItemRef::is_server_id(Some(&ids.id)) {
            return None;
        }
        let decoded = decode_pattern_placeholders(pattern);
        let tokens = scan_tokens(&decoded);
        if tokens.is_empty() {
            return Some(decoded);
        }
        if RPDB_DOMAINS.iter().any(|d| decoded.contains(d)) {
            resolve_rpdb_with_fallback(&decoded, &tokens, ids, r#type, shape)
        } else {
            fill(&decoded, &tokens, ids, r#type, shape)
        }
    }

    pub fn extract_ids(meta_id: &str, explicit_imdb_id: Option<&str>) -> ContentIds {
        let mut ids = ContentIds { id: meta_id.to_string(), ..Default::default() };
        let strip = |p: &str| meta_id.strip_prefix(p).map(str::to_string);
        if meta_id.starts_with("tt") {
            ids.imdb_id = Some(meta_id.to_string());
        } else if let Some(v) = strip("tmdb:") {
            ids.tmdb_id = Some(v);
        } else if let Some(v) = strip("tvdb:") {
            ids.tvdb_id = Some(v);
        } else if let Some(v) = strip("kitsu:") {
            ids.kitsu_id = Some(v);
        } else if let Some(v) = strip("anilist:") {
            ids.anilist_id = Some(v);
        } else if let Some(v) = strip("mal:") {
            ids.mal_id = Some(v);
        } else if let Some(v) = strip("anidb:") {
            ids.anidb_id = Some(v);
        }
        if let Some(imdb) = explicit_imdb_id.filter(|v| !v.trim().is_empty()) {
            ids.imdb_id = Some(imdb.to_string());
        }
        ids
    }
}

fn fill(decoded: &str, tokens: &[Token], ids: &ContentIds, content_type: &str, shape: &str) -> Option<String> {
    let (raw_id, raw_id_type) = extract_raw_id_and_type(ids);
    let typed_id = format_typed_id(&raw_id, &raw_id_type, content_type);
    // None means the key is not a known placeholder and must be left as written.
    let lookup = |key: &str| -> Option<String> {
        let or_empty = |v: &Option<String>| v.clone().unwrap_or_default();
        Some(match key {
            "id" => ids.id.clone(),
            "id_type" => raw_id_type.clone(),
            "typed_id" => typed_id.clone(),
            "type" => content_type.to_string(),
            "shape" => shape.to_string(),
            "imdb_id" => or_empty(&ids.imdb_id),
            "tmdb_id" => or_empty(&ids.tmdb_id),
            "tvdb_id" => or_empty(&ids.tvdb_id),
            "kitsu_id" => or_empty(&ids.kitsu_id),
            "anilist_id" => or_empty(&ids.anilist_id),
            "mal_id" => or_empty(&ids.mal_id),
            "anidb_id" => or_empty(&ids.anidb_id),
            _ => return None,
        })
    };
    let mut url = String::with_capacity(decoded.len() + 8);
    let mut cursor = 0;
    for token in tokens {
        url.push_str(&decoded[cursor..token.start]);
        if token.keys.len() > 1 {
            let value = token.keys.iter().filter_map(|k| lookup(k)).find(|v| !v.is_empty())?;
            url.push_str(&value);
        } else {
            match lookup(&token.keys[0]) {
                None => url.push_str(&decoded[token.start..token.end]),
                Some(value) => {
                    if value.is_empty() && !token.optional {
                        return None;
                    }
                    url.push_str(&value);
                }
            }
        }
        cursor = token.end;
    }
    url.push_str(&decoded[cursor..]);
    Some(url)
}

fn scan_tokens(decoded: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < decoded.len() {
        let Some(open) = decoded[index..].find('{').map(|i| i + index) else { break };
        let Some(close) = decoded[open + 1..].find('}').map(|i| i + open + 1) else { break };
        match parse_token(decoded, open, close) {
            Some(token) => {
                tokens.push(token);
                index = close + 1;
            }
            None => index = open + 1,
        }
    }
    tokens
}

fn parse_token(decoded: &str, open: usize, close: usize) -> Option<Token> {
    let optional = decoded.as_bytes()[close - 1] == b'?';
    let name_end = if optional { close - 1 } else { close };
    if name_end <= open + 1 {
        return None;
    }
    let mut keys = Vec::new();
    for part in decoded[open + 1..name_end].split('|') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
            return None;
        }
        keys.push(part.to_string());
    }
    Some(Token { start: open, end: close + 1, optional, keys })
}

fn extract_raw_id_and_type(ids: &ContentIds) -> (String, String) {
    let meta_id = &ids.id;
    if meta_id.starts_with("tt") {
        (meta_id.clone(), "imdb".into())
    } else if let Some((prefix, raw)) = meta_id.split_once(':') {
        (raw.to_string(), prefix.to_string())
    } else {
        (meta_id.clone(), "unknown".into())
    }
}

fn format_typed_id(raw_id: &str, id_type: &str, content_type: &str) -> String {
    if id_type == "tmdb" || id_type == "tvdb" {
        let prefix = if content_type == "movie" { "movie" } else { "series" };
        return format!("{prefix}-{raw_id}");
    }
    raw_id.to_string()
}

fn decode_pattern_placeholders(pattern: &str) -> String {
    if !pattern.contains('%') {
        return pattern.to_string();
    }
    let mut out = pattern.to_string();
    for (from, to) in [("%7B", "{"), ("%7D", "}"), ("%7C", "|")] {
        out = out.replace(from, to).replace(&from.to_ascii_lowercase(), to);
    }
    out
}

fn resolve_rpdb_with_fallback(pattern: &str, tokens: &[Token], ids: &ContentIds, content_type: &str, shape: &str) -> Option<String> {
    if let Some(direct) = fill(pattern, tokens, ids, content_type, shape) {
        return Some(direct);
    }
    let type_prefix = if content_type == "movie" { "movie" } else { "series" };
    let present = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    let (imdb, tmdb, tvdb) = (present(&ids.imdb_id), present(&ids.tmdb_id), present(&ids.tvdb_id));
    let mut fallbacks: Vec<String> = Vec::new();
    if pattern.contains("{imdb_id}") {
        if let Some(t) = &tmdb {
            fallbacks.push(pattern.replace("/imdb/", "/tmdb/").replace("{imdb_id}", &format!("{type_prefix}-{t}")));
        }
        if let Some(t) = &tvdb {
            fallbacks.push(pattern.replace("/imdb/", "/tvdb/").replace("{imdb_id}", &format!("{type_prefix}-{t}")));
        }
    } else if pattern.contains("{tmdb_id}") {
        if let Some(i) = &imdb {
            fallbacks.push(
                pattern
                    .replace("/tmdb/", "/imdb/")
                    .replace("{type}-{tmdb_id}", i)
                    .replace(&format!("{type_prefix}-{{tmdb_id}}"), i)
                    .replace("{tmdb_id}", i),
            );
        }
        if let Some(t) = &tvdb {
            fallbacks.push(pattern.replace("/tmdb/", "/tvdb/").replace("{tmdb_id}", t));
        }
    } else if pattern.contains("{tvdb_id}") {
        if let Some(i) = &imdb {
            fallbacks.push(
                pattern
                    .replace("/tvdb/", "/imdb/")
                    .replace("{type}-{tvdb_id}", i)
                    .replace(&format!("{type_prefix}-{{tvdb_id}}"), i)
                    .replace("{tvdb_id}", i),
            );
        }
        if let Some(t) = &tmdb {
            fallbacks.push(pattern.replace("/tvdb/", "/tmdb/").replace("{tvdb_id}", t));
        }
    }
    fallbacks.iter().find_map(|fb| fill(fb, &scan_tokens(fb), ids, content_type, shape))
}

// CustomPosterOverlay.kt (extension functions -> free functions)

fn content_type_for(value: &str) -> &'static str {
    if value.eq_ignore_ascii_case("movie") {
        "movie"
    } else {
        "series"
    }
}

pub fn with_custom_poster_url(item: &MetaPreview, pattern: &str) -> MetaPreview {
    if pattern.trim().is_empty() {
        return item.clone();
    }
    let ids = CustomPosterUrlResolver::extract_ids(&item.id, None);
    let content_type = content_type_for(&item.r#type);
    let supports_shape = pattern.contains("{shape}");
    if !supports_shape && item.poster_shape != PosterShape::Poster {
        return item.clone();
    }
    let shape = match (supports_shape, item.poster_shape) {
        (true, PosterShape::Landscape) => "landscape",
        (true, PosterShape::Square) => "square",
        _ => "poster",
    };
    let poster = CustomPosterUrlResolver::resolve(pattern, &ids, content_type, shape);
    let landscape = if supports_shape {
        CustomPosterUrlResolver::resolve(pattern, &ids, content_type, "landscape")
    } else {
        None
    };
    if poster.is_none() && landscape.is_none() {
        return item.clone();
    }
    MetaPreview {
        poster: poster.or_else(|| item.poster.clone()),
        raw_poster_url: item.raw_poster_url.clone().or_else(|| item.poster.clone()),
        landscape_poster: landscape.or_else(|| item.landscape_poster.clone()),
        raw_landscape_poster_url: if item.raw_poster_url.is_none() {
            item.landscape_poster.clone()
        } else {
            item.raw_landscape_poster_url.clone()
        },
        ..item.clone()
    }
}

pub fn reapply_custom_poster_url(item: &MetaPreview, pattern: &str) -> MetaPreview {
    let restored = if item.raw_poster_url.is_some() {
        MetaPreview {
            poster: item.raw_poster_url.clone(),
            landscape_poster: item.raw_landscape_poster_url.clone(),
            ..item.clone()
        }
    } else {
        item.clone()
    };
    if pattern.trim().is_empty() {
        return restored;
    }
    with_custom_poster_url(&restored, pattern)
}

pub fn reapply_custom_poster_urls(items: &[MetaPreview], pattern: &str) -> Vec<MetaPreview> {
    items.iter().map(|i| reapply_custom_poster_url(i, pattern)).collect()
}

pub fn with_custom_poster_urls(items: &[MetaPreview], pattern: &str) -> Vec<MetaPreview> {
    items.iter().map(|i| with_custom_poster_url(i, pattern)).collect()
}

pub fn continue_watching_with_custom_poster_url(item: &ContinueWatchingItem, pattern: &str) -> ContinueWatchingItem {
    if pattern.trim().is_empty() {
        return item.clone();
    }
    let ids = CustomPosterUrlResolver::extract_ids(&item.parent_meta_id, None);
    let content_type = content_type_for(&item.parent_meta_type);
    let poster = CustomPosterUrlResolver::resolve(pattern, &ids, content_type, "poster");
    let landscape = if pattern.contains("{shape}") {
        CustomPosterUrlResolver::resolve(pattern, &ids, content_type, "landscape")
    } else {
        None
    };
    if poster.is_none() && landscape.is_none() {
        return item.clone();
    }
    let mut out = item.clone();
    if item.image_url == item.poster && poster.is_some() {
        out.image_url = poster.clone();
    }
    out.raw_poster_url = item.raw_poster_url.clone().or_else(|| item.poster.clone());
    if landscape.is_some() {
        out.raw_background_url = item.raw_background_url.clone().or_else(|| item.background.clone());
    }
    out.poster = poster.or_else(|| item.poster.clone());
    out.background = landscape.or_else(|| item.background.clone());
    out
}

pub fn continue_watching_with_custom_poster_urls(items: &[ContinueWatchingItem], pattern: &str) -> Vec<ContinueWatchingItem> {
    items.iter().map(|i| continue_watching_with_custom_poster_url(i, pattern)).collect()
}

pub fn meta_details_with_custom_poster_urls(details: &MetaDetails, pattern: &str) -> MetaDetails {
    if pattern.trim().is_empty() {
        return details.clone();
    }
    MetaDetails {
        more_like_this: with_custom_poster_urls(&details.more_like_this, pattern),
        collection_items: with_custom_poster_urls(&details.collection_items, pattern),
        ..details.clone()
    }
}

pub fn person_detail_with_custom_poster_urls(person: &PersonDetail, pattern: &str) -> PersonDetail {
    if pattern.trim().is_empty() {
        return person.clone();
    }
    PersonDetail {
        movie_credits: with_custom_poster_urls(&person.movie_credits, pattern),
        tv_credits: with_custom_poster_urls(&person.tv_credits, pattern),
        ..person.clone()
    }
}

#[cfg(test)]
#[path = "poster_tests.rs"]
mod tests;
