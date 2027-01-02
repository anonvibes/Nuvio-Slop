//! SimklSyncRemote.kt and SimklSyncEngine.kt.
use std::sync::Arc;

use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::core::Core;
use crate::tracking::rewatch_run_position::RewatchRunPosition;

use super::simkl_api_client::{SimklApiRequest, SimklHttpMethod};
use super::simkl_playback_merge::merge_fetched_playback;
use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_playback_reconciliation::reconcile_watched_playback;
use super::simkl_rewatch_mode::{is_simkl_rewatch_plan_eligible, SimklRewatchMode};
use super::simkl_rewatch_runs::{derive_simkl_rewatch_runs, merge_rewatch_sessions};
use super::simkl_scrobble_reconciliation::matches_target;
use super::simkl_sync_models::*;

pub enum SimklAllItemsRequest {
    Bootstrap(SimklMediaType),
    Changes(String),
    CurrentIds,
}

#[async_trait]
pub trait SimklSyncRemote: Send + Sync {
    async fn fetch_activities(&self) -> anyhow::Result<SimklActivities>;
    async fn fetch_all_items(&self, request: SimklAllItemsRequest) -> anyhow::Result<SimklAllItemsResponse>;
    async fn fetch_playback(&self) -> anyhow::Result<Vec<SimklPlaybackSession>>;
    /// The rows of the `allow_rewatch=yes` read of shows and anime, changed since `date_from`.
    async fn fetch_rewatch_sessions(&self, date_from: Option<&str>) -> anyhow::Result<Vec<SimklLibraryEntry>> {
        let _ = date_from;
        Ok(Vec::new())
    }
}

/// Kotlin `SimklApiSyncRemote`.
pub struct SimklApiSyncRemote(pub Arc<Core>);

impl SimklApiSyncRemote {
    async fn get(&self, path: String, query: Vec<(String, String)>) -> anyhow::Result<String> {
        let mut request = SimklApiRequest::new(SimklHttpMethod::Get, path);
        request.query = query;
        Ok(self.0.app().tracking.simkl_api.execute(request).await?.body)
    }
}

fn decode<T: DeserializeOwned>(body: &str) -> anyhow::Result<T> {
    Ok(serde_json::from_str(body)?)
}

pub fn decode_all_items(body: &str) -> anyhow::Result<SimklAllItemsResponse> {
    Ok(match serde_json::from_str::<Value>(body)? {
        Value::Null => SimklAllItemsResponse::default(),
        Value::Array(list) if list.is_empty() => SimklAllItemsResponse::default(),
        element => serde_json::from_value(element)?,
    })
}

#[async_trait]
impl SimklSyncRemote for SimklApiSyncRemote {
    async fn fetch_activities(&self) -> anyhow::Result<SimklActivities> {
        decode(&self.get("/sync/activities".into(), Vec::new()).await?)
    }

    async fn fetch_all_items(&self, request: SimklAllItemsRequest) -> anyhow::Result<SimklAllItemsResponse> {
        let path = match &request {
            SimklAllItemsRequest::Bootstrap(media_type) => format!("/sync/all-items/{}", media_type.api_value()),
            _ => "/sync/all-items".to_string(),
        };
        let mut query: Vec<(String, String)> = Vec::new();
        let mut add = |k: &str, v: &str| query.push((k.to_string(), v.to_string()));
        if let SimklAllItemsRequest::Changes(date_from) = &request {
            add("date_from", date_from);
        }
        if let SimklAllItemsRequest::CurrentIds = request {
            add("extended", "simkl_ids_only");
        } else {
            add("extended", "full_anime_seasons");
            add("episode_watched_at", "yes");
            add("episode_tvdb_id", "yes");
            add("include_all_episodes", "yes");
            add("language", "en");
        }
        decode_all_items(&self.get(path, query).await?)
    }

