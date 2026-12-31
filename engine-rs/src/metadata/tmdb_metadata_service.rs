//! TmdbMetadataService.kt
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures::future::{join, join_all, BoxFuture, FutureExt, Shared};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;

use crate::content::{MetaCompany, MetaDetails, MetaPerson, MetaReleaseWindow, MetaTrailer, MetaVideo, MoreLikeThisSource, PersonDetail};
use crate::core::{Core, HttpError};
use crate::home::{MetaPreview, PosterShape};
use crate::tracking::MoreLikeThisSourcePreference;

use super::progressive_tmdb_enrichment::{progressive_tmdb_enrichment, TmdbEnrichmentStage, TmdbMerge};
use super::tmdb_age_ratings::preferred_age_rating_regions;
use super::tmdb_images::{build_image_url, select_best_localized_image_path, tmdb_image_languages, TmdbImagesResponse};
use super::tmdb_service::*;
use super::tmdb_settings::TmdbSettings;

const MORE_LIKE_THIS_LIMIT: usize = 12;
const ENTITY_RAIL_MAX_ITEMS: usize = 20;
const ENTITY_TOP_RATED_VOTE_FLOOR: i32 = 200;
const TMDB_TALK_GENRE_ID: i32 = 10767;

/// Notes whether any TMDB request made under it failed, so a partly loaded title is asked for again.
#[derive(Default)]
pub struct TmdbFailureTracker {
    failed: AtomicBool,
}

tokio::task_local! {
    static FAILURE_TRACKER: Arc<TmdbFailureTracker>;
}

impl TmdbFailureTracker {
    pub fn new() -> Arc<Self> { Arc::new(Self::default()) }
    pub fn failed(&self) -> bool { self.failed.load(Ordering::SeqCst) }
    /// Kotlin `withContext(tracker) { work }` (covers the futures awaited inside, not spawned tasks).
    pub async fn scope<F: std::future::Future>(self: Arc<Self>, work: F) -> F::Output {
        FAILURE_TRACKER.scope(self, work).await
    }
}

pub type ProgressCallback = Box<dyn Fn(MetaDetails, HashSet<TmdbEnrichmentStage>) -> BoxFuture<'static, ()> + Send + Sync>;

/// Result of the TMDB details fetch.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TmdbEnrichment {
    pub original_title: Option<String>,
    pub localized_title: Option<String>,
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub backdrop: Option<String>,
    pub logo: Option<String>,
    pub poster: Option<String>,
    pub people: Vec<MetaPerson>,
    pub director: Vec<String>,
    pub writer: Vec<String>,
    pub release_info: Option<String>,
    pub last_air_date: Option<String>,
    pub rating: Option<f64>,
    pub runtime_minutes: Option<i32>,
    pub age_rating: Option<String>,
    pub status: Option<String>,
    /// Some only when TMDB details enrichment ran.
    pub release_window: Option<MetaReleaseWindow>,
    pub countries: Vec<String>,
    pub language: Option<String>,
    pub production_companies: Vec<MetaCompany>,
    pub networks: Vec<MetaCompany>,
    pub collection_id: Option<i32>,
    pub collection_name: Option<String>,
    pub collection_items: Vec<MetaPreview>,
    pub more_like_this: Vec<MetaPreview>,
    pub trailers: Vec<MetaTrailer>,
}

impl TmdbEnrichment {
    pub fn has_content(&self) -> bool {
        self.localized_title.is_some() || self.description.is_some() || !self.genres.is_empty()
            || self.backdrop.is_some() || self.logo.is_some() || self.poster.is_some() || !self.people.is_empty()
            || !self.director.is_empty() || !self.writer.is_empty() || self.release_info.is_some()
            || self.last_air_date.is_some() || self.rating.is_some() || self.runtime_minutes.is_some()
            || self.age_rating.is_some() || self.status.is_some() || !self.countries.is_empty()
            || self.language.is_some() || !self.production_companies.is_empty() || !self.networks.is_empty()
            || !self.collection_items.is_empty() || !self.more_like_this.is_empty() || !self.trailers.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TmdbEpisodeEnrichment {
    pub title: Option<String>,
    pub overview: Option<String>,
    pub thumbnail: Option<String>,
    pub season_poster: Option<String>,
    pub runtime_minutes: Option<i32>,
}

type EpisodeMap = HashMap<(i32, i32), TmdbEpisodeEnrichment>;

#[derive(Default)]
struct Caches {
    /// Insertion ordered (`cached_original_title` takes the first matching entry).
    enrichment: Vec<(String, TmdbEnrichment)>,
    episodes: HashMap<String, EpisodeMap>,
    more_like_this: HashMap<String, Vec<MetaPreview>>,
    collection: HashMap<String, (Option<String>, Vec<MetaPreview>)>,
    trailers: HashMap<String, Vec<MetaTrailer>>,
    person: HashMap<String, PersonDetail>,
    entity_browse: HashMap<String, TmdbEntityBrowseData>,
    entity_header: HashMap<String, TmdbEntityHeader>,
    entity_rail: HashMap<String, Vec<MetaPreview>>,
}

pub struct TmdbMetadataService {
    core: Arc<Core>,
    caches: parking_lot::Mutex<Caches>,
}

fn q(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn not_blank(value: Option<&str>) -> Option<String> {
    value.filter(|v| !v.trim().is_empty()).map(str::to_string)
}

fn trimmed(value: Option<&str>) -> Option<String> {
    value.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

fn take4(value: Option<&str>) -> Option<String> {
    value.map(|v| v.chars().take(4).collect())
}

fn preview(id: String, type_: &str, name: String) -> MetaPreview {
    serde_json::from_value(json!({ "id": id, "type": type_, "name": name })).expect("minimal MetaPreview")
}

fn new_meta(id: &str, type_: &str, name: String) -> MetaDetails {
    serde_json::from_value(json!({ "id": id, "type": type_, "name": name })).expect("minimal MetaDetails")
}

fn distinct(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values.into_iter().filter(|v| seen.insert(v.clone())).collect()
}

fn normalize_meta_type(type_: &str) -> &'static str {
    match type_.trim().to_lowercase().as_str() {
        "series" | "tv" | "show" | "tvshow" => "tv",
        _ => "movie",
    }
}

pub fn normalize_tmdb_language(language: Option<&str>) -> String {
    let Some(raw) = language.map(str::trim).filter(|v| !v.is_empty()) else { return "en".into() };
    let raw = raw.replace('_', "-");
    let parts: Vec<&str> = raw.split('-').collect();
    let normalized = if parts.len() == 2 {
        format!("{}-{}", parts[0].to_lowercase(), parts[1].to_uppercase())
    } else {
        raw.to_lowercase()
    };
    if normalized == "es-419" { "es-MX".into() } else { normalized }
}

fn is_cjk_language(language: &str) -> bool {
    language.starts_with("ja") || language.starts_with("ko") || language.starts_with("zh")
}

pub fn contains_cjk_or_hangul(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c, '\u{3040}'..='\u{30FF}' | '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}'
            | '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}')
    })
}

pub fn resolve_person_name(localized: Option<&str>, original: Option<&str>, fallback_english: Option<&str>, preferred_language: &str) -> Option<String> {
    let name = trimmed(localized);
    let original = trimmed(original);
    let fallback = trimmed(fallback_english);
    let Some(name) = name else { return original.or(fallback) };
    if is_cjk_language(&preferred_language.to_lowercase()) { return Some(name); }
    if !contains_cjk_or_hangul(&name) { return Some(name); }
    if let Some(o) = original.as_ref().filter(|o| !contains_cjk_or_hangul(o)) { return Some(o.clone()); }
    if let Some(f) = fallback.as_ref().filter(|f| !contains_cjk_or_hangul(f)) { return Some(f.clone()); }
    fallback.or(original).or(Some(name))
}

fn person_name_needs_english_fallback(name: Option<&str>, original: Option<&str>) -> bool {
    name.is_some_and(|n| !n.trim().is_empty() && contains_cjk_or_hangul(n))
        && original.map_or(true, |o| o.trim().is_empty() || contains_cjk_or_hangul(o))
}

/// Kotlin `TALK_SHOW_HOST_CHARACTER_REGEX` = `\b(co-?)?host(s|ess)?\b`, ignoring case.
pub fn is_talk_show_guest_appearance(genre_ids: &[i32], character: Option<&str>) -> bool {
    if !genre_ids.contains(&TMDB_TALK_GENRE_ID) { return false; }
    static HOST: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let host = HOST.get_or_init(|| regex::Regex::new(r"(?i)\b(co-?)?host(s|ess)?\b").expect("fixed pattern"));
    !character.is_some_and(|c| host.is_match(c))
}

fn format_rating(value: f64) -> String { format!("{:?}", (value * 10.0).round_ties_even() / 10.0) }
fn format_runtime(value: i32) -> String { format!("{value}m") }

impl TmdbMetadataService {
    pub fn new(core: Arc<Core>) -> Self { Self { core, caches: Default::default() } }

    fn settings_snapshot(&self) -> TmdbSettings { self.core.app().metadata.tmdb_settings_repository.snapshot() }

