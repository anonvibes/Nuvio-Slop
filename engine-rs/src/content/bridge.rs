//! desktop-bridge DetailsExtrasBridge.kt, CalendarBridge.kt and the pick logic of RandomPickBridge.kt.

use std::collections::HashSet;
use std::sync::Arc;

use rand::seq::SliceRandom;
use serde_json::{json, Map, Value};

use crate::account::KidsBridge;
use crate::app::App;
use crate::bridge::{Bridge, BridgeError, BridgeResult, MethodOptions, Params};
use crate::core::Core;
use crate::home::{CustomPosterScreen, MetaPreview};
use crate::metadata::{normalize_tmdb_language, TmdbEntityKind, TmdbEntityMediaType, TmdbEntityRailType};
use crate::watch::watching_domain::{play_label, resume_label};
use crate::watch::CurrentDateProvider;

use super::addon_models::ManagedAddon;
use super::meta_details_helpers::{original_trailer_first, select_original_trailer};
use super::meta_details_models::*;
use super::shuffle::{
    shuffle_episode_progress, watched_shuffle_episodes, EpisodeShuffleSettings, RandomEpisodePicker, ShuffleSurface,
};

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    const SERIAL_METHODS: &[&str] = &[
        "details.shuffle.snapshot",
        "details.shuffle.pick",
        "details.shuffle.save",
        "details.rating.set",
        "details.watched.snapshot",
        "details.watched.toggle",
        "details.watched.toggleEpisode",
        "details.watched.togglePreviousEpisodes",
        "details.watched.toggleSeason",
        "details.rewatch.set",
        "calendar.snapshot",
    ];
    // Lookups that only read and may wait on the network: they must not hold up other calls.
    const CONCURRENT_METHODS: &[&str] = &[
        "details.extras",
        "details.person",
        "details.entity",
        "details.entity.page",
        "details.rating.snapshot",
        "trailers.resolve",
        "trailers.resolveHover",
    ];
    for &method in SERIAL_METHODS {
        register_method(app, bridge, method, MethodOptions::SERIAL);
    }
    for &method in CONCURRENT_METHODS {
        register_method(app, bridge, method, MethodOptions::CONCURRENT);
    }

    follow_watched(&app);
    // Quiet until the Calendar screen has been opened once: nothing bumps `changes` before that.
    let app = app.clone();
    let mut changes = app.content.calendar_repository.changes.subscribe();
    tokio::spawn(async move {
        while changes.changed().await.is_ok() {
            changes.borrow_and_update();
            let epoch = app.core.bridge.epoch();
            let data = calendar_snapshot(&app);
            if let Some(safe) = KidsBridge::sanitize_topic(&app, "calendar", data) {
                app.core.bridge.emit_for_epoch("calendar", safe, epoch);
            }
        }
    });
}

/// DesktopBridgeRuntime's `later` collector of `homeWatched`: the poster ticks follow changes made on
/// any page. Only changes are followed, so the stored profile is loaded first.
fn follow_watched(app: &Arc<App>) {
    let app = app.clone();
    let mut changes = app.watch.watched_repository.ui_state.subscribe();
    changes.borrow_and_update();
    tokio::spawn(async move {
        while changes.changed().await.is_ok() {
            changes.borrow_and_update();
            app.core.bridge.emit("homeWatched", watched_snapshot(&app, None, None));
        }
    });
}

/// Kids authorize before and sanitize after, as the Kotlin /rpc route did.
fn register_method(app: &Arc<App>, bridge: &Bridge, method: &'static str, options: MethodOptions) {
    let app = app.clone();
    bridge.register(method, options, move |params: Params, _ctx| {
        let app = app.clone();
        async move {
            KidsBridge::authorize(&app, method, &Value::Object(params.0.clone()))?;
            let result: BridgeResult = dispatch(&app, method, params).await;
            let result = result?;
            let committed = app.core.bridge.epoch();
            let safe = KidsBridge::sanitize_reply(&app, method, result);
            if committed != app.core.bridge.epoch() {
                return Err(BridgeError::stale());
            }
            Ok(safe)
        }
    });
}

