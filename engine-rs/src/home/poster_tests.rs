//! Ports of CustomPosterUrlResolverTest.kt and CustomPosterOverlayTest.kt.

use serde_json::json;

use super::*;

fn extract(id: &str) -> ContentIds {
    CustomPosterUrlResolver::extract_ids(id, None)
}

fn resolve(pattern: &str, ids: &ContentIds, content_type: &str) -> Option<String> {
    CustomPosterUrlResolver::resolve(pattern, ids, content_type, "poster")
}

const NATIVE: &str = "https://example.com/poster?id={id}&id_type={id_type}&type={type}";
const RPDB: &str = "https://api.ratingposterdb.com/t1-key/imdb/poster-default/{imdb_id}.jpg?fallback=true";
const UNIVERSAL_AIO: &str = "https://api.aioratings.com/KEY/{id_type}/poster-default/{typed_id}.jpg";

#[test]
fn extract_ids_parses_imdb_id() {
    let ids = extract("tt0137523");
    assert_eq!(ids.id, "tt0137523");
    assert_eq!(ids.imdb_id.as_deref(), Some("tt0137523"));
    assert_eq!(ids.tmdb_id, None);
}

#[test]
fn extract_ids_parses_tmdb_id() {
    let ids = extract("tmdb:1396");
    assert_eq!(ids.id, "tmdb:1396");
    assert_eq!(ids.tmdb_id.as_deref(), Some("1396"));
    assert_eq!(ids.imdb_id, None);
}

#[test]
fn extract_ids_parses_kitsu_id() {
    let ids = extract("kitsu:7442");
    assert_eq!(ids.id, "kitsu:7442");
    assert_eq!(ids.kitsu_id.as_deref(), Some("7442"));
    assert_eq!(ids.imdb_id, None);
    assert_eq!(ids.tmdb_id, None);
}

#[test]
fn extract_ids_parses_anilist_id() {
    assert_eq!(extract("anilist:21").anilist_id.as_deref(), Some("21"));
}

#[test]
fn extract_ids_parses_mal_id() {
    assert_eq!(extract("mal:1535").mal_id.as_deref(), Some("1535"));
}

#[test]
fn extract_ids_uses_explicit_imdb_id_over_parsed() {
    let ids = CustomPosterUrlResolver::extract_ids("tmdb:1396", Some("tt0903747"));
    assert_eq!(ids.id, "tmdb:1396");
    assert_eq!(ids.tmdb_id.as_deref(), Some("1396"));
    assert_eq!(ids.imdb_id.as_deref(), Some("tt0903747"));
}

#[test]
fn extract_ids_explicit_imdb_id_fills_when_stremio_id_is_not_imdb() {
    let ids = CustomPosterUrlResolver::extract_ids("kitsu:7442", Some("tt0137523"));
    assert_eq!(ids.kitsu_id.as_deref(), Some("7442"));
    assert_eq!(ids.imdb_id.as_deref(), Some("tt0137523"));
}

#[test]
fn resolve_nuvio_native_pattern_with_imdb_id() {
    let url = resolve(NATIVE, &extract("tt0137523"), "movie");
    assert_eq!(url.as_deref(), Some("https://example.com/poster?id=tt0137523&id_type=imdb&type=movie"));
}

#[test]
fn resolve_nuvio_native_pattern_with_tmdb_id() {
    let url = resolve(NATIVE, &extract("tmdb:1396"), "series");
    assert_eq!(url.as_deref(), Some("https://example.com/poster?id=tmdb:1396&id_type=tmdb&type=series"));
}

#[test]
fn resolve_nuvio_native_pattern_with_kitsu_id() {
    let url = resolve(NATIVE, &extract("kitsu:7442"), "series");
    assert_eq!(url.as_deref(), Some("https://example.com/poster?id=kitsu:7442&id_type=kitsu&type=series"));
}

#[test]
fn resolve_rpdb_pattern_with_imdb_id() {
    let url = resolve(RPDB, &extract("tt0137523"), "movie");
    assert_eq!(
        url.as_deref(),
        Some("https://api.ratingposterdb.com/t1-key/imdb/poster-default/tt0137523.jpg?fallback=true")
    );
}

#[test]
fn resolve_rpdb_pattern_falls_back_to_tmdb_when_imdb_id_missing() {
    let url = resolve(RPDB, &extract("tmdb:1396"), "series");
    assert_eq!(
        url.as_deref(),
        Some("https://api.ratingposterdb.com/t1-key/tmdb/poster-default/series-1396.jpg?fallback=true")
    );
}

