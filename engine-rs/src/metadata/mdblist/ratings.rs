//! MdbListMetadataService, MdbListRatingsClient, MdbListRatingsDecoder, MdbListRatingsRepository.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use super::auth::{account_changed, MdbListAuthScope};
use super::settings::MdbListSettings;
use super::values::content;
use crate::content::{MetaDetails, MetaExternalRating};
use crate::core::Core;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum MdbListRatingsCredential {
    ApiKey(String),
    Account(MdbListAuthScope),
}

// ---- MdbListRatingsClient.kt ----

struct MdbListRatingsClient {
    core: Arc<Core>,
}
impl MdbListRatingsClient {
    fn check(&self, credential: &MdbListRatingsCredential) -> anyhow::Result<()> {
        if let MdbListRatingsCredential::Account(scope) = credential {
            self.core.app().metadata.mdb_list_tracker.store.check_scope(*scope)?;
        }
        Ok(())
    }
    async fn media(&self, media_type: &str, imdb_id: &str, credential: &MdbListRatingsCredential) -> anyhow::Result<String> {
        match credential {
            MdbListRatingsCredential::ApiKey(key) => {
                let encoded: String = url::form_urlencoded::byte_serialize(key.as_bytes()).collect();
                let url = format!("https://api.mdblist.com/imdb/{media_type}/{imdb_id}/?apikey={encoded}&append_to_response=keyword");
                #[cfg(test)]
                if true {
                    return super::test_support::key_request(url, None).await;
                }
                Ok(self.core.http.get_text(&url, &[]).await?)
            }
            MdbListRatingsCredential::Account(scope) => {
                let app = self.core.app();
                let query = [("append_to_response".to_string(), "keyword".to_string())];
                Ok(app.metadata.mdb_list_tracker.api.get(&format!("/imdb/{media_type}/{imdb_id}/"), &query, *scope).await?.body)
            }
        }
    }
    async fn media_batch(&self, media_type: &str, imdb_ids: &[String], credential: &MdbListRatingsCredential) -> anyhow::Result<String> {
        let body = json!({ "ids": imdb_ids, "append_to_response": ["keyword"] });
        match credential {
            MdbListRatingsCredential::ApiKey(key) => {
                let encoded: String = url::form_urlencoded::byte_serialize(key.as_bytes()).collect();
                let url = format!("https://api.mdblist.com/imdb/{media_type}/?apikey={encoded}");
                #[cfg(test)]
                if true {
                    return super::test_support::key_request(url, Some(body.to_string())).await;
                }
                let response = self.core.http.post_json(&url, &[], &body).await?;
                anyhow::ensure!(response.is_success(), "HTTP {}", response.status);
                Ok(response.text())
            }
            MdbListRatingsCredential::Account(scope) => {
                let app = self.core.app();
                Ok(app.metadata.mdb_list_tracker.api.post(&format!("/imdb/{media_type}/"), &body.to_string(), *scope, &[]).await?.body)
            }
        }
    }
}

#[cfg(test)]
#[path = "ratings_tests.rs"]
mod ratings_tests;

// ---- MdbListRatingsDecoder.kt ----

