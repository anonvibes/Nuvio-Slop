//! Port of StreamsRepository.kt, StreamSearchSessions.kt, StreamFetchSupport.kt.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::task::{AbortHandle, JoinSet};

use crate::app::App;
use crate::core::log::line;
use crate::core::{time::now_millis, Core, StateFlow};
use crate::debrid::DebridSettings;
use crate::player_settings::PlayerSettingsUiState;

use super::plugin_models::*;
use super::stream_auto_play::*;
use super::stream_badges::{StreamBadgePresentation, StreamBadgeRules};
use super::stream_helpers::*;
use super::stream_link_cache::StreamLinkCacheRepository;
use super::stream_models::*;

/// How long auto-play waits for slower add-ons once another has returned a playable stream.
pub const AUTO_PLAY_STRAGGLER_GRACE_MS: u64 = 10_000;
const SOURCE_TIMED_OUT: &str = "Stream source timed out. Please try again.";

#[derive(Clone, Debug, PartialEq)]
pub struct InstalledStreamAddonTarget {
    pub addon_name: String,
    pub addon_id: String,
    pub manifest: crate::content::AddonManifest,
    pub manifest_url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PluginProviderGroup {
    pub addon_id: String,
    pub addon_name: String,
    pub scrapers: Vec<PluginScraper>,
}

/// The installed add-ons that answer a stream request, in their installed order.
pub(crate) fn stream_addon_targets(
    installed: &[crate::content::ManagedAddon],
    type_: &str,
    video_id: &str,
) -> Vec<InstalledStreamAddonTarget> {
    installed.iter().filter_map(|addon| {
        let manifest = addon.manifest.as_ref()?;
        if !manifest.supports_resource("stream", type_, video_id) { return None; }
        let title = addon.display_title();
        Some(InstalledStreamAddonTarget {
            addon_name: if title.trim().is_empty() { manifest.name.clone() } else { title },
            addon_id: stream_addon_instance_id(addon, &manifest.id),
            manifest: manifest.clone(),
            manifest_url: addon.manifest_url.clone(),
        })
    }).collect()
}

/// One loading group per source: add-ons, then plugins, then servers.
pub(crate) fn stream_loading_groups(
    stream_addons: &[InstalledStreamAddonTarget],
    provider_groups: &[PluginProviderGroup],
    server_sources: &[crate::servers::ServerStreamSource],
) -> Vec<AddonStreamGroup> {
    let loading = |name: &str, id: &str| AddonStreamGroup {
        addon_name: name.to_string(), addon_id: id.to_string(), streams: Vec::new(), is_loading: true, error: None,
    };
    let mut groups: Vec<AddonStreamGroup> = stream_addons.iter().map(|a| loading(&a.addon_name, &a.addon_id)).collect();
    groups.extend(provider_groups.iter().map(|g| loading(&g.addon_name, &g.addon_id)));
    groups.extend(server_sources.iter().map(|s| s.loading_group()));
    groups
}

#[derive(Clone, Debug, PartialEq)]
pub struct StreamSearchTargets {
    pub type_: String,
    pub video_id: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub stream_addons: Vec<InstalledStreamAddonTarget>,
    pub server_sources: Vec<crate::servers::ServerStreamSource>,
    pub plugin_provider_groups: Vec<PluginProviderGroup>,
}

impl StreamSearchTargets {
    /// Changes whenever the queried sources or the debrid account change.
    fn source_configuration(&self, debrid_configuration: &str) -> String {
        let mut parts: Vec<String> = Vec::new();
        parts.extend(self.stream_addons.iter().map(|a| format!("addon:{}", a.addon_id)));
        parts.extend(self.server_sources.iter().map(|s| format!("server:{}", s.addon_id)));
        parts.extend(self.plugin_provider_groups.iter().map(|g| {
            format!("plugin:{}:{}", g.addon_id, g.scrapers.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join(","))
        }));
        parts.push(format!("debrid:{debrid_configuration}"));
        parts.join("|")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StreamLoadCompletion {
    Addon { group: AddonStreamGroup },
    PluginScraper { addon_id: String, streams: Vec<StreamItem>, error: Option<String> },
}

/// Kotlin `List<PluginScraper>.toPluginProviderGroups(repositories, groupByRepository)`.
pub fn to_plugin_provider_groups(
    scrapers: &[PluginScraper],
    repositories: &[PluginRepositoryItem],
    group_by_repository: bool,
) -> Vec<PluginProviderGroup> {
    if !group_by_repository {
        return scrapers.iter().map(|s| PluginProviderGroup {
            addon_id: format!("plugin:{}", s.id),
            addon_name: s.name.clone(),
            scrapers: vec![s.clone()],
        }).collect();
    }
    let names: HashMap<&str, &str> = repositories.iter().map(|r| (r.manifest_url.as_str(), r.name.as_str())).collect();
    let mut grouped: Vec<(String, Vec<PluginScraper>)> = Vec::new();
    for scraper in scrapers {
        match grouped.iter_mut().find(|(url, _)| url == &scraper.repository_url) {
            Some((_, list)) => list.push(scraper.clone()),
            None => grouped.push((scraper.repository_url.clone(), vec![scraper.clone()])),
        }
    }
    let mut out: Vec<PluginProviderGroup> = grouped.into_iter().map(|(url, mut list)| {
        list.sort_by_key(|s| s.name.to_lowercase());
        let name = names.get(url.as_str()).filter(|n| !n.trim().is_empty()).map(|n| n.to_string())
            .unwrap_or_else(|| fallback_repository_label(&url));
        PluginProviderGroup { addon_id: format!("plugin-repo:{}", url.to_lowercase()), addon_name: name, scrapers: list }
    }).collect();
    out.sort_by_key(|g| g.addon_name.to_lowercase());
    out
}

fn fallback_repository_label(url: &str) -> String {
    let without_query = url.split('?').next().unwrap_or("");
    let without_manifest = without_query.strip_suffix("/manifest.json").unwrap_or(without_query);
    let after_scheme = without_manifest.split_once("://").map_or(without_manifest, |(_, rest)| rest);
    let host = after_scheme.split('/').next().unwrap_or("");
    if !host.trim().is_empty() { return host.to_string(); }
    let last = without_manifest.rsplit('/').next().unwrap_or("");
    if !last.trim().is_empty() { last.to_string() } else { "Plugin repository".to_string() }
}

/// Kotlin `List<AddonStreamGroup>.toEmptyStateReason(anyLoading)`.
pub fn to_empty_state_reason(groups: &[AddonStreamGroup], any_loading: bool) -> Option<StreamsEmptyStateReason> {
    if any_loading || groups.iter().any(|g| !g.streams.is_empty()) { return None; }
    let all_failed = !groups.is_empty()
        && groups.iter().all(|g| g.error.as_deref().is_some_and(|e| !e.trim().is_empty()));
    Some(if all_failed { StreamsEmptyStateReason::StreamFetchFailed } else { StreamsEmptyStateReason::NoStreamsFound })
}

/// Kotlin `runStreamSourceTask`: a source timeout is a failed result.
pub async fn run_stream_source_task<T>(
    timeout_millis: u64,
    task: impl std::future::Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    match tokio::time::timeout(Duration::from_millis(timeout_millis), task).await {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!(SOURCE_TIMED_OUT)),
    }
}

/// Kotlin `PluginRuntimeResult.toStreamItem(scraper, addonName, addonId, includeScraperNameInSubtitle)`.
pub fn plugin_result_to_stream_item(
    result: &PluginRuntimeResult,
    scraper: &PluginScraper,
    addon_name: &str,
    addon_id: &str,
    include_scraper_name_in_subtitle: bool,
) -> StreamItem {
    let parts: Vec<&str> = [
        Some(scraper.name.as_str()).filter(|_| include_scraper_name_in_subtitle),
        result.quality.as_deref(),
        result.size.as_deref(),
        result.language.as_deref(),
    ].into_iter().flatten().filter(|p| !p.trim().is_empty()).collect();
    let description = parts.join(" • ");
    let headers: std::collections::BTreeMap<String, String> = result.headers.iter().flatten()
        .filter_map(|(key, value)| {
            let (key, value) = (key.trim(), value.trim());
            (!key.is_empty() && !value.is_empty() && !key.eq_ignore_ascii_case("Range"))
                .then(|| (key.to_string(), value.to_string()))
        })
        .collect();
    let behavior_hints = if headers.is_empty() {
        StreamBehaviorHints { clear_keys: result.clear_keys.clone(), ..Default::default() }
    } else {
        StreamBehaviorHints {
            not_web_ready: true,
            proxy_headers: Some(StreamProxyHeaders { request: Some(headers), response: None }),
            clear_keys: result.clear_keys.clone(),
            ..Default::default()
        }
    };
    StreamItem {
        name: Some(result.name.clone().unwrap_or_else(|| result.title.clone())),
        description: (!description.trim().is_empty()).then_some(description),
        url: Some(result.url.clone()),
        info_hash: result.info_hash.clone(),
        source_name: Some(scraper.name.clone()),
        addon_logo: scraper.logo.as_deref().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string),
        addon_name: addon_name.to_string(),
        addon_id: addon_id.to_string(),
        stream_type: normalize_stream_type(result.type_.as_deref()),
        behavior_hints,
        external_subtitles: result.subtitles.iter().flatten().map(|s| StreamSubtitle {
            url: s.url.clone(),
            language: s.language.clone(),
            name: s.name.clone(),
            headers: s.headers.clone(),
        }).collect(),
        ..Default::default()
    }
}

/// Kotlin `List<StreamItem>.sortedForGroupedDisplay()`.
pub fn sorted_for_grouped_display(mut streams: Vec<StreamItem>) -> Vec<StreamItem> {
    streams.sort_by_cached_key(|s| (
        s.source_name.clone().unwrap_or_default().to_lowercase(),
        s.stream_label().to_lowercase(),
        s.stream_subtitle().unwrap_or_default().to_lowercase(),
    ));
    streams
}

/// The one group shown for streams that come with the title's details (`streams` must not be empty).
pub fn embedded_stream_group(
    streams: &[StreamItem],
    content_title: Option<&str>,
    prefer_matching_release_titles: bool,
    badge_rules: &StreamBadgeRules,
) -> AddonStreamGroup {
    let group = AddonStreamGroup {
        addon_name: streams.first().map(|s| s.addon_name.clone()).unwrap_or_default(),
        addon_id: "embedded".into(),
        streams: StreamTitlePreference::order(streams, content_title, prefer_matching_release_titles),
        is_loading: false,
        error: None,
    };
    StreamBadgePresentation::apply(std::slice::from_ref(&group), badge_rules).into_iter().next().unwrap_or(group)
}

/// `group` with badges and debrid details, as it is shown.
pub fn present_stream_group(
    group: AddonStreamGroup,
    badge_rules: &StreamBadgeRules,
    debrid_settings: &DebridSettings,
    content_title: Option<&str>,
) -> AddonStreamGroup {
    let badged = StreamBadgePresentation::apply(std::slice::from_ref(&group), badge_rules)
        .into_iter().next().unwrap_or(group);
    crate::debrid::DebridStreamPresentation::apply(std::slice::from_ref(&badged), debrid_settings, content_title)
        .into_iter().next().unwrap_or(badged)
}

/// Applies `transform` to the group of `addon_id`, then reorders the list and updates its loading state.
pub fn with_group_updated(
    state: &StreamsUiState,
    addon_id: &str,
    installed_order: &[String],
    preferred_group_ids: &BTreeSet<String>,
    transform: &dyn Fn(AddonStreamGroup) -> AddonStreamGroup,
) -> StreamsUiState {
    let groups: Vec<AddonStreamGroup> = state.groups.iter()
        .map(|g| if g.addon_id == addon_id { transform(g.clone()) } else { g.clone() })
        .collect();
    let updated = StreamAutoPlaySelector::order_addon_streams(&groups, installed_order, preferred_group_ids);
    let any_loading = updated.iter().any(|g| g.is_loading);
    StreamsUiState {
        empty_state_reason: to_empty_state_reason(&updated, any_loading),
        groups: updated,
        is_any_loading: any_loading,
        ..state.clone()
    }
}

/// Ends the loading state of sources a dropped search never reported.
pub fn without_pending_groups(state: &StreamsUiState) -> StreamsUiState {
    if !state.groups.iter().any(|g| g.is_loading) && !state.is_any_loading { return state.clone(); }
    let settled: Vec<AddonStreamGroup> = state.groups.iter()
        .map(|g| AddonStreamGroup { is_loading: false, ..g.clone() })
        .collect();
    StreamsUiState {
        empty_state_reason: to_empty_state_reason(&settled, false),
        groups: settled,
        is_any_loading: false,
        ..state.clone()
    }
}

/// Prepares the best debrid links of the eligible groups and swaps each into the list.
pub async fn prepare_direct_debrid_streams(
    app: &Arc<App>,
    state: &StateFlow<StreamsUiState>,
    eligible_group_ids: &HashSet<String>,
    season: Option<i32>,
    episode: Option<i32>,
    player_settings: &PlayerSettingsUiState,
    installed_addon_names: &HashSet<String>,
) {
    let streams: Vec<StreamItem> = state.with(|s| {
        s.groups.iter().filter(|g| eligible_group_ids.contains(&g.addon_id)).flat_map(|g| g.streams.clone()).collect()
    });
    let (app_for_update, state, eligible) = (app.clone(), state.clone(), eligible_group_ids.clone());
    app.debrid.direct_debrid_stream_preparer
        .prepare(streams, season, episode, player_settings, installed_addon_names, move |original, prepared| {
            state.modify(|current| {
                current.groups = app_for_update.debrid.direct_debrid_stream_preparer.replace_prepared_stream(
                    &current.groups, &original, &prepared, Some(&eligible),
                );
            });
        })
        .await;
}

/// Kotlin `class PluginResultMerger`.
pub struct PluginResultMerger {
    remaining: HashMap<String, usize>,
    first_error: HashMap<String, String>,
}
impl PluginResultMerger {
    pub fn new(provider_groups: &[PluginProviderGroup]) -> Self {
        Self {
            remaining: provider_groups.iter().map(|g| (g.addon_id.clone(), g.scrapers.len())).collect(),
            first_error: HashMap::new(),
        }
    }
    /// Counts one scraper's completion and returns how it changes its provider's group.
    pub fn merge(
        &mut self,
        addon_id: &str,
        streams: Vec<StreamItem>,
        error: Option<String>,
    ) -> impl Fn(AddonStreamGroup) -> AddonStreamGroup + Send + Sync {
        let remaining = self.remaining.get(addon_id).copied().unwrap_or(1).saturating_sub(1);
        self.remaining.insert(addon_id.to_string(), remaining);
        if let Some(error) = error.filter(|e| !e.trim().is_empty()) {
            self.first_error.entry(addon_id.to_string()).or_insert(error);
        }
        let first_error = self.first_error.get(addon_id).cloned();
        move |group| {
            let merged = if streams.is_empty() {
                group.streams
            } else {
                let mut all = group.streams;
                all.extend(streams.iter().cloned());
                sorted_for_grouped_display(all)
            };
            let still_loading = remaining > 0;
            AddonStreamGroup {
                error: if merged.is_empty() && !still_loading { first_error.clone() } else { None },
                streams: merged,
                is_loading: still_loading,
                ..group
            }
        }
    }
}

// ---- StreamSearchSessions ----

const COMPLETED_TTL_MS: i64 = 15 * 60 * 1_000;
const MAX_SESSIONS: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
struct StreamSearchKey {
    profile_id: i32,
    type_: String,
    video_id: String,
    season: Option<i32>,
    episode: Option<i32>,
    source_configuration: String,
}

#[derive(Clone, Default, PartialEq)]
struct Progress {
    completions: Vec<StreamLoadCompletion>,
    is_complete: bool,
}

struct Session {
    progress: StateFlow<Progress>,
    job: Mutex<Option<AbortHandle>>,
    completed_at_ms: Mutex<Option<i64>>,
    invalidated: std::sync::atomic::AtomicBool,
}

impl Session {
    fn cancel(&self) {
        self.invalidated.store(true, std::sync::atomic::Ordering::SeqCst);
        self.progress.modify(|p| p.is_complete = true);
        if let Some(job) = self.job.lock().take() { job.abort(); }
    }
    fn is_invalidated(&self) -> bool { self.invalidated.load(std::sync::atomic::Ordering::SeqCst) }
}

/// In insertion order (Kotlin `LinkedHashMap`).
type Sessions = Arc<Mutex<Vec<(StreamSearchKey, Arc<Session>)>>>;

fn remove_where(sessions: &mut Vec<(StreamSearchKey, Arc<Session>)>, drop: impl Fn(&StreamSearchKey, &Session) -> bool) {
    sessions.retain(|(key, session)| {
        let remove = drop(key, session);
        if remove { session.cancel(); }
        !remove
    });
}

/// Kotlin `object StreamSearchSessions`.
pub struct StreamSearchSessions {
    core: Arc<Core>,
    sessions: Sessions,
}
impl StreamSearchSessions {
    pub fn new(core: Arc<Core>) -> Self { Self { core, sessions: Arc::new(Mutex::new(Vec::new())) } }

