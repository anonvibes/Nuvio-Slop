//! MdbListProgressProjection, MdbListEpisodeMappingService, AddonEpisodeList, MdbListRemapCache.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::{OnceCell, Semaphore};

use super::values::*;
use super::writes::to_mdb_list_ids;
use crate::content::MetaVideo;
use crate::core::{Core, StateFlow};
use crate::tracking::{parse_tracking_external_ids, TrackingMediaKind, TrackingMediaReference};
use crate::watch::watch_progress_models::{build_playback_video_id, WatchProgressEntry};
use crate::watch::watched_models::{watched_item_keys, WatchedItem};

pub const COMPLETION_PERCENT: f32 = 80.0;

pub fn source_url(media: &MdbListMedia, r#type: MdbListItemType) -> Option<String> {
    let id = media.ids.mdblist.as_ref()
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))?;
    let kind = if r#type == MdbListItemType::Movie { "movie" } else { "show" };
    Some(format!("https://mdblist.com/{kind}/{id}"))
}

pub struct MdbListProgressProjection {
    media_index: MdbListMediaIndex,
    dropped_by_id: HashMap<String, Vec<Option<i32>>>,
    watched_records: Vec<MdbListWatchedRecord>,
    pub watched_items: Vec<WatchedItem>,
    pub watched_keys: BTreeSet<String>,
    pub hidden_content_ids: HashSet<String>,
    pub show_id_siblings: HashMap<String, HashSet<String>>,
    pub progress: Vec<WatchProgressEntry>,
    pub next_up_seeds: Vec<WatchProgressEntry>,
}

struct RecordEpisode {
    season: Option<i32>,
    episode: Option<i32>,
    video_id: Option<String>,
}

fn video_id(media: &MdbListMedia, season: Option<i32>, episode: Option<i32>) -> String {
    build_playback_video_id(&media.ids.content_id(), season, episode, None)
}

impl MdbListProgressProjection {
    pub fn empty() -> Arc<Self> {
        Arc::new(Self::new(&MdbListSyncSnapshot::default()))
    }