    async fn fetch_playback(&self) -> anyhow::Result<Vec<SimklPlaybackSession>> {
        decode(&self.get("/sync/playback".into(), Vec::new()).await?)
    }
    async fn fetch_rewatch_sessions(&self, date_from: Option<&str>) -> anyhow::Result<Vec<SimklLibraryEntry>> {
        let mut sessions = Vec::new();
        // A movie session has no episodes, so it never becomes a run.
        for media_type in [SimklMediaType::Shows, SimklMediaType::Anime] {
            let mut query: Vec<(String, String)> = [
                ("extended", "full_anime_seasons"),
                ("episode_tvdb_id", "yes"),
                ("allow_rewatch", "yes"),
                ("episode_watched_at", "yes"),
                ("language", "en"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into();
            if let Some(date_from) = date_from {
                query.push(("date_from".to_string(), date_from.to_string()));
            }
            let path = format!("/sync/all-items/{}", media_type.api_value());
            sessions.extend(decode_all_items(&self.get(path, query).await?)?.entries_for(media_type));
        }
        Ok(sessions)
    }
}

/// What decides whether the rewatch sessions are read.
#[derive(Clone, Debug, Default)]
pub struct SimklRewatchReadSettings {
    pub mode: SimklRewatchMode,
    pub account_type: Option<String>,
    /// A "Sync now": read even though nothing seems to have changed.
    pub force: bool,
}

#[derive(Default)]
struct SimklRewatchRead {
    runs: Vec<RewatchRunPosition>,
    sessions: Vec<SimklLibraryEntry>,
    /// False: the next read must not be limited to what changed since the watermark.
    complete: bool,
}

pub struct SimklSyncEngine<'a> {
    pub remote: &'a dyn SimklSyncRemote,
    pub now_epoch_ms: &'a (dyn Fn() -> i64 + Send + Sync),
    /// The anime ID choice the playback rows are compared by.
    pub preference: SimklAnimeIdPreference,
    pub rewatch: SimklRewatchReadSettings,
}

impl SimklSyncEngine<'_> {
    pub async fn synchronize(&self, current: &SimklSyncSnapshot) -> anyhow::Result<SimklSyncSnapshot> {
        if !current.is_initialized {
            return self.initial_sync().await;
        }
        let activities = self.remote.fetch_activities().await?;
        if activities.all == current.watermark && !self.rewatch.force && current.rewatch_sessions_complete {
            return Ok(SimklSyncSnapshot {
                activities: Some(activities),
                last_checked_at_epoch_ms: Some((self.now_epoch_ms)()),
                ..current.clone()
            });
        }
        let Some(watermark) = current.watermark.clone() else { return self.initial_sync().await };

        let previous = current.activities.as_ref();
        let mut entries = current.entries.clone();
        if has_all_items_activity_changed(previous, &activities) {
            let delta = self.remote.fetch_all_items(SimklAllItemsRequest::Changes(watermark)).await?;
            entries = merge_delta(&entries, &delta);
        }
        if changed(previous, &activities, |d| &d.removed_from_list) {
            let authoritative = self.remote.fetch_all_items(SimklAllItemsRequest::CurrentIds).await?;
            entries = reconcile_removed_entries(&entries, &authoritative);
        }
        let playback = if changed(previous, &activities, |d| &d.playback) {
            merge_fetched_playback(self.remote.fetch_playback().await?, &current.playback)
        } else {
            current.playback.clone()
        };
        let now = (self.now_epoch_ms)();
        let rewatch_activity = previous.is_none_or(|p| p.tv_shows != activities.tv_shows || p.anime != activities.anime);
        let rewatch = if self.rewatch.force || !current.rewatch_sessions_complete || rewatch_activity {
            self.read_rewatch_runs(Some(current)).await
        } else {
            SimklRewatchRead {
                runs: current.rewatch_runs.clone(),
                sessions: current.rewatch_sessions.clone(),
                complete: current.rewatch_sessions_complete,
            }
        };
        Ok(reconcile_watched_playback(self.preference, SimklSyncSnapshot {
            rewatch_runs: rewatch.runs,
            rewatch_sessions: rewatch.sessions,
            rewatch_sessions_complete: rewatch.complete,
            watermark: activities.all.clone(),
            activities: Some(activities),
            entries,
            playback,
            last_synced_at_epoch_ms: Some(now),
            last_checked_at_epoch_ms: Some(now),
            ..current.clone()
        }))
    }

    async fn initial_sync(&self) -> anyhow::Result<SimklSyncSnapshot> {
        // Read first: a change made while the library loads is then picked up by the next sync.
        let activities = self.remote.fetch_activities().await?;
        let mut entries = Vec::new();
        for media_type in SimklMediaType::ENTRIES {
            entries.extend(self.remote.fetch_all_items(SimklAllItemsRequest::Bootstrap(media_type)).await?.entries_for(media_type));
        }
        let playback = self.remote.fetch_playback().await?;
        let now = (self.now_epoch_ms)();
        let mut seen = std::collections::HashSet::new();
        entries.retain(|e| seen.insert(e.stable_key()));
        let rewatch = self.read_rewatch_runs(None).await;
        Ok(reconcile_watched_playback(self.preference, SimklSyncSnapshot {
            rewatch_runs: rewatch.runs,
            rewatch_sessions: rewatch.sessions,
            rewatch_sessions_complete: rewatch.complete,
            is_initialized: true,
            watermark: activities.all.clone(),
            activities: Some(activities),
            entries,
            playback,
            last_synced_at_epoch_ms: Some(now),
            last_checked_at_epoch_ms: Some(now),
        }))
    }