    /// Kotlin returns `Flow<StreamLoadCompletion>`; here a channel of completions that closes when
    /// the search ends.
    pub fn search(&self, profile_id: i32, targets: StreamSearchTargets, force_refresh: bool) -> tokio::sync::mpsc::Receiver<StreamLoadCompletion> {
        let app = self.core.app();
        let debrid_configuration = app.debrid.local_debrid_availability_service.cache_check_configuration();
        let key = StreamSearchKey {
            profile_id,
            type_: targets.type_.clone(),
            video_id: targets.video_id.clone(),
            season: targets.season,
            episode: targets.episode,
            source_configuration: targets.source_configuration(&debrid_configuration),
        };
        let mut session = self.acquire(app, &key, targets, force_refresh);
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        let sessions = self.sessions.clone();
        tokio::spawn(async move {
            let mut emitted = 0;
            loop {
                let mut progress = session.progress.subscribe();
                loop {
                    let current = progress.borrow_and_update().clone();
                    while emitted < current.completions.len() {
                        if tx.send(current.completions[emitted].clone()).await.is_err() { return; }
                        emitted += 1;
                    }
                    if current.is_complete { break; }
                    tokio::select! {
                        changed = progress.changed() => if changed.is_err() { break },
                        _ = tx.closed() => return,
                    }
                }
                // A search replaced by a newer one for the same title before reporting anything
                // follows the replacement instead of ending with no results.
                if emitted > 0 || !session.is_invalidated() { break; }
                let replacement = sessions.lock().iter().find(|(k, _)| k == &key).map(|(_, s)| s.clone());
                match replacement {
                    Some(next) if !Arc::ptr_eq(&next, &session) => {
                        line("StreamSearchSessions", &format!("Following the replaced source search for {} {}", key.type_, key.video_id));
                        session = next;
                    }
                    _ => break,
                }
            }
        });
        rx
    }

