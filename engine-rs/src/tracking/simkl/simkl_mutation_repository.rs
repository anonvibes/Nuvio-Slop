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

/// SimklMutationRepositoryTest.kt. A fake engine answers, so nothing leaves the machine.
#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use parking_lot::Mutex;

    use super::super::simkl_api_client::{SimklApiException, SimklHttpEngine, SimklRawResponse};
    use super::super::simkl_platform::SimklAuthStorage;
    use super::super::simkl_scrobble_result::SimklScrobbleOutcome;
    use super::*;
    use crate::app::App;

    struct RecordingEngine {
        responses: Mutex<VecDeque<(u16, &'static str)>>,
        paths: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl SimklHttpEngine for RecordingEngine {
        async fn execute(
            &self,
            _method: &str,
            url: &str,
            _headers: &[(String, String)],
            _body: &str,
        ) -> anyhow::Result<SimklRawResponse> {
            self.paths.lock().push(reqwest::Url::parse(url)?.path().to_string());
            let next = self.responses.lock().pop_front();
            let (status, body) = next.ok_or_else(|| anyhow::anyhow!("no response left"))?;
            Ok(SimklRawResponse { status, headers: Vec::new(), body: body.to_string() })
        }
    }

    /// The app is returned because the core only holds it weakly.
    fn test_client(responses: &[(u16, &'static str)]) -> (Arc<App>, SimklApiClient, Arc<RecordingEngine>) {
        let core = Core::for_tests(None);
        let app = App::new(core.clone());
        SimklAuthStorage::save_access_token(&core, Some("simkl-test-access-token"));
        let engine = Arc::new(RecordingEngine {
            responses: Mutex::new(responses.iter().copied().collect()),
            paths: Mutex::new(Vec::new()),
        });
        let client = SimklApiClient::new(core);
        let replacement: Arc<dyn SimklHttpEngine> = engine.clone();
        *client.engine.write() = replacement;
        (app, client, engine)
    }

    fn reference(
        kind: TrackingMediaKind,
        title: &str,
        year: i32,
        ids: TrackingExternalIds,
        episode: Option<TrackingEpisode>,
    ) -> TrackingMediaReference {
        TrackingMediaReference {
            kind,
            title: Some(title.to_string()),
            year: Some(year),
            ids,
            episode,
            catalog: None,
            poster_url: None,
        }
    }

    fn movie() -> TrackingMediaReference {
        let ids = TrackingExternalIds {
            simkl: Some(53536),
            imdb: Some("tt0181852".into()),
            tmdb: Some(296),
            trakt: Some(123),
            ..Default::default()
        };
        reference(TrackingMediaKind::Movie, "Terminator 3: Rise of the Machines", 2003, ids, None)
    }

    fn show_reference(episode: Option<TrackingEpisode>) -> TrackingMediaReference {
        let ids = TrackingExternalIds {
            simkl: Some(2090),
            imdb: Some("tt1520211".into()),
            tvdb: Some("153021".into()),
            ..Default::default()
        };
        reference(TrackingMediaKind::Show, "The Walking Dead", 2010, ids, episode)
    }

    fn anime_reference(episode: Option<TrackingEpisode>) -> TrackingMediaReference {
        let ids =
            TrackingExternalIds { simkl: Some(39687), mal: Some(16498), anidb: Some(9541), ..Default::default() };
        reference(TrackingMediaKind::Anime, "Attack on Titan", 2013, ids, episode)
    }

    fn episode(season: Option<i32>, number: i32) -> TrackingEpisode {
        TrackingEpisode { season, number, title: None, tmdb_id: None, tvdb_id: None, uses_tvdb_season_mapping: false }
    }

    fn watched(media: TrackingMediaReference, at: i64) -> TrackingHistoryItem {
        TrackingHistoryItem { media, watched_at_epoch_ms: Some(at) }
    }

    fn event(media: TrackingMediaReference, progress_percent: f64) -> TrackingScrobbleEvent {
        TrackingScrobbleEvent { media, progress_percent }
    }

    fn parse(body: String) -> Value {
        serde_json::from_str(&body).expect("body is JSON")
    }

    /// Kotlin `jsonArray.single()`.
    fn single(value: &Value) -> &Value {
        let list = value.as_array().expect("an array");
        assert_eq!(list.len(), 1);
        &list[0]
    }

    #[test]
    fn list_mutation_batches_types_and_puts_destination_on_every_item() {
        let mut with_poster = movie();
        with_poster.poster_url = Some("https://catalog.example/poster.webp".into());
        let body = parse(build_simkl_list_mutation_body(
            &[with_poster, anime_reference(None)],
            TrackingListStatus::PlanToWatch,
        ));

        assert!(body.get("to").is_none());
        let movie = single(&body["movies"]);
        let anime = single(&body["shows"]);
        assert_eq!(movie["to"], "plantowatch");
        assert_eq!(anime["to"], "plantowatch");
        assert_eq!(movie["ids"]["simkl"].as_i64(), Some(53536));
        assert_eq!(movie["ids"]["imdb"], "tt0181852");
        assert!(movie["ids"].get("trakt").is_none());
        assert!(movie.get("poster").is_none());
        assert!(movie.get("posterUrl").is_none());
        assert_eq!(anime["ids"]["mal"].as_i64(), Some(16498));
    }

    #[test]
    fn history_mutation_groups_show_episodes_and_keeps_timestamps_at_event_granularity() {
        let body = parse(build_simkl_history_mutation_body(&[
            watched(show_reference(Some(episode(Some(1), 1))), 1_700_000_000_000),
            watched(show_reference(Some(episode(Some(1), 2))), 1_700_003_600_000),
            watched(movie(), 1_700_000_000_000),
        ]));

        let season = single(&single(&body["shows"])["seasons"]);
        let episodes = season["episodes"].as_array().expect("episodes");
        assert_eq!(episodes.len(), 2);
        assert!(episodes[0].get("season").is_none());
        assert_eq!(episodes[0]["watched_at"], "2023-11-14T22:13:20Z");
        assert_eq!(episodes[1]["watched_at"], "2023-11-14T23:13:20Z");
        assert_eq!(single(&body["movies"])["watched_at"], "2023-11-14T22:13:20Z");
    }

    #[test]
    fn anime_history_uses_tvdb_mapping_flag_only_for_seasonal_coordinates() {
        let history = |media: TrackingMediaReference| {
            parse(build_simkl_history_mutation_body(&[watched(media, 1_700_000_000_000)]))
        };
        let seasonal = history(anime_reference(Some(episode(Some(2), 4))));
        assert_eq!(single(&seasonal["shows"])["use_tvdb_anime_seasons"], true);

        let flat = history(anime_reference(Some(episode(None, 4))));
        assert!(single(&flat["shows"]).get("use_tvdb_anime_seasons").is_none());

        let show = history(show_reference(Some(episode(Some(2), 4))));
        assert!(single(&show["shows"]).get("use_tvdb_anime_seasons").is_none());
    }

    #[test]
    fn anime_removal_uses_shows_array_and_contains_no_response_only_or_watch_fields() {
        let body = parse(build_simkl_history_removal_body(&[anime_reference(Some(episode(None, 4)))]));

        assert!(body.get("anime").is_none());
        let item = single(&body["shows"]);
        assert!(item.get("watched_at").is_none());
        assert!(item.get("status").is_none());
        assert_eq!(single(&item["episodes"])["number"].as_i64(), Some(4));

        let seasonal = parse(build_simkl_history_removal_body(&[anime_reference(Some(episode(Some(2), 4)))]));
        assert_eq!(single(&seasonal["shows"])["use_tvdb_anime_seasons"], true);
    }

    #[test]
    fn scrobble_payload_clamps_progress_and_uses_type_specific_wrappers() {
        let movie_body = parse(build_simkl_scrobble_body(&event(movie(), 105.129)));
        assert_eq!(movie_body["progress"].as_f64(), Some(100.0));
        assert!(movie_body.get("movie").is_some());
        assert!(movie_body.get("show").is_none());

        let seasonal = anime_reference(Some(episode(Some(2), 4)));
        let tv_style = parse(build_simkl_scrobble_body(&event(seasonal, 42.236)));
        assert_eq!(tv_style["progress"].as_f64(), Some(42.24));
        assert!(tv_style.get("show").is_some());
        assert!(tv_style.get("anime").is_none());
        assert_eq!(tv_style["episode"]["season"].as_i64(), Some(2));
        assert_eq!(tv_style["episode"]["number"].as_i64(), Some(4));

        let flat = anime_reference(Some(episode(None, 4)));
        let native = parse(build_simkl_scrobble_body(&event(flat, 42.236)));
        assert!(native.get("anime").is_some());
        assert!(native.get("show").is_none());
        assert!(native["episode"].get("season").is_none());
    }

    /// Kotlin counts `onMutationCommitted`; here the service hands the receipt to its caller.
    #[tokio::test]
    async fn service_reports_partial_not_found_and_returns_duplicate_stop_as_scrobbled() {
        let (_app, client, engine) = test_client(&[
            (201, r#"{"added":{"movies":[{"to":"completed"}]},"not_found":{"movies":[{"title":"Missing"}],"shows":[]}}"#),
            (409, r#"{"watched_at":"2026-05-14T23:46:29Z","expires_at":"2026-05-15T00:46:29Z"}"#),
        ]);
        let service = SimklMutationService { client: &client };
        let mut missing = movie();
        missing.title = Some("Missing".into());
        missing.ids = TrackingExternalIds::default();

        let receipt = service
            .move_to_list(&[movie(), missing], TrackingListStatus::PlanToWatch)
            .await
            .expect("the list write succeeds")
            .expect("the list write is committed");
        let scrobble = service
            .scrobble(TrackingScrobbleAction::Stop, &event(movie(), 90.0))
            .await
            .expect("a duplicate stop is a success");

        assert_eq!(receipt.result.attempted_count, 2);
        assert_eq!(receipt.result.not_found_count, 1);
        assert_eq!(receipt.result.resolved_list_statuses(), vec![TrackingListStatus::Completed]);
        assert!(!receipt.result.is_complete());
        assert_eq!(*engine.paths.lock(), ["/sync/add-to-list", "/scrobble/stop"]);
        assert_eq!(scrobble.outcome, SimklScrobbleOutcome::Scrobble);
        assert_eq!(scrobble.watched_at.as_deref(), Some("2026-05-14T23:46:29Z"));
    }

    #[tokio::test]
    async fn history_response_exposes_resolved_status_catalog_and_anime_subtype() {
        let (_app, client, _engine) = test_client(&[(
            201,
            r#"{"added":{"movies":0,"shows":1,"episodes":1,"statuses":[{"request":{"title":"Attack on Titan","type":"show"},"response":{"status":"watching","simkl_type":"anime","anime_type":"tv"}}]},"not_found":{"movies":[],"shows":[],"episodes":[]}}"#,
        )]);
        let service = SimklMutationService { client: &client };

        let receipt = service
            .add_to_history(&[watched(anime_reference(Some(episode(None, 1))), 1_700_000_000_000)])
            .await
            .expect("the history write succeeds")
            .expect("the history write is committed");

        assert_eq!(receipt.result.resolved_list_statuses(), vec![TrackingListStatus::Watching]);
        assert_eq!(receipt.result.resolutions.len(), 1);
        assert_eq!(receipt.result.resolutions[0].media_kind, Some(TrackingMediaKind::Anime));
        assert_eq!(receipt.result.resolutions[0].provider_subtype.as_deref(), Some("tv"));
    }

    #[tokio::test]
    async fn service_leaves_failed_scrobble_retry_to_the_next_player_event() {
        let (_app, client, engine) = test_client(&[(503, ""), (200, "")]);
        let service = SimklMutationService { client: &client };

        let result = service.scrobble(TrackingScrobbleAction::Pause, &event(movie(), 45.0)).await;

        let error = result.err().expect("a 503 fails the scrobble");
        assert!(error.downcast_ref::<SimklApiException>().is_some());
        assert_eq!(*engine.paths.lock(), ["/scrobble/pause"]);
    }

    #[tokio::test]
    async fn successful_pause_returns_local_reconciliation_data() {
        let (_app, client, engine) = test_client(&[(
            201,
            r#"{"id":42,"action":"pause","progress":45,"movie":{"title":"Terminator 3: Rise of the Machines","year":2003,"ids":{"simkl":53536}}}"#,
        )]);
        let service = SimklMutationService { client: &client };

        let result = service
            .scrobble(TrackingScrobbleAction::Pause, &event(movie(), 45.0))
            .await
            .expect("the pause succeeds");

        assert_eq!(*engine.paths.lock(), ["/scrobble/pause"]);
        assert_eq!(result.outcome, SimklScrobbleOutcome::Pause);
        assert_eq!(result.playback_id, Some(42));
        assert_eq!(result.progress, 45.0);
    }

    #[tokio::test]
    async fn low_progress_stop_returns_a_paused_playback() {
        let (_app, client, engine) = test_client(&[(
            201,
            r#"{"id":42,"action":"pause","progress":30,"movie":{"title":"Terminator 3: Rise of the Machines","year":2003,"ids":{"simkl":53536}}}"#,
        )]);
        let service = SimklMutationService { client: &client };

        let result = service
            .scrobble(TrackingScrobbleAction::Stop, &event(movie(), 30.0))
            .await
            .expect("the stop succeeds");

        assert_eq!(*engine.paths.lock(), ["/scrobble/stop"]);
        assert_eq!(result.outcome, SimklScrobbleOutcome::Pause);
        assert_eq!(result.playback_id, Some(42));
        assert_eq!(result.progress, 30.0);
    }
}