async fn dispatch(app: &Arc<App>, method: &str, params: Params) -> BridgeResult {
    match method {
        "details.shuffle.snapshot" | "details.shuffle.pick" | "details.shuffle.save" => {
            shuffle(app, method, &params).await
        }
        "details.extras" => {
            let (type_, id) = (params.str("type")?, params.str("id")?);
            let meta = require_meta(app, &type_, &id).await?;
            Ok(meta_details_json(app, &meta))
        }
        "trailers.resolve" => {
            // A trailer the user picked from the list. Null sources let the UI open YouTube instead.
            let url = params.str("url")?;
            let parsed = url::Url::parse(&url).map_err(|_| BridgeError::failed("Not a YouTube address"))?;
            let host = parsed.host_str().map(|h| h.strip_prefix("www.").unwrap_or(h));
            if !matches!(host, Some("youtube.com") | Some("youtu.be")) {
                return Err(BridgeError::failed("Not a YouTube address"));
            }
            Ok(playable_source(app, Some(url)).await)
        }
        "trailers.resolveHover" => {
            let (type_, id) = (params.str("type")?, params.str("id")?);
            let repository = &app.content.meta_details_repository;
            let meta = match repository.peek(&type_, &id) {
                Some(meta) => Some(meta),
                None => repository.fetch(&type_, &id, true).await,
            };
            let url = meta
                .and_then(|m| select_original_trailer(&m.trailers))
                .map(|t| t.youtube_playback_url());
            Ok(playable_source(app, url).await)
        }
        "details.person" => person(app, &params).await,
        "details.entity" => entity(app, &params).await,
        "details.entity.page" => entity_page(app, &params).await,
        "details.rating.snapshot" => {
            let (meta, episode) = rating_target(app, &params).await?;
            Ok(rating_json(app, &meta, episode.as_ref()))
        }
        "details.rating.set" => {
            let (meta, episode) = rating_target(app, &params).await?;
            let rating = params.opt_i64("rating");
            let max = i64::from(crate::tracking::TrackingRatings::MAX);
            if rating.is_some_and(|r| !(1..=max).contains(&r)) {
                return Err(BridgeError::failed(format!("rating must be between 1 and {max}")));
            }
            let reference = meta.rating_reference(episode.as_ref());
            let saved = app.tracking.tracking_ratings.rate(&reference, rating.map(|r| r as i32)).await;
            Ok(json!({ "saved": saved, "rating": rating_json(app, &meta, episode.as_ref()) }))
        }
        "details.watched.snapshot" => Ok(snapshot_for(app, &params)),
        "details.watched.toggle" => {
            app.watch.watched_repository.ensure_loaded();
            let preview = MetaPreview {
                poster: params.opt_str("poster"),
                banner: params.opt_str("background"),
                logo: params.opt_str("logo"),
                description: params.opt_str("description"),
                release_info: params.opt_str("releaseInfo"),
                imdb_rating: params.opt_str("rating"),
                genres: params
                    .0
                    .get("genres")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(super::json::content).collect())
                    .unwrap_or_default(),
                ..crate::library::blank_meta_preview(&params.str("id")?, &params.str("type")?, &params.str("name")?)
            };
            app.watch.watching_actions.toggle_poster_watched(&preview).await;
            Ok(snapshot_for(app, &params))
        }
        "details.watched.toggleEpisode" => {
            let meta = require_meta(app, &params.str("type")?, &params.str("id")?).await?;
            let episode = find_episode(&meta, &params)?;
            let watched = &app.watch.watched_repository;
            watched.ensure_loaded();
            let current = watched.is_watched(&meta.id, &meta.type_, episode.season, episode.episode);
            app.watch.watching_actions.toggle_episodes_watched(&meta, std::slice::from_ref(&episode), current);
            Ok(watched_snapshot(app, Some(&meta.type_), Some(&meta.id)))
        }
        "details.watched.togglePreviousEpisodes" => {
            let meta = require_meta(app, &params.str("type")?, &params.str("id")?).await?;
            let episode = find_episode(&meta, &params)?;
            let previous =
                crate::watch::previous_released_episodes_before(&meta, &episode, &CurrentDateProvider::today_iso_date());
            if previous.is_empty() {
                return Err(BridgeError::failed("No earlier released episodes are available"));
            }
            let watched = &app.watch.watched_repository;
            watched.ensure_loaded();
            let all = previous.iter().all(|e| watched.is_watched(&meta.id, &meta.type_, e.season, e.episode));
            app.watch.watching_actions.toggle_episodes_watched(&meta, &previous, all);
            Ok(watched_snapshot(app, Some(&meta.type_), Some(&meta.id)))
        }
        "details.watched.toggleSeason" => {
            let meta = require_meta(app, &params.str("type")?, &params.str("id")?).await?;
            let season = params.i64("season")? as i32;
            let episodes =
                crate::watch::released_episodes_for_season(&meta, season, &CurrentDateProvider::today_iso_date());
            if episodes.is_empty() {
                return Err(BridgeError::failed("No released episodes are available for this season"));
            }
            let watched = &app.watch.watched_repository;
            watched.ensure_loaded();
            let all = episodes.iter().all(|e| watched.is_watched(&meta.id, &meta.type_, e.season, e.episode));
            app.watch.watching_actions.toggle_episodes_watched(&meta, &episodes, all);
            Ok(watched_snapshot(app, Some(&meta.type_), Some(&meta.id)))
        }
        "details.rewatch.set" => set_rewatch(app, &params).await,
        "calendar.snapshot" => {
            app.content.calendar_repository.open();
            // The runtime publishes the "calendar" topic after the call, as for every feature method.
            Ok(calendar_snapshot(app))
        }
        _ => Err(BridgeError::failed(format!("Unknown method: {method}"))),
    }
}