    fn acquire(&self, app: Arc<App>, key: &StreamSearchKey, targets: StreamSearchTargets, force_refresh: bool) -> Arc<Session> {
        let mut sessions = self.sessions.lock();
        let now = now_millis();
        remove_where(&mut sessions, |_, s| s.completed_at_ms.lock().is_some_and(|at| now - at >= COMPLETED_TTL_MS));
        // Another profile's searches, and searches for the same episode with an older setup.
        remove_where(&mut sessions, |existing, _| {
            existing.profile_id != key.profile_id
                || (existing.type_ == key.type_ && existing.video_id == key.video_id && existing.season == key.season
                    && existing.episode == key.episode && existing.source_configuration != key.source_configuration)
        });
        if force_refresh {
            remove_where(&mut sessions, |k, _| k == key);
        } else if let Some((_, existing)) = sessions.iter().find(|(k, _)| k == key) {
            line("StreamSearchSessions", &format!("Joining source search for {} {}", key.type_, key.video_id));
            return existing.clone();
        }
        let session = Arc::new(Session {
            progress: StateFlow::new(Progress::default()),
            job: Mutex::new(None),
            completed_at_ms: Mutex::new(None),
            invalidated: Default::default(),
        });
        sessions.push((key.clone(), session.clone()));
        while sessions.len() > MAX_SESSIONS {
            sessions.remove(0).1.cancel();
        }
        let (held, running, key) = (self.sessions.clone(), session.clone(), key.clone());
        let job = tokio::spawn(async move {
            run_search_tasks(&app, targets, force_refresh, &running.progress).await;
            running.progress.modify(|p| p.is_complete = true);
            if running.is_invalidated() { return; }
            let mut sessions = held.lock();
            let Some(index) = sessions.iter().position(|(k, s)| *k == key && Arc::ptr_eq(s, &running)) else { return };
            let has_results = running.progress.with(|p| p.completions.iter().any(|c| match c {
                StreamLoadCompletion::Addon { group } => !group.streams.is_empty(),
                StreamLoadCompletion::PluginScraper { streams, .. } => !streams.is_empty(),
            }));
            if has_results {
                *running.completed_at_ms.lock() = Some(now_millis());
            } else {
                sessions.remove(index);
            }
        });
        *session.job.lock() = Some(job.abort_handle());
        session
    }
}

/// Queries every addon, server and plugin scraper of `targets` in parallel and reports each result.
/// Dropping the future cancels every source.
async fn run_search_tasks(app: &Arc<App>, targets: StreamSearchTargets, force_refresh: bool, progress: &StateFlow<Progress>) {
    let mut tasks: JoinSet<StreamLoadCompletion> = JoinSet::new();
    for addon in targets.stream_addons {
        let (app, type_, video_id) = (app.clone(), targets.type_.clone(), targets.video_id.clone());
        tasks.spawn(async move {
            let result = run_stream_source_task(60_000, async {
                let url = crate::content::build_addon_resource_url(&addon.manifest.transport_url, "stream", &type_, &video_id, None);
                line("StreamSearch", &format!("Stream fetch started: video={video_id} source={}", addon.addon_name));
                let payload = crate::content::fetch_addon_response_text(&app.core, &url, force_refresh).await?;
                StreamParser::parse(&payload, &addon.addon_name, &addon.addon_id, addon.manifest.logo_url.as_deref())
            })
            .await;
            let group = match result {
                Ok(streams) => {
                    line("StreamSearch", &format!("Stream response parsed: video={video_id} source={} count={}", addon.addon_name, streams.len()));
                    AddonStreamGroup { addon_name: addon.addon_name, addon_id: addon.addon_id, streams, is_loading: false, error: None }
                }
                Err(error) => {
                    line("StreamSearch", &format!("Stream fetch failed: video={video_id} source={}", addon.addon_name));
                    let message = if error.to_string() == SOURCE_TIMED_OUT {
                        SOURCE_TIMED_OUT.to_string()
                    } else {
                        "Could not load streams from this source. Please try again.".to_string()
                    };
                    AddonStreamGroup { addon_name: addon.addon_name, addon_id: addon.addon_id, streams: Vec::new(), is_loading: false, error: Some(message) }
                }
            };
            StreamLoadCompletion::Addon { group: with_debrid_availability(&app, group).await }
        });
    }
    for source in targets.server_sources {
        tasks.spawn(async move { StreamLoadCompletion::Addon { group: source.load().await } });
    }
    for provider in targets.plugin_provider_groups {
        for scraper in provider.scrapers.clone() {
            let (app, type_) = (app.clone(), targets.type_.clone());
            let (season, episode) = (targets.season, targets.episode);
            let content_id = plugin_content_id(&targets.video_id, season, episode);
            let (addon_id, addon_name) = (provider.addon_id.clone(), provider.addon_name.clone());
            tasks.spawn(async move {
                let result = run_stream_source_task(
                    60_000,
                    app.streams.plugin_repository.execute_scraper(&scraper, &content_id, &type_, season, episode),
                )
                .await;
                match result {
                    Ok(results) => StreamLoadCompletion::PluginScraper {
                        streams: results.iter()
                            .map(|r| plugin_result_to_stream_item(r, &scraper, &addon_name, &addon_id, false))
                            .collect(),
                        addon_id,
                        error: None,
                    },
                    Err(error) => {
                        line("StreamSearch", &format!("Plugin scraper failed: {}", scraper.name));
                        StreamLoadCompletion::PluginScraper { addon_id, streams: Vec::new(), error: Some(error.to_string()) }
                    }
                }
            });
        }
    }
    while let Some(joined) = tasks.join_next().await {
        if let Ok(completion) = joined {
            progress.modify(|p| p.completions.push(completion));
        }
    }
}

/// Checks which torrents of an installed addon are cached with the debrid service, once per search.
async fn with_debrid_availability(app: &Arc<App>, group: AddonStreamGroup) -> AddonStreamGroup {
    if group.streams.is_empty() { return group; }
    let eligible: HashSet<String> = HashSet::from([group.addon_id.clone()]);
    let service = &app.debrid.local_debrid_availability_service;
    if !service.has_pending_cache_check(std::slice::from_ref(&group), Some(&eligible)) { return group; }
    let checking = service.mark_checking(std::slice::from_ref(&group), Some(&eligible)).into_iter().next().unwrap_or(group);
    // A stalled check must not hold this source forever: checked streams then settle as UNKNOWN.
    let annotated = tokio::time::timeout(
        Duration::from_millis(20_000),
        service.annotate_cached_availability(vec![checking.clone()], Some(eligible)),
    )
    .await;
    match annotated {
        Ok(groups) => groups.into_iter().next().unwrap_or(checking),
        Err(_) => {
            let mut settled = checking;
            for stream in &mut settled.streams {
                if let Some(status) = stream.debrid_cache_status.as_mut() {
                    if status.state == StreamDebridCacheState::CHECKING { status.state = StreamDebridCacheState::UNKNOWN; }
                }
            }
            settled
        }
    }
}

// ---- StreamsRepository ----

/// The running search: its generation (writes of an older one are dropped) and its task.
#[derive(Default)]
struct Active {
    generation: u64,
    job: Option<AbortHandle>,
}

/// Kotlin `object StreamsRepository`.
pub struct StreamsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<StreamsUiState>,
    active: Arc<Mutex<Active>>,
    /// The saved link offered to the current search, and the key it is saved under.
    reused_link: Mutex<Option<(StreamItem, String)>>,
}