#[derive(Deserialize)]
struct MediaRatings {
    #[serde(default)] imdb_id: Option<String>,
    #[serde(default)] imdbid: Option<String>,
    #[serde(default)] ids: Option<serde_json::Map<String, Value>>,
    #[serde(default)] ratings: Option<Vec<SourceRating>>,
    #[serde(default)] keywords: Option<Vec<Value>>,
}
#[derive(Deserialize)]
struct SourceRating {
    source: String,
    #[serde(default)] value: Option<f64>,
    #[serde(default)] score: Option<f64>,
}
impl MediaRatings {
    fn to_ratings(&self) -> Vec<MetaExternalRating> {
        let keywords: HashSet<String> = self.keywords.iter().flatten()
            .filter_map(|keyword| match keyword {
                Value::Object(map) => map.get("name").and_then(content),
                other => content(other),
            })
            .map(|name| name.rsplit('.').next().unwrap_or("").to_string())
            .collect();
        let mut seen = HashSet::new();
        self.ratings.iter().flatten().filter_map(|rating| {
            let source = match rating.source.as_str() {
                "popcorn" | "audience" | "tomatoesaudience" => "audience",
                "myanimelist" | "mal" => "mal",
                s @ ("imdb" | "tmdb" | "tomatoes" | "metacritic" | "trakt" | "letterboxd") => s,
                _ => return None,
            };
            let maximum = match source { "imdb" | "mal" => 10.0, "letterboxd" => 5.0, _ => 100.0 };
            let raw = rating.value.filter(|v| *v >= 0.0)?;
            let value = match rating.score {
                Some(score) if source == "letterboxd" => score / 20.0,
                _ => raw,
            };
            if !(0.0..=maximum).contains(&value) {
                return None;
            }
            let is_certified = match source {
                "tomatoes" => keywords.contains("certified-fresh"),
                "audience" => keywords.contains("certified-hot"),
                _ => false,
            };
            Some(MetaExternalRating { source: source.to_string(), value, is_certified })
        })
        .filter(|r| seen.insert(r.source.clone()))
        .collect()
    }
}

pub(crate) fn parse_mdb_list_ratings(payload: &str) -> anyhow::Result<Vec<MetaExternalRating>> {
    Ok(serde_json::from_str::<MediaRatings>(payload)?.to_ratings())
}
pub(crate) fn parse_mdb_list_ratings_batch(payload: &str) -> anyhow::Result<HashMap<String, Vec<MetaExternalRating>>> {
    Ok(serde_json::from_str::<Vec<MediaRatings>>(payload)?.into_iter().filter_map(|media| {
        let id = media.imdb_id.clone()
            .or_else(|| media.imdbid.clone())
            .or_else(|| media.ids.as_ref().and_then(|i| i.get("imdb")).and_then(content))?;
        Some((id, media.to_ratings()))
    }).collect())
}

// ---- MdbListRatingsRepository.kt ----

const MAX_BATCH_SIZE: usize = 200;
const BATCH_WINDOW_MS: u64 = 50;

#[derive(Clone, PartialEq, Eq, Hash)]
struct RequestKey {
    media_type: String,
    imdb_id: String,
    credential: MdbListRatingsCredential,
}

type Sender = Arc<watch::Sender<Option<Vec<MetaExternalRating>>>>;

#[derive(Default)]
struct RatingsState {
    cache: HashMap<RequestKey, Vec<MetaExternalRating>>,
    in_flight: HashMap<RequestKey, Sender>,
    pending: Vec<(RequestKey, Sender)>,
    batch_scheduled: bool,
}

struct MdbListRatingsRepository {
    client: MdbListRatingsClient,
    state: Mutex<RatingsState>,
}

enum RatingsOutcome {
    Ratings(Vec<MetaExternalRating>),
    /// The shared request was cancelled by a cache clear.
    Cancelled,
}

fn select(ratings: &[MetaExternalRating], providers: &[String]) -> Vec<MetaExternalRating> {
    providers.iter().filter_map(|p| ratings.iter().find(|r| &r.source == p).cloned()).collect()
}