/// CalendarBridge.snapshot().
pub fn calendar_snapshot(app: &Arc<App>) -> Value {
    let repository = &app.content.calendar_repository;
    let view = repository.view();
    let now = crate::watch::release_date::now_epoch_ms();
    let today = super::calendar::CalendarDay { epoch_day: view.today, entries: Vec::new() }.date();
    let days: Vec<Value> = view
        .days
        .iter()
        .map(|day| {
            let items: Vec<Value> = day
                .entries
                .iter()
                .map(|entry| {
                    json!({
                        "id": entry.content_id,
                        "type": entry.content_type,
                        "name": entry.name,
                        "poster": entry.poster,
                        "videoId": entry.episode.video_id,
                        "season": entry.episode.season,
                        "episode": entry.episode.episode,
                        "episodeTitle": entry.episode.title,
                        "aired": entry.released_at <= now,
                        "watched": repository.is_watched(&view.watched, entry),
                    })
                })
                .collect();
            json!({ "date": day.date(), "items": items })
        })
        .collect();
    json!({
        "today": today,
        "loading": view.days.is_empty() && (view.is_refreshing || !view.has_refreshed),
        "refreshing": view.is_refreshing,
        "days": days,
    })
}

async fn playable_source(app: &Arc<App>, url: Option<String>) -> Value {
    let source = match url {
        Some(url) => {
            // A task of its own: a failure inside extraction only means no source.
            let app = app.clone();
            tokio::spawn(async move {
                app.content.trailer_playback_resolver.resolve_web_playable_from_you_tube_url(&url).await
            })
            .await
            .ok()
            .flatten()
        }
        None => None,
    };
    json!({
        "videoUrl": source.as_ref().map(|s| s.video_url.clone()),
        "audioUrl": source.and_then(|s| s.audio_url),
    })
}

fn find_episode(meta: &MetaDetails, params: &Params) -> Result<MetaVideo, BridgeError> {
    let video_id = params.opt_str("videoId");
    let season = params.opt_i64("season").map(|v| v as i32);
    let episode = params.opt_i64("episode").map(|v| v as i32);
    meta.videos
        .iter()
        .find(|v| Some(&v.id) == video_id.as_ref() || (v.season == season && v.episode == episode))
        .cloned()
        .ok_or_else(|| BridgeError::failed("Episode details are unavailable"))
}

async fn rating_target(app: &Arc<App>, params: &Params) -> Result<(MetaDetails, Option<MetaVideo>), BridgeError> {
    crate::tracking::ensure_tracking_providers_registered(app);
    let meta = require_meta(app, &params.str("type")?, &params.str("id")?).await?;
    let video_id = params.opt_str("videoId");
    let season = params.opt_i64("season").map(|v| v as i32);
    let number = params.opt_i64("episode").map(|v| v as i32);
    if video_id.is_none() && number.is_none() {
        return Ok((meta, None));
    }
    let episode = meta
        .videos
        .iter()
        .find(|v| Some(&v.id) == video_id.as_ref() || (number.is_some() && v.season == season && v.episode == number))
        .cloned()
        .ok_or_else(|| BridgeError::failed("Episode details are unavailable"))?;
    Ok((meta, Some(episode)))
}

fn rating_json(app: &Arc<App>, meta: &MetaDetails, episode: Option<&MetaVideo>) -> Value {
    let state = app.tracking.tracking_ratings.current(&meta.rating_reference(episode));
    json!({
        "available": state.is_available(),
        "provider": state.provider.map(|p| p.display_name()),
        "rating": state.rating,
    })
}

async fn require_meta(app: &Arc<App>, type_: &str, id: &str) -> Result<MetaDetails, BridgeError> {
    let repository = &app.content.meta_details_repository;
    if let Some(meta) = repository.peek(type_, id) {
        return Ok(meta);
    }
    repository.fetch(type_, id, true).await.ok_or_else(|| BridgeError::failed("Title details are unavailable"))
}

/// The episodes the running Simkl rewatch of a title has covered.
fn rewatched_episodes(app: &App, id: &str) -> Vec<(i32, i32)> {
    let repository = &app.tracking.simkl_sync_repository;
    repository.ensure_loaded();
    let preference = repository.anime_id_preference();
    let mut episodes: Vec<(i32, i32)> = repository.state.with(|s| {
        let Some(run) = s.snapshot.rewatch_runs.iter().find(|r| r.matches(Some(id))) else { return Vec::new() };
        crate::tracking::simkl::rewatched_catalogue_episodes_of(&s.snapshot.rewatch_sessions, &run.content_id, preference)
            .into_iter()
            .collect()
    });
    episodes.sort_unstable();
    episodes
}