/// Everything one search needs to decide auto-play.
struct AutoPlay {
    app: Arc<App>,
    video_id: String,
    mode: StreamAutoPlayMode,
    player: PlayerSettingsUiState,
    debrid: DebridSettings,
    installed_names: BTreeSet<String>,
    installed_ids: BTreeSet<String>,
    binge_group: Option<String>,
    filename: Option<String>,
    info_hash: Option<String>,
    content_title: Option<String>,
    season: Option<i32>,
    episode: Option<i32>,
    runtime_seconds: Option<i64>,
    direct_flow: bool,
    triggered: bool,
    timeout_elapsed: bool,
    straggler_at: Option<tokio::time::Instant>,
    straggler_started: bool,
    generation: u64,
    active: Arc<Mutex<Active>>,
    state: StateFlow<StreamsUiState>,
}

impl AutoPlay {
    /// `ui_state.update`, dropped when a newer request replaced this search.
    fn update(&self, change: impl FnOnce(&StreamsUiState) -> StreamsUiState) {
        let active = self.active.lock();
        if active.generation != self.generation { return; }
        // Atomic, so a screen's consume, skip or filter change is never written over.
        self.state.update(change);
    }

    fn all_streams(&self) -> Vec<StreamItem> {
        self.state.with(|s| s.groups.iter().flat_map(|g| g.streams.clone()).collect())
    }

