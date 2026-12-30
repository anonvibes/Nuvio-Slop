//! SimklMutationRepository.kt: the Simkl writes and their request bodies.
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Map, Value};

use crate::core::Core;
use crate::tracking::tracking_media::*;
use crate::tracking::tracking_provider::TrackingProviderId;
use crate::tracking::tracking_reads::TrackingRefreshIntent;
use crate::tracking::tracking_writes::*;

use super::simkl_api_client::{SimklApiClient, SimklApiRequest, SimklApiResponse, SimklHttpMethod, SimklRetryPolicy};
use super::simkl_diagnostics::SimklRefreshOrigin;
use super::simkl_mutation_receipt::*;
use super::simkl_projections::{enrich_media_reference, resolve_anime_episode_for_simkl};
use super::simkl_scrobble_result::{to_simkl_scrobble_result, SimklScrobbleResult};

fn validated(all: bool) -> anyhow::Result<()> {
    anyhow::ensure!(all, "Simkl mutation requires a media ID or title for every item");
    Ok(())
}

fn none_attempted() -> TrackingMutationResult {
    TrackingMutationResult::default()
}

/// Kotlin `SimklMutationService`; one per write.
pub struct SimklMutationService<'a> {
    pub client: &'a SimklApiClient,
}

impl SimklMutationService<'_> {
    async fn write(&self, path: &str, body: String) -> anyhow::Result<SimklApiResponse> {
        let mut request = SimklApiRequest::new(SimklHttpMethod::Post, path);
        request.body = body;
        request.retry_policy = SimklRetryPolicy::SyncWrite;
        Ok(self.client.execute(request).await?)
    }

    pub async fn move_to_list(
        &self,
        items: &[TrackingMediaReference],
        destination: TrackingListStatus,
    ) -> anyhow::Result<Option<SimklMutationReceipt>> {
        validated(items.iter().all(TrackingMediaReference::has_resolvable_identity))?;
        if items.is_empty() {
            return Ok(None);
        }
        let response = self.write("/sync/add-to-list", build_simkl_list_mutation_body(items, destination)).await?;
        Ok(Some(to_list_mutation_receipt(&response, items)))
    }

    pub async fn add_to_history(&self, items: &[TrackingHistoryItem]) -> anyhow::Result<Option<SimklMutationReceipt>> {
        validated(items.iter().all(|i| i.media.has_resolvable_identity()))?;
        if items.is_empty() {
            return Ok(None);
        }
        let response = self.write("/sync/history", build_simkl_history_mutation_body(items)).await?;
        Ok(Some(to_history_mutation_receipt(&response, items)))
    }

    pub async fn remove_from_history(&self, items: &[TrackingMediaReference]) -> anyhow::Result<Option<SimklMutationReceipt>> {
        validated(items.iter().all(TrackingMediaReference::has_resolvable_identity))?;
        if items.is_empty() {
            return Ok(None);
        }
        let response = self.write("/sync/history/remove", build_simkl_history_removal_body(items)).await?;
        Ok(Some(to_history_removal_receipt(&response, items)))
    }

    pub async fn scrobble(&self, action: TrackingScrobbleAction, event: &TrackingScrobbleEvent) -> anyhow::Result<SimklScrobbleResult> {
        anyhow::ensure!(event.media.has_resolvable_identity(), "Simkl scrobble requires a media ID or title");
        anyhow::ensure!(
            event.media.kind == TrackingMediaKind::Movie || event.media.episode.is_some(),
            "Simkl series scrobble requires an episode"
        );
        let mut request = SimklApiRequest::new(SimklHttpMethod::Post, format!("/scrobble/{}", action.wire_value()));
        request.body = build_simkl_scrobble_body(event);
        request.retry_policy = SimklRetryPolicy::Never;
        request.scrobble_stop_conflict_is_success = action == TrackingScrobbleAction::Stop;
        let response = self.client.execute(request).await?;
        Ok(to_simkl_scrobble_result(&response, action, event))
    }
}

/// Kotlin `object SimklMutationRepository`: the registry's list writer, history writer and scrobbler.
pub struct SimklMutationPort {
    core: Arc<Core>,
}