    fn cached_enrichment(&self, key: &str) -> Option<TmdbEnrichment> {
        self.caches.lock().enrichment.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    pub fn cached_original_title(&self, tmdb_id: &str, type_: &str) -> Option<String> {
        let prefix = format!("{tmdb_id}:{}:", TmdbService::normalize_media_type(type_));
        let caches = self.caches.lock();
        let found = caches.enrichment.iter().find(|(k, _)| k.starts_with(&prefix));
        found.and_then(|(_, e)| e.original_title.clone())
    }

    /// Drops everything loaded for details pages, so a forced reload asks TMDB again.
    pub fn clear_details_caches(&self) {
        let mut c = self.caches.lock();
        c.enrichment.clear();
        c.episodes.clear();
        c.more_like_this.clear();
        c.collection.clear();
        c.trailers.clear();
    }

    pub(crate) async fn fetch<T: DeserializeOwned>(&self, endpoint: &str, query: &[(String, String)]) -> Option<T> {
        self.fetch_or(endpoint, query, None).await
    }

    /// `missing` is the answer to give when TMDB has no such record.
    async fn fetch_or<T: DeserializeOwned>(&self, endpoint: &str, query: &[(String, String)], missing: Option<T>) -> Option<T> {
        let app = self.core.app();
        let transport = &app.metadata.tmdb_transport;
        if !transport.has_access() { return None; }
        let result: anyhow::Result<T> = async {
            let _permit = transport.limiter.acquire().await?;
            let body = transport.get(endpoint, query, None).await?;
            Ok(serde_json::from_str::<T>(&body)?)
        }
        .await;
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                // "No such record" is an answer: asking again would not change it.
                let not_found = matches!(error.downcast_ref::<HttpError>(), Some(HttpError::Status { status: 404, .. }));
                if !not_found {
                    let _ = FAILURE_TRACKER.try_with(|t| t.failed.store(true, Ordering::SeqCst));
                }
                let reason = error.downcast_ref::<HttpError>().map(|e| e.to_string()).unwrap_or_else(|| "request failed".into());
                crate::core::log::line("TmdbMetadata", &format!("TMDB request failed for {endpoint}: {reason}"));
                if not_found { missing } else { None }
            }
        }
    }

    pub async fn fetch_person_detail(&self, person_id: i32, prefer_crew_credits: Option<bool>) -> Option<PersonDetail> {
        let settings = self.settings_snapshot();
        if !settings.enabled { return None; }
        let language = normalize_tmdb_language(Some(&settings.language));
        let cache_key = format!(
            "{person_id}:{}:{language}",
            prefer_crew_credits.map(|b| b.to_string()).unwrap_or_else(|| "auto".into())
        );
        if let Some(found) = self.caches.lock().person.get(&cache_key) { return Some(found.clone()); }

        let person_endpoint = format!("person/{person_id}");
        let credits_endpoint = format!("person/{person_id}/combined_credits");
        let query = q(&[("language", &language)]);
        let (person, credits) = join(
            self.fetch::<TmdbPersonResponse>(&person_endpoint, &query),
            self.fetch::<TmdbPersonCombinedCreditsResponse>(&credits_endpoint, &query),
        )
        .await;
        let person = person?;

        let cjk = is_cjk_language(&language);
        let bio_blank = person.biography.as_deref().map_or(true, |b| b.trim().is_empty());
        let fetch_english_person = language != "en"
            && (bio_blank
                || (!cjk
                    && person.name.as_deref().is_some_and(contains_cjk_or_hangul)
                    && person.original_name.as_deref().map_or(true, contains_cjk_or_hangul)));
        let fetch_english_credits = language != "en" && !cjk && person_credits_contain_cjk_titles(credits.as_ref());

        let english_query = q(&[("language", "en")]);
        let (english_person, english_credits) = join(
            async {
                if fetch_english_person { self.fetch::<TmdbPersonResponse>(&person_endpoint, &english_query).await } else { None }
            },
            async {
                if fetch_english_credits {
                    self.fetch::<TmdbPersonCombinedCreditsResponse>(&credits_endpoint, &english_query).await
                } else {
                    None
                }
            },
        )
        .await;
        let english_titles = english_credit_titles_by_id(english_credits.as_ref());

        let biography = if bio_blank && language != "en" {
            english_person.as_ref().and_then(|p| p.biography.clone())
        } else {
            person.biography.clone()
        };
        let biography = not_blank(biography.as_deref());

        let prefer_crew = prefer_crew_credits.unwrap_or_else(|| {
            let department = person.known_for_department.as_deref().map(|d| d.trim().to_lowercase());
            department.is_some_and(|d| !d.is_empty() && d != "acting" && d != "actors")
        });

        let cast: &[TmdbPersonCredit] = credits.as_ref().map(|c| c.cast.as_slice()).unwrap_or(&[]);
        let crew: &[TmdbPersonCredit] = credits.as_ref().map(|c| c.crew.as_slice()).unwrap_or(&[]);
        let tv_cast: Vec<TmdbPersonCredit> = cast
            .iter()
            .filter(|c| !is_talk_show_guest_appearance(c.genre_ids.as_deref().unwrap_or(&[]), c.character.as_deref()))
            .cloned()
            .collect();
        let cast_movie = map_person_credits(cast, "movie", &language, &english_titles);
        let crew_movie = map_person_credits(crew, "movie", &language, &english_titles);
        let cast_tv = map_person_credits(&tv_cast, "tv", &language, &english_titles);
        let crew_tv = map_person_credits(crew, "tv", &language, &english_titles);

        let detail = PersonDetail {
            tmdb_id: person.id.unwrap_or(person_id),
            name: resolve_person_name(
                person.name.as_deref(),
                person.original_name.as_deref(),
                english_person.as_ref().and_then(|p| p.name.as_deref()),
                &language,
            )
            .unwrap_or_else(|| "Unknown".into()),
            biography,
            birthday: not_blank(person.birthday.as_deref()),
            deathday: not_blank(person.deathday.as_deref()),
            place_of_birth: not_blank(person.place_of_birth.as_deref()),
            profile_photo: build_image_url(person.profile_path.as_deref(), "w500"),
            known_for: not_blank(person.known_for_department.as_deref()),
            movie_credits: select_preferred_credits(prefer_crew, cast_movie, crew_movie),
            tv_credits: select_preferred_credits(prefer_crew, cast_tv, crew_tv),
        };
        if credits.is_some() { self.caches.lock().person.insert(cache_key, detail.clone()); }
        Some(detail)
    }

    pub async fn fetch_entity_browse(&self, entity_kind: TmdbEntityKind, entity_id: i32, source_type: &str, fallback_name: Option<&str>) -> Option<TmdbEntityBrowseData> {
        let settings = self.settings_snapshot();
        if !settings.enabled { return None; }
        let language = normalize_tmdb_language(Some(&settings.language));
        let source = if source_type.trim().to_lowercase() == "movie" { "movie" } else { "tv" };
        let cache_key = format!("{}:{entity_id}:{source}:{language}", entity_kind.route_value());
        if let Some(found) = self.caches.lock().entity_browse.get(&cache_key) { return Some(found.clone()); }

        let order: Vec<TmdbEntityMediaType> = if entity_kind == TmdbEntityKind::Network {
            vec![TmdbEntityMediaType::Tv]
        } else if source == "movie" {
            vec![TmdbEntityMediaType::Movie, TmdbEntityMediaType::Tv]
        } else {
            vec![TmdbEntityMediaType::Tv, TmdbEntityMediaType::Movie]
        };
        let mut wanted = Vec::new();
        for media in &order {
            for rail in TmdbEntityRailType::ENTRIES {
                wanted.push((*media, rail));
            }
        }
        let mut requests: Vec<BoxFuture<'_, (Option<TmdbEntityRail>, bool)>> = Vec::new();
        for (media_type, rail_type) in wanted {
            let language = language.clone();
            requests.push(
                async move {
                    let page = self.fetch_entity_rail_page(entity_kind, entity_id, media_type, rail_type, &language, 1).await;
                    let failed = page.failed;
                    let rail = (!page.items.is_empty()).then(|| TmdbEntityRail {
                        media_type,
                        rail_type,
                        items: page.items,
                        current_page: 1,
                        has_more: page.has_more,
                        is_loading: false,
                    });
                    (rail, failed)
                }
                .boxed(),
            );
        }
        let (header, rails) =
            join(self.fetch_entity_header(entity_kind, entity_id, fallback_name, &language), join_all(requests)).await;
        let rail_failed = rails.iter().any(|(_, failed)| *failed);
        let rails: Vec<TmdbEntityRail> = rails.into_iter().filter_map(|(rail, _)| rail).collect();

        if header.is_none() && rails.is_empty() { return None; }

        let data = TmdbEntityBrowseData {
            header: header.unwrap_or_else(|| TmdbEntityHeader {
                id: entity_id,
                kind: entity_kind,
                name: not_blank(fallback_name).unwrap_or_else(|| "Unknown".into()),
                logo: None,
                origin_country: None,
                secondary_label: None,
                description: None,
            }),
            rails,
        };
        // A page with a failed request is shown but not cached, so it is asked for again.
        let mut caches = self.caches.lock();
        let header_key = format!("{}:{entity_id}:{language}:header", entity_kind.route_value());
        if !rail_failed && caches.entity_header.contains_key(&header_key) {
            caches.entity_browse.insert(cache_key, data.clone());
        }
        Some(data)
    }

    pub async fn fetch_entity_rail_page(&self, entity_kind: TmdbEntityKind, entity_id: i32, media_type: TmdbEntityMediaType, rail_type: TmdbEntityRailType, language: &str, page: i32) -> TmdbEntityRailPageResult {
        if entity_kind == TmdbEntityKind::Network && media_type == TmdbEntityMediaType::Movie {
            return TmdbEntityRailPageResult { items: Vec::new(), has_more: false, failed: false };
        }
        let cache_key = format!(
            "{}:{entity_id}:{}:{}:{language}:page:{page}",
            entity_kind.route_value(), media_type.value(), rail_type.value()
        );
        if let Some(cached) = self.caches.lock().entity_rail.get(&cache_key) {
            return TmdbEntityRailPageResult { items: cached.clone(), has_more: !cached.is_empty(), failed: false };
        }

        let response = self.load_discover(entity_kind, entity_id, media_type, rail_type, language, page).await;
        let failed = response.is_none();
        let total_pages = response.as_ref().and_then(|r| r.total_pages).unwrap_or(page);
        let results = response.map(|r| r.results).unwrap_or_default();

        let need_english = language != "en" && !is_cjk_language(language) && discover_results_contain_cjk_titles(&results);
        let mut english_titles = HashMap::new();
        if need_english {
            let english = self.load_discover(entity_kind, entity_id, media_type, rail_type, "en", page).await;
            english_titles = english_discover_titles_by_id(&english.map(|r| r.results).unwrap_or_default());
        }

        let items: Vec<MetaPreview> = results
            .iter()
            .filter(|r| r.id > 0)
            .filter_map(|r| map_entity_discover_result(r, media_type, language, &english_titles))
            .take(ENTITY_RAIL_MAX_ITEMS)
            .collect();

        if !items.is_empty() { self.caches.lock().entity_rail.insert(cache_key, items.clone()); }
        let has_more = page < total_pages && !items.is_empty();
        TmdbEntityRailPageResult { items, has_more, failed }
    }

    async fn load_discover(&self, entity_kind: TmdbEntityKind, entity_id: i32, media_type: TmdbEntityMediaType, rail_type: TmdbEntityRailType, language: &str, page: i32) -> Option<TmdbDiscoverResponse> {
        let sort_by = match rail_type {
            TmdbEntityRailType::Popular => "popularity.desc",
            TmdbEntityRailType::TopRated => "vote_average.desc",
            TmdbEntityRailType::Recent => match media_type {
                TmdbEntityMediaType::Movie => "primary_release_date.desc",
                TmdbEntityMediaType::Tv => "first_air_date.desc",
            },
        };
        let endpoint = match media_type {
            TmdbEntityMediaType::Movie => "discover/movie",
            TmdbEntityMediaType::Tv => "discover/tv",
        };
        let id = entity_id.to_string();
        let mut params = q(&[("language", language), ("page", &page.to_string()), ("sort_by", sort_by)]);
        match media_type {
            TmdbEntityMediaType::Movie => params.push(("with_companies".into(), id)),
            TmdbEntityMediaType::Tv => {
                let name = if entity_kind == TmdbEntityKind::Company { "with_companies" } else { "with_networks" };
                params.push((name.into(), id));
            }
        }
        if rail_type == TmdbEntityRailType::TopRated {
            params.push(("vote_count.gte".into(), ENTITY_TOP_RATED_VOTE_FLOOR.to_string()));
        }
        self.fetch::<TmdbDiscoverResponse>(endpoint, &params).await
    }

    async fn fetch_entity_header(&self, entity_kind: TmdbEntityKind, entity_id: i32, fallback_name: Option<&str>, language: &str) -> Option<TmdbEntityHeader> {
        let cache_key = format!("{}:{entity_id}:{language}:header", entity_kind.route_value());
        if let Some(found) = self.caches.lock().entity_header.get(&cache_key) { return Some(found.clone()); }

        let endpoint = format!("{}/{entity_id}", entity_kind.route_value());
        let header = self.fetch::<TmdbEntityDetailsResponse>(&endpoint, &[]).await.map(|body| TmdbEntityHeader {
            id: body.id,
            kind: entity_kind,
            name: not_blank(body.name.as_deref()).or_else(|| not_blank(fallback_name)).unwrap_or_else(|| "Unknown".into()),
            logo: build_image_url(body.logo_path.as_deref(), "w500"),
            origin_country: not_blank(body.origin_country.as_deref()),
            secondary_label: not_blank(body.headquarters.as_deref()),
            description: match entity_kind {
                TmdbEntityKind::Company => not_blank(body.description.as_deref()),
                TmdbEntityKind::Network => None,
            },
        });

        if let Some(header) = header {
            self.caches.lock().entity_header.insert(cache_key, header.clone());
            return Some(header);
        }
        not_blank(fallback_name).map(|name| TmdbEntityHeader {
            id: entity_id,
            kind: entity_kind,
            name,
            logo: None,
            origin_country: None,
            secondary_label: None,
            description: None,
        })
    }

    async fn resolve_tmdb_id(&self, meta: &MetaDetails, fallback_item_id: &str, tmdb_type: &str) -> Option<String> {
        let app = self.core.app();
        let service = &app.metadata.tmdb_service;
        match service.ensure_tmdb_id(&meta.id, tmdb_type, meta.imdb_id.as_deref()).await {
            Some(id) => Some(id),
            None => service.ensure_tmdb_id(fallback_item_id, tmdb_type, meta.imdb_id.as_deref()).await,
        }
    }

    pub async fn enrich_meta(&self, meta: MetaDetails, fallback_item_id: &str, settings: &TmdbSettings, include_episodes: bool, on_progress: Option<ProgressCallback>) -> MetaDetails {
        if !settings.enabled { return meta; }

        let tmdb_type = normalize_meta_type(&meta.type_);
        let Some(tmdb_id) = self.resolve_tmdb_id(&meta, fallback_item_id, tmdb_type).await else { return meta };

        let needs_episodes = include_episodes && (settings.use_episodes || settings.use_season_posters) && tmdb_type == "tv";
        let meta_ref = &meta;
        let (enrichment, episode_map) = join(
            async {
                match &on_progress {
                    None => self.fetch_enrichment(&tmdb_id, tmdb_type, &settings.language, settings).await,
                    Some(callback) => self.fetch_progressive_enrichment(&tmdb_id, tmdb_type, settings, meta_ref, callback).await,
                }
            },
            async {
                if needs_episodes {
                    let seasons: Vec<i32> = meta_ref.videos.iter().filter_map(|v| v.season).collect();
                    self.fetch_episode_enrichment(&tmdb_id, &seasons, &settings.language).await
                } else {
                    EpisodeMap::new()
                }
            },
        )
        .await;

        self.apply_enrichment(meta, enrichment.as_ref(), &episode_map, settings)
    }

    pub async fn enrich_episodes(&self, meta: MetaDetails, fallback_item_id: &str, settings: &TmdbSettings) -> MetaDetails {
        if !settings.enabled || !self.core.app().metadata.tmdb_transport.has_access() { return meta; }
        if !settings.use_episodes && !settings.use_season_posters { return meta; }

        let tmdb_type = normalize_meta_type(&meta.type_);
        if tmdb_type != "tv" { return meta; }
        let Some(tmdb_id) = self.resolve_tmdb_id(&meta, fallback_item_id, tmdb_type).await else { return meta };
        let seasons: Vec<i32> = meta.videos.iter().filter_map(|v| v.season).collect();
        let episode_map = self.fetch_episode_enrichment(&tmdb_id, &seasons, &settings.language).await;
        self.apply_enrichment(meta, None, &episode_map, settings)
    }

    pub async fn fetch_standalone_meta(&self, type_: &str, id: &str, settings: &TmdbSettings) -> Option<MetaDetails> {
        let tmdb_id = crate::tracking::parse_tracking_external_ids(Some(id)).tmdb? as i32;
        let tmdb_type = normalize_meta_type(type_);
        let enrichment = self.fetch_enrichment(&tmdb_id.to_string(), tmdb_type, &settings.language, settings).await?;
        Some(self.build_standalone_meta(type_, id, tmdb_id, enrichment))
    }

    pub(crate) fn build_standalone_meta(&self, type_: &str, id: &str, tmdb_id: i32, e: TmdbEnrichment) -> MetaDetails {
        let mut m = new_meta(id, type_, e.localized_title.clone().unwrap_or_else(|| format!("TMDB {tmdb_id}")));
        m.poster = e.poster;
        m.background = e.backdrop;
        m.logo = e.logo;
        m.description = e.description;
        m.release_info = e.release_info;
        m.last_air_date = e.last_air_date;
        m.status = e.status;
        m.tmdb_release_window = e.release_window;
        m.imdb_rating = e.rating.map(format_rating);
        m.age_rating = e.age_rating;
        m.runtime = e.runtime_minutes.map(format_runtime);
        m.genres = e.genres;
        m.director = e.director;
        m.writer = e.writer;
        m.cast = e.people;
        m.production_companies = e.production_companies;
        m.networks = e.networks;
        m.country = (!e.countries.is_empty()).then(|| e.countries.join(", "));
        m.language = e.language;
        m.more_like_this_source = (!e.more_like_this.is_empty()).then_some(MoreLikeThisSource::Tmdb);
        m.more_like_this = e.more_like_this;
        m.collection_name = e.collection_name;
        m.collection_items = e.collection_items;
        m.trailers = e.trailers;
        m
    }

    fn apply_enrichment(&self, meta: MetaDetails, enrichment: Option<&TmdbEnrichment>, episode_map: &EpisodeMap, settings: &TmdbSettings) -> MetaDetails {
        if enrichment.is_none() && episode_map.is_empty() { return meta; }

        let original_videos = meta.videos.clone();
        let mut u = meta;

        if let Some(e) = enrichment {
            if settings.use_artwork {
                u.background = e.backdrop.clone().or(u.background.take());
                u.poster = e.poster.clone().or(u.poster.take());
                u.logo = e.logo.clone().or(u.logo.take());
            }
            if settings.use_basic_info {
                if let Some(title) = &e.localized_title { u.name = title.clone(); }
                u.description = e.description.clone().or(u.description.take());
                u.imdb_rating = not_blank(u.imdb_rating.as_deref()).or_else(|| e.rating.map(format_rating));
                if !e.genres.is_empty() { u.genres = e.genres.clone(); }
            }
            if settings.use_details {
                u.status = e.status.clone().or(u.status.take());
                u.tmdb_release_window = e.release_window.clone().or(u.tmdb_release_window.take());
                u.age_rating = e.age_rating.clone().or(u.age_rating.take());
                u.runtime = e.runtime_minutes.map(format_runtime).or(u.runtime.take());
                if !e.countries.is_empty() { u.country = Some(e.countries.join(", ")); }
                u.language = e.language.clone().or(u.language.take());
            }
            if settings.use_credits {
                if !e.director.is_empty() { u.director = e.director.clone(); }
                if !e.writer.is_empty() { u.writer = e.writer.clone(); }
                if !e.people.is_empty() { u.cast = e.people.clone(); }
            }
            if settings.use_productions && !e.production_companies.is_empty() {
                u.production_companies = e.production_companies.clone();
            }
            if settings.use_networks && !e.networks.is_empty() {
                u.networks = e.networks.clone();
            }
        }

        if !episode_map.is_empty() {
            u.videos = original_videos
                .into_iter()
                .map(|mut video: MetaVideo| {
                    let found = video.season.zip(video.episode).and_then(|key| episode_map.get(&key));
                    if let Some(found) = found {
                        if settings.use_episodes {
                            if let Some(title) = &found.title { video.title = title.clone(); }
                            video.overview = found.overview.clone().or(video.overview.take());
                            video.thumbnail = found.thumbnail.clone().or(video.thumbnail.take());
                            video.runtime = found.runtime_minutes.or(video.runtime);
                        }
                        if settings.use_season_posters {
                            video.season_poster = found.season_poster.clone().or(video.season_poster.take());
                        }
                    }
                    video
                })
                .collect();
        }

        if let Some(e) = enrichment {
            if settings.use_more_like_this {
                let app = self.core.app();
                app.tracking.tracking_settings_repository.ensure_loaded();
                let tmdb_preferred = app
                    .tracking
                    .tracking_settings_repository
                    .ui_state
                    .with(|s| s.more_like_this_source == MoreLikeThisSourcePreference::Tmdb);
                if tmdb_preferred || u.more_like_this.is_empty() {
                    u.more_like_this = e.more_like_this.clone();
                    u.more_like_this_source = (!e.more_like_this.is_empty()).then_some(MoreLikeThisSource::Tmdb);
                }
            }
            if settings.use_collections {
                u.collection_name = e.collection_name.clone();
                u.collection_items = e.collection_items.clone();
            }
            if settings.use_trailers && !e.trailers.is_empty() {
                u.trailers = e.trailers.clone();
            }
        }

        u
    }

    async fn fetch_progressive_enrichment(&self, tmdb_id: &str, media_type: &str, settings: &TmdbSettings, meta: &MetaDetails, on_progress: &ProgressCallback) -> Option<TmdbEnrichment> {
        let numeric_id: i32 = tmdb_id.parse().ok()?;
        let language = normalize_tmdb_language(Some(&settings.language));
        let (sender, receiver) = tokio::sync::oneshot::channel::<Option<i32>>();
        let collection_id: Shared<tokio::sync::oneshot::Receiver<Option<i32>>> = receiver.shared();

        let mut extras: Vec<(TmdbEnrichmentStage, BoxFuture<'_, TmdbMerge>)> = Vec::new();
        if settings.use_trailers {
            let language = language.clone();
            extras.push((TmdbEnrichmentStage::Trailers, async move {
                let trailers = self.fetch_trailers(numeric_id, media_type, &language).await;
                Box::new(move |e: &mut TmdbEnrichment| e.trailers = trailers) as TmdbMerge
            }.boxed()));
        }
        if settings.use_more_like_this {
            let language = language.clone();
            extras.push((TmdbEnrichmentStage::MoreLikeThis, async move {
                let related = self.fetch_more_like_this(numeric_id, media_type, &language).await;
                Box::new(move |e: &mut TmdbEnrichment| e.more_like_this = related) as TmdbMerge
            }.boxed()));
        }
        if settings.use_collections {
            let language = language.clone();
            extras.push((TmdbEnrichmentStage::Collection, async move {
                let items = match collection_id.await.ok().flatten() {
                    Some(id) => self.fetch_collection(id, &language).await.1,
                    None => Vec::new(),
                };
                Box::new(move |e: &mut TmdbEnrichment| e.collection_items = items) as TmdbMerge
            }.boxed()));
        }

        let core_settings = TmdbSettings { use_trailers: false, use_more_like_this: false, use_collections: false, ..settings.clone() };
        let core_language = language.clone();
        let core = async move {
            let result = self.fetch_enrichment(tmdb_id, media_type, &core_language, &core_settings).await;
            let _ = sender.send(result.as_ref().and_then(|r| r.collection_id));
            result
        }
        .boxed();

        progressive_tmdb_enrichment(core, extras, |partial, pending| {
            let shown = TmdbSettings {
                use_trailers: settings.use_trailers && !pending.contains(&TmdbEnrichmentStage::Trailers),
                use_more_like_this: settings.use_more_like_this && !pending.contains(&TmdbEnrichmentStage::MoreLikeThis),
                use_collections: settings.use_collections && !pending.contains(&TmdbEnrichmentStage::Collection),
                ..settings.clone()
            };
            let updated = self.apply_enrichment(meta.clone(), Some(&partial), &EpisodeMap::new(), &shown);
            on_progress(updated, pending)
        })
        .await
    }

    async fn fetch_enrichment(&self, tmdb_id: &str, media_type: &str, language: &str, settings: &TmdbSettings) -> Option<TmdbEnrichment> {
        let language = normalize_tmdb_language(Some(language));
        let cache_key = format!(
            "{tmdb_id}:{media_type}:{language}:related={}:trailers={}:collections={}:credits={}:artwork={}:details={}",
            settings.use_more_like_this, settings.use_trailers, settings.use_collections,
            settings.use_credits, settings.use_artwork, settings.use_details
        );
        if let Some(found) = self.cached_enrichment(&cache_key) { return Some(found); }

        let numeric_id: i32 = tmdb_id.parse().ok()?;
        let image_languages = tmdb_image_languages(&language);
        let lang_query = q(&[("language", &language)]);
        let is_tv = media_type == "tv";

        // A result with a failed part is shown but not cached, so it is asked for again.
        let part_failed = AtomicBool::new(false);
        let details = async { self.fetch::<TmdbDetailsResponse>(&format!("{media_type}/{numeric_id}"), &lang_query).await };
        let credits = async {
            if !settings.use_credits {
                None
            } else if is_tv {
                self.fetch::<TmdbAggregateCreditsResponse>(&format!("tv/{numeric_id}/aggregate_credits"), &lang_query)
                    .await
                    .map(TmdbAggregateCreditsResponse::into_standard)
            } else {
                self.fetch::<TmdbCreditsResponse>(&format!("movie/{numeric_id}/credits"), &lang_query).await
            }
        };
        let images = async {
            if !settings.use_artwork {
                None
            } else {
                let query = q(&[("include_image_language", &image_languages)]);
                self.fetch::<TmdbImagesResponse>(&format!("{media_type}/{numeric_id}/images"), &query).await
            }
        };
        // Age rating and release window come from the same film release dates.
        let dates = async {
            if !settings.use_details {
                return (None, None);
            }
            if is_tv {
                let ratings = self.fetch::<TmdbTvContentRatingsResponse>(&format!("tv/{numeric_id}/content_ratings"), &[]).await;
                if ratings.is_none() { part_failed.store(true, Ordering::SeqCst); }
                let results = ratings.map(|r| r.results).unwrap_or_default();
                (select_tv_age_rating(&results, &language), Some(MetaReleaseWindow::default()))
            } else {
                let results = self
                    .fetch::<TmdbMovieReleaseDatesResponse>(&format!("movie/{numeric_id}/release_dates"), &[])
                    .await
                    .map(|r| r.results);
                let age = select_movie_age_rating(results.as_deref().unwrap_or(&[]), &language);
                let window = results.map(|r| select_release_window(&r, &language));
                (age, window)
            }
        };
        let related = async {
            if settings.use_more_like_this && (media_type == "movie" || is_tv) {
                self.fetch_more_like_this(numeric_id, media_type, &language).await
            } else {
                Vec::new()
            }
        };
        let trailers = async {
            if settings.use_trailers && (media_type == "movie" || is_tv) {
                self.fetch_trailers(numeric_id, media_type, &language).await
            } else {
                Vec::new()
            }
        };
        let (details, credits, images, (age_rating, release_window), related, trailers) =
            futures::join!(details, credits, images, dates, related, trailers);

        let details = details?;
        if (settings.use_credits && credits.is_none())
            || (settings.use_artwork && images.is_none())
            || (settings.use_details && !is_tv && release_window.is_none())
        {
            part_failed.store(true, Ordering::SeqCst);
        }
        let english_names = if !settings.use_credits {
            HashMap::new()
        } else {
            self.fetch_english_fallback_names(numeric_id, media_type, &language, &details, credits.as_ref()).await
        };

        let (people, director, writer) = build_people(&details, credits.as_ref(), media_type, &language, &english_names);
        let collection_id = details.belongs_to_collection.as_ref().and_then(|c| c.id);
        let collection_items = match collection_id {
            Some(id) if settings.use_collections => self.fetch_collection(id, &language).await.1,
            _ => Vec::new(),
        };
        let mut countries: Vec<String> =
            details.production_countries.iter().filter_map(|c| trimmed(c.iso_3166_1.as_deref())).collect();
        if countries.is_empty() {
            countries = details.origin_country.iter().filter(|c| !c.trim().is_empty()).cloned().collect();
        }
        let logos = images.as_ref().map(|i| i.logos.as_slice()).unwrap_or(&[]);
        let enrichment = TmdbEnrichment {
            localized_title: trimmed(details.title.as_deref()).or_else(|| trimmed(details.name.as_deref())),
            original_title: details.original_title.clone().or_else(|| details.original_name.clone()),
            description: trimmed(details.overview.as_deref()),
            genres: details.genres.iter().filter_map(|g| trimmed(g.name.as_deref())).collect(),
            backdrop: build_image_url(details.backdrop_path.as_deref(), "w1280"),
            logo: build_image_url(select_best_localized_image_path(logos, &language).as_deref(), "w500"),
            poster: build_image_url(details.poster_path.as_deref(), "w500"),
            people,
            director,
            writer,
            release_info: details.release_date.clone().or_else(|| details.first_air_date.clone()),
            last_air_date: trimmed(details.last_air_date.as_deref()).filter(|_| is_tv),
            rating: details.vote_average,
            runtime_minutes: details.runtime.or_else(|| details.episode_run_time.first().copied()),
            age_rating,
            release_window,
            status: trimmed(details.status.as_deref()),
            countries,
            language: trimmed(details.original_language.as_deref()),
            production_companies: details.production_companies.iter().filter_map(to_meta_company).collect(),
            networks: details.networks.iter().filter_map(to_meta_company).collect(),
            collection_id,
            collection_name: details.belongs_to_collection.as_ref().and_then(|c| trimmed(c.name.as_deref())),
            collection_items,
            more_like_this: related,
            trailers,
        };

        if !enrichment.has_content() { return None; }
        if !part_failed.load(Ordering::SeqCst) {
            let mut caches = self.caches.lock();
            match caches.enrichment.iter_mut().find(|(k, _)| *k == cache_key) {
                Some(slot) => slot.1 = enrichment.clone(),
                None => caches.enrichment.push((cache_key, enrichment.clone())),
            }
        }
        Some(enrichment)
    }

    async fn fetch_english_fallback_names(&self, numeric_id: i32, media_type: &str, language: &str, details: &TmdbDetailsResponse, credits: Option<&TmdbCreditsResponse>) -> HashMap<i32, String> {
        let mut names = HashMap::new();
        if language.starts_with("en") || is_cjk_language(language) { return names; }
        let needs = credits.is_some_and(|c| {
            c.cast.iter().any(|m| person_name_needs_english_fallback(m.name.as_deref(), m.original_name.as_deref()))
                || c.crew.iter().any(|m| person_name_needs_english_fallback(m.name.as_deref(), m.original_name.as_deref()))
        }) || details.created_by.iter().any(|m| person_name_needs_english_fallback(m.name.as_deref(), m.original_name.as_deref()));
        if !needs { return names; }

        let query = q(&[("language", "en-US")]);
        let english_credits = self.fetch::<TmdbCreditsResponse>(&format!("{media_type}/{numeric_id}/credits"), &query).await;
        let english_details = if media_type == "tv" && !details.created_by.is_empty() {
            self.fetch::<TmdbDetailsResponse>(&format!("tv/{numeric_id}"), &query).await
        } else {
            None
        };
        let mut put = |id: Option<i32>, name: Option<&str>| {
            if let (Some(id), Some(name)) = (id, trimmed(name)) { names.insert(id, name); }
        };
        if let Some(c) = &english_credits {
            c.cast.iter().for_each(|m| put(m.id, m.name.as_deref()));
            c.crew.iter().for_each(|m| put(m.id, m.name.as_deref()));
        }
        if let Some(d) = &english_details {
            d.created_by.iter().for_each(|m| put(m.id, m.name.as_deref()));
        }
        names
    }

    async fn fetch_episode_enrichment(&self, tmdb_id: &str, season_numbers: &[i32], language: &str) -> EpisodeMap {
        let language = normalize_tmdb_language(Some(language));
        let Ok(numeric_id) = tmdb_id.parse::<i32>() else { return EpisodeMap::new() };
        let mut seasons = season_numbers.to_vec();
        seasons.sort_unstable();
        seasons.dedup();
        if seasons.is_empty() { return EpisodeMap::new(); }

        let joined: Vec<String> = seasons.iter().map(i32::to_string).collect();
        let cache_key = format!("{numeric_id}:{}:{language}", joined.join(","));
        if let Some(found) = self.caches.lock().episodes.get(&cache_key) { return found.clone(); }

        let requests: Vec<BoxFuture<'_, Option<EpisodeMap>>> =
            seasons.iter().map(|&season| self.fetch_season(numeric_id, season, language.clone()).boxed()).collect();
        let parts = join_all(requests).await;

        let complete = parts.iter().all(Option::is_some);
        let mut merged = EpisodeMap::new();
        for part in parts.into_iter().flatten() {
            merged.extend(part);
        }
        if !merged.is_empty() && complete {
            self.caches.lock().episodes.insert(cache_key, merged.clone());
        }
        merged
    }

    async fn fetch_season(&self, numeric_id: i32, season: i32, language: String) -> Option<EpisodeMap> {
        // A season the add-on numbers and TMDB does not is an empty answer.
        let details = self
            .fetch_or::<TmdbSeasonDetailsResponse>(
                &format!("tv/{numeric_id}/season/{season}"),
                &q(&[("language", &language)]),
                Some(TmdbSeasonDetailsResponse::default()),
            )
            .await?;
        let poster = build_image_url(details.poster_path.as_deref(), "w500");
        let mut map = EpisodeMap::new();
        for e in &details.episodes {
            let Some(number) = e.episode_number else { continue };
            map.insert(
                (season, number),
                TmdbEpisodeEnrichment {
                    title: trimmed(e.name.as_deref()),
                    overview: trimmed(e.overview.as_deref()),
                    thumbnail: build_image_url(e.still_path.as_deref(), "w500"),
                    season_poster: poster.clone(),
                    runtime_minutes: e.runtime,
                },
            );
        }
        Some(map)
    }

    async fn fetch_more_like_this(&self, tmdb_id: i32, media_type: &str, language: &str) -> Vec<MetaPreview> {
        let cache_key = format!("{tmdb_id}:{media_type}:{language}:recommendations");
        if let Some(found) = self.caches.lock().more_like_this.get(&cache_key) { return found.clone(); }

        let query = q(&[("language", language)]);
        let first = self
            .fetch::<TmdbRecommendationResponse>(&format!("{media_type}/{tmdb_id}/recommendations"), &query)
            .await;
        let got_first = first.is_some();
        let recommendations = first.map(|r| r.results).unwrap_or_default();
        let count = recommendations.len();
        let similar = if count < MORE_LIKE_THIS_LIMIT {
            self.fetch::<TmdbRecommendationResponse>(&format!("{media_type}/{tmdb_id}/similar"), &query).await
        } else {
            None
        };
        let got_similar = similar.is_some();
        let mut seen = HashSet::new();
        let items: Vec<MetaPreview> = recommendations
            .into_iter()
            .chain(similar.map(|r| r.results).unwrap_or_default())
            .filter(|r| r.id > 0)
            .filter(|r| seen.insert(r.id))
            .filter_map(|r| {
                let inferred = match r.media_type.as_deref().map(str::to_lowercase).as_deref() {
                    Some("tv") => "series",
                    Some("movie") => "movie",
                    _ => if media_type == "tv" { "series" } else { "movie" },
                };
                let title = trimmed(r.title.as_deref())
                    .or_else(|| trimmed(r.name.as_deref()))
                    .or_else(|| trimmed(r.original_title.as_deref()))
                    .or_else(|| trimmed(r.original_name.as_deref()))?;
                let date = r.release_date.as_deref().or(r.first_air_date.as_deref());
                let mut item = preview(format!("tmdb:{}", r.id), inferred, title);
                item.poster = build_image_url(r.poster_path.as_deref(), "w500")
                    .or_else(|| build_image_url(r.backdrop_path.as_deref(), "w780"));
                item.banner = build_image_url(r.backdrop_path.as_deref(), "w1280");
                item.poster_shape = PosterShape::Poster;
                item.description = trimmed(r.overview.as_deref());
                item.release_info = take4(date);
                item.raw_release_date = date.map(str::to_string);
                item.imdb_rating = r.vote_average.map(format_rating);
                Some(item)
            })
            .take(MORE_LIKE_THIS_LIMIT)
            .collect();

        // A failed or cancelled request must be asked again next time.
        if got_first && (count >= MORE_LIKE_THIS_LIMIT || got_similar) {
            self.caches.lock().more_like_this.insert(cache_key, items.clone());
        }
        items
    }

    async fn fetch_collection(&self, collection_id: i32, language: &str) -> (Option<String>, Vec<MetaPreview>) {
        let cache_key = format!("{collection_id}:{language}:collection");
        if let Some(found) = self.caches.lock().collection.get(&cache_key) { return found.clone(); }

        let Some(mut response) = self
            .fetch::<TmdbCollectionResponse>(&format!("collection/{collection_id}"), &q(&[("language", language)]))
            .await
        else {
            return (None, Vec::new());
        };
        response.parts.sort_by_key(|p| not_blank(p.release_date.as_deref()).unwrap_or_else(|| "9999".into()));
        let items: Vec<MetaPreview> = response
            .parts
            .iter()
            .filter_map(|part| {
                let title = trimmed(part.title.as_deref())?;
                let mut item = preview(format!("tmdb:{}", part.id), "movie", title);
                item.poster = build_image_url(part.backdrop_path.as_deref(), "w780")
                    .or_else(|| build_image_url(part.poster_path.as_deref(), "w500"));
                item.banner = build_image_url(part.backdrop_path.as_deref(), "w1280");
                item.poster_shape = PosterShape::Landscape;
                item.description = trimmed(part.overview.as_deref());
                item.release_info = take4(part.release_date.as_deref());
                item.raw_release_date = part.release_date.clone();
                item.imdb_rating = part.vote_average.map(format_rating);
                Some(item)
            })
            .collect();
        let result = (trimmed(response.name.as_deref()), items);
        self.caches.lock().collection.insert(cache_key, result.clone());
        result
    }

    async fn fetch_trailers(&self, tmdb_id: i32, media_type: &str, language: &str) -> Vec<MetaTrailer> {
        let cache_key = format!("{tmdb_id}:{media_type}:{language}:trailers");
        if let Some(found) = self.caches.lock().trailers.get(&cache_key) { return found.clone(); }

        let mut all: Vec<MetaTrailer> = Vec::new();
        for video in self.fetch_tmdb_videos(format!("{media_type}/{tmdb_id}/videos"), language.to_string()).await {
            let display = video.name.clone();
            all.push(to_meta_trailer(video, None, display));
        }

        if media_type == "tv" {
            let details = self
                .fetch::<TmdbDetailsResponse>(&format!("tv/{tmdb_id}"), &q(&[("language", language)]))
                .await;
            let seasons = details.and_then(|d| d.number_of_seasons).unwrap_or(0).max(0);
            let requests: Vec<BoxFuture<'_, Vec<TmdbVideoResult>>> = (1..=seasons)
                .map(|season| {
                    self.fetch_tmdb_videos(format!("tv/{tmdb_id}/season/{season}/videos"), language.to_string()).boxed()
                })
                .collect();
            for (index, list) in join_all(requests).await.into_iter().enumerate() {
                let season = index as i32 + 1;
                for video in list {
                    let display = format!("Season {season} - {}", video.name.as_deref().unwrap_or(""));
                    all.push(to_meta_trailer(video, Some(season), Some(display)));
                }
            }
        }

        let preferred = language.split('-').next().unwrap_or("").to_lowercase();
        let mut seen = HashSet::new();
        let mut categories: Vec<(String, Vec<MetaTrailer>)> = Vec::new();
        for trailer in all {
            if !trailer.site.eq_ignore_ascii_case("YouTube") || trailer.key.trim().is_empty() { continue; }
            if !seen.insert(trailer.key.clone()) { continue; }
            match categories.iter_mut().find(|(k, _)| *k == trailer.type_) {
                Some((_, list)) => list.push(trailer),
                None => categories.push((trailer.type_.clone(), vec![trailer])),
            }
        }

        let language_rank = |t: &MetaTrailer| match t.iso6391.as_deref().map(|l| l.trim().to_lowercase()) {
            Some(l) if l == preferred => 0,
            Some(l) if l == "en" => 1,
            _ => 2,
        };
        for (_, list) in categories.iter_mut() {
            list.sort_by(|a, b| {
                b.season_number.unwrap_or(i32::MIN).cmp(&a.season_number.unwrap_or(i32::MIN))
                    .then_with(|| language_rank(a).cmp(&language_rank(b)))
                    .then_with(|| b.official.cmp(&a.official))
                    .then_with(|| b.published_at.as_deref().unwrap_or("").cmp(a.published_at.as_deref().unwrap_or("")))
            });
        }
        categories.sort_by_key(|(category, list)| {
            let rank = if category.eq_ignore_ascii_case("Trailer") {
                0
            } else if list.iter().any(|t| t.official) {
                1
            } else {
                2
            };
            (rank, category.to_lowercase())
        });

        let result: Vec<MetaTrailer> = categories.into_iter().flat_map(|(_, list)| list).collect();
        if !result.is_empty() { self.caches.lock().trailers.insert(cache_key, result.clone()); }
        result
    }

    async fn fetch_tmdb_videos(&self, endpoint: String, language: String) -> Vec<TmdbVideoResult> {
        let mut localized = self
            .fetch::<TmdbVideosResponse>(&endpoint, &q(&[("language", &language)]))
            .await
            .map(|r| r.results)
            .unwrap_or_default();
        if language.split('-').next().unwrap_or("").eq_ignore_ascii_case("en")
            || localized.iter().any(|v| {
                v.site.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("YouTube"))
                    && v.type_.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("Trailer") || t.eq_ignore_ascii_case("Teaser"))
            })
        {
            return localized;
        }
        if let Some(english) = self.fetch::<TmdbVideosResponse>(&endpoint, &q(&[("language", "en-US")])).await {
            localized.extend(english.results);
        }
        localized
    }
}