    fn evaluate(&self, binge_group_only: bool) -> StreamAutoPlayEvaluation {
        let targets = self.app.social.data_saver_playback_repository.active_targets();
        let max_resolution = self.app.social.data_saver_settings_repository.snapshot().max_resolution;
        StreamAutoPlaySelector::evaluate_auto_play_stream_capped(
            &self.all_streams(),
            self.mode,
            &self.player.stream_auto_play_regex,
            self.player.stream_auto_play_source,
            &self.installed_names,
            &self.player.stream_auto_play_selected_addons,
            &self.player.stream_auto_play_selected_plugins,
            self.binge_group.as_deref(),
            self.binge_group.is_some(),
            binge_group_only,
            self.debrid.can_resolve_playable_links(),
            self.debrid.active_resolver_provider_id().as_deref(),
            self.content_title.as_deref(),
            self.debrid.stream_preferences.prefer_matching_release_titles,
            targets.as_ref(),
            self.runtime_seconds,
            max_resolution,
        )
    }

    fn settle(&mut self, evaluation: StreamAutoPlayEvaluation) {
        if self.triggered { return; }
        self.triggered = true;
        self.update(|current| match &evaluation.stream {
            None => StreamsUiState {
                auto_play_stream: None,
                auto_play_candidates: Vec::new(),
                is_direct_auto_play_flow: false,
                show_direct_auto_play_overlay: false,
                ..current.clone()
            },
            Some(stream) => StreamsUiState {
                auto_play_stream: Some(stream.clone()),
                auto_play_candidates: evaluation.ready_streams.clone(),
                ..current.clone()
            },
        });
    }

    fn settle_remembered(&mut self, stream: StreamItem) {
        // Retries after the remembered release follow the normal auto-play rules.
        let mut ready = vec![stream.clone()];
        ready.extend(self.evaluate(false).ready_streams.into_iter().filter(|s| *s != stream));
        self.settle(StreamAutoPlayEvaluation { stream: Some(stream), ready_streams: ready, has_pending_debrid_candidate: false });
    }

    fn after_streams_changed(&mut self) {
        if !self.direct_flow || self.triggered { return; }
        // Try binge group + filename first (most precise), then infoHash.
        if let Some(group) = self.binge_group.clone().filter(|_| !self.timeout_elapsed) {
            let all = self.all_streams();
            let same_group = |s: &StreamItem| s.behavior_hints.binge_group.as_deref() == Some(group.as_str());
            if let Some(filename) = &self.filename {
                let next = FilenameEpisodeMatcher::next_filename(filename, self.season, self.episode.unwrap_or(0));
                if let Some(stream) = all.iter().find(|s| {
                    same_group(s) && FilenameEpisodeMatcher::matches(s.behavior_hints.filename.as_deref(), Some(&next))
                }) {
                    return self.settle_remembered(stream.clone());
                }
            }
            if let Some(hash) = &self.info_hash {
                if let Some(stream) = all.iter().find(|s| {
                    same_group(s) && s.info_hash.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(hash))
                }) {
                    return self.settle_remembered(stream.clone());
                }
            }
        }
        let early = if self.timeout_elapsed {
            Some(self.evaluate(false))
        } else if self.binge_group.is_some() {
            Some(self.evaluate(true))
        } else {
            None
        };
        if let Some(early) = early.filter(|e| e.stream.is_some()) {
            return self.settle(early);
        }
        let loaded = self.state.with(|s| {
            are_auto_play_sources_loaded(&s.groups, self.player.stream_auto_play_source, &self.installed_ids)
        });
        if loaded {
            let evaluation = self.evaluate(false);
            return self.settle(evaluation);
        }
        // An add-on that hangs must not hold auto-play when another already returned a stream.
        if !self.straggler_started && self.state.with(|s| s.groups.iter().any(|g| !g.is_loading && !g.streams.is_empty())) {
            self.straggler_started = true;
            self.straggler_at = Some(tokio::time::Instant::now() + Duration::from_millis(AUTO_PLAY_STRAGGLER_GRACE_MS));
        }
    }
}

