//! SimklRatings.kt.
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Map, Value};

use crate::core::Core;
use crate::tracking::tracking_media::{TrackingMediaKind, TrackingMediaReference};
use crate::tracking::tracking_provider::TrackingProviderId;
use crate::tracking::tracking_ratings::TrackingRatingProvider;
use crate::tracking::tracking_writes::TrackingMutationResult;

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_api_client::{SimklApiRequest, SimklHttpMethod, SimklRetryPolicy};
use super::simkl_mutation_repository::to_simkl_json_object;
use super::simkl_projections::{enrich_media_reference, matches_content_id};
use super::simkl_scrobble_reconciliation::matches_target;
use super::simkl_scrobble_result::to_simkl_media;
use super::simkl_sync_models::{SimklLibraryEntry, SimklMediaType, SimklSyncSnapshot};

pub struct SimklRatingsPort {
    core: Arc<Core>,
}
impl SimklRatingsPort {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
}

#[async_trait]
impl TrackingRatingProvider for SimklRatingsPort {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Simkl }

    fn supports(&self, media: &TrackingMediaReference) -> bool {
        media.episode.is_none() && media.has_resolvable_identity()
    }

    fn rating(&self, media: &TrackingMediaReference) -> Option<f64> {
        let repository = &self.core.app().tracking.simkl_sync_repository;
        repository.ensure_loaded();
        let preference = repository.anime_id_preference();
        repository.state.with(|s| {
            rating_entry_index(&s.snapshot, media, preference)
                .and_then(|i| s.snapshot.entries[i].user_rating)
                .map(f64::from)
        })
    }

    async fn rate(&self, profile_id: i32, media: &TrackingMediaReference, rating: Option<i32>) -> anyhow::Result<TrackingMutationResult> {
        let app = self.core.app();
        if profile_id != app.account.profile_repository.active_profile_id() {
            return Ok(TrackingMutationResult { attempted_count: 1, not_found_count: 1, added_count: 0, resolutions: Vec::new() });
        }
        let repository = &app.tracking.simkl_sync_repository;
        let generation = repository.write_generation();
        let preference = repository.anime_id_preference();
        let body = repository.state.with(|s| {
            let entry = rating_entry_index(&s.snapshot, media, preference).map(|i| &s.snapshot.entries[i]);
            build_simkl_rating_body(&enrich_media_reference(&s.snapshot, media), entry, rating)
        });
        let path = if rating.is_none() { "/sync/ratings/remove" } else { "/sync/ratings" };
        let mut request = SimklApiRequest::new(SimklHttpMethod::Post, path);
        request.body = body;
        request.retry_policy = SimklRetryPolicy::SyncWrite;
        let response = app.tracking.simkl_api.execute(request).await?;
        let not_found = simkl_not_found_count(&response.body);
        if not_found == 0 {
            repository.commit_rating(media, rating, generation).await;
        }
        Ok(TrackingMutationResult { attempted_count: 1, not_found_count: not_found.min(1) as i32, added_count: 0, resolutions: Vec::new() })
    }
}

pub fn rating_entry_index(
    snapshot: &SimklSyncSnapshot,
    media: &TrackingMediaReference,
    preference: SimklAnimeIdPreference,
) -> Option<usize> {
    let movie = media.kind == TrackingMediaKind::Movie
        || media.catalog.as_ref().is_some_and(|c| ["movie", "film"].contains(&c.content_type.to_lowercase().as_str()));
    let target = to_simkl_media(media);
    snapshot.entries.iter().position(|entry| {
        entry.is_movie_entry() == movie
            && (media.catalog.as_ref().is_some_and(|c| matches_content_id(entry, &c.content_id, preference))
                || entry.media().is_some_and(|m| matches_target(m, &target)))
    })
}

pub fn with_rating(
    snapshot: &SimklSyncSnapshot,
    media: &TrackingMediaReference,
    rating: Option<i32>,
    rated_at: Option<String>,
    preference: SimklAnimeIdPreference,
) -> Option<SimklSyncSnapshot> {
    let index = rating_entry_index(snapshot, media, preference)?;
    let mut updated = snapshot.clone();
    updated.entries[index].user_rating = rating;
    updated.entries[index].user_rated_at = rated_at.filter(|_| rating.is_some());
    Some(updated)
}

pub fn build_simkl_rating_body(media: &TrackingMediaReference, entry: Option<&SimklLibraryEntry>, rating: Option<i32>) -> String {
    let entry_type = entry.map(|e| e.media_type);
    let anime = entry_type == Some(SimklMediaType::Anime) || entry.is_none() && media.kind == TrackingMediaKind::Anime;
    let bucket = if anime {
        if rating.is_none() { "shows" } else { "anime" }
    } else if entry_type == Some(SimklMediaType::Movies) || entry.is_none() && media.kind == TrackingMediaKind::Movie {
        "movies"
    } else {
        "shows"
    };
    let mut item = Map::new();
    if let Some(rating) = rating {
        item.insert("rating".into(), json!(rating));
    }
    if let Some(title) = media.title.as_deref().filter(|t| !t.trim().is_empty()) {
        item.insert("title".into(), json!(title));
    }
    if let Some(year) = media.year {
        item.insert("year".into(), json!(year));
    }
    if let Some(ids) = to_simkl_json_object(&media.ids) {
        item.insert("ids".into(), Value::Object(ids));
    }
    let mut body = Map::new();
    body.insert(bucket.into(), Value::Array(vec![Value::Object(item)]));
    Value::Object(body).to_string()
}