fn select_preferred_credits(prefer_crew: bool, cast: Vec<MetaPreview>, crew: Vec<MetaPreview>) -> Vec<MetaPreview> {
    if prefer_crew && !crew.is_empty() { crew } else if !cast.is_empty() { cast } else { crew }
}

fn map_person_credits(credits: &[TmdbPersonCredit], media_type: &str, language: &str, english: &HashMap<i32, String>) -> Vec<MetaPreview> {
    let is_movie = media_type == "movie";
    let mut seen = HashSet::new();
    let mut usable: Vec<&TmdbPersonCredit> = credits
        .iter()
        .filter(|c| c.media_type.as_deref() == Some(media_type) && (c.poster_path.is_some() || c.backdrop_path.is_some()))
        .collect();
    usable.sort_by(|a, b| b.vote_average.unwrap_or(0.0).total_cmp(&a.vote_average.unwrap_or(0.0)));
    usable
        .into_iter()
        .filter_map(|c| {
            if !seen.insert(c.id) { return None; }
            let localized = if is_movie { c.title.as_deref().or(c.name.as_deref()) } else { c.name.as_deref().or(c.title.as_deref()) };
            let original = if is_movie {
                c.original_title.as_deref().or(c.original_name.as_deref())
            } else {
                c.original_name.as_deref().or(c.original_title.as_deref())
            };
            let title = resolve_person_name(localized, original, english.get(&c.id).map(String::as_str), language)?;
            let poster = build_image_url(c.poster_path.as_deref(), "w500")
                .or_else(|| build_image_url(c.backdrop_path.as_deref(), "w780"))?;
            let date = if is_movie { c.release_date.as_deref() } else { c.first_air_date.as_deref() };
            let mut item = preview(format!("tmdb:{}", c.id), if is_movie { "movie" } else { "series" }, title);
            item.poster = Some(poster);
            item.banner = build_image_url(c.backdrop_path.as_deref(), "w780");
            item.description = not_blank(c.overview.as_deref());
            item.release_info = take4(date);
            item.raw_release_date = date.map(str::to_string);
            item.popularity = c.popularity;
            Some(item)
        })
        .collect()
}