async fn sleep_until(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

impl StreamsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(StreamsUiState::default()),
            active: Arc::new(Mutex::new(Active::default())),
            reused_link: Mutex::new(None),
        }
    }

    pub fn request_token(type_: &str, video_id: &str, season: Option<i32>, episode: Option<i32>, manual_selection: bool) -> String {
        let text = |v: Option<i32>| v.map_or_else(|| "null".to_string(), |v| v.to_string());
        format!("{type_}::{video_id}::{}::{}::{manual_selection}", text(season), text(episode))
    }

    /// Kotlin `StreamsUiState()`: opens in Data Saver mode while the Data Saver switch is on.
    fn fresh_state(app: &App) -> StreamsUiState {
        StreamsUiState {
            download_filter_mode: if app.social.data_saver_playback_repository.snapshot().enabled {
                crate::library::DownloadStreamFilterMode::DATA_SAVER
            } else {
                crate::library::DownloadStreamFilterMode::BEST_QUALITY
            },
            ..Default::default()
        }
    }

    fn cancel_active(&self) -> u64 {
        let mut active = self.active.lock();
        if let Some(job) = active.job.take() { job.abort(); }
        active.generation += 1;
        active.generation
    }

    #[allow(clippy::too_many_arguments)]
    pub fn reload(&self, type_: &str, video_id: &str, parent_meta_id: Option<&str>, season: Option<i32>, episode: Option<i32>, manual_selection: bool, content_title: Option<&str>) {
        let app = self.core.app();
        let plugins = &app.streams.plugin_repository;
        plugins.set_local_plugin_search_paused(false);
        plugins.initialize();
        let plugin_state = plugins.ui_state.value();
        let request_token = Self::request_token(type_, video_id, season, episode, manual_selection);
        let generation = self.cancel_active();
        *self.reused_link.lock() = None;
        self.ui_state.set(StreamsUiState {
            request_token: Some(request_token.clone()),
            ..Self::fresh_state(&app)
        });

        app.player_settings.player_settings_repository.ensure_loaded();
        let player = app.player_settings.player_settings_repository.ui_state.value();
        let debrid = app.debrid.debrid_settings_repository.snapshot();
        let badge_rules = app.streams.stream_badge_settings_repository.snapshot();
        let mode = player.stream_auto_play_mode;
        let auto_play_enabled = !manual_selection && mode != StreamAutoPlayMode::MANUAL
            && !(mode == StreamAutoPlayMode::REGEX_MATCH
                && !StreamAutoPlayPolicy::is_regex_selection_configured(&player.stream_auto_play_regex));

        // Look up the persisted binge group when both settings are enabled.
        let cache = &app.streams.binge_group_cache_repository;
        let remembered_parent = parent_meta_id.filter(|_| {
            player.stream_auto_play_prefer_binge_group && player.stream_auto_play_reuse_binge_group
        });
        let binge_group = remembered_parent.and_then(|id| cache.get(id));
        let with_group = parent_meta_id.filter(|_| binge_group.is_some());
        let filename = with_group.and_then(|id| cache.get_filename(id));
        let info_hash = with_group.and_then(|id| cache.get_info_hash(id));

        let binge_direct = !manual_selection && binge_group.is_some() && mode == StreamAutoPlayMode::MANUAL;
        let direct_flow = auto_play_enabled || binge_direct;
        if direct_flow {
            self.ui_state.set(StreamsUiState {
                request_token: Some(request_token.clone()),
                is_direct_auto_play_flow: true,
                show_direct_auto_play_overlay: true,
                ..Self::fresh_state(&app)
            });
        }

        let embedded = app.content.meta_details_repository.find_embedded_streams(video_id);
        if !embedded.is_empty() {
            line("StreamsRepo", &format!("Using {} embedded streams for type={type_} id={video_id}", embedded.len()));
            let group = embedded_stream_group(&embedded, content_title, debrid.stream_preferences.prefer_matching_release_titles, &badge_rules);
            self.ui_state.set(StreamsUiState {
                request_token: Some(request_token),
                groups: vec![group],
                is_any_loading: false,
                ..Self::fresh_state(&app)
            });
            return;
        }

        let native = crate::servers::ServerStreams::is_native_request(video_id);
        let server_sources = app.servers.server_streams.sources(type_, video_id, season, episode, true);
        let preferred: BTreeSet<String> = server_sources.iter().filter(|s| s.preferred).map(|s| s.addon_id.clone()).collect();
        let installed = if native {
            Vec::new()
        } else {
            crate::content::enabled_addons(&app.content.addon_repository.ui_state.value().addons)
        };
        let scrapers = if !native { plugins.get_enabled_scrapers_for_type(type_) } else { Vec::new() };
        let provider_groups = to_plugin_provider_groups(&scrapers, &plugin_state.repositories, plugin_state.group_streams_by_repository);
        let empty = |reason: StreamsEmptyStateReason| StreamsUiState {
            request_token: Some(request_token.clone()),
            is_any_loading: false,
            empty_state_reason: Some(reason),
            ..Self::fresh_state(&app)
        };
        if installed.is_empty() && provider_groups.is_empty() && server_sources.is_empty() {
            self.ui_state.set(empty(StreamsEmptyStateReason::NoAddonsInstalled));
            return;
        }

        let stream_addons = stream_addon_targets(&installed, type_, video_id);
        line("StreamsRepo", &format!("Found {} addons for stream type={type_} id={video_id}", stream_addons.len()));
        if stream_addons.is_empty() && provider_groups.is_empty() && server_sources.is_empty() {
            self.ui_state.set(empty(StreamsEmptyStateReason::NoCompatibleAddons));
            return;
        }

        let installed_order: Vec<String> = stream_addons.iter().map(|a| a.addon_name.clone()).collect();
        let groups = stream_loading_groups(&stream_addons, &provider_groups, &server_sources);
        let initial = StreamAutoPlaySelector::order_addon_streams(&groups, &installed_order, &preferred);

        // A saved link plays at once; the search still runs so the list is there if it fails.
        if !manual_selection && player.stream_reuse_last_link_enabled {
            let key = StreamLinkCacheRepository::content_key(type_, video_id, parent_meta_id, season, episode);
            let max_age = i64::from(player.stream_reuse_last_link_cache_hours) * 60 * 60 * 1000;
            *self.reused_link.lock() = app.streams.stream_link_cache_repository.get_valid(&key, max_age)
                .and_then(|l| l.to_stream_item())
                .map(|s| (s, key));
        }
        let reused = self.reused_link.lock().as_ref().map(|(s, _)| s.clone());
        self.ui_state.set(StreamsUiState {
            request_token: Some(request_token.clone()),
            is_any_loading: initial.iter().any(|g| g.is_loading),
            groups: initial.clone(),
            empty_state_reason: None,
            is_direct_auto_play_flow: direct_flow || reused.is_some(),
            show_direct_auto_play_overlay: direct_flow || reused.is_some(),
            auto_play_stream: reused.clone(),
            auto_play_candidates: reused.clone().into_iter().collect(),
            ..Self::fresh_state(&app)
        });

        let started = Instant::now();
        line("StreamsRepo", &format!("Stream search started: type={type_} video={video_id} sources={} fresh=true", initial.len()));
        let targets = StreamSearchTargets {
            type_: type_.to_string(),
            video_id: video_id.to_string(),
            season,
            episode,
            stream_addons: stream_addons.clone(),
            server_sources,
            plugin_provider_groups: provider_groups.clone(),
        };
        let installed_ids: BTreeSet<String> = stream_addons.iter().map(|a| a.addon_id.clone()).collect();
        let runtime_seconds = app.content.meta_details_repository.peek(type_, parent_meta_id.unwrap_or(video_id))
            .and_then(|meta| crate::library::download_runtime_resolver::runtime_seconds(Some(&meta), Some(video_id)));
        let mut auto = AutoPlay {
            app: app.clone(),
            video_id: video_id.to_string(),
            mode,
            player: player.clone(),
            debrid: debrid.clone(),
            installed_names: installed_order.iter().cloned().collect(),
            installed_ids: installed_ids.clone(),
            binge_group,
            filename,
            info_hash,
            content_title: content_title.map(str::to_string),
            season,
            episode,
            runtime_seconds,
            direct_flow,
            triggered: reused.is_some(),
            timeout_elapsed: false,
            straggler_at: None,
            straggler_started: false,
            generation,
            active: self.active.clone(),
            state: self.ui_state.clone(),
        };
        let title = content_title.map(str::to_string);
        let search = tokio::spawn(async move {
            let app = auto.app.clone();
            let mut merger = PluginResultMerger::new(&provider_groups);
            let present = |group: AddonStreamGroup| {
                line("StreamsRepo", &format!("Stream presentation started: source={} count={}", group.addon_name, group.streams.len()));
                present_stream_group(group, &badge_rules, &debrid, title.as_deref())
            };
            auto.after_streams_changed();

            // Timeout semantics: 0 = select on each response; 1-30 = wait, then select;
            // unlimited = select on each response with a 60 s fallback to the stream picker.
            let mut bounded_at = None;
            let mut fallback_at = None;
            if auto.direct_flow {
                let seconds = auto.player.stream_auto_play_timeout_seconds;
                if seconds <= 0 || seconds == i32::MAX {
                    auto.timeout_elapsed = true;
                    if seconds == i32::MAX {
                        fallback_at = Some(tokio::time::Instant::now() + Duration::from_secs(60));
                    }
                } else {
                    bounded_at = Some(tokio::time::Instant::now() + Duration::from_secs(seconds as u64));
                }
            }

            // Held so that a newer load cannot start its search first and then be replaced by this one.
            let mut results = {
                let active = auto.active.lock();
                if active.generation != generation {
                    return;
                }
                app.streams.stream_search_sessions.search(
                    app.account.profile_repository.active_profile_id(), targets, true,
                )
            };
            loop {
                tokio::select! {
                    completion = results.recv() => {
                        let Some(completion) = completion else { break };
                        match completion {
                            StreamLoadCompletion::Addon { group } => {
                                let group = present(group);
                                line("StreamsRepo", &format!(
                                    "Stream results published: video={} source={} count={} loading={} failed={} elapsedMs={}",
                                    auto.video_id, group.addon_name, group.streams.len(), group.is_loading,
                                    group.error.is_some(), started.elapsed().as_millis()));
                                let id = group.addon_id.clone();
                                auto.update(|s| with_group_updated(s, &id, &installed_order, &preferred, &|_| group.clone()));
                            }
                            StreamLoadCompletion::PluginScraper { addon_id, streams, error } => {
                                let merge = merger.merge(&addon_id, streams, error);
                                auto.update(|s| with_group_updated(s, &addon_id, &installed_order, &preferred, &|g| present(merge(g))));
                            }
                        }
                        auto.after_streams_changed();
                    }
                    _ = sleep_until(bounded_at) => {
                        bounded_at = None;
                        auto.timeout_elapsed = true;
                        if !auto.triggered && !auto.all_streams().is_empty() {
                            let evaluation = auto.evaluate(false);
                            if evaluation.stream.is_some() || !evaluation.has_pending_debrid_candidate {
                                auto.settle(evaluation);
                            }
                        }
                    }
                    _ = sleep_until(fallback_at) => {
                        fallback_at = None;
                        if !auto.triggered {
                            let evaluation = auto.evaluate(false);
                            auto.settle(evaluation);
                        }
                    }
                    _ = sleep_until(auto.straggler_at) => {
                        auto.straggler_at = None;
                        if !auto.triggered && auto.state.with(|s| s.groups.iter().any(|g| g.is_loading)) {
                            let evaluation = auto.evaluate(false);
                            if evaluation.stream.is_some() {
                                line("StreamsRepo", &format!("Auto-play continuing without slow add-ons: video={}", auto.video_id));
                                auto.settle(evaluation);
                            }
                        }
                    }
                }
            }

            // A search dropped before it finished leaves its remaining sources without a result.
            auto.update(without_pending_groups);
            if auto.direct_flow && !auto.triggered {
                let evaluation = auto.evaluate(false);
                auto.settle(evaluation);
            }
            let names: HashSet<String> = auto.installed_names.iter().cloned().collect();
            let ids: HashSet<String> = auto.installed_ids.iter().cloned().collect();
            prepare_direct_debrid_streams(&app, &auto.state, &ids, auto.season, auto.episode, &auto.player, &names).await;
        });
        {
            let mut active = self.active.lock();
            if active.generation == generation {
                active.job = Some(search.abort_handle());
            } else {
                search.abort();
            }
        }
        let (active, state, video_id) = (self.active.clone(), self.ui_state.clone(), video_id.to_string());
        tokio::spawn(async move {
            let failure = search.await.err();
            let kind = match &failure {
                None => "success",
                Some(e) if e.is_cancelled() => "cancelled",
                Some(_) => "panic",
            };
            line("StreamsRepo", &format!("Stream search finished: video={video_id} kind={kind} elapsedMs={}", started.elapsed().as_millis()));
            // A failure must not strand the UI; a cancelled older search never settles a newer one.
            if failure.is_some_and(|e| e.is_panic()) && active.lock().generation == generation {
                state.modify(|current| {
                    for group in current.groups.iter_mut().filter(|g| g.is_loading) {
                        group.is_loading = false;
                        group.error = Some("Could not process streams. Please try again.".into());
                    }
                    current.is_any_loading = false;
                    current.empty_state_reason = to_empty_state_reason(&current.groups, false);
                    current.show_direct_auto_play_overlay = false;
                    current.is_direct_auto_play_flow = false;
                });
            }
        });
    }

    pub fn select_filter(&self, addon_id: Option<&str>) {
        self.ui_state.update(|s| StreamsUiState { selected_filter: addon_id.map(str::to_string), ..s.clone() });
    }

    pub fn set_download_filter_mode(&self, mode: crate::library::DownloadStreamFilterMode) {
        self.ui_state.update(|s| StreamsUiState { download_filter_mode: mode, ..s.clone() });
    }

    pub fn consume_auto_play(&self) {
        self.ui_state.update(|s| StreamsUiState {
            auto_play_stream: None,
            auto_play_candidates: Vec::new(),
            is_direct_auto_play_flow: false,
            show_direct_auto_play_overlay: false,
            ..s.clone()
        });
    }

    pub fn is_reused_link(&self, stream: &StreamItem) -> bool {
        self.reused_link.lock().as_ref().is_some_and(|(s, _)| s == stream)
    }

    pub fn skip_auto_play_stream(&self, stream: &StreamItem) -> bool {
        // A saved link that cannot start is forgotten, so the next play searches as usual.
        let saved = self.reused_link.lock().as_ref().filter(|(s, _)| s == stream).map(|(_, key)| key.clone());
        if let Some(key) = saved {
            self.core.app().streams.stream_link_cache_repository.remove(&key);
        }
        let mut has_next = false;
        self.ui_state.modify(|current| {
            let skip = current.auto_play_candidates.iter().position(|s| s == stream).map_or(1, |i| i + 1);
            let remaining: Vec<StreamItem> = current.auto_play_candidates.iter().skip(skip).cloned().collect();
            has_next = !remaining.is_empty();
            current.auto_play_stream = remaining.first().cloned();
            current.auto_play_candidates = remaining;
            current.is_direct_auto_play_flow = has_next;
            current.show_direct_auto_play_overlay = has_next;
        });
        has_next
    }

    pub fn clear(&self) {
        let app = self.core.app();
        app.streams.plugin_repository.set_local_plugin_search_paused(true);
        self.cancel_active();
        self.ui_state.set(Self::fresh_state(&app));
    }
}