#[test]
fn resolve_rpdb_pattern_falls_back_to_tvdb_when_imdb_and_tmdb_missing() {
    let ids = ContentIds { id: "tvdb:81189".into(), tvdb_id: Some("81189".into()), ..Default::default() };
    assert_eq!(
        resolve(RPDB, &ids, "series").as_deref(),
        Some("https://api.ratingposterdb.com/t1-key/tvdb/poster-default/series-81189.jpg?fallback=true")
    );
}

#[test]
fn resolve_rpdb_with_both_imdb_and_tmdb_prefers_imdb() {
    let ids = ContentIds {
        id: "tt0903747".into(),
        imdb_id: Some("tt0903747".into()),
        tmdb_id: Some("1396".into()),
        ..Default::default()
    };
    assert_eq!(
        resolve(RPDB, &ids, "series").as_deref(),
        Some("https://api.ratingposterdb.com/t1-key/imdb/poster-default/tt0903747.jpg?fallback=true")
    );
}

#[test]
fn resolve_aioratings_pattern_falls_back_to_tmdb() {
    let url = resolve(
        "https://api.aioratings.com/mykey/imdb/poster-default/{imdb_id}.jpg?fallback=true",
        &extract("tmdb:550"),
        "movie",
    );
    assert_eq!(
        url.as_deref(),
        Some("https://api.aioratings.com/mykey/tmdb/poster-default/movie-550.jpg?fallback=true")
    );
}

#[test]
fn resolve_better_posters_pattern_with_imdb_id() {
    let url = resolve("https://btttr.cc/poster/imdb/poster-default/{imdb_id}.jpg", &extract("tt0137523"), "movie");
    assert_eq!(url.as_deref(), Some("https://btttr.cc/poster/imdb/poster-default/tt0137523.jpg"));
}

#[test]
fn resolve_better_posters_falls_back_to_tmdb_when_imdb_id_missing() {
    let url = resolve("https://btttr.cc/poster/imdb/poster-default/{imdb_id}.jpg", &extract("tmdb:1396"), "series");
    assert_eq!(url.as_deref(), Some("https://btttr.cc/poster/tmdb/poster-default/series-1396.jpg"));
}

#[test]
fn resolve_posters_plus_pattern_with_tmdb_id() {
    let url = resolve(
        "https://postersplus.example.com/poster?tmdb_id={tmdb_id}&type={type}",
        &extract("tmdb:1396"),
        "series",
    );
    assert_eq!(url.as_deref(), Some("https://postersplus.example.com/poster?tmdb_id=1396&type=series"));
}

const PLUS_OPTIONAL: &str = "https://postersplus.example.com/poster?tmdb_id={tmdb_id}&imdb_id={imdb_id?}&type={type}";

#[test]
fn resolve_posters_plus_with_optional_imdb_id() {
    let ids = CustomPosterUrlResolver::extract_ids("tmdb:1396", Some("tt0903747"));
    assert_eq!(
        resolve(PLUS_OPTIONAL, &ids, "series").as_deref(),
        Some("https://postersplus.example.com/poster?tmdb_id=1396&imdb_id=tt0903747&type=series")
    );
}

#[test]
fn resolve_posters_plus_optional_imdb_id_resolves_to_empty_when_missing() {
    assert_eq!(
        resolve(PLUS_OPTIONAL, &extract("tmdb:1396"), "series").as_deref(),
        Some("https://postersplus.example.com/poster?tmdb_id=1396&imdb_id=&type=series")
    );
}

#[test]
fn resolve_posters_plus_returns_none_when_tmdb_id_missing() {
    let url = resolve(
        "https://postersplus.example.com/poster?tmdb_id={tmdb_id}&type={type}",
        &extract("tt0137523"),
        "movie",
    );
    assert_eq!(url, None);
}

#[test]
fn resolve_posters_plus_with_stremio_id_for_anime() {
    let url = resolve(
        "https://postersplus.example.com/poster?tmdb_id={tmdb_id?}&stremio_id={id}&type={type}",
        &extract("kitsu:7442"),
        "series",
    );
    assert_eq!(
        url.as_deref(),
        Some("https://postersplus.example.com/poster?tmdb_id=&stremio_id=kitsu:7442&type=series")
    );
}