fn map_entity_discover_result(r: &TmdbDiscoverResult, media_type: TmdbEntityMediaType, language: &str, english: &HashMap<i32, String>) -> Option<MetaPreview> {
    let title = resolve_person_name(
        r.title.as_deref().or(r.name.as_deref()),
        r.original_title.as_deref().or(r.original_name.as_deref()),
        english.get(&r.id).map(String::as_str),
        language,
    )?;
    let poster = build_image_url(r.poster_path.as_deref(), "w500")
        .or_else(|| build_image_url(r.backdrop_path.as_deref(), "w780"))?;
    let release = match media_type {
        TmdbEntityMediaType::Movie => take4(r.release_date.as_deref()),
        TmdbEntityMediaType::Tv => take4(r.first_air_date.as_deref()),
    };
    let type_ = if media_type == TmdbEntityMediaType::Tv { "series" } else { "movie" };
    let mut item = preview(format!("tmdb:{}", r.id), type_, title);
    item.poster = Some(poster);
    // The engine is desktop only.
    item.banner = build_image_url(r.backdrop_path.as_deref(), "w1280");
    item.description = not_blank(r.overview.as_deref());
    item.release_info = release;
    Some(item)
}

fn discover_results_contain_cjk_titles(results: &[TmdbDiscoverResult]) -> bool {
    results.iter().any(|r| r.title.as_deref().or(r.name.as_deref()).is_some_and(contains_cjk_or_hangul))
}

