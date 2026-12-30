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
            return Ok(TrackingMutationResult { attempted_count: 1, not_found_count: 1, resolutions: Vec::new() });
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
        Ok(TrackingMutationResult { attempted_count: 1, not_found_count: not_found.min(1) as i32, resolutions: Vec::new() })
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