#[test]
fn resolve_full_posters_plus_url_with_static_params() {
    let ids = ContentIds {
        id: "tmdb:1396".into(),
        tmdb_id: Some("1396".into()),
        imdb_id: Some("tt0903747".into()),
        ..Default::default()
    };
    let pattern = "https://postersplus.stremio.ru/poster?tmdb_id={tmdb_id}&imdb_id={imdb_id?}&type={type}&primary_client=stremio_tv_nuvio&fallback_to_imdb=true&movie_weights=letterboxd%3A0.99";
    assert_eq!(
        resolve(pattern, &ids, "series").as_deref(),
        Some("https://postersplus.stremio.ru/poster?tmdb_id=1396&imdb_id=tt0903747&type=series&primary_client=stremio_tv_nuvio&fallback_to_imdb=true&movie_weights=letterboxd%3A0.99")
    );
}

#[test]
fn resolve_pipe_picks_first_available_id() {
    let url = resolve(
        "https://example.com/poster?content_id={imdb_id|tmdb_id|kitsu_id}&type={type}",
        &extract("tt0137523"),
        "movie",
    );
    assert_eq!(url.as_deref(), Some("https://example.com/poster?content_id=tt0137523&type=movie"));
}

#[test]
fn resolve_pipe_skips_unavailable_and_picks_second() {
    let url = resolve(
        "https://example.com/poster?content_id={imdb_id|kitsu_id|tvdb_id}&type={type}",
        &extract("kitsu:7442"),
        "series",
    );
    assert_eq!(url.as_deref(), Some("https://example.com/poster?content_id=7442&type=series"));
}

#[test]
fn resolve_pipe_returns_none_when_no_declared_id_available() {
    let url = resolve(
        "https://example.com/poster?content_id={imdb_id|kitsu_id}&type={type}",
        &extract("tmdb:1396"),
        "series",
    );
    assert_eq!(url, None);
}

#[test]
fn resolve_pipe_with_shape() {
    let url = CustomPosterUrlResolver::resolve(
        "https://example.com/art?id={imdb_id|tmdb_id}&type={type}&shape={shape}",
        &extract("tmdb:550"),
        "movie",
        "landscape",
    );
    assert_eq!(url.as_deref(), Some("https://example.com/art?id=550&type=movie&shape=landscape"));
}

#[test]
fn resolve_pipe_with_explicit_imdb_id_enrichment() {
    let ids = CustomPosterUrlResolver::extract_ids("tmdb:1396", Some("tt0903747"));
    let url = resolve("https://example.com/poster?content_id={imdb_id|tmdb_id}&type={type}", &ids, "series");
    assert_eq!(url.as_deref(), Some("https://example.com/poster?content_id=tt0903747&type=series"));
}

#[test]
fn resolve_typed_id_for_imdb_stays_as_is() {
    let url = resolve(UNIVERSAL_AIO, &extract("tt0137523"), "movie");
    assert_eq!(url.as_deref(), Some("https://api.aioratings.com/KEY/imdb/poster-default/tt0137523.jpg"));
}

#[test]
fn resolve_typed_id_for_tmdb_adds_movie_prefix() {
    let url = resolve(UNIVERSAL_AIO, &extract("tmdb:550"), "movie");
    assert_eq!(url.as_deref(), Some("https://api.aioratings.com/KEY/tmdb/poster-default/movie-550.jpg"));
}

#[test]
fn resolve_typed_id_for_tmdb_series_adds_series_prefix() {
    let url = resolve(UNIVERSAL_AIO, &extract("tmdb:1396"), "series");
    assert_eq!(url.as_deref(), Some("https://api.aioratings.com/KEY/tmdb/poster-default/series-1396.jpg"));
}

#[test]
fn resolve_typed_id_for_tvdb_adds_series_prefix() {
    let ids = ContentIds { id: "tvdb:81189".into(), tvdb_id: Some("81189".into()), ..Default::default() };
    assert_eq!(
        resolve(UNIVERSAL_AIO, &ids, "series").as_deref(),
        Some("https://api.aioratings.com/KEY/tvdb/poster-default/series-81189.jpg")
    );
}

#[test]
fn resolve_universal_aioratings_url_works_for_both_imdb_and_tmdb() {
    let pattern = "https://api.aioratings.com/KEY/{id_type}/poster-default/{typed_id}.jpg?fallback=true";
    assert_eq!(
        resolve(pattern, &extract("tt0137523"), "movie").as_deref(),
        Some("https://api.aioratings.com/KEY/imdb/poster-default/tt0137523.jpg?fallback=true")
    );
    assert_eq!(
        resolve(pattern, &extract("tmdb:1396"), "series").as_deref(),
        Some("https://api.aioratings.com/KEY/tmdb/poster-default/series-1396.jpg?fallback=true")
    );
}

