//! MdbListMutationTarget, HistoryPayload, HistoryService, ScrobbleReceipt, ScrobbleService, UserRatings.
use std::collections::{BTreeSet, HashSet};

use serde_json::{json, Map, Value};

use super::auth::MdbListAuthScope;
use super::http::{query, MdbListApiException, MdbListHttpResponse};
use super::values::*;
use crate::core::time::{millis_to_iso, now_millis};
use crate::tracking::{
    TrackingExternalIds, TrackingHistoryItem, TrackingMediaKind, TrackingMediaReference, TrackingMutationResult,
    TrackingRefreshIntent, TrackingScrobbleAction, TrackingScrobbleEvent,
};

// ---- MdbListMutationTarget.kt ----

#[derive(Clone, Debug, PartialEq)]
pub struct MdbListMutationTarget {
    pub r#type: MdbListItemType,
    pub media: MdbListMedia,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_title: Option<String>,
    pub episode_tmdb_id: Option<i64>,
    pub episode_tvdb_id: Option<i64>,
    pub scrobble_coordinates_resolved: bool,
}

impl MdbListMutationTarget {
    pub fn key(&self) -> String {
        format!("{}:{}:{}:{}", self.r#type.name(), self.media.ids.key(), self.season.unwrap_or(-1), self.episode.unwrap_or(-1))
    }
    fn matches_episode(&self, tmdb: Option<i64>, tvdb: Option<i64>, season: Option<i32>, episode: Option<i32>) -> bool {
        (self.episode_tmdb_id.is_some() && self.episode_tmdb_id == tmdb)
            || (self.episode_tvdb_id.is_some() && self.episode_tvdb_id == tvdb)
            || (self.season == season && self.episode == episode)
    }
    pub fn matches_watched(&self, r: &MdbListWatchedRecord) -> bool {
        r.r#type == self.r#type && self.media.ids.matches(&r.media.ids)
            && (self.r#type != MdbListItemType::Episode
                || self.matches_episode(r.episode_tmdb_id, r.episode_tvdb_id, r.season, r.episode))
    }
    pub fn matches_playback(&self, r: &MdbListPlayback) -> bool {
        r.r#type == self.r#type && self.media.ids.matches(&r.media.ids) && self.season == r.season && self.episode == r.episode
    }
    /// Whether marking this target watched also finishes the paused session.
    pub fn covers(&self, r: &MdbListPlayback) -> bool {
        match self.r#type {
            MdbListItemType::Show => r.r#type == MdbListItemType::Episode
                && self.media.ids.matches(&r.media.ids)
                && (self.season.is_none() || self.season == r.season),
            MdbListItemType::Episode => r.r#type == MdbListItemType::Episode
                && self.media.ids.matches(&r.media.ids)
                && self.matches_episode(r.episode_tmdb_id, r.episode_tvdb_id, r.season, r.episode),
            _ => self.matches_playback(r),
        }
    }
    pub fn matches_rating(&self, r: &MdbListRatingRecord) -> bool {
        r.r#type == self.r#type && r.media.ids.matches(&self.media.ids)
            && (r.r#type != MdbListItemType::Episode
                || (r.episode_tmdb_id.is_some() && r.episode_tmdb_id == self.episode_tmdb_id)
                || (r.episode_tvdb_id.is_some() && r.episode_tvdb_id == self.episode_tvdb_id)
                || (r.season == self.season && r.episode == self.episode))
    }
    pub fn watched(&self, at: &str) -> MdbListWatchedRecord {
        MdbListWatchedRecord {
            r#type: self.r#type,
            media: self.media.clone(),
            watched_at: at.to_string(),
            season: self.season,
            episode: self.episode,
            episode_title: self.episode_title.clone(),
            episode_tmdb_id: self.episode_tmdb_id,
            episode_tvdb_id: self.episode_tvdb_id,
        }
    }
    pub fn scrobble_body(&self, progress: Option<f64>) -> anyhow::Result<Value> {
        anyhow::ensure!(
            self.r#type == MdbListItemType::Movie
                || self.r#type == MdbListItemType::Episode && self.scrobble_coordinates_resolved,
            "Only a film, or an episode with known numbering, can be scrobbled"
        );
        let mut entry = Map::new();
        entry.insert("ids".into(), Value::Object(request_ids(&self.media.ids)));
        if self.r#type == MdbListItemType::Episode {
            entry.insert("season".into(), self.season.ok_or_else(|| anyhow::anyhow!("The episode has no season number"))?.into());
            entry.insert("episode".into(), self.episode.ok_or_else(|| anyhow::anyhow!("The episode has no episode number"))?.into());
        }
        let mut body = Map::new();
        body.insert(if self.r#type == MdbListItemType::Movie { "movie" } else { "show" }.into(), Value::Object(entry));
        if let Some(progress) = progress {
            anyhow::ensure!(progress.is_finite() && (0.0..=100.0).contains(&progress), "Playback progress must be between 0 and 100");
            // Cut (not round) to two decimals.
            let value = if progress < 0.01 {
                0.0
            } else {
                let decimal = progress.to_string();
                let (whole, fraction) = decimal.split_once('.').unwrap_or((&decimal, "0"));
                format!("{whole}.{}", &fraction[..fraction.len().min(2)]).parse()?
            };
            body.insert("progress".into(), json!(value));
        }
        Ok(Value::Object(body))
    }
}

