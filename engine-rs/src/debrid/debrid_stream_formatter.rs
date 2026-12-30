//! Port of DebridStreamFormatter.kt.
use once_cell::sync::Lazy;
use regex::Regex;

use super::debrid_stream_presentation::{is_managed, DebridStreamFacts, DebridStreamMetadata};
use super::debrid_stream_template_engine::{DebridStreamTemplateEngine, TemplateValue, TemplateValues};
use super::*;
use crate::streams::{StreamClientResolve, StreamClientResolveParsed, StreamDebridCacheState, StreamItem};

static WHITESPACE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[ \t\n\x0B\x0C\r]+").expect("fixed pattern"));

#[derive(Default)]
pub struct DebridStreamFormatter {
    engine: DebridStreamTemplateEngine,
}

fn lines(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n").split(['\n', '\r']).map(|l| l.trim().to_string()).collect()
}

impl DebridStreamFormatter {
    /// `facts` are the ones computed while filtering; without them they are computed here.
    pub fn format(&self, stream: &StreamItem, settings: &DebridSettings, facts: Option<&DebridStreamFacts>) -> StreamItem {
        if !is_managed(stream) {
            return stream.clone();
        }
        let computed;
        let facts = match facts {
            Some(facts) => facts,
            None => {
                computed = DebridStreamMetadata::facts(stream, &DebridStreamMetadata::effective_preferences(settings));
                &computed
            }
        };
        let values = build_values(stream, facts);
        let joined = lines(&self.engine.render(&settings.stream_name_template, &values)).join(" ");
        let name = WHITESPACE.replace_all(&joined, " ").trim().to_string();
        let description = lines(&self.engine.render(&settings.stream_description_template, &values))
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();

        let mut out = stream.clone();
        out.name = if name.is_empty() {
            stream.name.clone().or_else(|| Some(DebridProviders::display_name(service_id(stream))))
        } else {
            Some(name)
        };
        out.description = if description.is_empty() {
            stream.description.clone().or_else(|| stream.title.clone())
        } else {
            Some(description)
        };
        out
    }
}

fn text(value: Option<&str>) -> TemplateValue {
    value.map(|v| TemplateValue::Text(v.to_string())).unwrap_or(TemplateValue::Null)
}
fn int(value: Option<i64>) -> TemplateValue {
    value.map(TemplateValue::Int).unwrap_or(TemplateValue::Null)
}
fn bytes(value: Option<i64>) -> TemplateValue {
    value.map(TemplateValue::Bytes).unwrap_or(TemplateValue::Null)
}
fn texts<S: AsRef<str>>(values: impl IntoIterator<Item = S>) -> TemplateValue {
    TemplateValue::List(values.into_iter().map(|v| TemplateValue::Text(v.as_ref().to_string())).collect())
}
fn known(labels: impl IntoIterator<Item = &'static str>) -> TemplateValue {
    texts(labels.into_iter().filter(|l| !l.eq_ignore_ascii_case("Unknown")))
}