/// StreamSearchSessionsRaceTest.kt. Its other case, a cancelled request reaching the session lock late,
/// cannot happen here: `search` is not a suspension point, so a cancelled caller never calls it.
#[cfg(test)]
mod search_race_tests {
    use super::*;
    use crate::servers::{ServerStreamSource, StreamLoader};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::watch;

    fn targets(loads: Arc<AtomicUsize>, gate: watch::Receiver<bool>) -> StreamSearchTargets {
        let loader: StreamLoader = Arc::new(move || {
            let (loads, mut gate) = (loads.clone(), gate.clone());
            Box::pin(async move {
                loads.fetch_add(1, Ordering::SeqCst);
                gate.wait_for(|open| *open).await?;
                let stream: StreamItem = serde_json::from_value(serde_json::json!({
                    "name": "1080p", "url": "https://example.com/s4e5.mkv",
                    "addonName": "Server", "addonId": "server:test",
                }))?;
                Ok(vec![stream])
            })
        });
        StreamSearchTargets {
            type_: "series".into(),
            video_id: "tt3596174:4:5".into(),
            season: Some(4),
            episode: Some(5),
            stream_addons: Vec::new(),
            server_sources: vec![ServerStreamSource::new("server:test".into(), "Server".into(), false, loader)],
            plugin_provider_groups: Vec::new(),
        }
    }