impl MdbListRatingsRepository {
    async fn ratings(
        self: &Arc<Self>,
        media_type: &str,
        imdb_id: &str,
        credential: MdbListRatingsCredential,
        providers: &[String],
    ) -> anyhow::Result<RatingsOutcome> {
        if providers.is_empty() {
            return Ok(RatingsOutcome::Ratings(Vec::new()));
        }
        self.client.check(&credential)?;
        let key = RequestKey { media_type: media_type.into(), imdb_id: imdb_id.into(), credential: credential.clone() };
        let mut receiver = {
            let mut state = self.state.lock();
            if let Some(cached) = state.cache.get(&key) {
                return Ok(RatingsOutcome::Ratings(select(cached, providers)));
            }
            match state.in_flight.get(&key) {
                Some(sender) => sender.subscribe(),
                None => {
                    let sender: Sender = Arc::new(watch::channel(None).0);
                    let receiver = sender.subscribe();
                    state.in_flight.insert(key.clone(), sender.clone());
                    state.pending.push((key, sender));
                    if !state.batch_scheduled {
                        state.batch_scheduled = true;
                        let repository = self.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(BATCH_WINDOW_MS)).await;
                            repository.flush_pending().await;
                        });
                    }
                    receiver
                }
            }
        };
        let ratings = loop {
            if let Some(ratings) = receiver.borrow_and_update().clone() {
                break ratings;
            }
            if receiver.changed().await.is_err() {
                return Ok(RatingsOutcome::Cancelled);
            }
        };
        self.client.check(&credential).map_err(|_| account_changed())?;
        Ok(RatingsOutcome::Ratings(select(&ratings, providers)))
    }

    fn clear_cache(&self) {
        let mut state = self.state.lock();
        state.cache.clear();
        state.pending.clear();
        // Dropping the senders cancels whoever is waiting.
        state.in_flight.clear();
    }

    async fn flush_pending(&self) {
        let requests = {
            let mut state = self.state.lock();
            state.batch_scheduled = false;
            std::mem::take(&mut state.pending)
        };
        let mut groups: Vec<Vec<(RequestKey, Sender)>> = Vec::new();
        for (key, sender) in requests {
            match groups.iter_mut().find(|g| g[0].0.media_type == key.media_type && g[0].0.credential == key.credential) {
                Some(group) => group.push((key, sender)),
                None => groups.push(vec![(key, sender)]),
            }
        }
        for group in groups {
            for chunk in group.chunks(MAX_BATCH_SIZE) {
                self.fetch_batch(chunk).await;
            }
        }
    }

    fn is_current(state: &RatingsState, key: &RequestKey, sender: &Sender) -> bool {
        state.in_flight.get(key).is_some_and(|held| Arc::ptr_eq(held, sender))
    }

    async fn fetch_batch(&self, requests: &[(RequestKey, Sender)]) {
        let batch: Vec<(RequestKey, Sender)> = {
            let state = self.state.lock();
            requests.iter().filter(|(k, s)| Self::is_current(&state, k, s)).cloned().collect()
        };
        let Some(first) = batch.first().map(|(k, _)| k.clone()) else { return };
        let fetched: anyhow::Result<HashMap<String, Vec<MetaExternalRating>>> = async {
            self.client.check(&first.credential)?;
            let ratings = if batch.len() == 1 {
                let body = self.client.media(&first.media_type, &first.imdb_id, &first.credential).await?;
                HashMap::from([(first.imdb_id.clone(), parse_mdb_list_ratings(&body)?)])
            } else {
                let ids: Vec<String> = batch.iter().map(|(k, _)| k.imdb_id.clone()).collect();
                parse_mdb_list_ratings_batch(&self.client.media_batch(&first.media_type, &ids, &first.credential).await?)?
            };
            self.client.check(&first.credential)?;
            Ok(ratings)
        }
        .await;
        let mut state = self.state.lock();
        match fetched {
            Ok(ratings) => {
                for (key, sender) in &batch {
                    if Self::is_current(&state, key, sender) {
                        let result = ratings.get(&key.imdb_id).cloned().unwrap_or_default();
                        state.cache.insert(key.clone(), result.clone());
                        state.in_flight.remove(key);
                        sender.send_replace(Some(result));
                    }
                }
            }
            Err(error) => {
                let cancelled = super::auth::is_cancelled(&error);
                if !cancelled {
                    crate::core::log::line("MdbListRatings", &format!("MDBList ratings request failed for {} items", batch.len()));
                }
                for (key, sender) in &batch {
                    if Self::is_current(&state, key, sender) {
                        state.in_flight.remove(key);
                    }
                    if !cancelled {
                        sender.send_replace(Some(Vec::new()));
                    }
                }
            }
        }
    }
}

// ---- MdbListMetadataService.kt ----

pub struct MdbListMetadataService {
    repository: Arc<MdbListRatingsRepository>,
}