impl SimklMutationPort {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }

    fn is_active_profile(&self, profile_id: i32) -> bool {
        self.core.app().account.profile_repository.active_profile_id() == profile_id
    }

    async fn commit(&self, receipt: Option<SimklMutationReceipt>, generation: i64) -> TrackingMutationResult {
        let Some(receipt) = receipt else { return none_attempted() };
        let app = self.core.app();
        app.tracking.simkl_sync_repository.commit_mutation(&receipt, generation).await;
        if receipt.requires_reconciliation {
            app.tracking.simkl_sync_repository.refresh_async(TrackingRefreshIntent::Invalidated, SimklRefreshOrigin::Mutation);
        }
        receipt.result
    }
}

#[async_trait]
impl TrackingListWriter for SimklMutationPort {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Simkl }

    async fn move_to_list(
        &self,
        profile_id: i32,
        items: &[TrackingMediaReference],
        destination: TrackingListStatus,
    ) -> anyhow::Result<TrackingMutationResult> {
        if !self.is_active_profile(profile_id) {
            return Ok(none_attempted());
        }
        let app = self.core.app();
        let generation = app.tracking.simkl_sync_repository.write_generation();
        let receipt = SimklMutationService { client: &app.tracking.simkl_api }.move_to_list(items, destination).await?;
        Ok(self.commit(receipt, generation).await)
    }

    async fn remove_from_list(&self, profile_id: i32, items: &[TrackingMediaReference]) -> anyhow::Result<TrackingMutationResult> {
        TrackingHistoryWriter::remove_from_history(self, profile_id, items).await
    }
}

#[async_trait]
impl TrackingHistoryWriter for SimklMutationPort {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Simkl }

    async fn add_to_history(&self, profile_id: i32, items: &[TrackingHistoryItem]) -> anyhow::Result<TrackingMutationResult> {
        if !self.is_active_profile(profile_id) {
            return Ok(none_attempted());
        }
        let app = self.core.app();
        app.tracking.simkl_sync_repository.ensure_loaded();
        let resolved: Vec<TrackingHistoryItem> = app.tracking.simkl_sync_repository.state.with(|state| {
            items
                .iter()
                .map(|item| TrackingHistoryItem {
                    media: resolve_anime_episode_for_simkl(&enrich_media_reference(&state.snapshot, &item.media)),
                    watched_at_epoch_ms: item.watched_at_epoch_ms,
                })
                .collect()
        });
        let generation = app.tracking.simkl_sync_repository.write_generation();
        let receipt = SimklMutationService { client: &app.tracking.simkl_api }.add_to_history(&resolved).await?;
        Ok(self.commit(receipt, generation).await)
    }

    async fn remove_from_history(&self, profile_id: i32, items: &[TrackingMediaReference]) -> anyhow::Result<TrackingMutationResult> {
        if !self.is_active_profile(profile_id) {
            return Ok(none_attempted());
        }
        let app = self.core.app();
        let generation = app.tracking.simkl_sync_repository.write_generation();
        let receipt = SimklMutationService { client: &app.tracking.simkl_api }.remove_from_history(items).await?;
        Ok(self.commit(receipt, generation).await)
    }
}

#[async_trait]
impl TrackingScrobbler for SimklMutationPort {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Simkl }

    async fn scrobble(&self, profile_id: i32, action: TrackingScrobbleAction, event: &TrackingScrobbleEvent) -> anyhow::Result<()> {
        if !self.is_active_profile(profile_id) {
            return Ok(());
        }
        let app = self.core.app();
        let generation = app.tracking.simkl_sync_repository.write_generation();
        let enriched =
            app.tracking.simkl_sync_repository.state.with(|s| enrich_media_reference(&s.snapshot, &event.media));
        let event = TrackingScrobbleEvent {
            media: resolve_anime_episode_for_simkl(&enriched),
            progress_percent: event.progress_percent,
        };
        let result = SimklMutationService { client: &app.tracking.simkl_api }.scrobble(action, &event).await?;
        if action != TrackingScrobbleAction::Start {
            app.tracking.simkl_sync_repository.commit_scrobble(&result, generation).await;
        }
        Ok(())
    }
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// `{title?, year?, ids?}` in Kotlin's key order; absent values are left out.
fn media_fields(object: &mut Map<String, Value>, media: &TrackingMediaReference) {
    if let Some(title) = non_blank(media.title.as_deref()) {
        object.insert("title".into(), json!(title));
    }
    if let Some(year) = media.year {
        object.insert("year".into(), json!(year));
    }
    if let Some(ids) = to_simkl_json_object(&media.ids) {
        object.insert("ids".into(), Value::Object(ids));
    }
}