    #[tokio::test]
    async fn a_search_replaced_before_any_result_follows_its_replacement() {
        let app = crate::testing::test_app(None);
        let sessions = &app.streams.stream_search_sessions;
        let loads = Arc::new(AtomicUsize::new(0));
        let (first_gate, first) = watch::channel(false);
        let (_open_gate, open) = watch::channel(true);

        let mut viewer = sessions.search(1, targets(loads.clone(), first), true);
        tokio::time::timeout(Duration::from_secs(5), async {
            while loads.load(Ordering::SeqCst) < 1 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("first search started");
        // Another screen refreshes the same title: the first search is dropped.
        let refreshed = sessions.search(1, targets(loads.clone(), open), true).recv().await.expect("refreshed");

        let results = tokio::time::timeout(Duration::from_secs(5), async {
            let mut results = Vec::new();
            while let Some(completion) = viewer.recv().await {
                results.push(completion);
            }
            results
        })
        .await
        .expect("viewer finished");
        assert_eq!(results, [refreshed]);
        let _ = first_gate.send(true);
    }
}

#[cfg(test)]
mod plugin_logo_tests {
    use super::*;

    #[test]
    fn a_plugin_logo_belongs_to_the_provider_even_in_a_repository_group() {
        let scraper = PluginScraper {
            id: "one".into(),
            repository_url: "https://example.org/manifest.json".into(),
            name: "First".into(),
            description: String::new(),
            version: "1".into(),
            filename: "one.js".into(),
            supported_types: vec!["movie".into()],
            enabled: true,
            manifest_enabled: true,
            has_settings: false,
            logo: Some("https://example.org/one.png".into()),
            content_language: Vec::new(),
            formats: None,
            code: String::new(),
        };
        let result: PluginRuntimeResult =
            serde_json::from_value(serde_json::json!({"title": "Movie", "url": "https://example.org/v.mp4"})).unwrap();
        let grouped = plugin_result_to_stream_item(&result, &scraper, "Repository", "repo", false);
        assert_eq!(grouped.addon_name, "Repository");
        assert_eq!(grouped.addon_logo, scraper.logo);
        let blank = PluginScraper { logo: Some(" ".into()), ..scraper };
        assert_eq!(plugin_result_to_stream_item(&result, &blank, "Repository", "repo", false).addon_logo, None);
    }
}