pub fn request_ids(ids: &MdbListIds) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(v) = &ids.imdb { out.insert("imdb".into(), v.clone().into()); }
    if let Some(v) = ids.tmdb { out.insert("tmdb".into(), v.into()); }
    if let Some(v) = ids.tvdb { out.insert("tvdb".into(), v.into()); }
    if let Some(v) = ids.trakt { out.insert("trakt".into(), v.into()); }
    if let Some(v) = &ids.mdblist { out.insert("mdblist".into(), v.clone().into()); }
    out
}

pub fn to_mdb_list_ids(ids: &TrackingExternalIds) -> Option<MdbListIds> {
    let out = MdbListIds {
        imdb: ids.imdb.clone().filter(|v| is_imdb_id(v)),
        tmdb: ids.tmdb.filter(|v| *v > 0),
        tvdb: ids.tvdb.as_deref().and_then(|v| v.parse::<i64>().ok()).filter(|v| *v > 0),
        trakt: ids.trakt.filter(|v| *v > 0),
        mdblist: ids.mdblist.clone().filter(|v| !v.trim().is_empty()),
    };
    out.has_any().then_some(out)
}

pub fn mutation_target(snapshot: &MdbListSyncSnapshot, reference: &TrackingMediaReference) -> Option<MdbListMutationTarget> {
    let ids = to_mdb_list_ids(&reference.ids)?;
    let is_movie = reference.kind == TrackingMediaKind::Movie
        || reference.catalog.as_ref().is_some_and(|c| c.content_type == "movie" || c.content_type == "film");
    let r#type = if is_movie {
        MdbListItemType::Movie
    } else if reference.episode.is_some() {
        MdbListItemType::Episode
    } else {
        MdbListItemType::Show
    };
    let index = MdbListMediaIndex::new(snapshot);
    let media = index.resolve(r#type, &ids).merged(&MdbListMedia {
        ids: ids.clone(),
        title: reference.title.clone(),
        year: reference.year,
        poster: reference.poster_url.clone(),
        backdrop: None,
        runtime_minutes: None,
    });
    let episode = reference.episode.as_ref().filter(|_| !is_movie);
    let known = episode.and_then(|e| {
        snapshot.watched.iter().find(|r| {
            r.r#type == MdbListItemType::Episode && r.media.ids.matches(&ids)
                && ((e.tmdb_id.is_some() && e.tmdb_id == r.episode_tmdb_id)
                    || (e.tvdb_id.is_some() && e.tvdb_id == r.episode_tvdb_id)
                    || (!e.uses_tvdb_season_mapping && e.season == r.season && Some(e.number) == r.episode))
        })
    });
    let season = known.and_then(|k| k.season).or_else(|| episode.and_then(|e| e.season));
    let number_ = known.and_then(|k| k.episode).or_else(|| episode.map(|e| e.number));
    if r#type == MdbListItemType::Episode && !(season.is_some_and(|s| s >= 0) && number_.is_some_and(|n| n >= 1)) {
        return None;
    }
    Some(MdbListMutationTarget {
        r#type,
        media,
        season,
        episode: number_,
        episode_title: known.and_then(|k| k.episode_title.clone()).or_else(|| episode.and_then(|e| e.title.clone())),
        episode_tmdb_id: known.and_then(|k| k.episode_tmdb_id).or_else(|| episode.and_then(|e| e.tmdb_id)),
        episode_tvdb_id: known.and_then(|k| k.episode_tvdb_id).or_else(|| episode.and_then(|e| e.tvdb_id)),
        scrobble_coordinates_resolved: !episode.is_some_and(|e| e.uses_tvdb_season_mapping) || known.is_some(),
    })
}