/// Lists left out when empty (`encodeDefaults = false`).
fn non_empty_lists(lists: [(&str, Vec<Value>); 2]) -> Value {
    Value::Object(lists.into_iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), Value::Array(v))).collect())
}

pub fn build_simkl_list_mutation_body(items: &[TrackingMediaReference], destination: TrackingListStatus) -> String {
    let bucket = |movies: bool| {
        items
            .iter()
            .filter(|i| (i.kind == TrackingMediaKind::Movie) == movies)
            .map(|item| {
                let mut object = Map::new();
                object.insert("to".into(), json!(destination.wire_value()));
                media_fields(&mut object, item);
                Value::Object(object)
            })
            .collect::<Vec<_>>()
    };
    non_empty_lists([("movies", bucket(true)), ("shows", bucket(false))]).to_string()
}

pub fn build_simkl_history_mutation_body(items: &[TrackingHistoryItem]) -> String {
    build_history_request(items, true).to_string()
}

pub fn build_simkl_history_removal_body(items: &[TrackingMediaReference]) -> String {
    let history: Vec<_> =
        items.iter().map(|m| TrackingHistoryItem { media: m.clone(), watched_at_epoch_ms: None }).collect();
    build_history_request(&history, false).to_string()
}

pub fn build_simkl_scrobble_body(event: &TrackingScrobbleEvent) -> String {
    let mut media = Map::new();
    media_fields(&mut media, &event.media);
    let kind = event.media.kind;
    let tv_style_anime = kind == TrackingMediaKind::Anime && event.media.episode.as_ref().is_some_and(|e| e.season.is_some());
    let mut request = Map::new();
    request.insert("progress".into(), json!((event.progress_percent.clamp(0.0, 100.0) * 100.0).round_ties_even() / 100.0));
    let key = match kind {
        TrackingMediaKind::Movie => "movie",
        TrackingMediaKind::Show => "show",
        TrackingMediaKind::Anime if tv_style_anime => "show",
        TrackingMediaKind::Anime => "anime",
    };
    request.insert(key.into(), Value::Object(media));
    if let Some(episode) = &event.media.episode {
        request.insert("episode".into(), episode_dto(episode, true, None));
    }
    Value::Object(request).to_string()
}

fn episode_dto(episode: &TrackingEpisode, include_season: bool, watched_at_epoch_ms: Option<i64>) -> Value {
    let mut object = Map::new();
    if let Some(season) = episode.season.filter(|_| include_season) {
        object.insert("season".into(), json!(season));
    }
    object.insert("number".into(), json!(episode.number));
    if let Some(at) = watched_at_epoch_ms.and_then(epoch_ms_to_utc_iso) {
        object.insert("watched_at".into(), json!(at));
    }
    Value::Object(object)
}

fn history_item(media: &TrackingMediaReference, watched_at_epoch_ms: Option<i64>, status: Option<&str>) -> Map<String, Value> {
    let mut object = Map::new();
    media_fields(&mut object, media);
    if let Some(at) = watched_at_epoch_ms.and_then(epoch_ms_to_utc_iso) {
        object.insert("watched_at".into(), json!(at));
    }
    if let Some(status) = status {
        object.insert("status".into(), json!(status));
    }
    object
}