/// "Mark as rewatched" and its opposite: only Simkl hears of it, the watched mark stays.
async fn set_rewatch(app: &Arc<App>, params: &Params) -> BridgeResult {
    let meta = require_meta(app, &params.str("type")?, &params.str("id")?).await?;
    let episode = find_episode(&meta, params)?;
    let rewatched = params.opt_bool("rewatched").unwrap_or(true);
    let media = meta.rating_reference(Some(&episode));
    let profile_id = app.account.profile_repository.active_profile_id();
    let port = crate::tracking::simkl::SimklMutationPort::new(app.core.clone());
    let message = if rewatched {
        let item = crate::tracking::TrackingHistoryItem {
            is_rewatch: true,
            ..crate::tracking::TrackingHistoryItem::new(media, None)
        };
        match crate::tracking::TrackingHistoryWriter::add_to_history(&port, profile_id, &[item]).await {
            Ok(result) if result.is_complete() => {
                let status = result
                    .resolutions
                    .iter()
                    .find_map(|r| r.rewatch_status.as_deref())
                    .map(|s| s.trim().to_lowercase());
                if crate::tracking::simkl::simkl_history_rewatch_was_recorded(status.as_deref(), result.added_count) {
                    "detail_episode_marked_rewatched"
                } else if status.as_deref() == Some("too_soon") {
                    "detail_rewatch_too_soon"
                } else {
                    "detail_rewatch_not_recorded"
                }
            }
            _ => "detail_rewatch_update_failed",
        }
    } else {
        match port.remove_rewatch_from_history(profile_id, &media).await {
            Ok(Some(result)) if result.is_complete() => {
                // Simkl publishes the removal a moment later.
                let app = app.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
                    app.tracking.simkl_sync_repository.refresh_async(crate::tracking::TrackingRefreshIntent::UserInitiated);
                });
                "detail_episode_marked_not_rewatched"
            }
            _ => "detail_rewatch_update_failed",
        }
    };
    Ok(json!({ "message": message, "snapshot": watched_snapshot(app, Some(&meta.type_), Some(&meta.id)) }))
}

fn snapshot_for(app: &Arc<App>, params: &Params) -> Value {
    watched_snapshot(app, params.opt_str("type").as_deref(), params.opt_str("id").as_deref())
}