// ---- MdbListHistoryPayload.kt ----

pub struct MdbListHistoryChange {
    pub target: MdbListMutationTarget,
    pub watched_at: Option<String>,
}

/// The movies / episodes / shows-seasons-episodes request body; `field` is added where its value is set.
pub fn sync_payload(entries: &[(&MdbListMutationTarget, Option<Value>)], field: &str) -> String {
    let mut groups: Vec<(&str, Vec<Value>)> = Vec::new();
    for (target, value) in entries {
        let group = match target.r#type {
            MdbListItemType::Movie => "movies",
            MdbListItemType::Episode if target.episode_tmdb_id.is_some() || target.episode_tvdb_id.is_some() => "episodes",
            _ => "shows",
        };
        let mut item = Map::new();
        let ids = if group == "episodes" {
            let mut ids = Map::new();
            if let Some(v) = target.episode_tmdb_id { ids.insert("tmdb".into(), v.into()); }
            if let Some(v) = target.episode_tvdb_id { ids.insert("tvdb".into(), v.into()); }
            ids
        } else {
            request_ids(&target.media.ids)
        };
        item.insert("ids".into(), Value::Object(ids));
        if group == "shows" && target.r#type == MdbListItemType::Episode {
            let mut episode = Map::new();
            episode.insert("number".into(), json!(target.episode));
            if let Some(v) = value { episode.insert(field.into(), v.clone()); }
            item.insert("seasons".into(), json!([{ "number": target.season, "episodes": [episode] }]));
        } else if let Some(v) = value {
            item.insert(field.into(), v.clone());
        }
        match groups.iter_mut().find(|(name, _)| *name == group) {
            Some((_, items)) => items.push(Value::Object(item)),
            None => groups.push((group, vec![Value::Object(item)])),
        }
    }
    Value::Object(groups.into_iter().map(|(k, v)| (k.to_string(), Value::Array(v))).collect()).to_string()
}

pub fn history_payload(changes: &[MdbListHistoryChange]) -> String {
    let entries: Vec<(&MdbListMutationTarget, Option<Value>)> =
        changes.iter().map(|c| (&c.target, c.watched_at.clone().map(Value::String))).collect();
    sync_payload(&entries, "watched_at")
}

pub struct MdbListHistoryReceipt {
    pub confirmed: Vec<MdbListWatchedRecord>,
    pub complete: bool,
    pub needs_snapshot: bool,
    pub not_found_count: i32,
}