fn build_history_request(items: &[TrackingHistoryItem], include_watched_at: bool) -> Value {
    let movies: Vec<Value> = items
        .iter()
        .filter(|i| i.media.kind == TrackingMediaKind::Movie)
        .map(|i| Value::Object(history_item(&i.media, i.watched_at_epoch_ms, None)))
        .collect();
    let mut groups: Vec<(String, Vec<&TrackingHistoryItem>)> = Vec::new();
    for item in items.iter().filter(|i| i.media.kind != TrackingMediaKind::Movie) {
        let key = item.media.stable_key();
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some(group) => group.1.push(item),
            None => groups.push((key, vec![item])),
        }
    }
    let shows = groups.iter().map(|(_, group)| build_show_history_item(group, include_watched_at)).collect();
    non_empty_lists([("movies", movies), ("shows", shows)])
}

fn build_show_history_item(items: &[&TrackingHistoryItem], include_watched_at: bool) -> Value {
    let Some(first) = items.first() else { return Value::Null };
    if let Some(parent) = items.iter().rev().find(|i| i.media.episode.is_none()) {
        let status = include_watched_at.then(|| TrackingListStatus::Completed.wire_value());
        return Value::Object(history_item(&parent.media, parent.watched_at_epoch_ms, status));
    }
    let mut flat: Vec<Value> = Vec::new();
    let mut flat_numbers = Vec::new();
    // (season, episode numbers, episodes) in first-seen order.
    let mut seasons: Vec<(i32, Vec<i32>, Vec<Value>)> = Vec::new();
    for item in items {
        let Some(episode) = &item.media.episode else { continue };
        let dto = episode_dto(episode, false, item.watched_at_epoch_ms);
        match episode.season {
            None => {
                if !flat_numbers.contains(&episode.number) {
                    flat_numbers.push(episode.number);
                    flat.push(dto);
                }
            }
            Some(season) => {
                let index = seasons.iter().position(|s| s.0 == season).unwrap_or_else(|| {
                    seasons.push((season, Vec::new(), Vec::new()));
                    seasons.len() - 1
                });
                let group = &mut seasons[index];
                if !group.1.contains(&episode.number) {
                    group.1.push(episode.number);
                    group.2.push(dto);
                }
            }
        }
    }
    seasons.sort_by_key(|s| s.0);
    let use_tvdb_anime_seasons = first.media.kind == TrackingMediaKind::Anime && !seasons.is_empty();
    let mut object = history_item(&first.media, None, None);
    if !flat.is_empty() {
        object.insert("episodes".into(), Value::Array(flat));
    }
    if !seasons.is_empty() {
        let seasons = seasons.into_iter().map(|(number, _, episodes)| json!({"number": number, "episodes": episodes})).collect();
        object.insert("seasons".into(), Value::Array(seasons));
    }
    if use_tvdb_anime_seasons {
        object.insert("use_tvdb_anime_seasons".into(), json!(true));
    }
    Value::Object(object)
}

pub fn to_simkl_json_object(ids: &TrackingExternalIds) -> Option<Map<String, Value>> {
    let mut object = Map::new();
    let mut put = |key: &str, value: Option<Value>| {
        if let Some(value) = value {
            object.insert(key.to_string(), value);
        }
    };
    put("simkl", ids.simkl.map(|v| json!(v)));
    put("imdb", non_blank(ids.imdb.as_deref()).map(|v| json!(v)));
    put("tmdb", ids.tmdb.map(|v| json!(v)));
    put("tvdb", non_blank(ids.tvdb.as_deref()).map(|v| v.parse::<i64>().map_or_else(|_| json!(v), |n| json!(n))));
    put("mal", ids.mal.map(|v| json!(v)));
    put("anidb", ids.anidb.map(|v| json!(v)));
    put("anilist", ids.anilist.map(|v| json!(v)));
    put("kitsu", ids.kitsu.map(|v| json!(v)));
    (!object.is_empty()).then_some(object)
}

/// None for values that are not plausible epoch milliseconds. Whole seconds, as Kotlin.
pub fn epoch_ms_to_utc_iso(epoch_ms: i64) -> Option<String> {
    (epoch_ms >= 10_000_000_000).then(|| crate::core::time::millis_to_iso(epoch_ms / 1_000 * 1_000))
}