/// Kotlin `Regex("tt\\d+").find(value)`.
fn extract_imdb_id(value: Option<&str>) -> Option<String> {
    let value = value.filter(|v| !v.trim().is_empty())?;
    let bytes = value.as_bytes();
    (0..bytes.len().saturating_sub(2)).find_map(|start| {
        if !bytes[start..].starts_with(b"tt") {
            return None;
        }
        let digits = bytes[start + 2..].iter().take_while(|b| b.is_ascii_digit()).count();
        (digits > 0).then(|| value[start..start + 2 + digits].to_string())
    })
}

impl MdbListMetadataService {
    pub const PROVIDER_IMDB: &'static str = "imdb";
    pub const PROVIDER_TMDB: &'static str = "tmdb";
    pub const PROVIDER_TOMATOES: &'static str = "tomatoes";
    pub const PROVIDER_METACRITIC: &'static str = "metacritic";
    pub const PROVIDER_TRAKT: &'static str = "trakt";
    pub const PROVIDER_LETTERBOXD: &'static str = "letterboxd";
    pub const PROVIDER_AUDIENCE: &'static str = "audience";
    pub const PROVIDER_MAL: &'static str = "mal";
    pub const PROVIDER_PRIORITY_ORDER: [&'static str; 8] =
        ["imdb", "tmdb", "tomatoes", "metacritic", "trakt", "letterboxd", "audience", "mal"];

    pub fn new(core: Arc<Core>) -> Self {
        Self {
            repository: Arc::new(MdbListRatingsRepository { client: MdbListRatingsClient { core }, state: Mutex::default() }),
        }
    }

    pub fn should_fetch_for_meta(&self, meta: &MetaDetails, fallback_item_id: &str, settings: &MdbListSettings) -> bool {
        settings.is_active()
            && !settings.enabled_providers_in_priority_order().is_empty()
            && (extract_imdb_id(Some(&meta.id)).is_some()
                || extract_imdb_id(Some(fallback_item_id)).is_some()
                || extract_imdb_id(meta.imdb_id.as_deref()).is_some())
    }

    pub async fn enrich_meta(&self, mut meta: MetaDetails, fallback_item_id: &str, settings: &MdbListSettings) -> MetaDetails {
        let request = if self.should_fetch_for_meta(&meta, fallback_item_id, settings) {
            settings.credential().zip(
                extract_imdb_id(Some(&meta.id))
                    .or_else(|| extract_imdb_id(Some(fallback_item_id)))
                    .or_else(|| extract_imdb_id(meta.imdb_id.as_deref())),
            )
        } else {
            None
        };
        let Some((credential, imdb_id)) = request else {
            meta.external_ratings = Vec::new();
            return meta;
        };
        let media_type = if meta.type_.trim().eq_ignore_ascii_case("movie") { "movie" } else { "show" };
        let providers = settings.enabled_providers_in_priority_order();
        match self.repository.ratings(media_type, &imdb_id, credential, &providers).await {
            Ok(RatingsOutcome::Ratings(ratings)) => meta.external_ratings = ratings,
            // A cleared cache or a changed account leaves the page as it was.
            Ok(RatingsOutcome::Cancelled) | Err(_) => {}
        }
        meta
    }

    pub fn clear_cache(&self) {
        self.repository.clear_cache();
    }
}

/// Kotlin `MdbListRatingsDecoderTest`.
#[cfg(test)]
mod decoder_tests {
    use super::*;

    fn ratings(list: &[(&str, f64)]) -> Vec<MetaExternalRating> {
        list.iter().map(|(source, value)| MetaExternalRating { source: (*source).into(), value: *value, is_certified: false }).collect()
    }

    #[test]
    fn invalid_values_and_unknown_sources_are_skipped() {
        let parsed = parse_mdb_list_ratings(r#"{"ratings":[
            {"source":"imdb","value":null},{"source":"imdb","value":11},{"source":"imdb","value":0,"score":99},
            {"source":"tmdb","value":101},{"source":"tmdb","value":76,"score":90},
            {"source":"trakt","value":-1},{"source":"trakt","value":80},
            {"source":"letterboxd","value":5.1},{"source":"letterboxd","value":-1,"score":82},{"source":"letterboxd","value":4.1,"score":82},
            {"source":"myanimelist","value":10.1},{"source":"myanimelist","value":8.3},
            {"source":"metacritic","score":75},{"source":"metacriticuser","value":8.5}]}"#)
        .expect("ratings");
        assert_eq!(parsed, ratings(&[("imdb", 0.0), ("tmdb", 76.0), ("trakt", 80.0), ("letterboxd", 4.1), ("mal", 8.3)]));
    }