fn english_discover_titles_by_id(results: &[TmdbDiscoverResult]) -> HashMap<i32, String> {
    let mut titles = HashMap::new();
    for r in results {
        let Some(text) = trimmed(r.title.as_deref()).or_else(|| trimmed(r.name.as_deref())) else { continue };
        if !contains_cjk_or_hangul(&text) { titles.entry(r.id).or_insert(text); }
    }
    titles
}

fn person_credits_contain_cjk_titles(credits: Option<&TmdbPersonCombinedCreditsResponse>) -> bool {
    credits.is_some_and(|c| {
        c.cast.iter().chain(&c.crew).any(|x| x.title.as_deref().or(x.name.as_deref()).is_some_and(contains_cjk_or_hangul))
    })
}

fn english_credit_titles_by_id(credits: Option<&TmdbPersonCombinedCreditsResponse>) -> HashMap<i32, String> {
    let mut titles = HashMap::new();
    if let Some(c) = credits {
        for x in c.cast.iter().chain(&c.crew) {
            let Some(text) = trimmed(x.title.as_deref()).or_else(|| trimmed(x.name.as_deref())) else { continue };
            if !contains_cjk_or_hangul(&text) { titles.entry(x.id).or_insert(text); }
        }
    }
    titles
}

/// (people, director names, writer names)
fn build_people(
    details: &TmdbDetailsResponse,
    credits: Option<&TmdbCreditsResponse>,
    media_type: &str,
    language: &str,
    english: &HashMap<i32, String>,
) -> (Vec<MetaPerson>, Vec<String>, Vec<String>) {
    let display = |localized: Option<&str>, original: Option<&str>, id: Option<i32>| -> Option<String> {
        resolve_person_name(localized, original, id.and_then(|i| english.get(&i)).map(String::as_str), language)
            .filter(|n| !n.trim().is_empty())
    };
    let person = |name: String, role: Option<String>, profile: Option<&str>, id: Option<i32>| -> MetaPerson {
        MetaPerson { name, role, photo: build_image_url(profile, "w500"), tmdb_id: id }
    };
    let creators: Vec<MetaPerson> = if media_type == "tv" {
        details
            .created_by
            .iter()
            .filter_map(|c| {
                let name = display(c.name.as_deref(), c.original_name.as_deref(), c.id)?;
                Some(person(name, Some("Creator".into()), c.profile_path.as_deref(), c.id))
            })
            .collect()
    } else {
        Vec::new()
    };
    let crew: &[TmdbCrewMember] = credits.map(|c| c.crew.as_slice()).unwrap_or(&[]);
    let crew_person = |c: &TmdbCrewMember, role: &str| -> Option<MetaPerson> {
        let name = display(c.name.as_deref(), c.original_name.as_deref(), c.id)?;
        Some(person(name, Some(role.into()), c.profile_path.as_deref(), c.id))
    };
    let directors: Vec<MetaPerson> = crew
        .iter()
        .filter(|c| c.job.as_deref().is_some_and(|j| j.eq_ignore_ascii_case("Director")))
        .filter_map(|c| crew_person(c, "Director"))
        .collect();
    let writers: Vec<MetaPerson> = crew
        .iter()
        .filter(|c| {
            let job = c.job.as_deref().unwrap_or("").to_lowercase();
            job.contains("writer") || job.contains("screenplay")
        })
        .filter_map(|c| crew_person(c, "Writer"))
        .collect();
    let cast: Vec<MetaPerson> = credits
        .map(|c| c.cast.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter_map(|m| {
            let name = display(m.name.as_deref(), m.original_name.as_deref(), m.id)?;
            Some(person(name, trimmed(m.character.as_deref()), m.profile_path.as_deref(), m.id))
        })
        .collect();

    let primary = if media_type == "tv" && !creators.is_empty() {
        &creators
    } else if media_type != "tv" && !directors.is_empty() {
        &directors
    } else {
        &writers
    };
    let director_names = distinct((if media_type == "tv" { &creators } else { &directors }).iter().map(|p| p.name.clone()));
    let writer_names = if !director_names.is_empty() { Vec::new() } else { distinct(writers.iter().map(|p| p.name.clone())) };

    let mut merged: Vec<(String, MetaPerson)> = Vec::new();
    for p in primary.iter().chain(&cast) {
        let key = format!("{}|{}", p.name.to_lowercase(), p.role.as_deref().unwrap_or("").to_lowercase());
        match merged.iter_mut().find(|(k, _)| *k == key) {
            Some((_, existing)) => {
                if existing.photo.is_none() { existing.photo = p.photo.clone(); }
            }
            None => merged.push((key, p.clone())),
        }
    }
    (merged.into_iter().map(|(_, p)| p).collect(), director_names, writer_names)
}

fn region_is(code: &Option<String>, region: &str) -> bool {
    code.as_deref().is_some_and(|c| c.to_uppercase() == region)
}

fn select_movie_age_rating(countries: &[TmdbMovieReleaseDateCountry], language: &str) -> Option<String> {
    fn first_certification(dates: &[TmdbReleaseDate]) -> Option<String> {
        dates.iter().find_map(|d| trimmed(d.certification.as_deref()))
    }
    for region in preferred_age_rating_regions(language) {
        // associateBy: the last entry of a region wins.
        let found = countries
            .iter()
            .rev()
            .find(|c| region_is(&c.iso_3166_1, &region))
            .and_then(|c| first_certification(&c.release_dates));
        if found.is_some() { return found; }
    }
    countries.iter().find_map(|c| first_certification(&c.release_dates))
}

fn release_epoch_ms(value: &str) -> i64 {
    crate::core::time::iso_to_millis(value)
        .or_else(|| {
            let day = value.get(..10)?;
            crate::core::time::iso_to_millis(&format!("{day}T00:00:00Z"))
        })
        .unwrap_or(i64::MAX)
}

/// Cinema date from the first preferred region that has one (else the earliest anywhere), and the
/// earliest at-home date from any region.
pub(crate) fn select_release_window(countries: &[TmdbMovieReleaseDateCountry], language: &str) -> MetaReleaseWindow {
    fn earliest<'a>(dates: impl Iterator<Item = &'a TmdbReleaseDate>, types: &[i32]) -> Option<String> {
        dates
            .filter(|d| d.type_.is_some_and(|t| types.contains(&t)))
            .filter_map(|d| trimmed(d.release_date.as_deref()))
            .min_by_key(|d| release_epoch_ms(d))
    }
    let cinema = [2, 3];
    let all = || countries.iter().flat_map(|c| c.release_dates.iter());
    let theatrical = preferred_age_rating_regions(language)
        .iter()
        .find_map(|region| {
            countries
                .iter()
                .rev()
                .find(|c| region_is(&c.iso_3166_1, region))
                .and_then(|c| earliest(c.release_dates.iter(), &cinema))
        })
        .or_else(|| earliest(all(), &cinema));
    MetaReleaseWindow { theatrical, digital: earliest(all(), &[4, 5, 6]) }
}