    /// Reads the account's rewatch sessions. A failed read keeps what the last one found.
    async fn read_rewatch_runs(&self, current: Option<&SimklSyncSnapshot>) -> SimklRewatchRead {
        let kept = |runs: bool| SimklRewatchRead {
            runs: current.filter(|_| runs).map(|c| c.rewatch_runs.clone()).unwrap_or_default(),
            sessions: current.map(|c| c.rewatch_sessions.clone()).unwrap_or_default(),
            complete: current.is_some_and(|c| c.rewatch_sessions_complete),
        };
        let settings = &self.rewatch;
        if !settings.mode.is_enabled() || !is_simkl_rewatch_plan_eligible(settings.account_type.as_deref()) {
            // A plan not read yet is unknown, not ineligible: the runs stay.
            return kept(settings.mode.is_enabled() && settings.account_type.is_none());
        }
        let date_from = current.filter(|c| c.rewatch_sessions_complete).and_then(|c| c.watermark.clone());
        match self.remote.fetch_rewatch_sessions(date_from.as_deref()).await {
            Ok(read) => {
                let stored = current.map(|c| c.rewatch_sessions.as_slice()).unwrap_or_default();
                let sessions = merge_rewatch_sessions(&read, stored);
                let runs = derive_simkl_rewatch_runs(&sessions, true, self.preference);
                SimklRewatchRead { runs, sessions, complete: true }
            }
            Err(error) => {
                crate::core::log::line("SimklSync", &format!("Simkl rewatch sessions could not be read: {error}"));
                SimklRewatchRead { complete: false, ..kept(true) }
            }
        }
    }
}

pub fn merge_delta(current: &[SimklLibraryEntry], delta: &SimklAllItemsResponse) -> Vec<SimklLibraryEntry> {
    let mut merged: Vec<(String, SimklLibraryEntry)> = Vec::new();
    let put = |merged: &mut Vec<(String, SimklLibraryEntry)>, key: String, entry: SimklLibraryEntry| {
        match merged.iter_mut().find(|(k, _)| *k == key) {
            Some(held) => held.1 = entry,
            None => merged.push((key, entry)),
        }
    };
    for entry in current {
        if let Some(key) = entry.stable_key() {
            put(&mut merged, key, entry.clone());
        }
    }
    let mut arrived: Vec<(String, SimklLibraryEntry)> = Vec::new();
    for media_type in delta.present_types() {
        for entry in delta.entries_for(media_type) {
            let Some(key) = entry.stable_key() else { continue };
            // A mark made here has no Simkl id until the server sends the title back with one.
            if let Some(media) = entry.media().filter(|m| simkl_id_value(&m.ids).is_some()) {
                merged.retain(|(_, held)| {
                    !(held.media().and_then(|m| simkl_id_value(&m.ids)).is_none()
                        && (held.media_type == SimklMediaType::Movies) == (entry.media_type == SimklMediaType::Movies)
                        && held.media().is_some_and(|m| matches_target(m, media)))
                });
            }
            arrived.push((key.clone(), entry.clone()));
            put(&mut merged, key, entry);
        }
    }
    // A title can arrive under a new key while it is still held under the old one.
    for (key, entry) in &arrived {
        let Some(media) = entry.media() else { continue };
        merged.retain(|(held_key, held)| {
            held_key == key || held.media_type != entry.media_type || !held.media().is_some_and(|m| matches_target(m, media))
        });
    }
    sorted(merged.into_iter().map(|(_, e)| e).collect())
}

pub fn reconcile_removed_entries(current: &[SimklLibraryEntry], authoritative: &SimklAllItemsResponse) -> Vec<SimklLibraryEntry> {
    let allowed: std::collections::HashSet<String> = SimklMediaType::ENTRIES
        .into_iter()
        .flat_map(|t| authoritative.entries_for(t))
        .filter_map(|e| e.stable_key())
        .collect();
    sorted(current.iter().filter(|e| e.stable_key().is_some_and(|k| allowed.contains(&k))).cloned().collect())
}

fn sorted(mut entries: Vec<SimklLibraryEntry>) -> Vec<SimklLibraryEntry> {
    entries.sort_by_cached_key(|e| {
        (e.media_type, e.media().and_then(|m| m.title.clone()).unwrap_or_default().to_lowercase(), e.stable_key().unwrap_or_default())
    });
    entries
}

fn has_all_items_activity_changed(previous: Option<&SimklActivities>, current: &SimklActivities) -> bool {
    let Some(previous) = previous else { return true };
    SimklMediaType::ENTRIES.into_iter().any(|t| {
        let (a, b) = (current.domain(t), previous.domain(t));
        a.rated_at != b.rated_at
            || a.plantowatch != b.plantowatch
            || a.watching != b.watching
            || a.completed != b.completed
            || a.hold != b.hold
            || a.dropped != b.dropped
    })
}

fn changed(previous: Option<&SimklActivities>, current: &SimklActivities, field: fn(&SimklActivityDomain) -> &Option<String>) -> bool {
    let Some(previous) = previous else { return true };
    SimklMediaType::ENTRIES.into_iter().any(|t| field(previous.domain(t)) != field(current.domain(t)))
}

/// SimklSyncEngineTest.kt.
#[cfg(test)]
mod tests {
    use parking_lot::Mutex;
    use serde_json::json;

    use super::*;
    use crate::tracking::simkl::simkl_api_client::test_support::{answer, signed_in};
    use crate::tracking::simkl::simkl_projections::{
        simkl_poster_url, to_simkl_library_projection, to_simkl_progress_entries, to_simkl_watched_projection,
    };

    fn preference() -> SimklAnimeIdPreference {
        SimklAnimeIdPreference::from_storage(None)
    }

    enum Step {
        Activities(SimklActivities),
        AllItems(Option<SimklMediaType>, SimklAllItemsResponse),
        Playback(Vec<SimklPlaybackSession>),
        Failure,
    }