    #[test]
    fn batch_ids_come_in_current_and_legacy_forms() {
        let parsed = parse_mdb_list_ratings_batch(r#"[
            {"imdb_id":"tt1","ratings":[{"source":"imdb","value":1}]},
            {"imdbid":"tt2","ratings":[{"source":"imdb","value":2}]},
            {"ids":{"imdb":"tt3","tmdb":3,"mal":null},"ratings":[{"source":"imdb","value":3}]},
            {"id":4,"ratings":[{"source":"imdb","value":4}]}]"#)
        .expect("batch");
        assert_eq!(parsed.len(), 3);
        for (id, value) in [("tt1", 1.0), ("tt2", 2.0), ("tt3", 3.0)] {
            assert_eq!(parsed[id], ratings(&[("imdb", value)]));
        }
    }

    #[test]
    fn source_aliases_do_not_duplicate() {
        let parsed = parse_mdb_list_ratings(r#"{"ratings":[{"source":"popcorn","value":81},{"source":"tomatoesaudience","value":81},
            {"source":"audience","value":81},{"source":"mal","value":8.0},{"source":"myanimelist","value":8.0}]}"#)
        .expect("ratings");
        assert_eq!(parsed, ratings(&[("audience", 81.0), ("mal", 8.0)]));
    }

    #[test]
    fn letterboxd_uses_its_five_point_scale() {
        for (value, score, expected) in [(8.0, 80, 4.0), (2.4, 24, 1.2), (4.0, 80, 4.0)] {
            let body = format!(r#"{{"ratings":[{{"source":"letterboxd","value":{value},"score":{score}}}]}}"#);
            assert_eq!(parse_mdb_list_ratings(&body).expect("ratings"), ratings(&[("letterboxd", expected)]));
        }
        let single = parse_mdb_list_ratings(r#"{"ids":{"imdb":"tt0073195"},"ratings":[{"source":"letterboxd","value":3.9,"score":78}]}"#).expect("single");
        let batch = parse_mdb_list_ratings_batch(r#"[{"ids":{"imdb":"tt0073195"},"ratings":[{"source":"letterboxd","value":7.8,"score":78}]}]"#).expect("batch");
        assert_eq!(single, ratings(&[("letterboxd", 3.9)]));
        assert_eq!(batch["tt0073195"], single);
    }
}

#[cfg(test)]
mod rotten_tomatoes_tests {
    //! RottenTomatoesRatingTest.kt
    use super::{parse_mdb_list_ratings, MetaExternalRating};

    fn audience(value: f64, is_certified: bool) -> MetaExternalRating {
        MetaExternalRating { source: "audience".to_string(), value, is_certified }
    }

    #[test]
    fn missing_and_invalid_scores_are_skipped_but_zero_is_kept() {
        let parsed = parse_mdb_list_ratings(
            r#"{"ratings":[{"source":"tomatoes","value":null},{"source":"tomatoes"},{"source":"tomatoes","value":-1},
                {"source":"popcorn","value":101},{"source":"popcorn","value":0}],"keywords":null}"#,
        )
        .expect("ratings");
        assert_eq!(parsed, vec![audience(0.0, false)]);
        assert!(parse_mdb_list_ratings("{}").expect("empty").is_empty());
        assert!(parse_mdb_list_ratings(r#"{"ratings":null}"#).expect("null").is_empty());
    }

    #[test]
    fn audience_aliases_and_string_keywords_are_accepted() {
        for source in ["audience", "tomatoesaudience"] {
            let payload = format!(r#"{{"ratings":[{{"source":"{source}","value":91}}],"keywords":["certified-hot"]}}"#);
            assert_eq!(parse_mdb_list_ratings(&payload).expect("ratings"), vec![audience(91.0, true)]);
        }
    }
}