/// DetailsExtrasBridge.watchedSnapshot (also the `homeWatched` topic).
pub fn watched_snapshot(app: &Arc<App>, type_: Option<&str>, id: Option<&str>) -> Value {
    app.watch.watched_repository.ensure_loaded();
    app.watch.watch_progress_repository.ensure_loaded();
    let watched = app.watch.watched_repository.ui_state.value();
    let mut out = Map::new();
    out.insert("loaded".into(), json!(watched.is_loaded));
    out.insert("watchedKeys".into(), json!(watched.watched_keys));
    let blank = |v: Option<&str>| v.filter(|v| !v.trim().is_empty()).map(str::to_string);
    if let (Some(type_), Some(id)) = (blank(type_), blank(id)) {
        let meta = app.content.meta_details_repository.peek(&type_, &id);
        out.insert("watched".into(), json!(app.watch.watched_repository.is_watched(&id, &type_, None, None)));
        out.insert(
            "fullyWatched".into(),
            json!(app.watch.watched_repository.is_fully_watched_series(&id, &type_)),
        );
        out.insert(
            "primaryAction".into(),
            meta.as_ref().map(|m| primary_action_json(app, m)).unwrap_or(Value::Null),
        );
        let mut progress_map = Map::new();
        for video in meta.iter().flat_map(|m| m.videos.iter()) {
            let progress = app.watch.watch_progress_repository.progress_for_video(
                &video.id,
                Some(&id),
                video.season,
                video.episode,
            );
            if let Some(progress) = progress.filter(|p| p.duration_ms > 0 && !p.is_completed) {
                progress_map.insert(video.id.clone(), json!(progress.progress_fraction()));
            }
        }
        out.insert("episodeProgress".into(), Value::Object(progress_map));
        let rewatched: Vec<Value> = rewatched_episodes(app, &id)
            .into_iter()
            .map(|(season, episode)| json!({ "season": season, "episode": episode }))
            .collect();
        out.insert("rewatchedEpisodes".into(), Value::Array(rewatched));
        let episodes: Vec<Value> = watched
            .items
            .iter()
            .filter(|i| i.id == id && i.r#type == type_ && i.season.is_some() && i.episode.is_some())
            .map(|i| {
                json!({
                    "season": i.season,
                    "episode": i.episode,
                    "videoId": i.video_id,
                    "key": crate::watch::watched_item_key(&type_, &id, i.season, i.episode),
                })
            })
            .collect();
        out.insert("episodes".into(), Value::Array(episodes));
    }
    Value::Object(out)
}

fn meta_details_json(app: &Arc<App>, meta: &MetaDetails) -> Value {
    let state = app.content.meta_details_repository.ui_state.value();
    let same = state.meta.as_ref().is_some_and(|m| m.id == meta.id && m.type_ == meta.type_);
    let sections: Vec<MetaDetailsSection> =
        if same { state.loading_sections.into_iter().collect() } else { Vec::new() };
    let release_state = meta.release_state(&CurrentDateProvider::today_iso_date(), crate::watch::release_date::now_epoch_ms());
    let media = |items: &[MetaPreview]| -> Vec<Value> {
        items.iter().map(|i| app.watch.watched_bridge.media_json(i)).collect()
    };
    let mut trailers = meta.trailers.clone();
    trailers.sort_by(original_trailer_first);
    let season_posters: Map<String, Value> =
        meta.season_posters.iter().map(|(s, p)| (s.to_string(), json!(p))).collect();

    let mut out = Map::new();
    let mut put = |key: &str, value: Value| {
        out.insert(key.to_string(), value);
    };
    put("loadingSections", json!(sections));
    put("primaryAction", primary_action_json(app, meta));
    put("id", json!(meta.id));
    put("type", json!(meta.type_));
    put("name", json!(meta.name));
    put("imdbId", json!(meta.imdb_id));
    put("poster", json!(meta.poster));
    put("background", json!(meta.background));
    put("logo", json!(meta.logo));
    put("description", json!(meta.description));
    put("releaseInfo", json!(meta.release_info));
    put("lastAirDate", json!(meta.last_air_date));
    put("status", json!(meta.status));
    put(
        "releaseState",
        json!(release_state.map(|s| match s {
            MetaReleaseState::Unreleased => "unreleased",
            MetaReleaseState::InCinemas => "in_cinemas",
            MetaReleaseState::Released => "released",
        })),
    );
    put("rating", json!(meta.imdb_rating));
    put("ageRating", json!(meta.age_rating));
    put("runtime", json!(meta.runtime));
    put(
        "externalRatings",
        Value::Array(
            meta.external_ratings
                .iter()
                .map(|r| json!({ "source": r.source, "value": r.value, "certified": r.is_certified }))
                .collect(),
        ),
    );
    put("genres", json!(meta.genres));
    put("director", json!(meta.director));
    put("writer", json!(meta.writer));
    put("cast", Value::Array(meta.cast.iter().map(person_json).collect()));
    let company = |c: &MetaCompany| json!({ "name": c.name, "logo": c.logo, "tmdbId": c.tmdb_id });
    put("productionCompanies", Value::Array(meta.production_companies.iter().map(company).collect()));
    put("networks", Value::Array(meta.networks.iter().map(company).collect()));
    put("country", json!(meta.country));
    put("awards", json!(meta.awards));
    put("language", json!(meta.language));
    put("website", json!(meta.website));
    put("moreLikeThis", Value::Array(media(&meta.more_like_this)));
    put(
        "moreLikeThisSource",
        json!(meta.more_like_this_source.map(|s| match s {
            MoreLikeThisSource::Tmdb => "tmdb",
            MoreLikeThisSource::Simkl => "simkl",
        })),
    );
    put("collectionName", json!(meta.collection_name));
    put("collectionItems", Value::Array(media(&meta.collection_items)));
    put("trailers", Value::Array(trailers.iter().map(trailer_json).collect()));
    put(
        "links",
        Value::Array(
            meta.links.iter().map(|l| json!({ "name": l.name, "category": l.category, "url": l.url })).collect(),
        ),
    );
    put("seasonPosters", Value::Object(season_posters));
    put("videos", Value::Array(meta.videos.iter().map(video_json).collect()));
    Value::Object(out)
}

fn primary_action_json(app: &Arc<App>, meta: &MetaDetails) -> Value {
    let progress_repository = &app.watch.watch_progress_repository;
    progress_repository.ensure_loaded();
    app.watch.watched_repository.ensure_loaded();
    app.watch.continue_watching_preferences_repository.ensure_loaded();
    let has_episodes = meta.videos.iter().any(|v| v.season.is_some() || v.episode.is_some());
    let action = if meta.type_ == "series" || has_episodes {
        let entries = progress_repository.ui_state.with(|s| s.entries.clone());
        let watched = app.watch.watched_repository.ui_state.value();
        let prefer_furthest = app
            .watch
            .continue_watching_preferences_repository
            .ui_state
            .with(|s| s.up_next_from_furthest_episode);
        app.tracking.simkl_sync_repository.ensure_loaded();
        let run = app.tracking.simkl_sync_repository.state.with(|s| {
            s.snapshot.rewatch_runs.iter().find(|r| r.matches(Some(meta.id.as_str()))).cloned()
        });
        let today = CurrentDateProvider::today_iso_date();
        let show_unaired = app
            .watch
            .continue_watching_preferences_repository
            .ui_state
            .with(|s| s.show_unaired_next_up);
        run.and_then(|run| meta.rewatch_play_action(&run, &entries, &watched.items, &today, show_unaired)).or_else(|| meta.series_primary_action(
            &entries,
            &watched.items,
            &CurrentDateProvider::today_iso_date(),
            prefer_furthest,
            false,
            &watched.watched_keys,
            true,
        ))
    } else {
        None
    };
    let movie_progress = if meta.type_ != "series" && !has_episodes {
        progress_repository.progress_for_video(&meta.id, Some(&meta.id), None, None).filter(|p| !p.is_completed)
    } else {
        None
    };
    let resume_position =
        action.as_ref().and_then(|a| a.resume_position_ms).or_else(|| movie_progress.as_ref().map(|p| p.last_position_ms));
    // Total runtime of the resumable item, so the UI can show the time remaining.
    let duration = if resume_position.is_some_and(|p| p > 0) {
        movie_progress
            .clone()
            .or_else(|| {
                action.as_ref().and_then(|a| {
                    progress_repository.progress_for_video(
                        &a.video_id,
                        Some(&meta.id),
                        a.season_number,
                        a.episode_number,
                    )
                })
            })
            .map(|p| p.duration_ms)
            .filter(|d| *d > 0)
    } else {
        None
    };
    let label = match &action {
        Some(action) => action.label.clone(),
        None if movie_progress.is_some() => resume_label(None, None),
        None => play_label(None, None),
    };
    json!({
        "label": label,
        "videoId": action.as_ref().map_or(&meta.id, |a| &a.video_id),
        "seasonNumber": action.as_ref().and_then(|a| a.season_number),
        "episodeNumber": action.as_ref().and_then(|a| a.episode_number),
        "episodeTitle": action.as_ref().and_then(|a| a.episode_title.as_ref()),
        "episodeThumbnail": action.as_ref().and_then(|a| a.episode_thumbnail.as_ref()),
        "resumePositionMs": resume_position,
        "durationMs": duration,
    })
}

async fn person(app: &Arc<App>, params: &Params) -> BridgeResult {
    let person_id = params.i64("personId")? as i32;
    let mut person = app
        .metadata
        .tmdb_metadata_service
        .fetch_person_detail(person_id, params.opt_bool("preferCrew"))
        .await
        .ok_or_else(|| BridgeError::failed("Person details are unavailable"))?;
    let posters = &app.home.custom_poster_url_repository;
    posters.ensure_loaded();
    let pattern = posters.pattern_for_screen(CustomPosterScreen::Details);
    if !pattern.trim().is_empty() {
        person.movie_credits = crate::home::with_custom_poster_urls(&person.movie_credits, &pattern);
        person.tv_credits = crate::home::with_custom_poster_urls(&person.tv_credits, &pattern);
    }

    let mut seen = HashSet::new();
    let credits: Vec<&MetaPreview> = person
        .movie_credits
        .iter()
        .chain(person.tv_credits.iter())
        .filter(|c| seen.insert((c.r#type.clone(), c.id.clone())))
        .collect();
    let today = CurrentDateProvider::today_iso_date();
    let media = |items: Vec<&MetaPreview>| -> Vec<Value> {
        items.into_iter().map(|i| app.watch.watched_bridge.media_json(i)).collect()
    };
    let mut popular = credits.clone();
    popular.sort_by(|a, b| b.popularity.unwrap_or(0.0).total_cmp(&a.popularity.unwrap_or(0.0)));
    let mut latest: Vec<&MetaPreview> =
        credits.iter().copied().filter(|c| c.raw_release_date.as_ref().is_some_and(|d| *d <= today)).collect();
    latest.sort_by(|a, b| b.raw_release_date.cmp(&a.raw_release_date));
    let mut upcoming: Vec<&MetaPreview> =
        credits.iter().copied().filter(|c| c.raw_release_date.as_ref().is_some_and(|d| *d > today)).collect();
    upcoming.sort_by(|a, b| a.raw_release_date.cmp(&b.raw_release_date));
    let first_year = credits
        .iter()
        .filter_map(|c| c.raw_release_date.as_ref()?.chars().take(4).collect::<String>().parse::<i32>().ok())
        .min();
    let summary = if credits.is_empty() {
        String::new()
    } else {
        let noun = if credits.len() == 1 { " title" } else { " titles" };
        let since = first_year.map(|y| format!(" · since {y}")).unwrap_or_default();
        format!("{}{noun}{since}", credits.len())
    };
    Ok(json!({
        "tmdbId": person.tmdb_id,
        "name": person.name,
        "biography": person.biography,
        "birthday": person.birthday,
        "deathday": person.deathday,
        "placeOfBirth": person.place_of_birth,
        "profilePhoto": person.profile_photo,
        "movieCredits": media(person.movie_credits.iter().collect()),
        "tvCredits": media(person.tv_credits.iter().collect()),
        "popularCredits": media(popular),
        "latestCredits": media(latest),
        "upcomingCredits": media(upcoming),
        "creditSummary": summary,
    }))
}

async fn entity(app: &Arc<App>, params: &Params) -> BridgeResult {
    let kind = TmdbEntityKind::from_route_value(&params.str("kind")?);
    let entity_id = params.i64("entityId")? as i32;
    let source_type = params.str("sourceType")?;
    let name = params.opt_str("name");
    let browse = app
        .metadata
        .tmdb_metadata_service
        .fetch_entity_browse(kind, entity_id, &source_type, name.as_deref())
        .await
        .ok_or_else(|| BridgeError::failed("Company details are unavailable"))?;
    let header = &browse.header;
    let rails: Vec<Value> = browse
        .rails
        .iter()
        .map(|rail| {
            let items: Vec<Value> = rail.items.iter().map(|i| app.watch.watched_bridge.media_json(i)).collect();
            json!({
                "mediaType": rail.media_type.value(),
                "railType": rail.rail_type.value(),
                "currentPage": rail.current_page,
                "hasMore": rail.has_more,
                "items": items,
            })
        })
        .collect();
    Ok(json!({
        "header": {
            "id": header.id,
            "kind": header.kind.route_value(),
            "name": header.name,
            "logo": header.logo,
            "originCountry": header.origin_country,
            "secondaryLabel": header.secondary_label,
            "description": header.description,
        },
        "rails": rails,
    }))
}

async fn entity_page(app: &Arc<App>, params: &Params) -> BridgeResult {
    let kind = TmdbEntityKind::from_route_value(&params.str("kind")?);
    let media_type = params.str("mediaType")?;
    let media_type = [TmdbEntityMediaType::Movie, TmdbEntityMediaType::Tv]
        .into_iter()
        .find(|m| m.value() == media_type)
        .ok_or_else(|| BridgeError::failed("mediaType must be movie or tv"))?;
    let rail_type = params.str("railType")?;
    let rail_type = [TmdbEntityRailType::Popular, TmdbEntityRailType::TopRated, TmdbEntityRailType::Recent]
        .into_iter()
        .find(|r| r.value() == rail_type)
        .ok_or_else(|| BridgeError::failed("Unknown entity rail type"))?;
    let page = params.i64("page")? as i32;
    if page <= 0 {
        return Err(BridgeError::failed("page must be positive"));
    }
    let entity_id = params.i64("entityId")? as i32;
    let language =
        normalize_tmdb_language(Some(&app.metadata.tmdb_settings_repository.snapshot().language));
    let result = app
        .metadata
        .tmdb_metadata_service
        .fetch_entity_rail_page(kind, entity_id, media_type, rail_type, &language, page)
        .await;
    let items: Vec<Value> = result.items.iter().map(|i| app.watch.watched_bridge.media_json(i)).collect();
    Ok(json!({ "page": page, "hasMore": result.has_more, "items": items }))
}

fn person_json(person: &MetaPerson) -> Value {
    json!({ "name": person.name, "role": person.role, "photo": person.photo, "tmdbId": person.tmdb_id })
}

fn trailer_json(trailer: &MetaTrailer) -> Value {
    json!({
        "id": trailer.id,
        "key": trailer.key,
        "name": trailer.name,
        "type": trailer.type_,
        "seasonNumber": trailer.season_number,
        "displayName": trailer.display_name,
        "youtubeUrl": trailer.youtube_playback_url(),
    })
}

fn video_json(video: &MetaVideo) -> Value {
    json!({
        "id": video.id,
        "title": video.title,
        "released": video.released,
        "available": video.available,
        "thumbnail": video.thumbnail,
        "seasonPoster": video.season_poster,
        "season": video.season,
        "episode": video.episode,
        "overview": video.overview,
        "runtime": video.runtime,
        "rating": video.rating,
    })
}

async fn shuffle(app: &Arc<App>, method: &str, params: &Params) -> BridgeResult {
    let repository = &app.content.episode_shuffle_repository;
    repository.ensure_loaded();
    app.watch.watched_repository.ensure_loaded();
    app.watch.watch_progress_repository.ensure_loaded();
    let meta = require_meta(app, &params.str("type")?, &params.str("id")?).await?;
    let profile_id = app.account.profile_repository.active_profile_id();
    let saved = repository.ui_state.with(|s| s.settings(&meta.id, &meta.type_));
    let include_watched = params.opt_bool("includeWatched").unwrap_or(saved.include_watched);
    if method == "details.shuffle.save" {
        if !repository.ui_state.with(|s| s.available) {
            return Err(BridgeError::failed("Enable episode shuffle in Details settings first"));
        }
        let settings =
            EpisodeShuffleSettings { enabled: params.opt_bool("enabled").unwrap_or(true), include_watched };
        if !repository.save(&meta.id, settings, profile_id) {
            return Err(BridgeError::failed("Shuffle settings could not be saved"));
        }
    }
    let watched_keys = app.watch.watched_repository.ui_state.with(|s| s.watched_keys.clone());
    let watched = watched_shuffle_episodes(&meta.id, &meta.type_, &meta.videos, &watched_keys);
    let progress = app
        .watch
        .watch_progress_repository
        .ui_state
        .with(|s| shuffle_episode_progress(&meta.id, &s.entries));
    let today = CurrentDateProvider::today_iso_date();
    let picker = RandomEpisodePicker::new(&meta.id, &meta.videos, &watched, &progress, &today);
    let selected = if method == "details.shuffle.pick" {
        if params.opt_bool("reroll").unwrap_or(false) {
            repository.shuffle.clear_selection(profile_id, &meta.id, ShuffleSurface::Detail);
        }
        repository.shuffle.select(
            profile_id,
            &meta.id,
            &meta.videos,
            include_watched,
            &watched,
            &progress,
            ShuffleSurface::Detail,
            None,
            0,
        )
    } else {
        None
    };
    let settings_repository = &app.content.meta_screen_settings_repository;
    settings_repository.ensure_loaded();
    let blur = settings_repository.ui_state.with(|s| s.blur_unwatched_episodes);
    let series = ["series", "tv", "show", "tvshow"].contains(&meta.type_.to_lowercase().as_str());
    let is_watched = selected.as_ref().is_some_and(|v| picker.is_watched(v));
    let resume = selected.as_ref().is_some_and(|v| {
        let key = v.season.zip(v.episode);
        key.and_then(|k| progress.get(&k)).is_some_and(|p| p.is_resumable())
    });
    Ok(json!({
        "available": repository.ui_state.with(|s| s.available) && series,
        "enabled": repository.ui_state.with(|s| s.settings(&meta.id, &meta.type_).enabled),
        "includeWatched": include_watched,
        "allCount": picker.count(true),
        "unwatchedCount": picker.count(false),
        "episode": selected.as_ref().map(video_json),
        "watched": is_watched,
        "hideArtwork": selected.is_some() && blur && !is_watched,
        "resume": resume,
    }))
}

// ------------------------------------------------------------------------------------ RandomPickBridge.kt
// The `random.pick` method itself is registered by the runtime area, which calls these.

const PICKABLE_TYPES: [&str; 2] = ["movie", "series"];

/// A catalog that can be read without first choosing a genre or typing a search.
#[derive(Clone, Debug, PartialEq)]
pub struct PickableCatalog {
    pub manifest_url: String,
    pub type_: String,
    pub catalog_id: String,
}

pub fn pickable_catalogs(addons: &[ManagedAddon], type_: Option<&str>) -> Vec<PickableCatalog> {
    addons
        .iter()
        .flat_map(|addon| {
            addon
                .manifest
                .iter()
                .flat_map(|m| m.catalogs.iter())
                .filter(move |c| {
                    PICKABLE_TYPES.contains(&c.type_.as_str())
                        && type_.map_or(true, |t| c.type_ == t)
                        && !c.extra.iter().any(|e| e.is_required)
                })
                .map(move |c| PickableCatalog {
                    manifest_url: addon.manifest_url.clone(),
                    type_: c.type_.clone(),
                    catalog_id: c.id.clone(),
                })
        })
        .collect()
}

/// One random title: up to 5 random catalogs are read until one has a title that was not shown yet.
/// A catalog that fails to load is skipped.
pub async fn pick_random_title(core: &Arc<Core>, catalogs: &[PickableCatalog], shown: &HashSet<String>) -> Option<MetaPreview> {
    let mut order = catalogs.to_vec();
    order.shuffle(&mut rand::thread_rng());
    for catalog in order.into_iter().take(5) {
        let page = crate::home::catalog::fetch_catalog_page(
            core,
            &catalog.manifest_url,
            &catalog.type_,
            &catalog.catalog_id,
            None,
            None,
            None,
            None,
            false,
        )
        .await;
        let Ok(page) = page else { continue };
        let fresh: Vec<&MetaPreview> = page
            .items
            .iter()
            .filter(|i| {
                PICKABLE_TYPES.contains(&i.r#type.as_str()) && !shown.contains(&format!("{}:{}", i.r#type, i.id))
            })
            .collect();
        if let Some(picked) = fresh.choose(&mut rand::thread_rng()) {
            return Some((*picked).clone());
        }
    }
    None
}
