//! Port of StreamBadgeRules.kt, StreamBadgePresentation.kt, StreamBadgeSettingsRepository.kt (+Storage).
//! BadgeImageLoader.kt and StreamBadgeChip.kt are drawing only and are not engine work.
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::core::{Core, StateFlow};
use super::stream_auto_play::PatternRegex;
use super::stream_models::{AddonStreamGroup, StreamBadge, StreamItem};

pub const STREAM_BADGE_IMPORT_LIMIT: usize = 3;

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct StreamBadgeRules { #[serde(default)] pub imports: Vec<StreamBadgeImport> }

impl StreamBadgeRules {
    pub fn has_import(&self) -> bool { !self.imports.is_empty() }
    pub fn active_import(&self) -> Option<&StreamBadgeImport> {
        self.imports.iter().find(|i| i.is_active).or_else(|| self.imports.first())
    }
    pub fn enabled_filter_count(&self) -> usize { self.active_import().map_or(0, StreamBadgeImport::enabled_filter_count) }

    pub fn normalized(&self) -> Self {
        let mut out: Vec<StreamBadgeImport> = Vec::new();
        for import in &self.imports {
            let url = import.source_url.trim();
            if url.is_empty() || import.filters.is_empty() { continue; }
            let next = StreamBadgeImport { source_url: url.to_string(), ..import.clone() };
            match out.iter().position(|i| same_url(&i.source_url, url)) {
                Some(index) => out[index] = next,
                None if out.len() < STREAM_BADGE_IMPORT_LIMIT => out.push(next),
                None => {}
            }
        }
        if !out.is_empty() {
            let active = out.iter().position(|i| i.is_active).unwrap_or(0);
            for (index, import) in out.iter_mut().enumerate() {
                import.is_active = index == active;
            }
        }
        Self { imports: out }
    }

    pub fn upsert(&self, import: StreamBadgeImport, activate: bool) -> Self {
        let url = import.source_url.trim().to_string();
        if url.is_empty() { return self.normalized(); }
        let next = StreamBadgeImport { source_url: url.clone(), is_active: activate, ..import };
        let exists = self.imports.iter().any(|i| same_url(&i.source_url, &url));
        let mut list: Vec<StreamBadgeImport> = self.imports.iter()
            .map(|i| if same_url(&i.source_url, &url) { next.clone() } else { i.clone() })
            .collect();
        if !exists { list.push(next); }
        if activate {
            for i in &mut list { i.is_active = same_url(&i.source_url, &url); }
        }
        Self { imports: list }.normalized()
    }

    pub fn set_active_source(&self, source_url: &str) -> Self {
        let url = source_url.trim();
        if url.is_empty() || !self.imports.iter().any(|i| same_url(&i.source_url, url)) { return self.normalized(); }
        let imports = self.imports.iter()
            .map(|i| StreamBadgeImport { is_active: same_url(&i.source_url, url), ..i.clone() })
            .collect();
        Self { imports }.normalized()
    }

    pub fn for_player(&self, source_url: &str) -> Self {
        if source_url.trim().is_empty() { self.normalized() } else { self.set_active_source(source_url) }
    }

    pub fn remove_source(&self, source_url: &str) -> Self {
        let url = source_url.trim();
        Self { imports: self.imports.iter().filter(|i| !same_url(&i.source_url, url)).cloned().collect() }.normalized()
    }
}

fn same_url(a: &str, b: &str) -> bool { a.to_lowercase() == b.to_lowercase() }
fn default_true() -> bool { true }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamBadgeImport {
    #[serde(default)] pub source_url: String,
    #[serde(default)] pub filters: Vec<StreamBadgeFilter>,
    #[serde(default)] pub groups: Vec<StreamBadgeGroup>,
    #[serde(default = "default_true")] pub is_active: bool,
}
impl StreamBadgeImport {
    pub fn enabled_filter_count(&self) -> usize { self.filters.iter().filter(|f| f.is_enabled).count() }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamBadgeFilter {
    #[serde(default)] pub id: String,
    #[serde(default)] pub group_id: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub pattern: String,
    #[serde(default, rename = "imageURL")] pub image_url: String,
    #[serde(default = "default_true")] pub is_enabled: bool,
    #[serde(default)] pub tag_color: String,
    #[serde(default)] pub tag_style: String,
    #[serde(default)] pub text_color: String,
    #[serde(default)] pub border_color: String,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamBadgeGroup {
    #[serde(default)] pub id: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub color: String,
    #[serde(default = "default_true")] pub is_expanded: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StreamBadgeImportResult {
    Success { rules: StreamBadgeRules },
    Error { message: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FilterPayload {
    id: Option<String>,
    group_id: Option<String>,
    name: Option<String>,
    pattern: Option<String>,
    #[serde(rename = "imageURL")]
    image_url: Option<String>,
    is_enabled: Option<bool>,
    tag_color: Option<String>,
    tag_style: Option<String>,
    text_color: Option<String>,
    border_color: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupPayload { id: Option<String>, name: Option<String>, color: Option<String>, is_expanded: Option<bool> }

#[derive(Deserialize)]
struct BadgePayload {
    #[serde(default)] filters: Vec<FilterPayload>,
    #[serde(default)] groups: Vec<GroupPayload>,
}

/// Kotlin `object StreamBadgeRulesParser`.
pub fn parse_stream_badge_import(source_url: &str, payload: &str) -> Result<StreamBadgeImport, String> {
    let decoded: BadgePayload = serde_json::from_str(payload).map_err(|e| format!("Invalid badge JSON: {e}"))?;
    let filters: Vec<StreamBadgeFilter> = decoded.filters.into_iter().filter_map(|f| {
        let name = f.name.unwrap_or_default().trim().to_string();
        let pattern = f.pattern.unwrap_or_default().trim().to_string();
        if name.is_empty() || pattern.is_empty() { return None; }
        Some(StreamBadgeFilter {
            id: f.id.unwrap_or_default(),
            group_id: f.group_id.unwrap_or_default(),
            name,
            pattern,
            image_url: f.image_url.unwrap_or_default(),
            is_enabled: f.is_enabled.unwrap_or(true),
            tag_color: f.tag_color.unwrap_or_default(),
            tag_style: f.tag_style.unwrap_or_default(),
            text_color: f.text_color.unwrap_or_default(),
            border_color: f.border_color.unwrap_or_default(),
        })
    }).collect();
    if filters.is_empty() { return Err("Badge import did not contain any usable filters.".into()); }
    let groups = decoded.groups.into_iter().map(|g| StreamBadgeGroup {
        id: g.id.unwrap_or_default(),
        name: g.name.unwrap_or_default(),
        color: g.color.unwrap_or_default(),
        is_expanded: g.is_expanded.unwrap_or(true),
    }).collect();
    Ok(StreamBadgeImport { source_url: source_url.trim().to_string(), filters, groups, is_active: true })
}

#[derive(Clone)]
pub struct CompiledStreamBadgeFilter {
    pub badge: StreamBadge,
    regex: Arc<PatternRegex>,
    pub group_id: String,
}

fn dedupe_key(badge: &StreamBadge) -> String {
    if badge.image_url.trim().is_empty() { badge.name.to_lowercase() } else { badge.image_url.to_lowercase() }
}

static WHITESPACE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[ \t\n\x0B\x0C\r]+").expect("whitespace"));
fn squash(text: &str) -> String { WHITESPACE.replace_all(text, " ").into_owned() }

fn distinct_badges<'a>(badges: impl Iterator<Item = &'a StreamBadge>) -> Vec<StreamBadge> {
    let mut seen = HashSet::new();
    badges.filter(|b| seen.insert(dedupe_key(b))).cloned().collect()
}

/// Kotlin `object StreamBadgeMatcher`.
pub struct StreamBadgeMatcher;
impl StreamBadgeMatcher {
    pub fn compile(rules: &StreamBadgeRules) -> Vec<CompiledStreamBadgeFilter> {
        if !rules.has_import() { return Vec::new(); }
        rules.normalized().imports.iter().filter(|i| i.is_active).flat_map(|import| {
            import.filters.iter().filter_map(|f| {
                if !f.is_enabled || f.name.trim().is_empty() || f.pattern.trim().is_empty() { return None; }
                let regex = PatternRegex::new(&f.pattern, false)?;
                Some(CompiledStreamBadgeFilter {
                    badge: StreamBadge {
                        name: f.name.clone(),
                        image_url: f.image_url.clone(),
                        tag_color: f.tag_color.clone(),
                        tag_style: f.tag_style.clone(),
                        text_color: f.text_color.clone(),
                        border_color: f.border_color.clone(),
                    },
                    regex: Arc::new(regex),
                    group_id: f.group_id.clone(),
                })
            })
        }).collect()
    }

    pub fn matched_badges(stream: &StreamItem, filters: &[CompiledStreamBadgeFilter]) -> Vec<StreamBadge> {
        if filters.is_empty() { return Vec::new(); }
        Self::matched_badges_for(&Self::badge_match_candidates(stream), filters)
    }

    /// Kotlin `matchedBadges(candidates, filters)`.
    pub fn matched_badges_for(candidates: &[String], filters: &[CompiledStreamBadgeFilter]) -> Vec<StreamBadge> {
        if filters.is_empty() || candidates.is_empty() { return Vec::new(); }
        let normalized: Vec<String> = candidates.iter().map(|c| squash(c)).collect();
        distinct_badges(filters.iter().filter(|f| normalized.iter().any(|c| f.regex.is_match(c))).map(|f| &f.badge))
    }

    /// Two-phase badge matching for the player.
    pub fn matched_player_badges(
        playback_candidate: Option<&str>,
        meta_candidates: &[String],
        filters: &[CompiledStreamBadgeFilter],
    ) -> Vec<StreamBadge> {
        if filters.is_empty() { return Vec::new(); }
        let playback = playback_candidate.map(squash);
        let meta: Vec<String> = meta_candidates.iter().map(|c| squash(c)).collect();
        let hits: Vec<bool> = filters.iter().map(|f| playback.as_deref().is_some_and(|p| f.regex.is_match(p))).collect();
        let covered: HashSet<&str> = filters.iter().zip(&hits)
            .filter(|(f, hit)| **hit && !f.group_id.trim().is_empty())
            .map(|(f, _)| f.group_id.as_str())
            .collect();
        distinct_badges(filters.iter().zip(&hits).filter(|(f, hit)| {
            **hit || ((f.group_id.trim().is_empty() || !covered.contains(f.group_id.as_str()))
                && meta.iter().any(|c| f.regex.is_match(c)))
        }).map(|(f, _)| &f.badge))
    }

    pub fn badge_match_candidates(stream: &StreamItem) -> Vec<String> {
        let resolve = stream.client_resolve.as_ref();
        let raw = resolve.and_then(|r| r.stream.as_ref()).and_then(|s| s.raw.as_ref());
        let parsed = raw.and_then(|r| r.parsed.as_ref());
        let all: Vec<Option<String>> = vec![
            raw.and_then(|r| r.filename.clone()),
            resolve.and_then(|r| r.filename.clone()),
            stream.behavior_hints.filename.clone(),
            stream.debrid_cache_status.as_ref().and_then(|s| s.cached_name.clone()),
            raw.and_then(|r| r.torrent_name.clone()),
            resolve.and_then(|r| r.torrent_name.clone()),
            stream.name.clone(),
            stream.title.clone(),
            stream.description.clone(),
            parsed.and_then(|p| p.raw_title.clone()),
            parsed.and_then(|p| p.parsed_title.clone()),
            parsed.and_then(|p| p.resolution.clone()),
            parsed.and_then(|p| p.quality.clone()),
            parsed.and_then(|p| p.codec.clone()),
            parsed.and_then(|p| p.edition.clone()),
            parsed.map(|p| p.audio.join(" ")),
            parsed.map(|p| p.channels.join(" ")),
            parsed.map(|p| p.hdr.join(" ")),
            parsed.and_then(|p| p.group.clone()),
            stream.source_name.clone(),
            Some(stream.addon_name.clone()),
        ];
        let mut out: Vec<String> = Vec::new();
        for value in all.into_iter().flatten() {
            let value = squash(&value).trim().to_string();
            if !value.is_empty() && !out.contains(&value) { out.push(value); }
        }
        if out.len() > 1 {
            let joined = out.join(" ");
            out.push(joined);
        }
        out
    }
}

type FilterCache = Option<(StreamBadgeRules, Vec<CompiledStreamBadgeFilter>)>;
static FILTER_CACHE: Lazy<Mutex<FilterCache>> = Lazy::new(|| Mutex::new(None));

/// Each addon group is presented on its own with the same rules, so their regexes are compiled once.
fn compiled_filters(rules: &StreamBadgeRules) -> Vec<CompiledStreamBadgeFilter> {
    let mut cache = FILTER_CACHE.lock();
    if let Some((cached, filters)) = cache.as_ref() {
        if cached == rules { return filters.clone(); }
    }
    let filters = StreamBadgeMatcher::compile(rules);
    *cache = Some((rules.clone(), filters.clone()));
    filters
}

/// Kotlin `object StreamBadgePresentation`.
pub struct StreamBadgePresentation;
impl StreamBadgePresentation {
    pub fn apply(groups: &[AddonStreamGroup], rules: &StreamBadgeRules) -> Vec<AddonStreamGroup> {
        let filters = compiled_filters(rules);
        if filters.is_empty() { return groups.to_vec(); }
        groups.iter().map(|group| {
            let mut group = group.clone();
            for stream in &mut group.streams {
                let matched = StreamBadgeMatcher::matched_badges(stream, &filters);
                if matched.is_empty() { continue; }
                if stream.badges.is_empty() {
                    stream.badges = matched;
                } else {
                    let mut seen: HashSet<String> = stream.badges.iter().map(dedupe_key).collect();
                    stream.badges.extend(matched.into_iter().filter(|b| seen.insert(dedupe_key(b))));
                }
            }
            group
        }).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StreamBackgroundMode { #[default] Normal, Cinematic }
impl StreamBackgroundMode {
    pub fn name(self) -> &'static str { match self { Self::Normal => "Normal", Self::Cinematic => "Cinematic" } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StreamBadgePlacement { TOP, #[default] BOTTOM }
impl StreamBadgePlacement {
    pub fn name(self) -> &'static str { match self { Self::TOP => "TOP", Self::BOTTOM => "BOTTOM" } }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StreamBadgeSettingsUiState {
    pub rules: StreamBadgeRules,
    pub show_file_size_badges: bool,
    pub show_addon_logo: bool,
    pub show_in_player: bool,
    pub player_badge_source: String,
    pub badge_placement: StreamBadgePlacement,
    pub background_mode: StreamBackgroundMode,
}
impl Default for StreamBadgeSettingsUiState {
    fn default() -> Self {
        Self { rules: StreamBadgeRules::default(), show_file_size_badges: true, show_addon_logo: false, show_in_player: false,
            player_badge_source: String::new(), badge_placement: StreamBadgePlacement::BOTTOM, background_mode: StreamBackgroundMode::Normal }
    }
}

// StreamBadgeSettingsStorage.desktop.kt
const STORE: &str = "nuvio_stream_badge_settings";
const LEGACY_STORE: &str = "nuvio_debrid_settings";
const RULES_KEY: &str = "stream_badge_rules";
const FILE_SIZE_KEY: &str = "show_file_size_badges";
const ADDON_LOGO_KEY: &str = "show_addon_logo";
const IN_PLAYER_KEY: &str = "show_badges_in_player";
const PLAYER_SOURCE_KEY: &str = "player_badge_source";
const BACKGROUND_KEY: &str = "stream_background_mode";
const PLACEMENT_KEY: &str = "stream_badge_placement";
const LEGACY_RULES_KEY: &str = "debrid_stream_badge_rules";
/// Order matters: sync compares the payload as text. The bool says whether the value is text.
const SYNC_KEYS: [(&str, bool); 6] = [(RULES_KEY, true), (FILE_SIZE_KEY, false), (IN_PLAYER_KEY, false),
    (PLAYER_SOURCE_KEY, true), (BACKGROUND_KEY, true), (PLACEMENT_KEY, true)];

pub struct StreamBadgeSettingsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<StreamBadgeSettingsUiState>,
    has_loaded: AtomicBool,
}

impl StreamBadgeSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(StreamBadgeSettingsUiState::default()), has_loaded: AtomicBool::new(false) }
    }
    pub fn ensure_loaded(&self) {
        if self.has_loaded.load(Ordering::SeqCst) { return; }
        self.load_from_disk();
    }
    pub fn on_profile_changed(&self) { self.load_from_disk(); }
    pub fn clear_local_state(&self) {
        self.has_loaded.store(false, Ordering::SeqCst);
        self.ui_state.set(StreamBadgeSettingsUiState::default());
    }
    pub fn snapshot(&self) -> StreamBadgeRules {
        self.ensure_loaded();
        self.ui_state.with(|s| s.rules.clone())
    }

    pub async fn import_stream_badge_rules_from_url(&self, url: &str) -> StreamBadgeImportResult {
        self.ensure_loaded();
        let url = url.trim();
        let error = |message: &str| StreamBadgeImportResult::Error { message: message.to_string() };
        if url.is_empty() { return error("Enter a badge JSON URL."); }
        let lower = url.to_lowercase();
        if !lower.starts_with("https://") && !lower.starts_with("http://") {
            return error("Badge URL must start with http:// or https://.");
        }
        let current = self.ui_state.with(|s| s.rules.normalized());
        let existing = current.imports.iter().any(|i| same_url(&i.source_url, url));
        if !existing && current.imports.len() >= STREAM_BADGE_IMPORT_LIMIT {
            return error(&format!("You can import up to {STREAM_BADGE_IMPORT_LIMIT} badge URLs."));
        }
        let payload = match crate::content::http_get_text(&self.core, url).await {
            Ok(payload) => payload,
            Err(e) => return error(&e.to_string()),
        };
        match parse_stream_badge_import(url, &payload) {
            Ok(import) => {
                let next = current.upsert(import, true);
                self.save_and_publish(next.clone());
                StreamBadgeImportResult::Success { rules: next }
            }
            Err(message) => error(&message),
        }
    }

    pub fn set_active_stream_badge_rules_source(&self, source_url: &str) {
        self.ensure_loaded();
        let current = self.ui_state.with(|s| s.rules.normalized());
        let next = current.set_active_source(source_url);
        if next != current { self.save_and_publish(next); }
    }
    pub fn delete_stream_badge_rules_source(&self, source_url: &str) {
        self.ensure_loaded();
        let current = self.ui_state.with(|s| s.rules.normalized());
        let next = current.remove_source(source_url);
        if next != current { self.save_and_publish(next); }
    }
    pub fn set_show_file_size_badges(&self, enabled: bool) {
        self.ensure_loaded();
        if self.ui_state.with(|s| s.show_file_size_badges) == enabled { return; }
        self.save_boolean(FILE_SIZE_KEY, enabled);
        self.ui_state.update(|s| StreamBadgeSettingsUiState { show_file_size_badges: enabled, ..s.clone() });
    }
    pub fn set_show_addon_logo(&self, enabled: bool) {
        self.ensure_loaded();
        if self.ui_state.with(|s| s.show_addon_logo) == enabled { return; }
        self.save_boolean(ADDON_LOGO_KEY, enabled);
        self.ui_state.update(|s| StreamBadgeSettingsUiState { show_addon_logo: enabled, ..s.clone() });
    }
    pub fn set_show_in_player(&self, enabled: bool) {
        self.ensure_loaded();
        if self.ui_state.with(|s| s.show_in_player) == enabled { return; }
        self.save_boolean(IN_PLAYER_KEY, enabled);
        self.ui_state.update(|s| StreamBadgeSettingsUiState { show_in_player: enabled, ..s.clone() });
    }
    pub fn set_player_badge_source(&self, source: &str) {
        self.ensure_loaded();
        if self.ui_state.with(|s| s.player_badge_source == source) { return; }
        self.save_string(PLAYER_SOURCE_KEY, source);
        self.ui_state.update(|s| StreamBadgeSettingsUiState { player_badge_source: source.to_string(), ..s.clone() });
    }
    pub fn set_badge_placement(&self, placement: StreamBadgePlacement) {
        self.ensure_loaded();
        if self.ui_state.with(|s| s.badge_placement) == placement { return; }
        self.save_string(PLACEMENT_KEY, placement.name());
        self.ui_state.update(|s| StreamBadgeSettingsUiState { badge_placement: placement, ..s.clone() });
    }
    pub fn set_background_mode(&self, mode: StreamBackgroundMode) {
        self.ensure_loaded();
        if self.ui_state.with(|s| s.background_mode) == mode { return; }
        self.save_string(BACKGROUND_KEY, &mode.name().to_lowercase());
        self.ui_state.update(|s| StreamBadgeSettingsUiState { background_mode: mode, ..s.clone() });
    }

    /// Kotlin `StreamBadgeSettingsStorage.exportToSyncPayload()`.
    pub fn export_to_sync_payload(&self) -> Map<String, Value> {
        let store = self.core.storage.store(STORE);
        let mut out = Map::new();
        for (key, is_text) in SYNC_KEYS {
            let scoped = self.key(key);
            let value = if is_text {
                store.get_string(&scoped).map(|v| crate::account::sync::encode_sync_string(&v))
            } else {
                store.get_boolean(&scoped).map(crate::account::sync::encode_sync_boolean)
            };
            if let Some(value) = value { out.insert(key.to_string(), value); }
        }
        out
    }

    /// Kotlin `StreamBadgeSettingsStorage.replaceFromSyncPayload(payload)`.
    pub fn replace_from_sync_payload(&self, payload: &Map<String, Value>) {
        let entries: Vec<(String, Option<String>, Option<bool>)> = SYNC_KEYS.iter().map(|(key, is_text)| {
            let text = if *is_text { crate::account::sync::decode_sync_string(payload, key) } else { None };
            let flag = if *is_text { None } else { crate::account::sync::decode_sync_boolean(payload, key) };
            (self.key(key), text, flag)
        }).collect();
        let _ = self.core.storage.store(STORE).update(|edit| {
            for (key, text, flag) in &entries {
                edit.remove(key);
                if let Some(text) = text { edit.put_string(key, Some(text)); }
                if let Some(flag) = flag { edit.put_boolean(key, *flag); }
            }
            Ok::<_, std::convert::Infallible>(())
        });
    }

    fn key(&self, base: &str) -> String {
        crate::core::storage::profile_key(base, self.core.app().account.profile_repository.active_profile_id())
    }
    fn load_string(&self, key: &str) -> Option<String> { self.core.storage.store(STORE).get_string(&self.key(key)) }
    fn load_boolean(&self, key: &str) -> Option<bool> { self.core.storage.store(STORE).get_boolean(&self.key(key)) }
    fn save_string(&self, key: &str, value: &str) { self.core.storage.store(STORE).put_string(&self.key(key), Some(value)); }
    fn save_boolean(&self, key: &str, value: bool) { self.core.storage.store(STORE).put_boolean(&self.key(key), value); }

    fn load_from_disk(&self) {
        self.has_loaded.store(true, Ordering::SeqCst);
        let stored = parse_stored_rules(self.load_string(RULES_KEY).as_deref());
        let legacy_store = self.core.storage.store(LEGACY_STORE);
        let legacy = if stored.is_none() {
            parse_stored_rules(legacy_store.get_string(&self.key(LEGACY_RULES_KEY)).as_deref())
        } else {
            None
        };
        let background = self.load_string(BACKGROUND_KEY).and_then(|v| {
            [StreamBackgroundMode::Normal, StreamBackgroundMode::Cinematic].into_iter().find(|m| m.name().eq_ignore_ascii_case(&v))
        });
        let placement = self.load_string(PLACEMENT_KEY).and_then(|v| {
            [StreamBadgePlacement::TOP, StreamBadgePlacement::BOTTOM].into_iter().find(|p| p.name().eq_ignore_ascii_case(&v))
        });
        let is_legacy = legacy.is_some();
        let loaded = StreamBadgeSettingsUiState {
            rules: stored.or(legacy).unwrap_or_default(),
            show_file_size_badges: self.load_boolean(FILE_SIZE_KEY).unwrap_or(true),
            show_addon_logo: self.load_boolean(ADDON_LOGO_KEY).unwrap_or(false),
            show_in_player: self.load_boolean(IN_PLAYER_KEY).unwrap_or(false),
            player_badge_source: self.load_string(PLAYER_SOURCE_KEY).unwrap_or_default(),
            background_mode: background.unwrap_or_default(),
            badge_placement: placement.unwrap_or_default(),
        };
        if is_legacy {
            self.save_rules(&loaded.rules);
            legacy_store.remove(&self.key(LEGACY_RULES_KEY));
        }
        self.ui_state.set(loaded);
    }

    fn save_and_publish(&self, rules: StreamBadgeRules) {
        self.save_rules(&rules);
        self.ui_state.update(|s| StreamBadgeSettingsUiState { rules: rules.clone(), ..s.clone() });
    }

    fn save_rules(&self, rules: &StreamBadgeRules) {
        let normalized = rules.normalized();
        // Kotlin's encoder omits properties that still hold their default value.
        let payload = if normalized.has_import() { encode_rules(&normalized) } else { String::new() };
        self.save_string(RULES_KEY, &payload);
    }
}

fn encode_rules(rules: &StreamBadgeRules) -> String {
    let mut value = serde_json::to_value(rules).unwrap_or(Value::Null);
    fn strip(object: &mut Value) {
        match object {
            Value::Object(map) => {
                map.retain(|key, v| match v {
                    Value::String(s) => !s.is_empty(),
                    Value::Array(a) => !a.is_empty(),
                    Value::Bool(b) => !(*b && matches!(key.as_str(), "isActive" | "isEnabled" | "isExpanded")),
                    _ => true,
                });
                map.values_mut().for_each(strip);
            }
            Value::Array(a) => a.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut value);
    value.to_string()
}

fn parse_stored_rules(value: Option<&str>) -> Option<StreamBadgeRules> {
    let value = value.filter(|v| !v.trim().is_empty())?;
    // Kotlin ignores unknown keys, so a legacy single-import object decodes to empty rules here.
    let decoded = serde_json::from_str::<StreamBadgeRules>(value).ok().map(|r| r.normalized());
    if decoded.as_ref().is_some_and(StreamBadgeRules::has_import) { return decoded; }
    let legacy = serde_json::from_str::<StreamBadgeImport>(value).ok()
        .map(|i| StreamBadgeRules { imports: vec![StreamBadgeImport { is_active: true, ..i }] }.normalized());
    legacy.filter(StreamBadgeRules::has_import).or(decoded)
}

#[cfg(test)]
#[path = "stream_background_tests.rs"]
mod stream_background_tests;