    pub fn new(snapshot: &MdbListSyncSnapshot) -> Self {
        let media_index = MdbListMediaIndex::new(snapshot);
        let mut dropped_by_id: HashMap<String, Vec<Option<i32>>> = HashMap::new();
        for record in &snapshot.dropped {
            for alias in media_index.resolve(MdbListItemType::Show, &record.ids).ids.aliases() {
                dropped_by_id.entry(alias).or_default().push(record.season);
            }
        }
        let watched_records: Vec<_> = snapshot.watched.iter()
            .filter(|r| matches!(r.r#type, MdbListItemType::Movie | MdbListItemType::Episode))
            .cloned()
            .collect();
        let hidden_content_ids = dropped_by_id.iter().filter(|(_, s)| s.contains(&None)).map(|(k, _)| k.clone()).collect();
        let mut show_id_siblings = HashMap::new();
        let shows = snapshot.watched.iter().filter(|r| r.r#type != MdbListItemType::Movie).map(|r| &r.media)
            .chain(snapshot.playback.iter().filter(|r| r.r#type != MdbListItemType::Movie).map(|r| &r.media));
        for media in shows {
            let aliases: HashSet<String> = media.ids.aliases().into_iter().collect();
            for alias in &aliases {
                show_id_siblings.insert(alias.clone(), aliases.clone());
            }
        }
        let mut out = Self {
            media_index,
            dropped_by_id,
            watched_records,
            watched_items: Vec::new(),
            watched_keys: BTreeSet::new(),
            hidden_content_ids,
            show_id_siblings,
            progress: Vec::new(),
            next_up_seeds: Vec::new(),
        };
        out.watched_items = out.watched_items(&|_| None);
        out.watched_keys = out.watched_keys(&|_| None);

        let history: HashMap<String, &MdbListWatchedRecord> = snapshot.watched.iter().map(|r| (r.key(), r)).collect();
        let time = |value: &str| timestamp_ms(value).unwrap_or(0);
        let mut progress: Vec<WatchProgressEntry> = Vec::new();
        let mut positions: HashMap<(String, Option<i32>, Option<i32>), usize> = HashMap::new();
        for session in &snapshot.playback {
            let key = format!("{}:{}:{}:{}", session.r#type.name(), session.media.ids.key(),
                session.season.unwrap_or(-1), session.episode.unwrap_or(-1));
            let newer = history.get(&key).is_none_or(|w| time(&session.updated_at) > time(&w.watched_at));
            if !(session.progress < COMPLETION_PERCENT && !out.is_hidden(&session.media.ids.content_id(), session.season) && newer) {
                continue;
            }
            let entry = out.entry(session.r#type, &session.media, session.season, session.episode,
                session.episode_title.clone(), session.progress, &session.updated_at, session.runtime_minutes, "mdblist_playback");
            let group = (entry.parent_meta_id.clone(), entry.season_number, entry.episode_number);
            match positions.get(&group) {
                Some(&at) => {
                    if entry.last_updated_epoch_ms > progress[at].last_updated_epoch_ms {
                        progress[at] = entry;
                    }
                }
                None => {
                    positions.insert(group, progress.len());
                    progress.push(entry);
                }
            }
        }
        progress.sort_by_key(|e| std::cmp::Reverse(e.last_updated_epoch_ms));
        out.progress = progress;
        out.next_up_seeds = snapshot.watched.iter()
            .filter(|r| {
                r.r#type == MdbListItemType::Episode && r.season.is_some_and(|s| s > 0)
                    && !out.is_hidden(&r.media.ids.content_id(), None)
            })
            .map(|r| out.entry(r.r#type, &r.media, r.season, r.episode, r.episode_title.clone(), 100.0, &r.watched_at, None, "mdblist_history"))
            .collect();
        out
    }

    pub fn is_hidden(&self, content_id: &str, season: Option<i32>) -> bool {
        self.dropped_by_id.get(content_id)
            .is_some_and(|seasons| seasons.iter().any(|s| s.is_none() || (season.is_some() && *s == season)))
    }
    fn resolved_show(&self, content_id: &str) -> Option<MdbListIds> {
        let ids = to_mdb_list_ids(&parse_tracking_external_ids(Some(content_id)))?;
        Some(self.media_index.resolve(MdbListItemType::Show, &ids).ids)
    }
    pub fn canonical_content_id(&self, content_id: &str) -> Option<String> {
        self.resolved_show(content_id).map(|ids| ids.content_id())
    }
    pub fn tmdb_show_id(&self, content_id: &str) -> Option<i64> {
        self.resolved_show(content_id).and_then(|ids| ids.tmdb)
    }

    fn addon_episode(record: &MdbListWatchedRecord, mapping_for: &dyn Fn(&str) -> Option<Arc<MdbListEpisodeMapping>>) -> Option<RecordEpisode> {
        let own = RecordEpisode { season: record.season, episode: record.episode, video_id: None };
        // Specials are not remapped: both sides list them as season 0.
        let (Some(season), Some(episode)) = (record.season, record.episode) else { return Some(own) };
        if season == 0 {
            return Some(own);
        }
        let Some(mapping) = mapping_for(&record.media.ids.content_id()).filter(|m| m.remaps()) else { return Some(own) };
        mapping.to_addon(season, episode).map(|e| RecordEpisode {
            season: Some(e.season), episode: Some(e.episode), video_id: e.video_id.clone(),
        })
    }

    /// Watched movies and episodes, with remapped shows in the addon's numbering.
    pub fn watched_items(&self, mapping_for: &dyn Fn(&str) -> Option<Arc<MdbListEpisodeMapping>>) -> Vec<WatchedItem> {
        let mut items: Vec<WatchedItem> = self.watched_records.iter().filter_map(|record| {
            let episode = Self::addon_episode(record, mapping_for)?;
            let media = &record.media;
            Some(WatchedItem {
                id: media.ids.content_id(),
                r#type: record.r#type.content_type().to_string(),
                name: media.title.clone().unwrap_or_else(|| media.ids.content_id()),
                season: episode.season,
                episode: episode.episode,
                video_id: Some(episode.video_id.unwrap_or_else(|| video_id(media, episode.season, episode.episode))),
                marked_at_epoch_ms: timestamp_ms(&record.watched_at).unwrap_or(0),
                poster: media.poster.clone(),
                release_info: media.year.map(|y| y.to_string()),
                tracking_provider_id: Some("mdblist".into()),
                tracking_provider_item_id: media.ids.mdblist.as_ref().map(|v| format!("mdblist:{v}")),
                tracking_source_url: source_url(media, record.r#type),
            })
        }).collect();
        items.sort_by_key(|i| std::cmp::Reverse(i.marked_at_epoch_ms));
        items
    }

    /// Watched keys of every id the show is known by, numbered as in `watched_items`.
    pub fn watched_keys(&self, mapping_for: &dyn Fn(&str) -> Option<Arc<MdbListEpisodeMapping>>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for record in &self.watched_records {
            let Some(episode) = Self::addon_episode(record, mapping_for) else { continue };
            for id in record.media.ids.aliases() {
                out.extend(watched_item_keys(record.r#type.content_type(), &id, episode.season, episode.episode));
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn entry(
        &self,
        r#type: MdbListItemType,
        media: &MdbListMedia,
        season: Option<i32>,
        episode: Option<i32>,
        episode_title: Option<String>,
        percent: f32,
        timestamp: &str,
        runtime: Option<i32>,
        source: &str,
    ) -> WatchProgressEntry {
        let duration = i64::from(runtime.or(media.runtime_minutes).unwrap_or(0)) * 60_000;
        WatchProgressEntry {
            content_type: r#type.content_type().into(),
            parent_meta_id: media.ids.content_id(),
            parent_meta_type: r#type.content_type().into(),
            video_id: video_id(media, season, episode),
            title: media.title.clone().unwrap_or_else(|| media.ids.content_id()),
            logo: None,
            poster: media.poster.clone(),
            background: media.backdrop.clone(),
            season_number: season,
            episode_number: episode,
            episode_title,
            episode_thumbnail: None,
            last_position_ms: (duration as f64 * f64::from(percent) / 100.0) as i64,
            duration_ms: duration,
            last_updated_epoch_ms: timestamp_ms(timestamp).unwrap_or(0),
            provider_name: None,
            provider_addon_id: None,
            last_stream_title: None,
            last_stream_subtitle: None,
            pause_description: None,
            last_source_url: None,
            is_completed: percent >= COMPLETION_PERCENT,
            progress_percent: Some(percent),
            source: source.into(),
            tracking_provider_id: Some("mdblist".into()),
            tracking_provider_item_id: media.ids.mdblist.as_ref().map(|v| format!("mdblist:{v}")),
            tracking_source_url: source_url(media, r#type),
            progress_key: None,
            excluded_next_up_seasons: self.dropped_by_id.get(&media.ids.content_id())
                .map(|s| s.iter().flatten().copied().collect())
                .unwrap_or_default(),
        }
    }
}

/// Kotlin `WatchProgressEntry.inAddonNumbering`.
pub fn in_addon_numbering(entry: WatchProgressEntry, mapping: &MdbListEpisodeMapping) -> WatchProgressEntry {
    if !mapping.remaps() {
        return entry;
    }
    let (Some(season), Some(episode)) = (entry.season_number, entry.episode_number) else { return entry };
    let Some(addon) = mapping.to_addon(season, episode) else { return entry };
    let video_id = build_playback_video_id(&entry.parent_meta_id, Some(addon.season), Some(addon.episode), Some(&entry.video_id));
    WatchProgressEntry {
        season_number: Some(addon.season),
        episode_number: Some(addon.episode),
        video_id,
        episode_title: addon.title.clone().or_else(|| entry.episode_title.clone()),
        ..entry
    }
}

// ---- episode mapping ----

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EpisodeMappingEntry {
    pub season: i32,
    pub episode: i32,
    pub title: Option<String>,
    pub video_id: Option<String>,
}

/// Episode numbering of one show, translated between the addon and MDBList (TMDB).
#[derive(Debug, Default)]
pub struct MdbListEpisodeMapping {
    addon_by_tmdb: HashMap<(i32, i32), EpisodeMappingEntry>,
    tmdb_by_addon: HashMap<(i32, i32), EpisodeMappingEntry>,
    tmdb_by_video_id: HashMap<String, EpisodeMappingEntry>,
}

fn normalized_title(title: Option<&str>) -> String {
    title.unwrap_or("").to_lowercase()
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
fn is_useful_title(title: &str) -> bool {
    if title.trim().is_empty() {
        return false;
    }
    let generic = title.split_once(' ').is_some_and(|(word, number)| {
        matches!(word, "episode" | "ep" | "e") && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
    });
    !generic
}
fn ordered(episodes: &[EpisodeMappingEntry]) -> Vec<EpisodeMappingEntry> {
    let mut seen = HashSet::new();
    let mut out: Vec<_> = episodes.iter().filter(|e| seen.insert((e.season, e.episode))).cloned().collect();
    out.sort_by_key(|e| (e.season, e.episode));
    out
}
/// Each episode's match in `target`: its title when exactly one target episode has it, else its position.
fn matched_in(source: &[EpisodeMappingEntry], target: &[EpisodeMappingEntry]) -> Vec<(EpisodeMappingEntry, EpisodeMappingEntry)> {
    let mut by_title: HashMap<String, Vec<&EpisodeMappingEntry>> = HashMap::new();
    for episode in target {
        by_title.entry(normalized_title(episode.title.as_deref())).or_default().push(episode);
    }
    source.iter().enumerate().filter_map(|(index, episode)| {
        let title = normalized_title(episode.title.as_deref());
        let single = by_title.get(&title).filter(|m| m.len() == 1 && is_useful_title(&title)).map(|m| m[0]);
        single.or_else(|| target.get(index)).map(|found| (episode.clone(), found.clone()))
    }).collect()
}

impl MdbListEpisodeMapping {
    /// False when both sides split the show the same way and episodes keep their numbers.
    pub fn remaps(&self) -> bool { !self.addon_by_tmdb.is_empty() || !self.tmdb_by_addon.is_empty() }
    pub fn to_addon(&self, season: i32, episode: i32) -> Option<&EpisodeMappingEntry> {
        self.addon_by_tmdb.get(&(season, episode))
    }
    pub fn to_tmdb(&self, season: i32, episode: i32, video_id: Option<&str>) -> Option<&EpisodeMappingEntry> {
        video_id.filter(|v| !v.trim().is_empty())
            .and_then(|v| self.tmdb_by_video_id.get(v))
            .or_else(|| self.tmdb_by_addon.get(&(season, episode)))
    }
    pub fn between(addon_episodes: &[EpisodeMappingEntry], tmdb_episodes: &[EpisodeMappingEntry]) -> Self {
        let addon = ordered(addon_episodes);
        let tmdb = ordered(tmdb_episodes);
        let by_addon = matched_in(&addon, &tmdb);
        Self {
            addon_by_tmdb: matched_in(&tmdb, &addon).into_iter().map(|(e, m)| ((e.season, e.episode), m)).collect(),
            tmdb_by_video_id: by_addon.iter().filter_map(|(e, m)| e.video_id.clone().map(|v| (v, m.clone()))).collect(),
            tmdb_by_addon: by_addon.into_iter().map(|(e, m)| ((e.season, e.episode), m)).collect(),
        }
    }
}

// ---- AddonEpisodeList.kt ----

type EpisodeList = Arc<OnceCell<Vec<EpisodeMappingEntry>>>;

fn to_mapping_entries(videos: &[MetaVideo]) -> Vec<EpisodeMappingEntry> {
    let mut seen = HashSet::new();
    let mut out: Vec<EpisodeMappingEntry> = videos.iter()
        .filter_map(|video| {
            let (season, episode) = (video.season?, video.episode?);
            (season > 0).then(|| EpisodeMappingEntry {
                season,
                episode,
                title: Some(video.title.clone()).filter(|t| !t.trim().is_empty()),
                video_id: Some(video.id.clone()).filter(|t| !t.trim().is_empty()),
            })
        })
        .filter(|e| seen.insert(e.video_id.clone().unwrap_or_else(|| format!("{}:{}", e.season, e.episode))))
        .collect();
    out.sort_by_key(|e| (e.season, e.episode));
    out
}

async fn fetch_addon_episodes(core: &Core, content_id: &str, content_type: &str) -> Vec<EpisodeMappingEntry> {
    let normalized = content_type.to_lowercase();
    let mut types: Vec<&str> = Vec::new();
    if !normalized.trim().is_empty() {
        types.push(&normalized);
    }
    if normalized == "series" || normalized == "tv" {
        for extra in ["series", "tv"] {
            if !types.contains(&extra) {
                types.push(extra);
            }
        }
    }
    let mut ids = vec![content_id.to_string()];
    for prefix in ["tmdb:", "trakt:"] {
        if let Some(rest) = content_id.strip_prefix(prefix) {
            ids.push(rest.to_string());
        }
    }
    let app = core.app();
    for r#type in types {
        for id in &ids {
            let fetch = app.content.meta_details_repository.fetch(r#type, id, true);
            let Ok(Some(meta)) = tokio::time::timeout(std::time::Duration::from_millis(3500), fetch).await else { continue };
            let episodes = to_mapping_entries(&meta.videos);
            if !episodes.is_empty() {
                return episodes;
            }
        }
    }
    Vec::new()
}

// ---- MdbListEpisodeMappingService.kt ----

const TMDB_SEASON_REQUEST_CONCURRENCY: usize = 4;
type Resolution = Arc<OnceCell<Option<Arc<MdbListEpisodeMapping>>>>;

/// The mappings known so far; `version` changes whenever the map does.
#[derive(Clone, Default)]
pub struct Remapped {
    pub version: u64,
    pub mappings: Arc<BTreeMap<String, Arc<MdbListEpisodeMapping>>>,
}
impl Remapped {
    pub fn get(&self, content_id: &str) -> Option<Arc<MdbListEpisodeMapping>> {
        self.mappings.get(content_id).cloned()
    }
}

#[derive(Default)]
struct MappingState {
    resolved: HashMap<String, Arc<MdbListEpisodeMapping>>,
    prefetched: HashSet<String>,
    in_flight: HashMap<String, Resolution>,
    addon_cache: HashMap<String, EpisodeList>,
}

pub struct MdbListEpisodeMappingService {
    core: Arc<Core>,
    state: Mutex<MappingState>,
    pub remapped: StateFlow<Remapped>,
}

impl MdbListEpisodeMappingService {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, state: Default::default(), remapped: StateFlow::new(Remapped::default()) }
    }

    /// The mapping for `content_id` when it was already resolved, without touching the network.
    pub fn cached(&self, content_id: &str) -> Option<Arc<MdbListEpisodeMapping>> {
        self.state.lock().resolved.get(content_id.trim()).cloned()
    }

    pub async fn resolve(&self, content_id: &str, projection: &MdbListProgressProjection) -> Option<Arc<MdbListEpisodeMapping>> {
        let key = content_id.trim();
        if key.is_empty() {
            return None;
        }
        if let Some(cached) = self.cached(key) {
            return Some(self.remember(key, cached, projection));
        }
        let cell = self.state.lock().in_flight.entry(key.to_string()).or_default().clone();
        let mapping = cell.get_or_init(|| async {
            let mapping = self.load(key, projection.tmdb_show_id(key)).await.map(Arc::new);
            if let Some(mapping) = &mapping {
                self.remember(key, mapping.clone(), projection);
            }
            mapping
        })
        .await
        .clone();
        let mut state = self.state.lock();
        if state.in_flight.get(key).is_some_and(|held| Arc::ptr_eq(held, &cell)) {
            state.in_flight.remove(key);
        }
        mapping
    }

    /// Resolves in the background the shows in `content_ids` that were not tried yet.
    pub fn prefetch(&self, content_ids: Vec<String>, projection: Arc<MdbListProgressProjection>) {
        let pending: Vec<String> = {
            let mut state = self.state.lock();
            content_ids.into_iter()
                .filter(|id| !state.resolved.contains_key(id) && state.prefetched.insert(id.clone()))
                .collect()
        };
        if pending.is_empty() {
            return;
        }
        let core = self.core.clone();
        tokio::spawn(async move {
            let app = core.app();
            for id in pending {
                app.metadata.mdb_list_tracker.episode_mappings.resolve(&id, &projection).await;
            }
        });
    }

    /// `reference` with its episode moved from the addon's numbering to TMDB's.
    pub async fn to_mdb_list_numbering(
        &self,
        reference: TrackingMediaReference,
        projection: &MdbListProgressProjection,
    ) -> TrackingMediaReference {
        if reference.kind == TrackingMediaKind::Movie {
            return reference;
        }
        let (Some(episode), Some(catalog)) = (reference.episode.clone(), reference.catalog.clone()) else { return reference };
        let Some(season) = episode.season else { return reference };
        let Some(mapping) = self.resolve(&catalog.content_id, projection).await else { return reference };
        let Some(tmdb) = mapping.to_tmdb(season, episode.number, catalog.video_id.as_deref()) else { return reference };
        if tmdb.season == season && tmdb.episode == episode.number {
            return reference;
        }
        let mut out = reference;
        if let Some(e) = out.episode.as_mut() {
            e.season = Some(tmdb.season);
            e.number = tmdb.episode;
        }
        out
    }

    /// Keeps `mapping` under every id MDBList knows the show by.
    fn remember(&self, content_id: &str, mapping: Arc<MdbListEpisodeMapping>, projection: &MdbListProgressProjection) -> Arc<MdbListEpisodeMapping> {
        let mut ids = projection.show_id_siblings.get(content_id).cloned().unwrap_or_default();
        ids.insert(content_id.to_string());
        let changed = {
            let mut state = self.state.lock();
            let differs = ids.iter().any(|id| !state.resolved.get(id).is_some_and(|m| Arc::ptr_eq(m, &mapping)));
            if differs {
                ids.iter().for_each(|id| { state.resolved.insert(id.clone(), mapping.clone()); });
            }
            differs
        };
        if changed && mapping.remaps() {
            self.remapped.modify(|r| {
                let mut next = (*r.mappings).clone();
                ids.iter().for_each(|id| { next.insert(id.clone(), mapping.clone()); });
                r.mappings = Arc::new(next);
                r.version += 1;
            });
        }
        mapping
    }

    pub fn clear(&self) {
        {
            let mut state = self.state.lock();
            state.resolved.clear();
            state.prefetched.clear();
        }
        self.remapped.modify(|r| {
            r.mappings = Arc::default();
            r.version += 1;
        });
    }

    /// Kotlin `AddonEpisodeList.get`: cached, one request per show at a time, empty answers asked again.
    async fn addon_episodes(&self, content_id: &str, content_type: &str) -> Vec<EpisodeMappingEntry> {
        let key = format!("{}|{}", content_type.trim().to_lowercase(), content_id.trim());
        let cell = self.state.lock().addon_cache.entry(key.clone()).or_default().clone();
        let episodes = cell.get_or_init(|| fetch_addon_episodes(&self.core, content_id, content_type)).await.clone();
        if episodes.is_empty() {
            let mut state = self.state.lock();
            if state.addon_cache.get(&key).is_some_and(|held| Arc::ptr_eq(held, &cell)) {
                state.addon_cache.remove(&key);
            }
        }
        episodes
    }

    async fn load(&self, content_id: &str, tmdb_show_id: Option<i64>) -> Option<MdbListEpisodeMapping> {
        let addon = self.addon_episodes(content_id, "series").await;
        if addon.is_empty() {
            return None;
        }
        let tmdb_id = match tmdb_show_id {
            Some(id) => id,
            None => self.tmdb_show_id(content_id).await?,
        };
        let seasons = self.tmdb_season_counts(tmdb_id).await;
        if seasons.is_empty() {
            return None;
        }
        if seasons.keys().copied().collect::<BTreeSet<_>>() == addon.iter().map(|e| e.season).collect() {
            return Some(MdbListEpisodeMapping::default());
        }
        let permits = Semaphore::new(TMDB_SEASON_REQUEST_CONCURRENCY);
        let by_season = futures::future::join_all(seasons.keys().map(|&season| {
            let permits = &permits;
            async move {
                let _permit = permits.acquire().await.ok();
                self.tmdb_episodes(tmdb_id, season).await
            }
        }))
        .await;
        // A season that failed to load would shift every episode matched by position after it.
        if by_season.iter().any(Vec::is_empty) {
            return None;
        }
        let tmdb: Vec<EpisodeMappingEntry> = by_season.into_iter().flatten().collect();
        crate::core::log::line("MdbListEpMap", &format!("remapping: addon={} tmdb={}", addon.len(), tmdb.len()));
        Some(MdbListEpisodeMapping::between(&addon, &tmdb))
    }

    async fn tmdb_fetch(&self, endpoint: &str, query: &[(&str, &str)]) -> Option<Value> {
        let app = self.core.app();
        let api_key = app.metadata.tmdb_settings_repository.effective_api_key();
        if api_key.trim().is_empty() {
            return None;
        }
        let query: Vec<(String, String)> = query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let url = crate::metadata::build_tmdb_url(endpoint, &api_key, &query);
        let text = self.core.http.get_text(&url, &[]).await.ok()?;
        serde_json::from_str(&text).ok()
    }

    async fn tmdb_show_id(&self, content_id: &str) -> Option<i64> {
        let ids = parse_tracking_external_ids(Some(content_id));
        if let Some(id) = ids.tmdb.filter(|id| *id > 0) {
            return Some(id);
        }
        if let Some(imdb) = ids.imdb {
            let app = self.core.app();
            return app.metadata.tmdb_service.ensure_tmdb_id(&imdb, "tv", None).await?.parse().ok();
        }
        let tvdb = ids.tvdb?;
        let found = self.tmdb_fetch(&format!("find/{tvdb}"), &[("external_source", "tvdb_id")]).await?;
        found.get("tv_results")?.get(0)?.get("id")?.as_i64()
    }

    async fn tmdb_season_counts(&self, show_id: i64) -> BTreeMap<i32, i64> {
        let show = self.tmdb_fetch(&format!("tv/{show_id}"), &[("language", "en-US")]).await;
        show.as_ref().and_then(|s| s.get("seasons")).and_then(Value::as_array).into_iter().flatten()
            .filter_map(|s| {
                let number = s.get("season_number")?.as_i64().filter(|n| *n > 0)?;
                let count = s.get("episode_count")?.as_i64().filter(|n| *n > 0)?;
                Some((i32::try_from(number).ok()?, count))
            })
            .collect()
    }

    async fn tmdb_episodes(&self, show_id: i64, season: i32) -> Vec<EpisodeMappingEntry> {
        let body = self.tmdb_fetch(&format!("tv/{show_id}/season/{season}"), &[("language", "en-US")]).await;
        body.as_ref().and_then(|s| s.get("episodes")).and_then(Value::as_array).into_iter().flatten()
            .filter_map(|e| {
                let number = e.get("episode_number")?.as_i64().filter(|n| *n > 0)?;
                Some(EpisodeMappingEntry {
                    season,
                    episode: i32::try_from(number).ok()?,
                    title: e.get("name").and_then(Value::as_str).map(str::to_string),
                    video_id: None,
                })
            })
            .collect()
    }
}

/// Kotlin `MdbListRemapCache`: rebuilt only when the projection or the mappings change.
pub struct MdbListRemapCache<T> {
    last: Mutex<Option<(Arc<MdbListProgressProjection>, u64, T)>>,
}
impl<T> Default for MdbListRemapCache<T> {
    fn default() -> Self { Self { last: Mutex::new(None) } }
}
impl<T: Clone> MdbListRemapCache<T> {
    pub fn get(&self, projection: &Arc<MdbListProgressProjection>, version: u64, build: impl FnOnce() -> T) -> T {
        let mut last = self.last.lock();
        if let Some((held, held_version, value)) = last.as_ref() {
            if Arc::ptr_eq(held, projection) && *held_version == version {
                return value.clone();
            }
        }
        let value = build();
        *last = Some((projection.clone(), version, value.clone()));
        value
    }
}

/// Kotlin `MdbListProgressProjectionTest`.
#[cfg(test)]
mod projection_tests {
    use super::*;
    use crate::metadata::mdblist::writes::mutation_target;
    use crate::tracking::tracking_media::TrackingExternalIds;

    const AT: &str = "2026-09-06T00:00:00Z";

    fn movie() -> MdbListWatchedRecord {
        let ids = MdbListIds { imdb: Some("tt1".into()), tmdb: Some(1), ..Default::default() };
        MdbListWatchedRecord {
            r#type: MdbListItemType::Movie,
            media: MdbListMedia { title: Some("Movie 1".into()), ..MdbListMedia::of(ids) },
            watched_at: AT.into(),
            season: None,
            episode: None,
            episode_title: None,
            episode_tmdb_id: None,
            episode_tvdb_id: None,
        }
    }
    fn episode(season: i32, number: i32) -> MdbListWatchedRecord {
        MdbListWatchedRecord { r#type: MdbListItemType::Episode, season: Some(season), episode: Some(number), ..movie() }
    }
    fn playback(progress: f32, updated_at: &str) -> MdbListPlayback {
        MdbListPlayback {
            id: Some(7),
            r#type: MdbListItemType::Movie,
            media: movie().media,
            progress,
            updated_at: updated_at.into(),
            season: None,
            episode: None,
            episode_title: None,
            episode_tmdb_id: None,
            episode_tvdb_id: None,
            runtime_minutes: None,
        }
    }
    fn snapshot(watched: Vec<MdbListWatchedRecord>, playback: Vec<MdbListPlayback>) -> MdbListSyncSnapshot {
        MdbListSyncSnapshot { watched, playback, ..MdbListSyncSnapshot::new(42) }
    }
    fn dropped(season: Option<i32>) -> Vec<MdbListDroppedRecord> {
        vec![MdbListDroppedRecord { ids: MdbListIds { tmdb: Some(1), ..Default::default() }, season }]
    }

    #[test]
    fn playback_uses_runtime_and_stops_at_the_completion_threshold() {
        let mut row = playback(79.99, AT);
        row.media.runtime_minutes = Some(100);
        let projection = MdbListProgressProjection::new(&snapshot(Vec::new(), vec![row.clone()]));
        assert_eq!(projection.progress.len(), 1);
        let entry = &projection.progress[0];
        assert_eq!(entry.duration_ms, 6_000_000);
        assert_eq!(entry.last_position_ms, (6_000_000.0 * f64::from(79.99f32) / 100.0) as i64);
        assert!(!entry.is_effectively_completed());
        assert_eq!(entry.source, "mdblist_playback");
        row.progress = 80.0;
        assert!(MdbListProgressProjection::new(&snapshot(Vec::new(), vec![row])).progress.is_empty());
    }

    #[test]
    fn completed_episodes_provide_aliases_and_next_up_seeds() {
        let projection = MdbListProgressProjection::new(&snapshot(vec![episode(2, 4)], Vec::new()));
        assert!(projection.watched_keys.contains(&crate::watch::watched_item_key("series", "tmdb:1", Some(2), Some(4))));
        assert!(!projection.watched_keys.contains(&crate::watch::watched_item_key("series", "tt1", Some(2), Some(5))));
        assert_eq!(projection.watched_items.len(), 1);
        assert_eq!(projection.watched_items[0].video_id.as_deref(), Some("tt1:2:4"));
        assert_eq!(projection.next_up_seeds.len(), 1);
        assert!(projection.next_up_seeds[0].is_effectively_completed());
        assert_eq!(projection.next_up_seeds[0].season_number, Some(2));
    }

    #[test]
    fn dropped_shows_and_seasons_hide_only_matching_progress() {
        let row = MdbListPlayback { r#type: MdbListItemType::Episode, season: Some(2), episode: Some(4), ..playback(40.0, AT) };
        let mut base = snapshot(vec![episode(1, 1)], vec![row]);
        base.dropped = dropped(Some(2));
        let projection = MdbListProgressProjection::new(&base);
        assert!(projection.progress.is_empty());
        assert!(!projection.next_up_seeds.is_empty());
        assert!(projection.is_hidden("tt1", Some(2)));
        assert!(!projection.is_hidden("tt1", Some(1)));
        base.dropped = dropped(None);
        let projection = MdbListProgressProjection::new(&base);
        assert!(projection.next_up_seeds.is_empty());
        assert!(projection.hidden_content_ids.contains("tt1"));
    }

    #[test]
    fn a_newer_rewatch_keeps_resume_but_stale_playback_does_not() {
        let stale = snapshot(vec![movie()], vec![playback(40.0, AT)]);
        assert!(MdbListProgressProjection::new(&stale).progress.is_empty());
        let newer = snapshot(vec![movie()], vec![playback(40.0, "2026-09-06T01:00:00Z")]);
        assert_eq!(MdbListProgressProjection::new(&newer).progress.len(), 1);
    }

    #[test]
    fn percent_truncation_keeps_every_hundredth_and_never_crosses_completion() {
        let reference = TrackingMediaReference {
            kind: TrackingMediaKind::Movie,
            title: None,
            year: None,
            ids: TrackingExternalIds { tmdb: Some(1), ..Default::default() },
            episode: None,
            catalog: None,
            poster_url: None,
        };
        let target = mutation_target(&MdbListSyncSnapshot::new(42), &reference).expect("target");
        let sent = |value: f64| target.scrobble_body(Some(value)).expect("body")["progress"].as_f64();
        for hundredths in 0..=10_000 {
            let value = f64::from(hundredths) / 100.0;
            assert_eq!(sent(value), Some(value));
        }
        assert_eq!(sent(79.999999), Some(79.99));
        assert_eq!(sent(0.00001), Some(0.0));
    }
}