#[test]
fn resolve_with_shape_placeholder_for_landscape() {
    let url = CustomPosterUrlResolver::resolve(
        "https://example.com/poster?id={id}&id_type={id_type}&type={type}&shape={shape}",
        &extract("tmdb:1396"),
        "series",
        "landscape",
    );
    assert_eq!(
        url.as_deref(),
        Some("https://example.com/poster?id=tmdb:1396&id_type=tmdb&type=series&shape=landscape")
    );
}

#[test]
fn resolve_shape_defaults_to_poster() {
    let url = resolve("https://example.com/poster?id={id}&shape={shape}", &extract("tt0137523"), "movie");
    assert_eq!(url.as_deref(), Some("https://example.com/poster?id=tt0137523&shape=poster"));
}

#[test]
fn resolve_optional_shape_placeholder() {
    let url = CustomPosterUrlResolver::resolve(
        "https://example.com/poster?id={id}&type={type}&shape={shape?}",
        &extract("tt0137523"),
        "movie",
        "square",
    );
    assert_eq!(url.as_deref(), Some("https://example.com/poster?id=tt0137523&type=movie&shape=square"));
}

#[test]
fn resolve_returns_none_for_blank_pattern() {
    let ids = extract("tt0137523");
    assert_eq!(resolve("", &ids, "movie"), None);
    assert_eq!(resolve("   ", &ids, "movie"), None);
}

#[test]
fn resolve_pattern_without_any_placeholders_returns_as_is() {
    let url = resolve("https://example.com/static-poster.jpg", &extract("tt0137523"), "movie");
    assert_eq!(url.as_deref(), Some("https://example.com/static-poster.jpg"));
}

#[test]
fn resolve_open_poster_db_backdrop_pattern_with_tmdb_type_prefix() {
    let ids = ContentIds {
        id: "tt0137523".into(),
        imdb_id: Some("tt0137523".into()),
        tmdb_id: Some("550".into()),
        ..Default::default()
    };
    assert_eq!(
        resolve("https://opdb.example.com/key123/tmdb/backdrop-default/{type}-{tmdb_id}.jpg", &ids, "movie").as_deref(),
        Some("https://opdb.example.com/key123/tmdb/backdrop-default/movie-550.jpg")
    );
}

// CustomPosterOverlayTest

const OVERLAY_RPDB: &str = "https://api.ratingposterdb.com/key/imdb/poster-default/{imdb_id}.jpg";
const OVERLAY_UNIVERSAL: &str = "https://example.com/{id_type}/poster-default/{typed_id}.jpg";
const SHAPED: &str = "https://example.com/{id_type}/{shape}/{typed_id}.jpg";
const ORIGINAL: &str = "https://original.com/poster.jpg";

fn item(id: &str, content_type: &str, poster: &str) -> MetaPreview {
    let mut item: MetaPreview =
        serde_json::from_value(json!({ "id": id, "type": content_type, "name": "Test" })).unwrap();
    item.poster = Some(poster.into());
    item
}

fn movie() -> MetaPreview {
    item("tt0137523", "movie", ORIGINAL)
}

#[test]
fn with_custom_poster_url_replaces_poster_and_preserves_raw_poster_url() {
    let result = with_custom_poster_url(&movie(), OVERLAY_RPDB);
    assert_eq!(
        result.poster.as_deref(),
        Some("https://api.ratingposterdb.com/key/imdb/poster-default/tt0137523.jpg")
    );
    assert_eq!(result.raw_poster_url.as_deref(), Some(ORIGINAL));
}

#[test]
fn with_custom_poster_url_blank_pattern_returns_unchanged() {
    let result = with_custom_poster_url(&movie(), "");
    assert_eq!(result.poster.as_deref(), Some(ORIGINAL));
    assert_eq!(result.raw_poster_url, None);
}

#[test]
fn with_custom_poster_url_unresolvable_id_returns_unchanged() {
    let result = with_custom_poster_url(&item("kitsu:7442", "series", ORIGINAL), OVERLAY_RPDB);
    assert_eq!(result.poster.as_deref(), Some(ORIGINAL));
    assert_eq!(result.raw_poster_url, None);
}

#[test]
fn with_custom_poster_url_shape_pattern_sets_landscape_poster() {
    let result = with_custom_poster_url(&movie(), SHAPED);
    assert_eq!(result.poster.as_deref(), Some("https://example.com/imdb/poster/tt0137523.jpg"));
    assert_eq!(result.landscape_poster.as_deref(), Some("https://example.com/imdb/landscape/tt0137523.jpg"));
    assert_eq!(result.raw_poster_url.as_deref(), Some(ORIGINAL));
}