pub fn simkl_not_found_count(body: &str) -> usize {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("not_found").and_then(Value::as_object).cloned())
        .map_or(0, |o| o.values().map(|v| v.as_array().map_or(0, Vec::len)).sum())
}

/// SimklRatingsTest.kt.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracking::tracking_media::{TrackingCatalogReference, TrackingEpisode, TrackingExternalIds};

    use super::super::simkl_sync_models::SimklMedia;

    fn preference() -> SimklAnimeIdPreference {
        SimklAnimeIdPreference::from_storage(None)
    }

    fn movie() -> TrackingMediaReference {
        TrackingMediaReference {
            kind: TrackingMediaKind::Movie,
            title: Some("Movie".to_string()),
            year: Some(2024),
            ids: TrackingExternalIds { imdb: Some("tt1".to_string()), ..Default::default() },
            episode: None,
            catalog: Some(TrackingCatalogReference {
                content_id: "tt1".to_string(),
                content_type: "movie".to_string(),
                video_id: None,
            }),
            poster_url: None,
        }
    }

    fn anime() -> TrackingMediaReference {
        TrackingMediaReference {
            kind: TrackingMediaKind::Anime,
            title: None,
            year: None,
            ids: TrackingExternalIds { mal: Some(5114), ..Default::default() },
            episode: None,
            catalog: None,
            poster_url: None,
        }
    }

    fn media(title: &str, imdb: &str) -> SimklMedia {
        SimklMedia {
            title: Some(title.to_string()),
            ids: json!({ "imdb": imdb }).as_object().cloned().expect("ids"),
            ..Default::default()
        }
    }

    fn movie_entry() -> SimklLibraryEntry {
        SimklLibraryEntry {
            media_type: SimklMediaType::Movies,
            movie: Some(SimklMedia { year: Some(2024), ..media("Movie", "tt1") }),
            ..Default::default()
        }
    }

    fn show_entry(media_type: SimklMediaType) -> SimklLibraryEntry {
        SimklLibraryEntry { media_type, show: Some(media("Show", "tt2")), ..Default::default() }
    }

    fn body(value: String) -> Value {
        serde_json::from_str(&value).expect("body")
    }

    fn rating_of(snapshot: &SimklSyncSnapshot) -> Option<i32> {
        rating_entry_index(snapshot, &movie(), preference()).and_then(|i| snapshot.entries[i].user_rating)
    }

    #[test]
    fn rating_body_puts_each_kind_in_its_own_bucket() {
        let rated = body(build_simkl_rating_body(&movie(), None, Some(8)));
        let item = &rated["movies"][0];
        assert_eq!(item["rating"], json!(8));
        assert_eq!(item["ids"]["imdb"], json!("tt1"));
        assert_eq!(item["title"], json!("Movie"));
        assert_eq!(rated["movies"].as_array().map(Vec::len), Some(1));

        assert!(body(build_simkl_rating_body(&anime(), None, Some(9))).get("anime").is_some());
        let removal = body(build_simkl_rating_body(&anime(), None, None));
        assert_eq!(removal["shows"].as_array().map(Vec::len), Some(1));
        assert!(removal["shows"][0].get("rating").is_none());

        let show = TrackingMediaReference { kind: TrackingMediaKind::Show, ..movie() };
        assert!(body(build_simkl_rating_body(&show, None, Some(7))).get("shows").is_some());
        let entry = show_entry(SimklMediaType::Anime);
        assert!(body(build_simkl_rating_body(&show, Some(&entry), Some(7))).get("anime").is_some());
    }

    #[test]
    fn rating_is_read_from_and_written_to_the_matching_library_entry() {
        let snapshot = SimklSyncSnapshot {
            entries: vec![
                SimklLibraryEntry { user_rating: Some(6), ..movie_entry() },
                show_entry(SimklMediaType::Shows),
            ],
            ..Default::default()
        };
        assert_eq!(rating_of(&snapshot), Some(6));
        let other = TrackingMediaReference { kind: TrackingMediaKind::Show, catalog: None, ..movie() };
        assert_eq!(rating_entry_index(&snapshot, &other, preference()), None);

        let updated = with_rating(&snapshot, &movie(), Some(9), Some("2026-11-06T10:00:00Z".to_string()), preference())
            .expect("updated");
        assert_eq!(rating_of(&updated), Some(9));
        let index = rating_entry_index(&updated, &movie(), preference()).expect("entry");
        assert_eq!(updated.entries[index].user_rated_at.as_deref(), Some("2026-11-06T10:00:00Z"));
        let cleared = with_rating(&updated, &movie(), None, Some("x".to_string()), preference()).expect("cleared");
        assert_eq!(rating_of(&cleared), None);
        assert!(with_rating(&SimklSyncSnapshot::default(), &movie(), Some(9), None, preference()).is_none());
    }

    #[test]
    fn episodes_are_left_to_other_trackers() {
        let ratings = SimklRatingsPort::new(Core::for_tests(None));
        let episode: TrackingEpisode =
            serde_json::from_value(json!({ "season": 1, "number": 1 })).expect("episode");
        assert!(!ratings.supports(&TrackingMediaReference { episode: Some(episode), ..movie() }));
        assert!(ratings.supports(&movie()));
    }

    #[test]
    fn not_found_items_count_as_failures() {
        assert_eq!(simkl_not_found_count(r#"{"added":{"movies":1},"not_found":{"movies":[],"shows":[]}}"#), 0);
        assert_eq!(simkl_not_found_count(r#"{"added":{"movies":0},"not_found":{"movies":[{"rating":11}]}}"#), 1);
        assert_eq!(simkl_not_found_count(""), 0);
    }
}