fn select_tv_age_rating(ratings: &[TmdbTvContentRating], language: &str) -> Option<String> {
    for region in preferred_age_rating_regions(language) {
        let found = ratings
            .iter()
            .rev()
            .find(|r| region_is(&r.iso_3166_1, &region))
            .and_then(|r| trimmed(r.rating.as_deref()));
        if found.is_some() { return found; }
    }
    ratings.iter().find_map(|r| trimmed(r.rating.as_deref()))
}

fn to_meta_company(company: &TmdbCompany) -> Option<MetaCompany> {
    let name = trimmed(company.name.as_deref())?;
    Some(MetaCompany { name, logo: build_image_url(company.logo_path.as_deref(), "w300"), tmdb_id: company.id })
}

fn to_meta_trailer(video: TmdbVideoResult, season_number: Option<i32>, display_name: Option<String>) -> MetaTrailer {
    let key = video.key.as_deref().map(str::trim).unwrap_or("").to_string();
    MetaTrailer {
        id: trimmed(video.id.as_deref()).unwrap_or_else(|| key.clone()),
        name: trimmed(video.name.as_deref()).unwrap_or_else(|| "Trailer".into()),
        site: trimmed(video.site.as_deref()).unwrap_or_else(|| "YouTube".into()),
        size: video.size,
        type_: trimmed(video.type_.as_deref()).unwrap_or_else(|| "Trailer".into()),
        official: video.official == Some(true),
        published_at: video.published_at,
        season_number,
        display_name,
        iso6391: trimmed(video.iso_639_1.as_deref()),
        key,
    }
}

// ---- TMDB answers. Field names are TMDB's own. ----