    /// What was asked for, in a form that can be compared.
    #[derive(Debug, PartialEq)]
    enum Asked {
        Bootstrap(SimklMediaType),
        Changes(String),
        CurrentIds,
    }

    struct ScriptedRemote {
        remaining: Mutex<Vec<Step>>,
        all_items: Mutex<Vec<Asked>>,
    }

    impl ScriptedRemote {
        fn new(steps: Vec<Step>) -> Self {
            Self { remaining: Mutex::new(steps), all_items: Mutex::new(Vec::new()) }
        }
        fn next(&self) -> Step {
            self.remaining.lock().remove(0)
        }
        fn is_exhausted(&self) -> bool {
            self.remaining.lock().is_empty()
        }
        fn asked(&self) -> Vec<Asked> {
            std::mem::take(&mut *self.all_items.lock())
        }
    }

    #[async_trait]
    impl SimklSyncRemote for ScriptedRemote {
        async fn fetch_activities(&self) -> anyhow::Result<SimklActivities> {
            match self.next() {
                Step::Activities(value) => Ok(value),
                Step::Failure => anyhow::bail!("network"),
                _ => panic!("expected activities"),
            }
        }
        async fn fetch_all_items(&self, request: SimklAllItemsRequest) -> anyhow::Result<SimklAllItemsResponse> {
            let (asked, wanted) = match request {
                SimklAllItemsRequest::Bootstrap(t) => (Asked::Bootstrap(t), Some(t)),
                SimklAllItemsRequest::Changes(date) => (Asked::Changes(date), None),
                SimklAllItemsRequest::CurrentIds => (Asked::CurrentIds, None),
            };
            self.all_items.lock().push(asked);
            match self.next() {
                Step::AllItems(media_type, value) => {
                    assert_eq!(media_type, wanted);
                    Ok(value)
                }
                Step::Failure => anyhow::bail!("network"),
                _ => panic!("expected all items"),
            }
        }
        async fn fetch_playback(&self) -> anyhow::Result<Vec<SimklPlaybackSession>> {
            match self.next() {
                Step::Playback(value) => Ok(value),
                Step::Failure => anyhow::bail!("network"),
                _ => panic!("expected playback"),
            }
        }
    }

    async fn run(remote: &ScriptedRemote, now: i64, current: &SimklSyncSnapshot) -> anyhow::Result<SimklSyncSnapshot> {
        let clock = move || now;
        let engine = SimklSyncEngine { remote, now_epoch_ms: &clock, preference: preference(), rewatch: Default::default() };
        engine.synchronize(current).await
    }

    fn media(id: &str) -> SimklMedia {
        SimklMedia {
            title: Some(format!("Title {id}")),
            ids: json!({ "simkl": id.parse::<i64>().expect("id") }).as_object().cloned().expect("ids"),
            ..Default::default()
        }
    }

    fn entry_with(media_type: SimklMediaType, id: &str, status: SimklListStatus) -> SimklLibraryEntry {
        let movie = media_type == SimklMediaType::Movies;
        SimklLibraryEntry {
            media_type,
            status: Some(status),
            show: (!movie).then(|| media(id)),
            movie: movie.then(|| media(id)),
            ..Default::default()
        }
    }

    fn entry(media_type: SimklMediaType, id: &str) -> SimklLibraryEntry {
        entry_with(media_type, id, SimklListStatus::Watching)
    }

    fn response_of(entry: SimklLibraryEntry) -> SimklAllItemsResponse {
        let media_type = entry.media_type;
        let list = Some(vec![entry]);
        match media_type {
            SimklMediaType::Shows => SimklAllItemsResponse { shows: list, ..Default::default() },
            SimklMediaType::Movies => SimklAllItemsResponse { movies: list, ..Default::default() },
            SimklMediaType::Anime => SimklAllItemsResponse { anime: list, ..Default::default() },
        }
    }

    fn playback(id: &str) -> SimklPlaybackSession {
        SimklPlaybackSession {
            id: Some(id.parse().expect("id")),
            progress: 42.0,
            movie: Some(media(id)),
            ..Default::default()
        }
    }

    fn episode_playback(id: &str, paused_at: &str) -> SimklPlaybackSession {
        SimklPlaybackSession {
            id: Some(id.parse().expect("id")),
            progress: 62.5,
            paused_at: Some(paused_at.to_string()),
            r#type: Some("episode".to_string()),
            episode: Some(SimklPlaybackEpisode { season: Some(1), number: Some(5), ..Default::default() }),
            show: Some(media(id)),
            ..Default::default()
        }
    }

    fn watched_show_entry(id: &str, watched_at: &str) -> SimklLibraryEntry {
        SimklLibraryEntry {
            last_watched_at: Some(watched_at.to_string()),
            seasons: vec![SimklSeason {
                number: Some(1),
                episodes: vec![SimklEpisode { number: Some(5), watched_at: Some(watched_at.to_string()), tvdb: None }],
            }],
            ..entry(SimklMediaType::Shows, id)
        }
    }

    fn some(value: &str) -> Option<String> {
        Some(value.to_string())
    }