pub fn decode_history_receipt(body: &str, changes: &[MdbListHistoryChange], remove: bool) -> Decoded<MdbListHistoryReceipt> {
    let root = response_element(body)?;
    let payload = object(&root)?;
    let counts = match child(payload, if remove { "deleted" } else { "updated" })? {
        Some(counts) => counts,
        None => (if remove { child(payload, "removed")? } else { None }).ok_or(MdbListDecodingException)?,
    };
    let mut failures: i64 = 0;
    if let Some(not_found) = child(payload, "not_found")? {
        for value in not_found.values() {
            failures += match value {
                Value::Array(a) => a.len() as i64,
                other => other.to_string().parse::<i32>().map(|n| i64::from(n.max(0))).map_err(|_| MdbListDecodingException)?,
            };
        }
    }
    let errors = array(payload, "errors")?.len() as i64;
    let types: HashSet<MdbListItemType> = changes.iter().map(|c| c.target.r#type).collect();
    let complete = failures == 0 && errors == 0 && types.into_iter().all(|t| {
        let requested = changes.iter().filter(|c| c.target.r#type == t).count() as i64;
        i64::from(integer(counts, &[&format!("{}s", t.lower())]).unwrap_or(0)) >= requested
    });
    let plays = if remove {
        Vec::new()
    } else {
        array(payload, "plays")?.iter().map(|p| decode_play(object(p)?, changes)).collect::<Decoded<Vec<_>>>()?
    };
    let confirmed = if !plays.is_empty() {
        plays
    } else if complete && !remove {
        changes.iter().filter(|c| c.target.r#type != MdbListItemType::Show)
            .map(|c| c.watched_at.as_deref().map(|at| c.target.watched(at)).ok_or(MdbListDecodingException))
            .collect::<Decoded<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let has_expansion = changes.iter().any(|c| c.target.r#type == MdbListItemType::Show);
    let not_found_count = if complete {
        0
    } else {
        failures.max(errors).max(changes.len() as i64 - confirmed.len() as i64).max(1) as i32
    };
    Ok(MdbListHistoryReceipt {
        needs_snapshot: !complete || has_expansion || confirmed.len() != changes.len() && !remove,
        confirmed,
        complete,
        not_found_count,
    })
}

fn decode_play(row: &Map<String, Value>, changes: &[MdbListHistoryChange]) -> Decoded<MdbListWatchedRecord> {
    let r#type = match text(row, &["type"]).as_deref() {
        Some("movie") => MdbListItemType::Movie,
        Some("episode") => MdbListItemType::Episode,
        _ => return Err(MdbListDecodingException),
    };
    let is_episode = r#type == MdbListItemType::Episode;
    let ids = decode_ids(if is_episode { child(row, "show")?.ok_or(MdbListDecodingException)? } else { row })?;
    let season = if is_episode {
        Some(integer(row, &["season"]).filter(|s| *s >= 0).ok_or(MdbListDecodingException)?)
    } else {
        None
    };
    let episode = if is_episode {
        Some(integer(row, &["number", "episode"]).filter(|e| *e > 0).ok_or(MdbListDecodingException)?)
    } else {
        None
    };
    let episode_ids = child(row, "ids")?.filter(|_| is_episode);
    let mut record = MdbListWatchedRecord {
        r#type,
        media: MdbListMedia::of(ids.clone()),
        watched_at: timestamp(row, &["watched_at"])?.ok_or(MdbListDecodingException)?,
        season,
        episode,
        episode_title: None,
        episode_tmdb_id: episode_ids.and_then(|i| number(i, &["tmdb"])),
        episode_tvdb_id: episode_ids.and_then(|i| number(i, &["tvdb"])),
    };
    let requested = changes.iter().find(|c| c.target.matches_watched(&record))
        .or_else(|| changes.iter().find(|c| c.target.r#type == MdbListItemType::Show && c.target.media.ids.matches(&ids)))
        .map(|c| &c.target)
        .ok_or(MdbListDecodingException)?;
    record.media = record.media.merged(&requested.media);
    record.episode_title = requested.episode_title.clone();
    Ok(record)
}

// ---- MdbListScrobbleReceipt.kt ----

pub struct MdbListScrobbleReceipt {
    pub target: MdbListMutationTarget,
    pub action: TrackingScrobbleAction,
    pub progress: f32,
    pub timestamp: String,
    pub playback_id: Option<i64>,
    pub completion_percent: f32,
    /// What the server says it did.
    pub server_action: String,
}
impl MdbListScrobbleReceipt {
    pub fn is_watched(&self) -> bool {
        match self.server_action.as_str() {
            "scrobble" => true,
            "pause" | "start" | "skip" => false,
            _ => self.action != TrackingScrobbleAction::Start && self.progress >= self.completion_percent,
        }
    }
}

pub fn decode_scrobble_receipt(
    response: &MdbListHttpResponse,
    target: &MdbListMutationTarget,
    action: TrackingScrobbleAction,
    now_epoch_ms: i64,
    completion_percent: f32,
) -> Decoded<MdbListScrobbleReceipt> {
    let root = response_element(&response.body)?;
    let body = object(&root)?;
    let accepted: &[&str] = if action == TrackingScrobbleAction::Start { &["start"] } else { &["pause", "stop", "scrobble", "skip"] };
    let server_action = text(body, &["action"]).filter(|a| accepted.contains(&a.as_str())).ok_or(MdbListDecodingException)?;
    let progress = text(body, &["progress"]).and_then(|p| p.parse::<f32>().ok())
        .filter(|p| p.is_finite() && (0.0..=100.0).contains(p))
        .ok_or(MdbListDecodingException)?;
    let episode = child(body, "episode")?;
    let parent = match child(body, if target.r#type == MdbListItemType::Movie { "movie" } else { "show" })? {
        Some(parent) => Some(parent),
        None => match episode { Some(e) => child(e, "show")?, None => None },
    };
    let media = match parent {
        Some(parent) => {
            let media = decode_media(parent)?;
            if !media.ids.matches(&target.media.ids) {
                return Err(MdbListDecodingException);
            }
            media.merged(&target.media)
        }
        None => target.media.clone(),
    };
    let ids = match episode { Some(e) => child(e, "ids")?, None => None };
    let resolved = MdbListMutationTarget {
        media,
        season: episode.and_then(|e| integer(e, &["season"])).or(target.season),
        episode: episode.and_then(|e| integer(e, &["number", "episode"])).or(target.episode),
        episode_title: episode.and_then(|e| text(e, &["title", "name"])).or_else(|| target.episode_title.clone()),
        episode_tmdb_id: ids.and_then(|i| number(i, &["tmdb", "tmdbid"])).or(target.episode_tmdb_id),
        episode_tvdb_id: ids.and_then(|i| number(i, &["tvdb", "tvdbid"])).or(target.episode_tvdb_id),
        ..target.clone()
    };
    if resolved.r#type == MdbListItemType::Episode
        && !(resolved.season.is_some_and(|s| s >= 0) && resolved.episode.is_some_and(|e| e >= 1))
    {
        return Err(MdbListDecodingException);
    }
    let timestamp = match timestamp(body, &["watched_at", "paused_at"])? {
        Some(value) => value,
        None => {
            let started = self::timestamp(body, &["started_at"])?.filter(|_| action == TrackingScrobbleAction::Start);
            started
                .or_else(|| {
                    response.header("Date")
                        .and_then(|d| chrono::DateTime::parse_from_rfc2822(d).ok())
                        .map(|d| millis_to_iso(d.timestamp_millis()))
                })
                .unwrap_or_else(|| millis_to_iso(now_epoch_ms))
        }
    };
    Ok(MdbListScrobbleReceipt {
        target: resolved,
        action,
        progress,
        timestamp,
        playback_id: number(body, &["id"]).filter(|i| *i > 0),
        completion_percent,
        server_action,
    })
}

pub fn apply_scrobble(mut snapshot: MdbListSyncSnapshot, receipt: &MdbListScrobbleReceipt) -> MdbListSyncSnapshot {
    if receipt.server_action == "skip" {
        return snapshot;
    }
    let target = &receipt.target;
    let previous_id = snapshot.playback.iter().find(|p| target.matches_playback(p)).and_then(|p| p.id);
    snapshot.playback.retain(|p| !target.matches_playback(p));
    if receipt.action == TrackingScrobbleAction::Start {
        return snapshot;
    }
    if receipt.is_watched() {
        snapshot.watched.retain(|w| !target.matches_watched(w));
        snapshot.watched.push(target.watched(&receipt.timestamp));
    } else {
        snapshot.playback.push(MdbListPlayback {
            id: receipt.playback_id.or(previous_id),
            r#type: target.r#type,
            media: target.media.clone(),
            progress: receipt.progress,
            updated_at: receipt.timestamp.clone(),
            season: target.season,
            episode: target.episode,
            episode_title: target.episode_title.clone(),
            episode_tmdb_id: target.episode_tmdb_id,
            episode_tvdb_id: target.episode_tvdb_id,
            runtime_minutes: None,
        });
    }
    snapshot.normalize_media()
}

// ---- MdbListHistoryService.kt / ScrobbleService.kt / UserRatings.kt ----

use super::sync::MdbListSyncRepository;
use crate::core::config::VERSION_NAME;
use crate::core::Core;
use std::sync::Arc;

const MIN_PROGRESS_QUERY_KEY: &str = "min_progress";
const SCROBBLE_APP_NAME: &str = "NuvioMobile";

#[derive(Clone)]
pub struct MdbListWrites {
    pub core: Arc<Core>,
}

impl MdbListWrites {
    pub async fn history_add(&self, scope: MdbListAuthScope, items: Vec<TrackingHistoryItem>) -> anyhow::Result<TrackingMutationResult> {
        self.history(scope, items, false).await
    }
    pub async fn history_remove(&self, scope: MdbListAuthScope, items: Vec<TrackingMediaReference>) -> anyhow::Result<TrackingMutationResult> {
        let items = items.into_iter().map(|media| TrackingHistoryItem::new(media, None)).collect();
        self.history(scope, items, true).await
    }

    async fn history(&self, scope: MdbListAuthScope, items: Vec<TrackingHistoryItem>, remove: bool) -> anyhow::Result<TrackingMutationResult> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let sync: &MdbListSyncRepository = &tracker.sync;
        let resolvable: Vec<&TrackingHistoryItem> = items.iter().filter(|i| to_mdb_list_ids(&i.media.ids).is_some()).collect();
        let mut failed = (items.len() - resolvable.len()) as i32;
        for batch in resolvable.chunks(100) {
            let result = sync.write(scope, &[MdbListSyncBucket::Watched, MdbListSyncBucket::Playback], |snapshot| async move {
                let mapped: Vec<MdbListHistoryChange> = batch.iter().filter_map(|item| {
                    mutation_target(&snapshot, &item.media).map(|target| MdbListHistoryChange {
                        target,
                        watched_at: (!remove).then(|| millis_to_iso(item.watched_at_epoch_ms.unwrap_or_else(now_millis))),
                    })
                }).collect();
                let mapped_count = mapped.len() as i32;
                let mut seen = BTreeSet::new();
                let changes: Vec<MdbListHistoryChange> = mapped.into_iter().filter(|c| seen.insert(c.target.key())).collect();
                let size = batch.len() as i32;
                let mut next = (*snapshot).clone();
                if changes.is_empty() {
                    return Ok((next, TrackingMutationResult { attempted_count: size, not_found_count: size, added_count: 0, resolutions: Vec::new() }));
                }
                let q = if remove { Vec::new() } else { query(&[("report_added", "true")]) };
                let path = if remove { "/sync/watched/remove" } else { "/sync/watched" };
                let response = tracker.api.post(path, &history_payload(&changes), scope, &q).await?;
                let receipt = decode_history_receipt(&response.body, &changes, remove)?;
                if remove && receipt.complete {
                    next.watched.retain(|record| {
                        !changes.iter().any(|c| {
                            c.target.matches_watched(record)
                                || c.target.r#type == MdbListItemType::Show && record.r#type != MdbListItemType::Movie
                                    && c.target.media.ids.matches(&record.media.ids)
                        })
                    });
                } else {
                    let confirmed: Vec<MdbListMutationTarget> = receipt.confirmed.iter().map(|r| MdbListMutationTarget {
                        r#type: r.r#type,
                        media: r.media.clone(),
                        season: r.season,
                        episode: r.episode,
                        episode_title: r.episode_title.clone(),
                        episode_tmdb_id: r.episode_tmdb_id,
                        episode_tvdb_id: r.episode_tvdb_id,
                        scrobble_coordinates_resolved: true,
                    }).collect();
                    next.watched.retain(|record| !confirmed.iter().any(|t| t.matches_watched(record)));
                    next.watched.extend(receipt.confirmed.iter().cloned());
                }
                if receipt.needs_snapshot {
                    next.invalidated_buckets.insert(MdbListSyncBucket::Watched);
                }
                // Marking watched ends the paused spot, or unmarking later would bring it back.
                if !remove {
                    let before = next.playback.len();
                    next.playback.retain(|session| !changes.iter().any(|c| c.target.covers(session)));
                    if next.playback.len() != before {
                        next.invalidated_buckets.insert(MdbListSyncBucket::Playback);
                    }
                }
                Ok((
                    next.normalize_media(),
                    TrackingMutationResult {
                        attempted_count: size,
                        not_found_count: (size - mapped_count + receipt.not_found_count).min(size),
                        added_count: 0,
                        resolutions: Vec::new(),
                    },
                ))
            })
            .await?;
            failed += result.not_found_count;
        }
        if sync.current_snapshot().is_some_and(|s| !s.invalidated_buckets.is_empty()) {
            sync.refresh_async(TrackingRefreshIntent::Invalidated);
        }
        Ok(TrackingMutationResult { attempted_count: items.len() as i32, not_found_count: failed, added_count: 0, resolutions: Vec::new() })
    }

    pub async fn scrobble(&self, scope: MdbListAuthScope, action: TrackingScrobbleAction, event: TrackingScrobbleEvent) -> anyhow::Result<()> {
        if !event.progress_percent.is_finite() || to_mdb_list_ids(&event.media.ids).is_none() {
            return Ok(());
        }
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let settings = &app.tracking.tracking_settings_repository;
        settings.ensure_loaded();
        let setting = settings.ui_state.with(|s| s.mdblist_watched_threshold_percent);
        // The credits marker, when there is a usable one, outranks the setting.
        let threshold = crate::tracking::simkl::simkl_completion_threshold_percent(setting, event.content_end_percent) as i32;
        tracker.sync.write(scope, &[MdbListSyncBucket::Watched, MdbListSyncBucket::Playback], |snapshot| async move {
            let next = (*snapshot).clone();
            let Some(target) = mutation_target(&snapshot, &event.media) else { return Ok((next, ())) };
            if target.r#type == MdbListItemType::Show || !target.scrobble_coordinates_resolved {
                return Ok((next, ()));
            }
            let progress = event.progress_percent.clamp(0.0, 100.0);
            let mut body = target.scrobble_body(Some(progress))?;
            body["app_name"] = SCROBBLE_APP_NAME.into();
            body["app_version"] = Some(VERSION_NAME).filter(|v| !v.trim().is_empty()).unwrap_or("dev").into();
            let path = format!("/v2/scrobble/{}", action.wire_value());
            let q = query(&[(MIN_PROGRESS_QUERY_KEY, &threshold.to_string())]);
            let now = now_millis();
            let receipt = match tracker.api.post(&path, &body.to_string(), scope, &q).await {
                Ok(response) => decode_scrobble_receipt(&response, &target, action, now, threshold as f32)?,
                // A repeated stop within a day: the watch is already recorded.
                Err(error) if action == TrackingScrobbleAction::Stop
                    && error.downcast_ref::<MdbListApiException>().and_then(|e| e.status) == Some(409) =>
                {
                    MdbListScrobbleReceipt {
                        target,
                        action,
                        progress: progress as f32,
                        timestamp: millis_to_iso(now),
                        playback_id: None,
                        completion_percent: threshold as f32,
                        server_action: "scrobble".to_string(),
                    }
                }
                Err(error) => return Err(error.into()),
            };
            Ok((apply_scrobble(next, &receipt), ()))
        })
        .await
    }

    pub async fn clear_scrobble(&self, scope: MdbListAuthScope, content_id: &str, season: Option<i32>, episode: Option<i32>) -> anyhow::Result<()> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        tracker.sync.ensure_loaded().await?;
        let sessions: Vec<MdbListPlayback> = tracker.sync.current_snapshot()
            .map(|s| {
                s.playback.iter().filter(|p| {
                    p.media.ids.aliases().iter().any(|a| a == content_id)
                        && (season.is_none() || episode.is_none() || p.season == season && p.episode == episode)
                }).cloned().collect()
            })
            .unwrap_or_default();
        for session in sessions {
            tracker.sync.write(scope, &[MdbListSyncBucket::Playback], |snapshot| async move {
                let target = MdbListMutationTarget {
                    r#type: session.r#type,
                    media: session.media,
                    season: session.season,
                    episode: session.episode,
                    episode_title: None,
                    episode_tmdb_id: None,
                    episode_tvdb_id: None,
                    scrobble_coordinates_resolved: true,
                };
                let outcome: anyhow::Result<()> = async {
                    let body = target.scrobble_body(None)?.to_string();
                    let response = tracker.api.post("/scrobble/clear", &body, scope, &[]).await?;
                    let root = response_element(&response.body)?;
                    let body = object(&root)?;
                    if text(body, &["action"]).as_deref() != Some("clear") || flag(body, "deleted").is_none() {
                        return Err(MdbListDecodingException.into());
                    }
                    Ok(())
                }
                .await;
                if let Err(error) = outcome {
                    if error.downcast_ref::<MdbListApiException>().and_then(|e| e.status) != Some(404) {
                        return Err(error);
                    }
                }
                let mut next = (*snapshot).clone();
                next.playback.retain(|p| !target.matches_playback(p));
                Ok((next, ()))
            })
            .await?;
        }
        Ok(())
    }

    pub fn user_rating(&self, reference: &TrackingMediaReference) -> Option<f64> {
        let app = self.core.app();
        let snapshot = app.metadata.mdb_list_tracker.sync.current_snapshot()?;
        let ratings = snapshot.ratings.as_ref()?;
        let target = mutation_target(&snapshot, reference)?;
        ratings.iter().find(|r| target.matches_rating(r)).map(|r| r.rating)
    }

    pub async fn rate(&self, profile_id: i32, media: &TrackingMediaReference, rating: Option<i32>) -> anyhow::Result<TrackingMutationResult> {
        let result = |not_found| TrackingMutationResult { attempted_count: 1, not_found_count: not_found, added_count: 0, resolutions: Vec::new() };
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = tracker.sync.current_scope()?;
        if scope.profile_id != profile_id {
            return Ok(result(1));
        }
        tracker.sync.write(scope, &[MdbListSyncBucket::Ratings], |snapshot| async move {
            let mut next = (*snapshot).clone();
            let Some(target) = mutation_target(&snapshot, media) else { return Ok((next, result(1))) };
            let path = if rating.is_none() { "/sync/ratings/remove" } else { "/sync/ratings" };
            let payload = sync_payload(&[(&target, rating.map(Value::from))], "rating");
            let response = tracker.api.post(path, &payload, scope, &[]).await?;
            let failed = rating_failures(&response.body)? > 0;
            if failed {
                next.invalidated_buckets.insert(MdbListSyncBucket::Ratings);
            } else if let Some(ratings) = next.ratings.as_mut() {
                ratings.retain(|r| !target.matches_rating(r));
                if let Some(rating) = rating {
                    ratings.push(MdbListRatingRecord {
                        r#type: target.r#type,
                        media: target.media.clone(),
                        rating: f64::from(rating),
                        rated_at: millis_to_iso(now_millis()),
                        season: target.season,
                        episode: target.episode,
                        episode_tmdb_id: target.episode_tmdb_id,
                        episode_tvdb_id: target.episode_tvdb_id,
                    });
                }
            }
            Ok((next, result(i32::from(failed))))
        })
        .await
    }
}