macro_rules! answers {
    ($($item:item)*) => { $( #[derive(Clone, Debug, Default, Deserialize)] #[serde(default)] $item )* };
}

answers! {
    struct TmdbDetailsResponse {
        original_title: Option<String>, original_name: Option<String>, title: Option<String>, name: Option<String>,
        overview: Option<String>, release_date: Option<String>, first_air_date: Option<String>,
        last_air_date: Option<String>, status: Option<String>, vote_average: Option<f64>, runtime: Option<i32>,
        episode_run_time: Vec<i32>, production_countries: Vec<TmdbProductionCountry>, origin_country: Vec<String>,
        original_language: Option<String>, poster_path: Option<String>, backdrop_path: Option<String>,
        created_by: Vec<TmdbCreator>, genres: Vec<TmdbNamedItem>, production_companies: Vec<TmdbCompany>,
        networks: Vec<TmdbCompany>, belongs_to_collection: Option<TmdbCollectionRef>, number_of_seasons: Option<i32>,
    }
    struct TmdbVideosResponse { results: Vec<TmdbVideoResult>, }
    struct TmdbVideoResult {
        id: Option<String>, key: Option<String>, name: Option<String>, site: Option<String>, size: Option<i32>,
        #[serde(rename = "type")] type_: Option<String>, official: Option<bool>, published_at: Option<String>,
        iso_639_1: Option<String>,
    }
    struct TmdbNamedItem { name: Option<String>, }
    struct TmdbProductionCountry { iso_3166_1: Option<String>, }
    struct TmdbCreator { name: Option<String>, original_name: Option<String>, id: Option<i32>, profile_path: Option<String>, }
    struct TmdbCreditsResponse { cast: Vec<TmdbCastMember>, crew: Vec<TmdbCrewMember>, }
    struct TmdbAggregateCreditsResponse { cast: Vec<TmdbAggregateCastMember>, crew: Vec<TmdbAggregateCrewMember>, }
    struct TmdbAggregateCastMember { id: Option<i32>, name: Option<String>, roles: Vec<TmdbAggregateRole>, profile_path: Option<String>, }
    struct TmdbAggregateRole { character: Option<String>, }
    struct TmdbAggregateCrewMember { id: Option<i32>, name: Option<String>, jobs: Vec<TmdbAggregateJob>, profile_path: Option<String>, }
    struct TmdbAggregateJob { job: Option<String>, }
    struct TmdbCastMember { id: Option<i32>, name: Option<String>, original_name: Option<String>, character: Option<String>, profile_path: Option<String>, }
    struct TmdbCrewMember { id: Option<i32>, name: Option<String>, original_name: Option<String>, job: Option<String>, profile_path: Option<String>, }
    struct TmdbMovieReleaseDatesResponse { results: Vec<TmdbMovieReleaseDateCountry>, }
    pub(crate) struct TmdbMovieReleaseDateCountry { pub iso_3166_1: Option<String>, pub release_dates: Vec<TmdbReleaseDate>, }
    pub(crate) struct TmdbReleaseDate {
        pub certification: Option<String>,
        /// 1 premiere, 2 limited cinema, 3 cinema, 4 digital, 5 physical, 6 TV.
        #[serde(rename = "type")] pub type_: Option<i32>,
        pub release_date: Option<String>,
    }
    struct TmdbTvContentRatingsResponse { results: Vec<TmdbTvContentRating>, }
    struct TmdbTvContentRating { iso_3166_1: Option<String>, rating: Option<String>, }
    struct TmdbCompany { id: Option<i32>, name: Option<String>, logo_path: Option<String>, }
    struct TmdbCollectionRef { id: Option<i32>, name: Option<String>, }
    struct TmdbRecommendationResponse { results: Vec<TmdbRecommendationItem>, }
    struct TmdbCollectionResponse { name: Option<String>, parts: Vec<TmdbCollectionPart>, }
    struct TmdbSeasonDetailsResponse { poster_path: Option<String>, episodes: Vec<TmdbEpisodeResponse>, }
    struct TmdbEpisodeResponse { name: Option<String>, overview: Option<String>, still_path: Option<String>, runtime: Option<i32>, episode_number: Option<i32>, }
    struct TmdbPersonResponse {
        id: Option<i32>, name: Option<String>, original_name: Option<String>, biography: Option<String>,
        birthday: Option<String>, deathday: Option<String>, place_of_birth: Option<String>,
        profile_path: Option<String>, known_for_department: Option<String>,
    }
    struct TmdbPersonCombinedCreditsResponse { cast: Vec<TmdbPersonCredit>, crew: Vec<TmdbPersonCredit>, }
    struct TmdbPersonCredit {
        id: i32, media_type: Option<String>, title: Option<String>, name: Option<String>,
        original_title: Option<String>, original_name: Option<String>, character: Option<String>,
        poster_path: Option<String>, backdrop_path: Option<String>, overview: Option<String>,
        release_date: Option<String>, first_air_date: Option<String>, vote_average: Option<f64>,
        popularity: Option<f64>, genre_ids: Option<Vec<i32>>,
    }
    struct TmdbDiscoverResponse { results: Vec<TmdbDiscoverResult>, total_pages: Option<i32>, }
}

// These have a required `id` in Kotlin, so they take no default for it.
#[derive(Clone, Debug, Deserialize)]
struct TmdbRecommendationItem {
    id: i32,
    title: Option<String>, name: Option<String>, original_title: Option<String>, original_name: Option<String>,
    poster_path: Option<String>, backdrop_path: Option<String>, overview: Option<String>,
    release_date: Option<String>, first_air_date: Option<String>, vote_average: Option<f64>, media_type: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct TmdbCollectionPart {
    id: i32,
    title: Option<String>, poster_path: Option<String>, backdrop_path: Option<String>, overview: Option<String>,
    release_date: Option<String>, vote_average: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
struct TmdbDiscoverResult {
    id: i32,
    title: Option<String>, name: Option<String>, original_title: Option<String>, original_name: Option<String>,
    poster_path: Option<String>, backdrop_path: Option<String>, overview: Option<String>,
    release_date: Option<String>, first_air_date: Option<String>,
}

/// Company and network answers share their fields (a network has no description).
#[derive(Clone, Debug, Deserialize)]
struct TmdbEntityDetailsResponse {
    id: i32,
    name: Option<String>, description: Option<String>, headquarters: Option<String>,
    logo_path: Option<String>, origin_country: Option<String>,
}

impl TmdbAggregateCreditsResponse {
    fn into_standard(self) -> TmdbCreditsResponse {
        let cast = self
            .cast
            .into_iter()
            .map(|m| TmdbCastMember {
                id: m.id,
                name: m.name,
                original_name: None,
                character: m.roles.into_iter().next().and_then(|r| r.character),
                profile_path: m.profile_path,
            })
            .collect();
        let mut crew = Vec::new();
        for m in self.crew {
            for job in m.jobs {
                crew.push(TmdbCrewMember {
                    id: m.id,
                    name: m.name.clone(),
                    original_name: None,
                    job: job.job,
                    profile_path: m.profile_path.clone(),
                });
            }
        }
        TmdbCreditsResponse { cast, crew }
    }
}

#[cfg(test)]
mod release_window_tests {
    //! TmdbReleaseWindowTest.kt
    use super::{select_release_window, TmdbMovieReleaseDateCountry, TmdbReleaseDate};
    use crate::content::{MetaDetails, MetaReleaseState};

    fn country(code: &str, kind: i32, date: &str) -> TmdbMovieReleaseDateCountry {
        TmdbMovieReleaseDateCountry {
            iso_3166_1: Some(code.to_string()),
            release_dates: vec![TmdbReleaseDate {
                certification: None,
                type_: Some(kind),
                release_date: Some(date.to_string()),
            }],
        }
    }

    // The Mongoose (TMDB 1294189): US lists only a cinema date, several countries released it digitally.
    fn mongoose() -> Vec<TmdbMovieReleaseDateCountry> {
        vec![
            country("AE", 3, "2026-10-29T00:00:00.000Z"),
            country("DE", 4, "2026-11-04T00:00:00.000Z"),
            country("BR", 4, "2026-11-04T00:00:00.000Z"),
            country("US", 3, "2026-10-30T00:00:00.000Z"),
        ]
    }

    #[test]
    fn cinema_date_is_from_the_preferred_region_and_digital_from_any() {
        let window = select_release_window(&mongoose(), "en-US");
        assert_eq!(window.theatrical.as_deref(), Some("2026-10-30T00:00:00.000Z"));
        assert_eq!(window.digital.as_deref(), Some("2026-11-04T00:00:00.000Z"));
    }

    #[test]
    fn a_digital_release_abroad_makes_the_title_released() {
        let mut meta: MetaDetails = serde_json::from_value(serde_json::json!({
            "id": "tt1", "type": "movie", "name": "The Mongoose", "releaseInfo": "2026",
        }))
        .expect("meta");
        meta.tmdb_release_window = Some(select_release_window(&mongoose(), "en-US"));
        // 2026-11-19T12:00:00Z
        assert_eq!(meta.release_state("2026-11-19", 1_795_089_600_000), Some(MetaReleaseState::Released));
    }

    #[test]
    fn cinema_date_falls_back_to_the_earliest_anywhere() {
        let countries =
            vec![country("AE", 3, "2026-10-29T00:00:00.000Z"), country("TW", 3, "2026-10-30T00:00:00.000Z")];
        let window = select_release_window(&countries, "en-US");
        assert_eq!(window.theatrical.as_deref(), Some("2026-10-29T00:00:00.000Z"));
        assert_eq!(window.digital, None);
    }
}

/// TmdbMetadataServiceTest.kt
#[cfg(test)]
mod service_tests {
    use super::*;
    use serde_json::{json, Value};

    fn meta(value: Value) -> MetaDetails {
        serde_json::from_value(value).expect("meta")
    }
    fn person(name: &str, role: Option<&str>) -> MetaPerson {
        serde_json::from_value(json!({"name": name, "role": role})).expect("person")
    }
    fn company(name: &str) -> MetaCompany {
        serde_json::from_value(json!({"name": name})).expect("company")
    }
    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }
    fn some(value: &str) -> Option<String> {
        Some(value.to_string())
    }
    fn enabled() -> TmdbSettings {
        TmdbSettings { enabled: true, ..Default::default() }
    }
    fn service() -> TmdbMetadataService {
        TmdbMetadataService::new(crate::testing::test_app(None).core.clone())
    }
    fn apply(
        meta: MetaDetails,
        enrichment: Option<&TmdbEnrichment>,
        episodes: &EpisodeMap,
        settings: &TmdbSettings,
    ) -> MetaDetails {
        service().apply_enrichment(meta, enrichment, episodes, settings)
    }
    fn one_episode(episode: TmdbEpisodeEnrichment) -> EpisodeMap {
        [((1, 1), episode)].into_iter().collect()
    }

    #[tokio::test]
    async fn disabled_enrichment_leaves_addon_metadata_unchanged() {
        let base = meta(json!({"id": "tmdb:862", "type": "movie", "name": "Addon title", "description": "Addon details"}));
        let settings = TmdbSettings { enabled: false, use_trailers: true, ..Default::default() };
        let id = base.id.clone();
        assert_eq!(service().enrich_meta(base.clone(), &id, &settings, true, None).await, base);
    }

    #[tokio::test]
    async fn a_standalone_meta_maps_the_enrichment() {
        let enrichment = TmdbEnrichment {
            localized_title: some("TMDB Movie"),
            description: some("TMDB description"),
            genres: strings(&["Adventure"]),
            backdrop: some("backdrop"),
            logo: some("logo"),
            poster: some("poster"),
            people: vec![person("Cast Member", Some("Hero"))],
            director: strings(&["Director"]),
            writer: strings(&["Writer"]),
            release_info: some("2026-01-01"),
            rating: Some(8.4),
            runtime_minutes: Some(105),
            age_rating: some("PG-13"),
            status: some("Released"),
            countries: strings(&["US", "GB"]),
            language: some("en"),
            production_companies: vec![company("Studio")],
            ..Default::default()
        };
        let result = service().build_standalone_meta("movie", "tmdb:123", 123, enrichment);
        assert_eq!((result.id.as_str(), result.type_.as_str()), ("tmdb:123", "movie"));
        assert_eq!(result.name, "TMDB Movie");
        assert_eq!(result.description, some("TMDB description"));
        assert_eq!(result.imdb_rating, some("8.4"));
        assert_eq!(result.runtime, some("105m"));
        assert_eq!(result.country, some("US, GB"));
        assert_eq!(result.cast.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Cast Member"]);
        assert_eq!(result.production_companies, vec![company("Studio")]);
    }

    #[tokio::test]
    async fn enrichment_replaces_the_enabled_groups() {
        let base = meta(json!({"id": "tt1234567", "type": "series", "name": "Original", "description": "Addon description",
            "videos": [{"id": "ep1", "title": "Episode 1", "released": "2023-12-31T19:00:00Z", "season": 1, "episode": 1}]}));
        let enrichment = TmdbEnrichment {
            localized_title: some("Localized"),
            description: some("TMDB description"),
            genres: strings(&["Drama", "Mystery"]),
            backdrop: some("https://example.com/backdrop.jpg"),
            logo: some("https://example.com/logo.png"),
            poster: some("https://example.com/poster.jpg"),
            people: vec![person("Person", Some("Creator"))],
            director: strings(&["Director Name"]),
            release_info: some("2024-01-01"),
            rating: Some(8.4),
            runtime_minutes: Some(52),
            age_rating: some("TV-MA"),
            status: some("Returning Series"),
            countries: strings(&["US"]),
            language: some("en"),
            production_companies: vec![company("A24")],
            networks: vec![company("HBO")],
            ..Default::default()
        };
        let episodes = one_episode(TmdbEpisodeEnrichment {
            title: some("Pilot"),
            overview: some("Episode overview"),
            thumbnail: some("https://example.com/thumb.jpg"),
            season_poster: None,
            runtime_minutes: Some(58),
        });
        let result = apply(base, Some(&enrichment), &episodes, &enabled());
        assert_eq!(result.name, "Localized");
        assert_eq!(result.description, some("TMDB description"));
        assert_eq!(result.genres, strings(&["Drama", "Mystery"]));
        assert_eq!(result.imdb_rating, some("8.4"));
        assert_eq!(result.age_rating, some("TV-MA"));
        assert_eq!(result.runtime, some("52m"));
        assert_eq!(result.director, strings(&["Director Name"]));
        assert_eq!(result.production_companies, vec![company("A24")]);
        assert_eq!(result.networks, vec![company("HBO")]);
        assert_eq!(result.videos[0].title, "Pilot");
        assert_eq!(result.videos[0].runtime, Some(58));
        assert_eq!(result.videos[0].released, some("2023-12-31T19:00:00Z"));
    }

    #[tokio::test]
    async fn episode_release_dates_are_never_replaced() {
        let base = meta(json!({"id": "tt1234567", "type": "series", "name": "Original",
            "videos": [{"id": "ep1", "title": "Episode 1", "released": "2023-12-31T19:00:00Z", "season": 1, "episode": 1}]}));
        let episodes = one_episode(TmdbEpisodeEnrichment {
            title: None,
            overview: None,
            thumbnail: None,
            season_poster: None,
            runtime_minutes: None,
        });
        let result = apply(base, None, &episodes, &enabled());
        assert_eq!(result.videos[0].released, some("2023-12-31T19:00:00Z"));
    }

    #[tokio::test]
    async fn top_level_release_dates_are_never_replaced() {
        let base = meta(json!({"id": "tt1234567", "type": "series", "name": "Original",
            "releaseInfo": "2023-12-31T19:00:00Z", "lastAirDate": "2023-12-31T20:00:00Z"}));
        let enrichment = TmdbEnrichment {
            release_info: some("2024-01-01"),
            last_air_date: some("2024-12-31"),
            ..Default::default()
        };
        let result = apply(base.clone(), Some(&enrichment), &EpisodeMap::new(), &enabled());
        assert_eq!(result.release_info, base.release_info);
        assert_eq!(result.last_air_date, base.last_air_date);
    }

    #[tokio::test]
    async fn disabled_groups_are_preserved() {
        let base = meta(json!({"id": "tt7654321", "type": "movie", "name": "Original",
            "description": "Original description", "videos": [{"id": "movie", "title": "Original title"}]}));
        let enrichment = TmdbEnrichment {
            localized_title: some("Localized"),
            description: some("TMDB description"),
            genres: strings(&["Sci-Fi"]),
            people: vec![person("Cast Member", None)],
            director: strings(&["Director"]),
            writer: strings(&["Writer"]),
            production_companies: vec![company("Studio")],
            ..Default::default()
        };
        let settings = TmdbSettings {
            use_artwork: false,
            use_basic_info: false,
            use_details: false,
            use_credits: false,
            use_productions: false,
            use_networks: false,
            use_episodes: false,
            ..enabled()
        };
        let result = apply(base.clone(), Some(&enrichment), &EpisodeMap::new(), &settings);
        assert_eq!(result.name, base.name);
        assert_eq!(result.description, base.description);
        assert_eq!(result.genres, base.genres);
        assert_eq!(result.director, base.director);
        assert_eq!(result.cast, base.cast);
        assert_eq!(result.production_companies, base.production_companies);
    }

    #[test]
    fn japanese_chinese_and_korean_scripts_are_detected() {
        for name in ["\u{7530}\u{4e2d}\u{6566}\u{5b50}", "\u{6210}\u{9f99}", "\u{ae40}\u{c218}\u{d604}"] {
            assert!(contains_cjk_or_hangul(name), "{name}");
        }
        assert!(!contains_cjk_or_hangul("Atsuko Tanaka"));
        assert!(!contains_cjk_or_hangul("Scarlett Johansson"));
    }

    #[test]
    fn talk_show_guests_are_skipped_but_hosts_and_other_series_kept() {
        for (genres, character, guest) in [
            (&[10767, 35][..], Some("Self - Guest"), true),
            (&[10767], Some("Self"), true),
            (&[10767], None, true),
            (&[10767], Some("Self - Host"), false),
            (&[10767], Some("Co-Host"), false),
            (&[18, 80], Some("Self"), false),
            (&[], Some("Detective Ghost"), false),
            (&[10767], Some("Ghost"), true),
        ] {
            assert_eq!(is_talk_show_guest_appearance(genres, character), guest, "{genres:?} {character:?}");
        }
    }

    fn name(localized: Option<&str>, original: Option<&str>, english: Option<&str>, language: &str) -> Option<String> {
        resolve_person_name(localized, original, english, language)
    }

    const TANAKA: &str = "\u{7530}\u{4e2d}\u{6566}\u{5b50}";
    const KIM: &str = "\u{ae40}\u{c218}\u{d604}";
    const CHAN: &str = "\u{6210}\u{9f99}";
    const GHOST: &str = "\u{653b}\u{6bbb}\u{6a5f}\u{52d5}\u{968a} STAND ALONE COMPLEX";
    const GHOST_EN: &str = "Ghost in the Shell: Stand Alone Complex";

    #[test]
    fn japanese_names_fall_back_to_romaji_except_in_japanese() {
        assert_eq!(name(Some(TANAKA), Some("Atsuko Tanaka"), None, "tr-TR"), some("Atsuko Tanaka"));
        assert_eq!(name(Some(TANAKA), Some(TANAKA), Some("Atsuko Tanaka"), "de-DE"), some("Atsuko Tanaka"));
        assert_eq!(name(Some(TANAKA), Some("Atsuko Tanaka"), Some("Atsuko Tanaka"), "ja-JP"), some(TANAKA));
    }

    #[test]
    fn hangul_names_fall_back_to_latin_except_in_korean() {
        assert_eq!(name(Some(KIM), Some("Kim Soo-hyun"), None, "de-DE"), some("Kim Soo-hyun"));
        assert_eq!(name(Some(KIM), Some(KIM), Some("Kim Soo-hyun"), "fr-FR"), some("Kim Soo-hyun"));
        assert_eq!(name(Some(KIM), Some("Kim Soo-hyun"), Some("Kim Soo-hyun"), "ko-KR"), some(KIM));
    }

    #[test]
    fn chinese_names_fall_back_to_the_stage_name_except_in_chinese() {
        assert_eq!(name(Some(CHAN), Some("Jackie Chan"), None, "es-ES"), some("Jackie Chan"));
        assert_eq!(name(Some(CHAN), Some(CHAN), Some("Jackie Chan"), "en-US"), some("Jackie Chan"));
        assert_eq!(name(Some(CHAN), Some("Jackie Chan"), Some("Jackie Chan"), "zh-CN"), some(CHAN));
    }

    #[test]
    fn latin_names_are_unchanged_and_missing_ones_are_handled() {
        let scarlett = "Scarlett Johansson";
        assert_eq!(name(Some(scarlett), Some(scarlett), None, "tr-TR"), some(scarlett));
        assert_eq!(name(Some("Tom Hanks"), Some("Tom Hanks"), None, "ja-JP"), some("Tom Hanks"));
        assert_eq!(name(None, Some("Takuya Kimura"), None, "tr-TR"), some("Takuya Kimura"));
        assert_eq!(name(Some(scarlett), None, None, "tr-TR"), some(scarlett));
        assert_eq!(name(None, None, None, "tr-TR"), None);
        let kimura = "  \u{6728}\u{6751}\u{62d3}\u{54c9}  ";
        assert_eq!(name(Some(kimura), Some("Takuya Kimura"), None, "fr-FR"), some("Takuya Kimura"));
    }

    #[test]
    fn filmography_titles_fall_back_to_english_except_in_japanese() {
        assert_eq!(name(Some(GHOST), Some(GHOST), Some(GHOST_EN), "pl-PL"), some(GHOST_EN));
        assert_eq!(name(Some("Make My Day"), Some("Make My Day"), None, "pl-PL"), some("Make My Day"));
        assert_eq!(name(Some(GHOST), Some(GHOST), Some(GHOST_EN), "ja-JP"), some(GHOST));
    }

    #[test]
    fn network_browse_titles_fall_back_to_english() {
        let results = |value: Value| -> Vec<TmdbDiscoverResult> { serde_json::from_value(value).expect("results") };
        let maruko = "\u{3061}\u{3073}\u{307e}\u{308b}\u{5b50}\u{3061}\u{3083}\u{3093}";
        let localized = results(json!([
            {"id": 57775, "name": maruko, "original_name": maruko, "poster_path": "/maruko.jpg", "first_air_date": "1990-01-07"},
            {"id": 37854, "name": "One Piece", "original_name": "\u{30ef}\u{30f3}\u{30d4}\u{30fc}\u{30b9}",
             "poster_path": "/op.jpg", "first_air_date": "1999-10-20"},
        ]));
        let english = results(json!([
            {"id": 57775, "name": "Chibi Maruko-chan", "original_name": maruko, "poster_path": "/maruko.jpg"},
        ]));
        assert!(discover_results_contain_cjk_titles(&localized));
        let by_id = english_discover_titles_by_id(&english);
        let titles: Vec<String> = localized
            .iter()
            .filter_map(|r| map_entity_discover_result(r, TmdbEntityMediaType::Tv, "tr-TR", &by_id))
            .map(|item| item.name)
            .collect();
        assert_eq!(titles, ["Chibi Maruko-chan", "One Piece"]);
    }
}