#[test]
fn with_custom_poster_url_non_poster_shape_without_shape_placeholder_returns_unchanged() {
    let wide = MetaPreview { poster_shape: PosterShape::Landscape, ..movie() };
    assert_eq!(with_custom_poster_url(&wide, OVERLAY_RPDB).poster.as_deref(), Some(ORIGINAL));
}

#[test]
fn with_custom_poster_url_non_poster_shape_with_shape_placeholder_resolves() {
    let wide = MetaPreview { poster_shape: PosterShape::Landscape, ..movie() };
    assert_eq!(
        with_custom_poster_url(&wide, SHAPED).poster.as_deref(),
        Some("https://example.com/imdb/landscape/tt0137523.jpg")
    );
}

#[test]
fn reapply_custom_poster_url_restores_original_then_applies_new_pattern() {
    let mut card = item("tt0137523", "movie", "https://old-service.com/custom.jpg");
    card.raw_poster_url = Some(ORIGINAL.into());
    let result = reapply_custom_poster_url(&card, OVERLAY_UNIVERSAL);
    assert_eq!(result.poster.as_deref(), Some("https://example.com/imdb/poster-default/tt0137523.jpg"));
    assert_eq!(result.raw_poster_url.as_deref(), Some(ORIGINAL));
}

#[test]
fn reapply_custom_poster_url_blank_pattern_restores_original() {
    let mut card = item("tt0137523", "movie", "https://custom-service.com/custom.jpg");
    card.raw_poster_url = Some(ORIGINAL.into());
    assert_eq!(reapply_custom_poster_url(&card, "").poster.as_deref(), Some(ORIGINAL));
}

#[test]
fn reapply_custom_poster_url_no_raw_poster_url_applies_normally() {
    let result = reapply_custom_poster_url(&movie(), OVERLAY_UNIVERSAL);
    assert_eq!(result.poster.as_deref(), Some("https://example.com/imdb/poster-default/tt0137523.jpg"));
    assert_eq!(result.raw_poster_url.as_deref(), Some(ORIGINAL));
}

#[test]
fn reapply_custom_poster_url_keeps_addon_landscape_poster_without_shape_placeholder() {
    let mut card = movie();
    card.landscape_poster = Some("https://addon.com/landscape.jpg".into());
    let result = reapply_custom_poster_url(&with_custom_poster_url(&card, OVERLAY_RPDB), OVERLAY_RPDB);
    assert_eq!(result.landscape_poster.as_deref(), Some("https://addon.com/landscape.jpg"));
}

#[test]
fn reapply_custom_poster_url_blank_pattern_restores_addon_landscape_poster() {
    let mut card = movie();
    card.landscape_poster = Some("https://addon.com/landscape.jpg".into());
    let overlaid = with_custom_poster_url(&card, SHAPED);
    assert_eq!(overlaid.landscape_poster.as_deref(), Some("https://example.com/imdb/landscape/tt0137523.jpg"));

    let result = reapply_custom_poster_url(&overlaid, "");
    assert_eq!(result.poster.as_deref(), Some(ORIGINAL));
    assert_eq!(result.landscape_poster.as_deref(), Some("https://addon.com/landscape.jpg"));
}

#[test]
fn with_custom_poster_urls_applies_to_all_items() {
    let items = [
        item("tt0137523", "movie", "https://a.com/1.jpg"),
        item("tt0903747", "series", "https://a.com/2.jpg"),
    ];
    let result = with_custom_poster_urls(&items, OVERLAY_RPDB);
    assert_eq!(
        result[0].poster.as_deref(),
        Some("https://api.ratingposterdb.com/key/imdb/poster-default/tt0137523.jpg")
    );
    assert_eq!(
        result[1].poster.as_deref(),
        Some("https://api.ratingposterdb.com/key/imdb/poster-default/tt0903747.jpg")
    );
    assert_eq!(result[0].raw_poster_url.as_deref(), Some("https://a.com/1.jpg"));
    assert_eq!(result[1].raw_poster_url.as_deref(), Some("https://a.com/2.jpg"));
}

#[test]
fn with_custom_poster_urls_blank_pattern_returns_same_list() {
    let items = vec![item("tt0137523", "movie", "https://a.com/1.jpg")];
    assert_eq!(with_custom_poster_urls(&items, ""), items);
}