fn build_values(stream: &StreamItem, facts: &DebridStreamFacts) -> TemplateValues {
    let resolve = stream.client_resolve.as_ref();
    let raw = resolve.and_then(|r| r.stream.as_ref()).and_then(|s| s.raw.as_ref());
    let parsed = raw.and_then(|r| r.parsed.as_ref());
    let seasons: Vec<i32> = parsed.map(|p| p.seasons.clone()).unwrap_or_default();
    let episodes: Vec<i32> = parsed.map(|p| p.episodes.clone()).unwrap_or_default();
    let season = resolve.and_then(|r| r.season).or_else(|| seasons.first().copied());
    let episode = resolve.and_then(|r| r.episode).or_else(|| episodes.first().copied());
    let edition = parsed.and_then(|p| p.edition.clone()).or_else(|| build_edition(parsed));
    let badges: Vec<&str> = stream.badges.iter().map(|b| b.name.as_str()).collect();
    let languages: Vec<String> = match parsed.map(|p| p.languages.clone()).filter(|l| !l.is_empty()) {
        Some(languages) => languages,
        None => facts.languages.iter().map(|l| l.code().to_string()).collect(),
    };
    let ints = |values: &[i32]| TemplateValue::List(values.iter().map(|v| TemplateValue::Int(*v as i64)).collect());

    TemplateValues::from([
        ("stream.title", text(parsed.and_then(|p| p.parsed_title.as_deref()).or_else(|| resolve.and_then(|r| r.title.as_deref())).or(stream.title.as_deref()))),
        ("stream.year", int(parsed.and_then(|p| p.year).map(i64::from))),
        ("stream.season", int(season.map(i64::from))),
        ("stream.episode", int(episode.map(i64::from))),
        ("stream.seasons", ints(&seasons)),
        ("stream.episodes", ints(&episodes)),
        ("stream.seasonEpisode", texts(season_episode_list(season, episode, &seasons, &episodes))),
        ("stream.formattedEpisodes", TemplateValue::Text(episodes.iter().map(|e| format!("E{}", two_digits(*e))).collect::<Vec<_>>().join(" | "))),
        ("stream.formattedSeasons", TemplateValue::Text(seasons.iter().map(|s| format!("S{}", two_digits(*s))).collect::<Vec<_>>().join(" | "))),
        ("stream.resolution", text((facts.resolution != DebridStreamResolution::UNKNOWN).then(|| facts.resolution.label()))),
        ("stream.library", TemplateValue::Bool(false)),
        ("stream.quality", text((facts.quality != DebridStreamQuality::UNKNOWN).then(|| facts.quality.label()))),
        ("stream.visualTags", known(facts.visual_tags.iter().map(|t| t.label()))),
        ("stream.audioTags", known(facts.audio_tags.iter().map(|t| t.label()))),
        ("stream.audioChannels", known(facts.audio_channels.iter().map(|t| t.label()))),
        ("stream.languageEmojis", texts(languages.iter().map(|l| language_emoji(l)))),
        ("stream.languages", texts(&languages)),
        ("stream.size", bytes(facts.size)),
        ("stream.folderSize", bytes(raw.and_then(|r| r.folder_size))),
        ("stream.encode", text((facts.encode != DebridStreamEncode::UNKNOWN).then(|| facts.encode.label()))),
        ("stream.indexer", text(raw.and_then(|r| r.indexer.as_deref().or(r.tracker.as_deref())).or(stream.source_name.as_deref()))),
        ("stream.network", text(parsed.and_then(|p| p.network.as_deref()).or_else(|| raw.and_then(|r| r.network.as_deref())))),
        ("stream.releaseGroup", text(Some(facts.release_group.as_str()).filter(|g| !g.trim().is_empty()))),
        ("stream.duration", int(parsed.and_then(|p| p.duration))),
        ("stream.edition", text(edition.as_deref())),
        ("stream.filename", text(
            raw.and_then(|r| r.filename.as_deref())
                .or_else(|| resolve.and_then(|r| r.filename.as_deref()))
                .or(stream.behavior_hints.filename.as_deref())
                .or_else(|| stream.debrid_cache_status.as_ref().and_then(|s| s.cached_name.as_deref())),
        )),
        ("stream.regexMatched", texts(&badges)),
        ("stream.rseMatched", texts(&badges)),
        ("stream.type", TemplateValue::Text(stream_type(stream, resolve))),
        ("service.cached", service_cached(stream, resolve).map(TemplateValue::Bool).unwrap_or(TemplateValue::Null)),
        ("service.shortName", TemplateValue::Text(DebridProviders::short_name(service_id(stream)))),
        ("service.name", TemplateValue::Text(DebridProviders::display_name(service_id(stream)))),
        ("addon.name", TemplateValue::Text(stream.addon_name.clone())),
    ])
}

fn service_id(stream: &StreamItem) -> Option<&str> {
    stream
        .debrid_cache_status
        .as_ref()
        .map(|s| s.provider_id.as_str())
        .or_else(|| stream.client_resolve.as_ref().and_then(|r| r.service.as_deref()))
}

