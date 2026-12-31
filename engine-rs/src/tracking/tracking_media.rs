//! Port of features/tracking/TrackingMedia.kt (interfaces only).
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrackingMediaKind { Movie, Show, Anime }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TrackingExternalIds {
    pub imdb: Option<String>,
    pub tmdb: Option<i64>,
    pub tvdb: Option<String>,
    pub trakt: Option<i64>,
    pub simkl: Option<i64>,
    pub mal: Option<i64>,
    pub anidb: Option<i64>,
    pub anilist: Option<i64>,
    pub kitsu: Option<i64>,
    pub mdblist: Option<String>,
}

impl TrackingExternalIds {
    pub fn has_any(&self) -> bool {
        let filled = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
        filled(&self.imdb) || self.tmdb.is_some() || filled(&self.tvdb) || self.trakt.is_some() || self.simkl.is_some()
            || self.mal.is_some() || self.anidb.is_some() || self.anilist.is_some() || self.kitsu.is_some() || filled(&self.mdblist)
    }
    pub fn merge_missing(&self, other: &TrackingExternalIds) -> TrackingExternalIds {
        let keep = |v: &Option<String>, o: &Option<String>| v.clone().filter(|s| !s.trim().is_empty()).or_else(|| o.clone());
        TrackingExternalIds {
            imdb: keep(&self.imdb, &other.imdb),
            tmdb: self.tmdb.or(other.tmdb),
            tvdb: keep(&self.tvdb, &other.tvdb),
            trakt: self.trakt.or(other.trakt),
            simkl: self.simkl.or(other.simkl),
            mal: self.mal.or(other.mal),
            anidb: self.anidb.or(other.anidb),
            anilist: self.anilist.or(other.anilist),
            kitsu: self.kitsu.or(other.kitsu),
            mdblist: self.mdblist.clone().or_else(|| other.mdblist.clone()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackingEpisode {
    #[serde(default)] pub season: Option<i32>,
    pub number: i32,
    #[serde(default)] pub title: Option<String>,
    #[serde(default)] pub tmdb_id: Option<i64>,
    #[serde(default)] pub tvdb_id: Option<i64>,
    #[serde(default)] pub uses_tvdb_season_mapping: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackingCatalogReference {
    pub content_id: String,
    pub content_type: String,
    #[serde(default)] pub video_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackingMediaReference {
    pub kind: TrackingMediaKind,
    #[serde(default)] pub title: Option<String>,
    #[serde(default)] pub year: Option<i32>,
    #[serde(default)] pub ids: TrackingExternalIds,
    #[serde(default)] pub episode: Option<TrackingEpisode>,
    #[serde(default)] pub catalog: Option<TrackingCatalogReference>,
    #[serde(default)] pub poster_url: Option<String>,
}

impl TrackingMediaReference {
    pub fn has_resolvable_identity(&self) -> bool {
        self.ids.has_any() || self.title.as_deref().is_some_and(|t| !t.trim().is_empty())
    }
    pub fn stable_key(&self) -> String {
        let kind = match self.kind {
            TrackingMediaKind::Movie => "movie",
            TrackingMediaKind::Show => "show",
            TrackingMediaKind::Anime => "anime",
        };
        let ids = &self.ids;
        let id = ids.simkl.map(|v| format!("simkl:{v}"))
            .or_else(|| ids.imdb.as_ref().map(|v| format!("imdb:{v}")))
            .or_else(|| ids.tmdb.map(|v| format!("tmdb:{v}")))
            .or_else(|| ids.tvdb.as_ref().map(|v| format!("tvdb:{v}")))
            .or_else(|| ids.trakt.map(|v| format!("trakt:{v}")))
            .or_else(|| ids.mal.map(|v| format!("mal:{v}")))
            .or_else(|| ids.anidb.map(|v| format!("anidb:{v}")))
            .or_else(|| ids.anilist.map(|v| format!("anilist:{v}")))
            .or_else(|| ids.kitsu.map(|v| format!("kitsu:{v}")))
            .or_else(|| ids.mdblist.as_ref().map(|v| format!("mdblist:{v}")))
            .unwrap_or_else(|| {
                format!("title:{}:{}", self.title.as_deref().unwrap_or("").trim().to_lowercase(), self.year.unwrap_or(0))
            });
        format!("{kind}:{id}")
    }
}

/// Parses the canonical IDs Nuvio receives from addons and tracker-backed lists.
/// An unprefixed number retains its legacy Trakt meaning; it is never guessed to be a Simkl ID.
pub fn parse_tracking_external_ids(raw_value: Option<&str>) -> TrackingExternalIds {
    let mut ids = TrackingExternalIds::default();
    let Some(raw) = raw_value.filter(|r| !r.trim().is_empty()) else { return ids };
    let full = raw.trim();
    if full.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("tt")) {
        ids.imdb = Some(full.split(':').next().unwrap_or(full).to_string());
        return ids;
    }
    let (prefix, rest) = match full.split_once(':') {
        Some((p, r)) => (p.to_lowercase(), r),
        None => (full.to_lowercase(), ""),
    };
    let value = rest.split(':').next().unwrap_or("").trim();
    let text = || (!value.is_empty()).then(|| value.to_string());
    let number = || value.parse::<i64>().ok();
    match prefix.as_str() {
        "imdb" => ids.imdb = text(),
        "tmdb" => ids.tmdb = number(),
        "tvdb" => ids.tvdb = text(),
        "trakt" => ids.trakt = number(),
        "simkl" => ids.simkl = number(),
        "mal" => ids.mal = number(),
        "anidb" => ids.anidb = number(),
        "anilist" => ids.anilist = number(),
        "kitsu" => ids.kitsu = number(),
        "mdblist" => ids.mdblist = text(),
        _ => ids.trakt = full.parse::<i64>().ok(),
    }
    ids
}

pub fn tracking_media_kind(content_type: &str, ids: &TrackingExternalIds) -> TrackingMediaKind {
    let normalized = content_type.trim().to_lowercase();
    let has_anime_ids = ids.mal.is_some() || ids.anidb.is_some() || ids.anilist.is_some() || ids.kitsu.is_some();
    if has_anime_ids || normalized == "anime" {
        TrackingMediaKind::Anime
    } else if normalized == "movie" || normalized == "film" {
        TrackingMediaKind::Movie
    } else {
        TrackingMediaKind::Show
    }
}

/// Kotlin `Regex("(19|20)\\d{2}")`, first match.
pub fn extract_tracking_year(value: Option<&str>) -> Option<i32> {
    value?.as_bytes().windows(4).find_map(|w| {
        let digits = w.iter().all(u8::is_ascii_digit);
        (digits && (&w[..2] == b"19" || &w[..2] == b"20")).then(|| w.iter().fold(0, |n, d| n * 10 + i32::from(d - b'0')))
    })
}

/// Mirrors Kotlin `buildTrackingMediaReference` (parameter order kept).
#[allow(clippy::too_many_arguments)]
pub fn build_tracking_media_reference(
    content_type: &str,
    parent_meta_id: &str,
    video_id: Option<&str>,
    title: Option<&str>,
    release_info: Option<&str>,
    season_number: Option<i32>,
    episode_number: Option<i32>,
    episode_title: Option<&str>,
) -> TrackingMediaReference {
    let ids = parse_tracking_external_ids(Some(parent_meta_id)).merge_missing(&parse_tracking_external_ids(video_id));
    TrackingMediaReference {
        kind: tracking_media_kind(content_type, &ids),
        title: title.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string),
        year: extract_tracking_year(release_info),
        ids,
        episode: episode_number.map(|number| TrackingEpisode {
            season: season_number,
            number,
            title: episode_title.map(str::to_string),
            tmdb_id: None,
            tvdb_id: None,
            uses_tvdb_season_mapping: false,
        }),
        catalog: Some(TrackingCatalogReference {
            content_id: parent_meta_id.trim().to_string(),
            content_type: content_type.trim().to_string(),
            video_id: video_id.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string),
        }),
        poster_url: None,
    }
}

/// Kotlin `TrackingMediaTest`.
#[cfg(test)]
mod tests {
    use super::*;