    fn domain(all: &str, removed: &str, playback: &str, library: &str) -> SimklActivityDomain {
        SimklActivityDomain {
            all: some(all),
            rated_at: some(library),
            playback: some(playback),
            plantowatch: some(library),
            watching: some(library),
            completed: some(library),
            hold: some(library),
            dropped: some(library),
            removed_from_list: some(removed),
        }
    }

    fn activities_of(all: &str, domain: SimklActivityDomain, settings: &str) -> SimklActivities {
        SimklActivities {
            all: some(all),
            settings: SimklActivitySettings { all: some(settings) },
            tv_shows: domain.clone(),
            movies: domain.clone(),
            anime: domain,
        }
    }

    struct Act<'a> {
        removed: &'a str,
        playback: &'a str,
        library: Option<&'a str>,
        settings: &'a str,
    }

    const ACT: Act<'static> = Act { removed: "removed", playback: "playback", library: None, settings: "settings" };

    fn activities(all: &str, a: Act<'_>) -> SimklActivities {
        activities_of(all, domain(all, a.removed, a.playback, a.library.unwrap_or(all)), a.settings)
    }

    fn plain(all: &str) -> SimklActivities {
        activities(all, ACT)
    }

    fn initialized(activities: SimklActivities, entries: Vec<SimklLibraryEntry>) -> SimklSyncSnapshot {
        SimklSyncSnapshot {
            is_initialized: true,
            watermark: some("v1"),
            activities: Some(activities),
            entries,
            ..Default::default()
        }
    }

    fn ids(entries: &[SimklLibraryEntry]) -> Vec<String> {
        entries.iter().filter_map(|e| e.media().and_then(|m| simkl_id_value(&m.ids))).collect()
    }

    fn playback_ids(snapshot: &SimklSyncSnapshot) -> Vec<String> {
        snapshot.playback.iter().filter_map(|p| p.media().and_then(|m| simkl_id_value(&m.ids))).collect()
    }

    fn show_with(ids: serde_json::Value) -> SimklLibraryEntry {
        SimklLibraryEntry {
            media_type: SimklMediaType::Shows,
            status: Some(SimklListStatus::Watching),
            show: Some(SimklMedia { title: some("Show"), ids: ids.as_object().cloned().expect("ids"), ..Default::default() }),
            ..Default::default()
        }
    }

    #[test]
    fn delta_merge_drops_a_row_the_same_media_is_already_held_by_under_another_key() {
        let unidentified = show_with(json!({ "tmdb": 555 }));
        let identified = show_with(json!({ "simkl": 20, "tmdb": 555 }));
        // Either side can be the one that arrives without the Simkl id.
        for (old, fresh) in [(unidentified.clone(), identified.clone()), (identified, unidentified)] {
            assert_eq!(merge_delta(&[old], &response_of(fresh.clone())), vec![fresh]);
        }
    }

    #[test]
    fn id_disagreement_resolves_on_the_tv_ids_before_the_anime_ids() {
        use super::super::simkl_scrobble_reconciliation::matches_target;
        let media = |imdb: &str, mal: i64| SimklMedia {
            ids: json!({ "imdb": imdb, "mal": mal }).as_object().cloned().expect("ids"),
            ..Default::default()
        };
        assert!(!matches_target(&media("tt100", 111), &media("tt200", 111)));
        assert!(matches_target(&media("tt100", 111), &media("tt100", 222)));
    }

    #[test]
    fn a_local_mark_without_a_simkl_id_is_replaced_by_the_server_entry() {
        let show = |ids: serde_json::Value| SimklLibraryEntry {
            media_type: SimklMediaType::Shows,
            show: Some(SimklMedia {
                title: some("Show"),
                ids: ids.as_object().cloned().expect("ids"),
                ..Default::default()
            }),
            ..Default::default()
        };
        let server = show(json!({ "simkl": "7", "imdb": "tt1" }));
        let delta = SimklAllItemsResponse { shows: Some(vec![server.clone()]), ..Default::default() };
        assert_eq!(merge_delta(&[show(json!({ "imdb": "tt1" }))], &delta), vec![server]);
    }

    #[test]
    fn documented_all_items_fixture_decodes_flexible_ids_and_nullable_fields() {
        let response = decode_all_items(ALL_ITEMS_FIXTURE).expect("fixture");

        let shows = response.entries_for(SimklMediaType::Shows);
        assert_eq!(shows.len(), 1);
        let show = &shows[0];
        let ids = &show.media().expect("media").ids;
        assert_eq!(simkl_id_value(ids).as_deref(), Some("2090"));
        assert_eq!(id_value(ids, "tvdb").as_deref(), Some("153021"));
        assert_eq!(show.status, Some(SimklListStatus::Watching));
        assert_eq!(show.seasons[0].episodes[0].watched_at.as_deref(), Some("2026-05-15T00:32:20Z"));

        let movies = response.entries_for(SimklMediaType::Movies);
        assert_eq!(movies.len(), 1);
        let movie = &movies[0];
        assert_eq!(id_value(&movie.media().expect("media").ids, "tmdb").as_deref(), Some("238"));
        assert_eq!(movie.user_rating, None);
        assert_eq!(movie.media_type, SimklMediaType::Movies);
    }

    #[tokio::test]
    async fn initial_sync_reads_activities_then_each_type_then_playback() {
        let remote = ScriptedRemote::new(vec![
            Step::Activities(plain("v1")),
            Step::AllItems(Some(SimklMediaType::Shows), response_of(entry(SimklMediaType::Shows, "1"))),
            Step::AllItems(Some(SimklMediaType::Movies), response_of(entry(SimklMediaType::Movies, "2"))),
            Step::AllItems(Some(SimklMediaType::Anime), response_of(entry(SimklMediaType::Anime, "3"))),
            Step::Playback(vec![playback("2")]),
        ]);
        let result = run(&remote, 500, &SimklSyncSnapshot::default()).await.expect("sync");
        assert!(result.is_initialized);
        assert_eq!(result.watermark.as_deref(), Some("v1"));
        assert_eq!(ids(&result.entries), ["1", "2", "3"]);
        assert_eq!(result.playback.len(), 1);
        assert_eq!(result.last_synced_at_epoch_ms, Some(500));
        assert!(remote.is_exhausted());
        assert_eq!(
            remote.asked(),
            vec![
                Asked::Bootstrap(SimklMediaType::Shows),
                Asked::Bootstrap(SimklMediaType::Movies),
                Asked::Bootstrap(SimklMediaType::Anime),
            ]
        );
    }

    #[tokio::test]
    async fn unchanged_activities_gate_avoids_library_and_playback_calls() {
        let current = SimklSyncSnapshot {
            last_checked_at_epoch_ms: Some(10),
            ..initialized(plain("v1"), vec![entry(SimklMediaType::Shows, "1")])
        };
        let remote = ScriptedRemote::new(vec![Step::Activities(plain("v1"))]);
        let result = run(&remote, 20, &current).await.expect("sync");
        assert_eq!(result.entries, current.entries);
        assert_eq!(result.last_checked_at_epoch_ms, Some(20));
        assert!(remote.is_exhausted());
    }

    #[tokio::test]
    async fn playback_only_activity_refreshes_playback_without_all_items() {
        let current = SimklSyncSnapshot {
            playback: vec![playback("1")],
            ..initialized(
                activities("v1", Act { playback: "p1", library: Some("l1"), ..ACT }),
                vec![entry(SimklMediaType::Shows, "1")],
            )
        };
        let remote = ScriptedRemote::new(vec![
            Step::Activities(activities("v2", Act { playback: "p2", library: Some("l1"), ..ACT })),
            Step::Playback(vec![playback("2")]),
        ]);
        let result = run(&remote, 900, &current).await.expect("sync");
        assert_eq!(result.entries, current.entries);
        assert_eq!(playback_ids(&result), ["2"]);
        assert_eq!(result.watermark.as_deref(), Some("v2"));
        assert!(remote.asked().is_empty());
        assert!(remote.is_exhausted());
    }

    #[tokio::test]
    async fn settings_only_activity_updates_watermark_without_projection_calls() {
        let current = SimklSyncSnapshot {
            playback: vec![playback("1")],
            ..initialized(
                activities("v1", Act { library: Some("l1"), settings: "s1", ..ACT }),
                vec![entry(SimklMediaType::Shows, "1")],
            )
        };
        let remote = ScriptedRemote::new(vec![Step::Activities(activities(
            "v2",
            Act { library: Some("l1"), settings: "s2", ..ACT },
        ))]);
        let result = run(&remote, 900, &current).await.expect("sync");
        assert_eq!(result.entries, current.entries);
        assert_eq!(result.playback, current.playback);
        assert_eq!(result.activities.as_ref().and_then(|a| a.settings.all.as_deref()), Some("s2"));
        assert_eq!(result.watermark.as_deref(), Some("v2"));
        assert!(remote.asked().is_empty());
        assert!(remote.is_exhausted());
    }

    #[tokio::test]
    async fn removal_only_activity_reconciles_ids_without_delta() {
        let retained = entry(SimklMediaType::Shows, "1");
        let current = initialized(
            activities("v1", Act { removed: "r1", library: Some("l1"), ..ACT }),
            vec![retained.clone(), entry_with(SimklMediaType::Movies, "2", SimklListStatus::PlanToWatch)],
        );
        let authoritative = SimklAllItemsResponse {
            shows: Some(vec![retained]),
            movies: Some(Vec::new()),
            anime: Some(Vec::new()),
        };
        let remote = ScriptedRemote::new(vec![
            Step::Activities(activities("v2", Act { removed: "r2", library: Some("l1"), ..ACT })),
            Step::AllItems(None, authoritative),
        ]);
        let result = run(&remote, 900, &current).await.expect("sync");
        assert_eq!(ids(&result.entries), ["1"]);
        assert_eq!(remote.asked(), vec![Asked::CurrentIds]);
        assert!(remote.is_exhausted());
    }

    #[tokio::test]
    async fn each_library_activity_timestamp_requests_an_all_items_delta() {
        let previous = SimklActivityDomain {
            all: some("d1"),
            rated_at: some("rated1"),
            playback: some("playback"),
            plantowatch: some("plantowatch1"),
            watching: some("watching1"),
            completed: some("completed1"),
            hold: some("hold1"),
            dropped: some("dropped1"),
            removed_from_list: some("removed"),
        };
        let changes: [(&str, fn(&mut SimklActivityDomain)); 6] = [
            ("rated_at", |d| d.rated_at = Some("rated2".into())),
            ("plantowatch", |d| d.plantowatch = Some("plantowatch2".into())),
            ("watching", |d| d.watching = Some("watching2".into())),
            ("completed", |d| d.completed = Some("completed2".into())),
            ("hold", |d| d.hold = Some("hold2".into())),
            ("dropped", |d| d.dropped = Some("dropped2".into())),
        ];
        for (name, change) in changes {
            let before = SimklActivities {
                all: some("v1"),
                tv_shows: previous.clone(),
                movies: previous.clone(),
                anime: previous.clone(),
                ..Default::default()
            };
            let mut shows = previous.clone();
            change(&mut shows);
            shows.all = some("d2");
            let after = SimklActivities { all: some("v2"), tv_shows: shows, ..before.clone() };
            let current = initialized(before, Vec::new());
            let remote = ScriptedRemote::new(vec![
                Step::Activities(after),
                Step::AllItems(None, SimklAllItemsResponse::default()),
            ]);
            run(&remote, 900, &current).await.expect("sync");
            assert_eq!(remote.asked(), vec![Asked::Changes("v1".to_string())], "{name}");
            assert!(remote.is_exhausted(), "{name}");
        }
    }

    #[tokio::test]
    async fn watched_delta_discards_retained_playback_without_fetching_playback() {
        let current = SimklSyncSnapshot {
            playback: vec![episode_playback("1", "2024-04-30T22:13:00Z")],
            ..initialized(activities("v1", Act { playback: "p1", ..ACT }), vec![entry(SimklMediaType::Shows, "1")])
        };
        let remote = ScriptedRemote::new(vec![
            Step::Activities(activities("v2", Act { playback: "p1", ..ACT })),
            Step::AllItems(None, response_of(watched_show_entry("1", "2024-04-30T22:14:00Z"))),
        ]);
        let result = run(&remote, 900, &current).await.expect("sync");
        assert!(result.playback.is_empty());
        assert!(to_simkl_progress_entries(&result, preference()).is_empty());
        assert!(to_simkl_watched_projection(&result, preference())
            .items
            .iter()
            .any(|w| w.season == Some(1) && w.episode == Some(5)));
        assert_eq!(remote.asked(), vec![Asked::Changes("v1".to_string())]);
        assert!(remote.is_exhausted());
    }

    #[tokio::test]
    async fn initial_sync_discards_playback_superseded_by_watched_history() {
        let remote = ScriptedRemote::new(vec![
            Step::Activities(activities("v1", Act { playback: "p1", ..ACT })),
            Step::AllItems(
                Some(SimklMediaType::Shows),
                response_of(watched_show_entry("1", "2024-04-30T22:14:00Z")),
            ),
            Step::AllItems(
                Some(SimklMediaType::Movies),
                SimklAllItemsResponse { movies: Some(Vec::new()), ..Default::default() },
            ),
            Step::AllItems(
                Some(SimklMediaType::Anime),
                SimklAllItemsResponse { anime: Some(Vec::new()), ..Default::default() },
            ),
            Step::Playback(vec![episode_playback("1", "2024-04-30T22:13:00Z")]),
        ]);
        let result = run(&remote, 900, &SimklSyncSnapshot::default()).await.expect("sync");
        assert!(result.playback.is_empty());
        assert_eq!(to_simkl_watched_projection(&result, preference()).items.len(), 1);
        assert!(remote.is_exhausted());
    }

    #[tokio::test]
    async fn delta_merge_reconciles_removals_and_replaces_changed_playback_atomically() {
        let current = SimklSyncSnapshot {
            playback: vec![playback("1")],
            ..initialized(
                activities("v1", Act { removed: "r1", playback: "p1", ..ACT }),
                vec![
                    entry(SimklMediaType::Shows, "1"),
                    entry_with(SimklMediaType::Movies, "2", SimklListStatus::PlanToWatch),
                ],
            )
        };
        let delta = SimklAllItemsResponse {
            shows: Some(vec![entry(SimklMediaType::Shows, "3")]),
            movies: Some(vec![entry_with(SimklMediaType::Movies, "2", SimklListStatus::Dropped)]),
            anime: None,
        };
        let authoritative = SimklAllItemsResponse {
            shows: Some(vec![entry(SimklMediaType::Shows, "3")]),
            movies: Some(vec![entry(SimklMediaType::Movies, "2")]),
            anime: Some(Vec::new()),
        };
        let remote = ScriptedRemote::new(vec![
            Step::Activities(activities("v2", Act { removed: "r2", playback: "p2", ..ACT })),
            Step::AllItems(None, delta),
            Step::AllItems(None, authoritative),
            Step::Playback(vec![playback("3")]),
        ]);
        let result = run(&remote, 900, &current).await.expect("sync");
        let mut kept = ids(&result.entries);
        kept.sort();
        assert_eq!(kept, ["2", "3"]);
        let movie = result
            .entries
            .iter()
            .find(|e| e.media().and_then(|m| simkl_id_value(&m.ids)).as_deref() == Some("2"))
            .expect("movie");
        assert_eq!(movie.status, Some(SimklListStatus::Dropped));
        assert_eq!(playback_ids(&result), ["3"]);
        assert_eq!(result.watermark.as_deref(), Some("v2"));
        assert_eq!(remote.asked(), vec![Asked::Changes("v1".to_string()), Asked::CurrentIds]);
        assert!(remote.is_exhausted());
    }

    #[tokio::test]
    async fn delta_replaces_local_poster_fallback_with_canonical_simkl_artwork() {
        let current_entry = SimklLibraryEntry {
            local_poster_url: some("https://catalog.example/poster.webp"),
            ..entry(SimklMediaType::Shows, "1")
        };
        let current = initialized(activities("v1", Act { library: Some("l1"), ..ACT }), vec![current_entry]);
        let canonical = SimklLibraryEntry {
            show: Some(SimklMedia { poster: some("12/canonical"), ..media("1") }),
            ..entry(SimklMediaType::Shows, "1")
        };
        let remote = ScriptedRemote::new(vec![
            Step::Activities(activities("v2", Act { library: Some("l2"), ..ACT })),
            Step::AllItems(None, response_of(canonical)),
        ]);
        let result = run(&remote, 900, &current).await.expect("sync");
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].local_poster_url, None);
        let items = to_simkl_library_projection(&result, preference()).items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].poster, simkl_poster_url(Some("12/canonical")));
        assert_eq!(remote.asked(), vec![Asked::Changes("v1".to_string())]);
        assert!(remote.is_exhausted());
    }

    #[tokio::test]
    async fn failed_delta_returns_an_error() {
        let current = initialized(plain("v1"), vec![entry(SimklMediaType::Shows, "1")]);
        let remote = ScriptedRemote::new(vec![Step::Activities(plain("v2")), Step::Failure]);
        assert!(run(&remote, 1_000, &current).await.is_err());
    }

    #[tokio::test]
    async fn remote_applies_documented_bootstrap_delta_and_reconciliation_parameters() {
        let (app, fake) = signed_in((0..3).map(|_| answer(200, "{}")).collect());
        let remote = SimklApiSyncRemote(app.core.clone());
        for request in [
            SimklAllItemsRequest::Bootstrap(SimklMediaType::Shows),
            SimklAllItemsRequest::Changes("2026-05-08T14:23:11Z".to_string()),
            SimklAllItemsRequest::CurrentIds,
        ] {
            remote.fetch_all_items(request).await.expect("items");
        }
        let urls: Vec<String> = fake.requests.lock().iter().map(|r| r.url.clone()).collect();
        assert!(!urls[0].contains("date_from="));
        for part in ["extended=full", "episode_watched_at=yes", "include_all_episodes=yes", "episode_tvdb_id=yes"] {
            assert!(urls[0].contains(part), "{part}: {}", urls[0]);
        }
        for part in [
            "date_from=2026-05-08T14%3A23%3A11Z",
            "extended=full_anime_seasons",
            "episode_watched_at=yes",
            "episode_tvdb_id=yes",
            "include_all_episodes=yes",
        ] {
            assert!(urls[1].contains(part), "{part}: {}", urls[1]);
        }
        assert!(urls[2].contains("extended=simkl_ids_only"), "{}", urls[2]);
    }

    #[tokio::test]
    async fn remote_treats_top_level_empty_all_items_variants_as_empty() {
        for body in ["null", "[]"] {
            let (app, _fake) = signed_in(vec![answer(200, body)]);
            let response = SimklApiSyncRemote(app.core.clone())
                .fetch_all_items(SimklAllItemsRequest::Bootstrap(SimklMediaType::Anime))
                .await
                .expect("items");
            assert!(response.entries_for(SimklMediaType::Anime).is_empty());
            assert!(response.present_types().is_empty());
        }
    }

    const ALL_ITEMS_FIXTURE: &str = r#"
        {
          "shows": [{
            "last_watched_at": "2026-05-15T00:35:15Z",
            "user_rating": null,
            "status": "watching",
            "last_watched": "S01E01",
            "watched_episodes_count": 1,
            "total_episodes_count": 177,
            "show": {
              "title": "The Walking Dead",
              "year": 2010,
              "ids": {"simkl": 2090, "imdb": "tt1520211", "tvdb": "153021"}
            },
            "seasons": [{"number": 1, "episodes": [{"number": 1, "watched_at": "2026-05-15T00:32:20Z"}]}]
          }],
          "movies": [{
            "user_rating": null,
            "status": "completed",
            "movie": {
              "title": "The Godfather",
              "year": 1972,
              "ids": {"simkl": 53434, "imdb": "tt0068646", "tmdb": "238"}
            }
          }]
        }
    "#;
}