fn service_cached(stream: &StreamItem, resolve: Option<&StreamClientResolve>) -> Option<bool> {
    match stream.debrid_cache_status.as_ref().map(|s| s.state) {
        Some(StreamDebridCacheState::CACHED) => Some(true),
        Some(StreamDebridCacheState::NOT_CACHED) => Some(false),
        _ => resolve.and_then(|r| r.is_cached),
    }
}

fn stream_type(stream: &StreamItem, resolve: Option<&StreamClientResolve>) -> String {
    let kind = resolve.and_then(|r| r.type_.as_deref());
    if stream.debrid_cache_status.is_some() || kind.is_some_and(|k| k.eq_ignore_ascii_case("debrid")) {
        "Debrid".to_string()
    } else if kind.is_some_and(|k| k.eq_ignore_ascii_case("torrent")) {
        "p2p".to_string()
    } else {
        kind.unwrap_or_default().to_string()
    }
}

fn build_edition(parsed: Option<&StreamClientResolveParsed>) -> Option<String> {
    let parsed = parsed?;
    let words: Vec<&str> = [
        (parsed.extended, "extended"),
        (parsed.theatrical, "theatrical"),
        (parsed.remastered, "remastered"),
        (parsed.unrated, "unrated"),
    ]
    .into_iter()
    .filter(|(flag, _)| *flag == Some(true))
    .map(|(_, word)| word)
    .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

fn season_episode_list(season: Option<i32>, episode: Option<i32>, seasons: &[i32], episodes: &[i32]) -> Vec<String> {
    if let (Some(s), Some(e)) = (season, episode) {
        return vec![format!("S{}E{}", two_digits(s), two_digits(e))];
    }
    if seasons.is_empty() || episodes.is_empty() {
        return Vec::new();
    }
    seasons
        .iter()
        .flat_map(|s| episodes.iter().map(move |e| format!("S{}E{}", two_digits(*s), two_digits(*e))))
        .collect()
}

fn two_digits(value: i32) -> String {
    format!("{:0>2}", value.to_string())
}

fn language_emoji(language: &str) -> String {
    let code = match language.to_lowercase().as_str() {
        "en" | "eng" | "english" => "GB",
        "hi" | "hin" | "hindi" | "ml" | "mal" | "malayalam" | "ta" | "tam" | "tamil" | "te" | "tel" | "telugu" | "kn" | "kan" | "kannada" => "IN",
        "ja" | "jpn" | "japanese" => "JP",
        "ko" | "kor" | "korean" => "KR",
        "fr" | "fre" | "fra" | "french" => "FR",
        "es" | "spa" | "spanish" => "ES",
        "de" | "ger" | "deu" | "german" => "DE",
        "it" | "ita" | "italian" => "IT",
        "la" | "latino" => "MX",
        "pt" | "por" | "portuguese" => "PT",
        "pl" | "pol" | "polish" => "PL",
        "cs" | "cze" | "czech" => "CZ",
        "zh" | "chi" | "chinese" => "CN",
        "hu" | "hun" | "hungarian" => "HU",
        "he" | "heb" | "hebrew" => "IL",
        "ru" | "rus" | "russian" => "RU",
        "uk" | "ukr" | "ukrainian" => "UA",
        "ar" | "ara" | "arabic" => "SA",
        "tr" | "tur" | "turkish" => "TR",
        "nl" | "dut" | "dutch" => "NL",
        "sv" | "swe" | "swedish" => "SE",
        "no" | "nor" | "norwegian" => "NO",
        "da" | "dan" | "danish" => "DK",
        "fi" | "fin" | "finnish" => "FI",
        "el" | "gre" | "greek" => "GR",
        "ro" | "rum" | "romanian" => "RO",
        "th" | "tha" | "thai" => "TH",
        "vi" | "vie" | "vietnamese" => "VN",
        "id" | "ind" | "indonesian" => "ID",
        "multi" => "Multi",
        _ => return language.to_string(),
    };
    code.to_string()
}