    fn parse(value: &str) -> TrackingExternalIds { parse_tracking_external_ids(Some(value)) }

    #[test]
    fn addon_ids_parse_without_guessing_a_simkl_id() {
        assert_eq!(parse("tt1520211:1:2").imdb.as_deref(), Some("tt1520211"));
        assert_eq!(parse("tmdb:1399:1:2").tmdb, Some(1399));
        assert_eq!(parse("tvdb:153021").tvdb.as_deref(), Some("153021"));
        assert_eq!(parse("simkl:2090").simkl, Some(2090));
        assert_eq!(parse("mal:16498").mal, Some(16498));
        let numeric = parse("42");
        assert_eq!((numeric.trakt, numeric.simkl), (Some(42), None));
    }

    #[test]
    fn ids_merge_and_anime_is_told_from_them() {
        let ids = TrackingExternalIds { imdb: Some("tt2560140".into()), ..Default::default() }
            .merge_missing(&TrackingExternalIds { tmdb: Some(1429), mal: Some(16498), ..Default::default() });
        assert_eq!(ids.imdb.as_deref(), Some("tt2560140"));
        assert_eq!((ids.tmdb, ids.mal), (Some(1429), Some(16498)));
        assert!(ids.has_any());
        assert_eq!(tracking_media_kind("series", &ids), TrackingMediaKind::Anime);
        assert_eq!(tracking_media_kind("film", &TrackingExternalIds::default()), TrackingMediaKind::Movie);
        assert!(!TrackingExternalIds::default().has_any());
    }

    #[test]
    fn playback_media_falls_back_to_the_video_id() {
        let media = build_tracking_media_reference(
            "series", "addon_specific_identifier", Some("tt4574334:2:7"), Some("Stranger Things"),
            Some("2016\u{2013}"), Some(2), Some(7), Some("The Lost Sister"),
        );
        assert_eq!(media.ids.imdb.as_deref(), Some("tt4574334"));
        assert_eq!(media.kind, TrackingMediaKind::Show);
        assert_eq!(media.year, Some(2016));
        assert_eq!(media.episode.as_ref().map(|e| (e.season, e.number)), Some((Some(2), 7)));
        let catalog = media.catalog.expect("catalog");
        assert_eq!(catalog.content_id, "addon_specific_identifier");
        assert_eq!(catalog.content_type, "series");
        assert_eq!(catalog.video_id.as_deref(), Some("tt4574334:2:7"));
    }
}
