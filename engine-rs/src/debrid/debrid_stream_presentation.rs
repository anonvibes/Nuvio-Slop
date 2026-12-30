//! Port of DebridStreamPresentation.kt (formatter, template engine and language detector live in
//! their own files).
use std::cmp::Ordering;
use std::collections::HashMap;

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;

use super::debrid_stream_formatter::DebridStreamFormatter;
use super::debrid_stream_language_detector::{DebridLanguageDetection, DebridStreamLanguageDetector};
use super::*;
use crate::streams::{AddonStreamGroup, StreamDebridCacheState, StreamItem, StreamTitlePreference};

/// Kotlin `object DebridStreamPresentation`.
pub struct DebridStreamPresentation;
impl DebridStreamPresentation {
    pub fn apply(groups: &[AddonStreamGroup], settings: &DebridSettings, content_title: Option<&str>) -> Vec<AddonStreamGroup> {
        let prefer = settings.stream_preferences.prefer_matching_release_titles;
        let regroup = |group: &AddonStreamGroup, streams: &[StreamItem]| AddonStreamGroup {
            streams: StreamTitlePreference::order(streams, content_title, prefer),
            ..group.clone()
        };
        if !settings.can_resolve_playable_links() {
            return groups.iter().map(|g| regroup(g, &g.streams)).collect();
        }
        let formatter = DebridStreamFormatter::default();
        groups
            .iter()
            .map(|group| {
                let visible: Vec<StreamItem> = group
                    .streams
                    .iter()
                    .filter(|s| !is_inactive_resolver_stream(s, settings) && !is_uncached_debrid_stream(s))
                    .cloned()
                    .collect();
                let debrid: Vec<StreamItem> = visible.iter().filter(|s| is_managed(s)).cloned().collect();
                if debrid.is_empty() {
                    return regroup(group, &visible);
                }
                let mut presented: Vec<StreamItem> = Self::apply_preferences_with_facts(&debrid, settings, content_title)
                    .into_iter()
                    .map(|(stream, facts)| formatter.format(&stream, settings, Some(&facts)))
                    .collect();
                presented.extend(visible.into_iter().filter(|s| !is_managed(s)));
                regroup(group, &presented)
            })
            .collect()
    }

    pub fn is_managed_debrid_stream(stream: &StreamItem) -> bool {
        is_managed(stream)
    }

    pub fn apply_preferences(streams: &[StreamItem], settings: &DebridSettings, content_title: Option<&str>) -> Vec<StreamItem> {
        Self::apply_preferences_with_facts(streams, settings, content_title).into_iter().map(|p| p.0).collect()
    }

    /// Same as `apply_preferences`, but keeps each stream's facts so callers don't recompute them.
    pub fn apply_preferences_with_facts(
        streams: &[StreamItem],
        settings: &DebridSettings,
        content_title: Option<&str>,
    ) -> Vec<(StreamItem, DebridStreamFacts)> {
        let preferences = DebridStreamMetadata::effective_preferences(settings);
        let mut matched: Vec<(StreamItem, DebridStreamFacts)> = streams
            .iter()
            .map(|s| (s.clone(), DebridStreamMetadata::facts(s, &preferences)))
            .filter(|(_, facts)| matches_filters(facts, &preferences))
            .collect();
        if sorts_results(&preferences) {
            matched.sort_by(|left, right| automatic_order(&left.1, &right.1));
        }
        let ordered: Vec<StreamItem> = matched.iter().map(|p| p.0.clone()).collect();
        let title_ordered = StreamTitlePreference::order(&ordered, content_title, preferences.prefer_matching_release_titles);
        let with_facts = title_ordered
            .into_iter()
            .filter_map(|stream| {
                let facts = matched.iter().find(|p| p.0 == stream)?.1.clone();
                Some((stream, facts))
            })
            .collect();
        apply_limits(with_facts, &preferences)
    }
}

pub fn is_managed(stream: &StreamItem) -> bool {
    stream.is_addon_debrid_candidate()
        && (stream.is_direct_debrid_stream()
            || (stream.is_torrent_stream()
                && stream.debrid_cache_status.as_ref().is_some_and(|status| {
                    supports_cache_check(Some(&status.provider_id)) && status.state != StreamDebridCacheState::CHECKING
                })))
}

fn supports_cache_check(provider_id: Option<&str>) -> bool {
    DebridProviders::by_id(provider_id).is_some_and(|p| p.supports(DebridProviderCapability::LocalTorrentCacheCheck))
}

fn is_uncached_debrid_stream(stream: &StreamItem) -> bool {
    stream.is_installed_addon_stream()
        && stream.debrid_cache_status.as_ref().is_some_and(|status| {
            supports_cache_check(Some(&status.provider_id)) && status.state == StreamDebridCacheState::NOT_CACHED
        })
}

fn is_inactive_resolver_stream(stream: &StreamItem, settings: &DebridSettings) -> bool {
    let service = stream.client_resolve.as_ref().and_then(|r| r.service.as_deref());
    let Some(stream_provider) = DebridProviders::by_id(service).map(|p| p.id) else { return false };
    let Some(active) = settings.active_resolver_provider_id() else { return false };
    stream.is_direct_debrid_stream() && stream_provider != active
}

fn apply_limits(
    streams: Vec<(StreamItem, DebridStreamFacts)>,
    preferences: &DebridStreamPreferences,
) -> Vec<(StreamItem, DebridStreamFacts)> {
    let mut resolutions: HashMap<DebridStreamResolution, i32> = HashMap::new();
    let mut qualities: HashMap<DebridStreamQuality, i32> = HashMap::new();
    let mut result = Vec::new();
    for stream in streams {
        if preferences.max_results > 0 && result.len() >= preferences.max_results as usize {
            break;
        }
        if preferences.max_per_resolution > 0
            && resolutions.get(&stream.1.resolution).copied().unwrap_or(0) >= preferences.max_per_resolution
        {
            continue;
        }
        if preferences.max_per_quality > 0
            && qualities.get(&stream.1.quality).copied().unwrap_or(0) >= preferences.max_per_quality
        {
            continue;
        }
        *resolutions.entry(stream.1.resolution).or_insert(0) += 1;
        *qualities.entry(stream.1.quality).or_insert(0) += 1;
        result.push(stream);
    }
    result
}

fn matches_filters(f: &DebridStreamFacts, p: &DebridStreamPreferences) -> bool {
    if !p.required_resolutions.is_empty() && !p.required_resolutions.contains(&f.resolution) { return false; }
    if p.excluded_resolutions.contains(&f.resolution) { return false; }
    if !p.required_qualities.is_empty() && !p.required_qualities.contains(&f.quality) { return false; }
    if p.excluded_qualities.contains(&f.quality) { return false; }
    if !p.required_visual_tags.is_empty() && !f.visual_tags.iter().any(|t| p.required_visual_tags.contains(t)) { return false; }
    if f.visual_tags.iter().any(|t| p.excluded_visual_tags.contains(t)) { return false; }
    if !p.required_audio_tags.is_empty() && !f.audio_tags.iter().any(|t| p.required_audio_tags.contains(t)) { return false; }
    if f.audio_tags.iter().any(|t| p.excluded_audio_tags.contains(t)) { return false; }
    if !p.required_audio_channels.is_empty() && !f.audio_channels.iter().any(|t| p.required_audio_channels.contains(t)) { return false; }
    if f.audio_channels.iter().any(|t| p.excluded_audio_channels.contains(t)) { return false; }
    if !p.required_encodes.is_empty() && !p.required_encodes.contains(&f.encode) { return false; }
    if p.excluded_encodes.contains(&f.encode) { return false; }
    if !p.required_languages.is_empty() && !f.match_languages.iter().any(|l| p.required_languages.contains(l)) { return false; }
    let excluded_all = if f.languages.is_empty() {
        p.excluded_languages.contains(&DebridStreamLanguage::UNKNOWN)
    } else {
        f.languages.iter().all(|l| p.excluded_languages.contains(l))
    };
    if excluded_all { return false; }
    let group = f.release_group.to_lowercase();
    if !p.required_release_groups.is_empty() && !p.required_release_groups.iter().any(|g| g.to_lowercase() == group) { return false; }
    if p.excluded_release_groups.iter().any(|g| g.to_lowercase() == group) { return false; }
    if let Some(size) = f.size {
        if p.size_min_gb > 0 && size < gigabytes(p.size_min_gb) { return false; }
        if p.size_max_gb > 0 && size > gigabytes(p.size_max_gb) { return false; }
    }
    true
}

fn gigabytes(value: i32) -> i64 {
    value as i64 * 1_000_000_000
}

/// Sorting kicks in once the user customizes any "Preferred ..." rule. A sort profile saved before
/// the "Sort results" setting was hidden also opts in, but its shape is ignored.
fn sorts_results(p: &DebridStreamPreferences) -> bool {
    let d = DebridStreamPreferences::default();
    !p.sort_criteria.is_empty()
        || !p.preferred_languages.is_empty()
        || p.preferred_resolutions != d.preferred_resolutions
        || p.preferred_qualities != d.preferred_qualities
        || p.preferred_visual_tags != d.preferred_visual_tags
        || p.preferred_audio_tags != d.preferred_audio_tags
        || p.preferred_audio_channels != d.preferred_audio_channels
        || p.preferred_encodes != d.preferred_encodes
}

/// Foreign-only streams sink first, then highest quality wins. An explicit preferred-language tag
/// only breaks ties.
fn automatic_order(a: &DebridStreamFacts, b: &DebridStreamFacts) -> Ordering {
    let key = |f: &DebridStreamFacts| {
        (f.language_group, f.resolution_rank, f.quality_rank, f.visual_rank, f.audio_rank, f.channel_rank, f.encode_rank, f.language_rank)
    };
    key(a).cmp(&key(b)).then_with(|| b.size.unwrap_or(0).cmp(&a.size.unwrap_or(0)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct DebridStreamFacts {
    pub resolution: DebridStreamResolution,
    pub quality: DebridStreamQuality,
    pub visual_tags: Vec<DebridStreamVisualTag>,
    pub audio_tags: Vec<DebridStreamAudioTag>,
    pub audio_channels: Vec<DebridStreamAudioChannel>,
    pub encode: DebridStreamEncode,
    /// Audio languages actually named by the stream; shown by the formatter.
    pub languages: Vec<DebridStreamLanguage>,
    /// `languages` plus what untagged / multi-audio streams are assumed to carry.
    pub match_languages: Vec<DebridStreamLanguage>,
    pub release_group: String,
    pub size: Option<i64>,
    pub resolution_rank: usize,
    pub quality_rank: usize,
    pub visual_rank: usize,
    pub audio_rank: usize,
    pub channel_rank: usize,
    pub encode_rank: usize,
    /// 0 when the stream matches a preferred language (or none are set), 1 when foreign-only.
    pub language_group: i32,
    pub language_rank: usize,
}

fn fixed(pattern: &str) -> Regex {
    Regex::new(pattern).expect("fixed pattern")
}

fn resolution_regex(tokens: &str) -> Regex {
    fixed(&format!("(^|[^a-z0-9])({tokens})([^a-z0-9]|$)"))
}

static DOLBY_VISION: Lazy<Regex> = Lazy::new(|| fixed(r"(^|[^a-z0-9])(dv|dovi|dolby[ ._-]?vision)([^a-z0-9]|$)"));
static HDR: Lazy<Regex> = Lazy::new(|| fixed(r"(^|[^a-z0-9])(hdr|hdr10|hdr10plus|hdr10\+|hlg)([^a-z0-9]|$)"));
// A group closes the release name: before a video extension, a [tag] or the end of the line.
// (Kotlin uses a lookahead; what is consumed here never holds another "-group".)
static RELEASE_GROUP: Lazy<Regex> =
    Lazy::new(|| fixed(r"(?i)-([a-z0-9]{2,25})(?:\.(?:mkv|mp4|avi|m4v|m2ts|ts)\b|[ \t]*(?:\[|\n|$))"));
static NON_ALPHANUMERIC_RUN: Lazy<Regex> = Lazy::new(|| fixed("[^a-z0-9]+"));
static TOKEN_REGEXES: Lazy<Mutex<HashMap<String, Regex>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static RESOLUTION_TOKENS: Lazy<Vec<(Regex, DebridStreamResolution)>> = Lazy::new(|| {
    use DebridStreamResolution as R;
    [
        ("2160p?", R::P2160),
        ("1440p?", R::P1440),
        ("1080p?", R::P1080),
        ("720p?", R::P720),
        ("576p?", R::P576),
        ("480p?", R::P480),
        ("360p?", R::P360),
        // Words come after pixel counts: "1080p UHD BluRay" is a 1080p file.
        ("4k|uhd", R::P2160),
        ("2k", R::P1440),
        ("fhd", R::P1080),
        ("hd", R::P720),
        ("sd", R::P480),
    ]
    .into_iter()
    .map(|(token, resolution)| (resolution_regex(token), resolution))
    .collect()
});

/// The text must already be lowercase.
fn has_token(text: &str, token: &str) -> bool {
    let regex = TOKEN_REGEXES
        .lock()
        .entry(token.to_string())
        .or_insert_with(|| resolution_regex(&regex::escape(&token.to_lowercase())))
        .clone();
    regex.is_match(text)
}

pub struct DebridStreamMetadata;
impl DebridStreamMetadata {
    pub fn effective_preferences(settings: &DebridSettings) -> DebridStreamPreferences {
        let default = DebridStreamPreferences::default();
        if settings.stream_preferences != default {
            return settings.stream_preferences.normalized();
        }
        if settings.stream_max_results == 0
            && settings.stream_sort_mode == DebridStreamSortMode::DEFAULT
            && settings.stream_minimum_quality == DebridStreamMinimumQuality::ANY
            && settings.stream_dolby_vision_filter == DebridStreamFeatureFilter::ANY
            && settings.stream_hdr_filter == DebridStreamFeatureFilter::ANY
            && settings.stream_codec_filter == DebridStreamCodecFilter::ANY
        {
            return default;
        }
        let mut preferences = DebridStreamPreferences {
            max_results: settings.stream_max_results,
            sort_criteria: sort_criteria_for_legacy_mode(settings.stream_sort_mode),
            required_resolutions: resolutions_for_minimum_quality(settings.stream_minimum_quality),
            ..default
        };
        let mut apply = |filter: DebridStreamFeatureFilter, tags: &[DebridStreamVisualTag]| match filter {
            DebridStreamFeatureFilter::ANY => {}
            DebridStreamFeatureFilter::EXCLUDE => preferences.excluded_visual_tags.extend_from_slice(tags),
            DebridStreamFeatureFilter::ONLY => preferences.required_visual_tags.extend_from_slice(tags),
        };
        apply(settings.stream_dolby_vision_filter, &dolby_vision_tags());
        apply(settings.stream_hdr_filter, &hdr_tags());
        // As in Kotlin, "any codec" returns without normalizing.
        match settings.stream_codec_filter {
            DebridStreamCodecFilter::ANY => preferences,
            filter => {
                preferences.required_encodes = vec![match filter {
                    DebridStreamCodecFilter::H264 => DebridStreamEncode::AVC,
                    DebridStreamCodecFilter::HEVC => DebridStreamEncode::HEVC,
                    _ => DebridStreamEncode::AV1,
                }];
                preferences.normalized()
            }
        }
    }

    pub fn facts(stream: &StreamItem, preferences: &DebridStreamPreferences) -> DebridStreamFacts {
        let parsed = stream
            .client_resolve
            .as_ref()
            .and_then(|r| r.stream.as_ref())
            .and_then(|s| s.raw.as_ref())
            .and_then(|r| r.parsed.as_ref());
        let search = stream_text_sources(stream).join(" ").to_lowercase();
        let parsed_quality = parsed.and_then(|p| p.quality.as_deref());
        let resolution = [parsed.and_then(|p| p.resolution.as_deref()), parsed_quality, Some(search.as_str())]
            .into_iter()
            .find_map(resolution_value)
            .unwrap_or(DebridStreamResolution::UNKNOWN);
        let quality = stream_quality(parsed_quality, &search);
        let visual_tags = stream_visual_tags(parsed.map(|p| p.hdr.as_slice()).unwrap_or(&[]), &search);
        let audio_tags = stream_audio_tags(parsed.map(|p| p.audio.as_slice()).unwrap_or(&[]), &search);
        let audio_channels = stream_audio_channels(parsed.map(|p| p.channels.as_slice()).unwrap_or(&[]), &search);
        let encode = stream_encode(parsed.and_then(|p| p.codec.as_deref()), &search);
        let detection = DebridStreamLanguageDetector::detect(
            &language_text_sources(stream),
            parsed.map(|p| p.languages.as_slice()).unwrap_or(&[]),
        );
        let match_languages = implied_languages(&detection);
        let language_rank = language_rank(&detection, &match_languages, &preferences.preferred_languages);
        let release_group = parsed
            .and_then(|p| p.group.clone())
            .filter(|g| !g.trim().is_empty())
            .unwrap_or_else(|| release_group_from_text(&stream_text_sources(stream)));
        DebridStreamFacts {
            resolution_rank: rank(&resolution, &preferences.preferred_resolutions),
            quality_rank: rank(&quality, &preferences.preferred_qualities),
            visual_rank: rank_any(&visual_tags, &preferences.preferred_visual_tags),
            audio_rank: rank_any(&audio_tags, &preferences.preferred_audio_tags),
            channel_rank: rank_any(&audio_channels, &preferences.preferred_audio_channels),
            encode_rank: rank(&encode, &preferences.preferred_encodes),
            language_group: if preferences.preferred_languages.is_empty() || language_rank != usize::MAX { 0 } else { 1 },
            language_rank,
            resolution,
            quality,
            visual_tags,
            audio_tags,
            audio_channels,
            encode,
            languages: detection.audio,
            match_languages,
            release_group,
            size: stream_size(stream),
        }
    }
}

/// Untagged releases are almost always English, and multi/dual audio usually includes it.
fn implied_languages(detection: &DebridLanguageDetection) -> Vec<DebridStreamLanguage> {
    use DebridStreamLanguage as L;
    if detection.audio.is_empty() && detection.untagged_is_foreign {
        vec![L::UNKNOWN]
    } else if detection.audio.is_empty() {
        vec![L::EN, L::UNKNOWN]
    } else {
        let mut out = detection.audio.clone();
        if detection.audio.contains(&L::MULTI) {
            out.push(L::EN);
        }
        out
    }
}

/// Explicitly tagged matches rank first, then multi-audio, then untagged streams, each tier ordered
/// by the user's preferred list.
fn language_rank(detection: &DebridLanguageDetection, matched: &[DebridStreamLanguage], preferred: &[DebridStreamLanguage]) -> usize {
    if preferred.is_empty() {
        return usize::MAX;
    }
    let multi: &[DebridStreamLanguage] =
        if detection.audio.contains(&DebridStreamLanguage::MULTI) { &[DebridStreamLanguage::EN] } else { &[] };
    let untagged: &[DebridStreamLanguage] = if detection.audio.is_empty() { matched } else { &[] };
    for (tier, values) in [detection.audio.as_slice(), multi, untagged].into_iter().enumerate() {
        if let Some(best) = values.iter().filter_map(|v| preferred.iter().position(|p| p == v)).min() {
            return tier * preferred.len() + best;
        }
    }
    usize::MAX
}

fn resolution_value(value: Option<&str>) -> Option<DebridStreamResolution> {
    let normalized = value.unwrap_or("").to_lowercase();
    RESOLUTION_TOKENS.iter().find(|(regex, _)| regex.is_match(&normalized)).map(|(_, r)| *r)
}

fn stream_quality(parsed_quality: Option<&str>, search: &str) -> DebridStreamQuality {
    use DebridStreamQuality as Q;
    let text = [parsed_quality, Some(search)].into_iter().flatten().collect::<Vec<_>>().join(" ").to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if any(&["remux"]) { Q::BLURAY_REMUX }
    else if any(&["blu-ray", "bluray", "bdrip", "brrip"]) { Q::BLURAY }
    else if any(&["web-dl", "webdl"]) { Q::WEB_DL }
    else if any(&["webrip", "web-rip"]) { Q::WEBRIP }
    else if any(&["hdrip"]) { Q::HDRIP }
    else if any(&["hd-rip", "hcrip"]) { Q::HD_RIP }
    else if any(&["dvdrip"]) { Q::DVDRIP }
    else if any(&["hdtv"]) { Q::HDTV }
    else if has_token(&text, "cam") { Q::CAM }
    else if has_token(&text, "ts") { Q::TS }
    else if has_token(&text, "tc") { Q::TC }
    else if has_token(&text, "scr") { Q::SCR }
    else if has_token(&text, "web") { Q::WEB_DL }
    else { Q::UNKNOWN }
}

fn joined(parsed: &[String], search: &str) -> String {
    parsed.iter().map(String::as_str).chain([search]).collect::<Vec<_>>().join(" ").to_lowercase()
}

fn stream_visual_tags(parsed_hdr: &[String], search: &str) -> Vec<DebridStreamVisualTag> {
    use DebridStreamVisualTag as V;
    let text = joined(parsed_hdr, search);
    let mut tags = Vec::new();
    let dv = DOLBY_VISION.is_match(search);
    let hdr = HDR.is_match(search);
    let mut add = |condition: bool, tag: V| {
        if condition && !tags.contains(&tag) {
            tags.push(tag);
        }
    };
    add(dv && hdr, V::HDR_DV);
    add(dv && !hdr, V::DV_ONLY);
    add(hdr && !dv, V::HDR_ONLY);
    add(text.contains("hdr10+") || text.contains("hdr10plus"), V::HDR10_PLUS);
    add(text.contains("hdr10"), V::HDR10);
    add(dv, V::DV);
    add(hdr, V::HDR);
    add(has_token(&text, "hlg"), V::HLG);
    add(text.contains("10bit") || text.contains("10 bit"), V::TEN_BIT);
    add(has_token(&text, "3d"), V::THREE_D);
    add(has_token(&text, "imax"), V::IMAX);
    add(has_token(&text, "ai"), V::AI);
    add(has_token(&text, "sdr"), V::SDR);
    add(text.contains("h-ou"), V::H_OU);
    add(text.contains("h-sbs"), V::H_SBS);
    if tags.is_empty() { vec![V::UNKNOWN] } else { tags }
}

fn stream_audio_tags(parsed_audio: &[String], search: &str) -> Vec<DebridStreamAudioTag> {
    use DebridStreamAudioTag as A;
    let text = joined(parsed_audio, search);
    let mut tags = Vec::new();
    let mut add = |condition: bool, tag: A| {
        if condition {
            tags.push(tag);
        }
    };
    add(has_token(&text, "atmos"), A::ATMOS);
    let plus_names = ["dd+", "eac3", "e-ac-3", "dolby digital plus"];
    add(text.contains("ddp") || plus_names.iter().any(|n| text.contains(n)), A::DD_PLUS);
    let without_plus = plus_names.iter().fold(text.clone(), |remaining, name| remaining.replace(name, " "));
    add(has_token(&without_plus, "dd") || without_plus.contains("ac3") || without_plus.contains("dolby digital"), A::DD);
    add(text.contains("dts:x") || text.contains("dtsx"), A::DTS_X);
    add(text.contains("dts-hd ma") || text.contains("dtshd ma"), A::DTS_HD_MA);
    add(text.contains("dts-hd") || text.contains("dtshd"), A::DTS_HD);
    add(text.contains("dts-es") || text.contains("dtses"), A::DTS_ES);
    add(has_token(&text, "dts"), A::DTS);
    add(text.contains("truehd") || text.contains("true hd"), A::TRUEHD);
    add(has_token(&text, "opus"), A::OPUS);
    add(has_token(&text, "flac"), A::FLAC);
    add(has_token(&text, "aac"), A::AAC);
    if tags.is_empty() { vec![A::UNKNOWN] } else { tags }
}

fn stream_audio_channels(parsed_channels: &[String], search: &str) -> Vec<DebridStreamAudioChannel> {
    use DebridStreamAudioChannel as C;
    let text = joined(parsed_channels, search);
    let mut channels = Vec::new();
    if has_token(&text, "7.1") { channels.push(C::CH_7_1); }
    if has_token(&text, "6.1") { channels.push(C::CH_6_1); }
    if has_token(&text, "5.1") || has_token(&text, "6ch") { channels.push(C::CH_5_1); }
    if has_token(&text, "2.0") { channels.push(C::CH_2_0); }
    if channels.is_empty() { vec![C::UNKNOWN] } else { channels }
}

fn stream_encode(parsed_codec: Option<&str>, search: &str) -> DebridStreamEncode {
    use DebridStreamEncode as E;
    let text = [parsed_codec, Some(search)].into_iter().flatten().collect::<Vec<_>>().join(" ").to_lowercase();
    let any = |tokens: &[&str]| tokens.iter().any(|t| has_token(&text, t));
    if any(&["av1"]) { E::AV1 }
    else if any(&["hevc", "h265", "x265"]) { E::HEVC }
    else if any(&["avc", "h264", "x264"]) { E::AVC }
    else if any(&["xvid"]) { E::XVID }
    else if any(&["divx"]) { E::DIVX }
    else { E::UNKNOWN }
}

fn release_group_from_text(sources: &[String]) -> String {
    sources
        .iter()
        .flat_map(|s| RELEASE_GROUP.captures_iter(s))
        .filter_map(|c| c.get(1).map(|m| m.as_str()))
        .find(|group| !["dl", "rip", "ray", "hd"].contains(&group.to_lowercase().as_str()))
        .unwrap_or("")
        .to_string()
}

fn rank<T: PartialEq>(value: &T, preferred: &[T]) -> usize {
    preferred.iter().position(|p| p == value).unwrap_or(usize::MAX)
}

fn rank_any<T: PartialEq>(values: &[T], preferred: &[T]) -> usize {
    values.iter().map(|v| rank(v, preferred)).min().unwrap_or(usize::MAX)
}

fn stream_size(stream: &StreamItem) -> Option<i64> {
    stream
        .client_resolve
        .as_ref()
        .and_then(|r| r.stream.as_ref())
        .and_then(|s| s.raw.as_ref())
        .and_then(|r| r.size)
        .or(stream.behavior_hints.video_size)
        .or_else(|| stream.debrid_cache_status.as_ref().and_then(|s| s.cached_size))
}

/// Strip a known media title once per source, preserving case for the detector.
fn language_text_sources(stream: &StreamItem) -> Vec<String> {
    let resolve = stream.client_resolve.as_ref();
    let parsed_title = resolve
        .and_then(|r| r.stream.as_ref())
        .and_then(|s| s.raw.as_ref())
        .and_then(|r| r.parsed.as_ref())
        .and_then(|p| p.parsed_title.as_deref());
    let mut patterns: Vec<String> = Vec::new();
    for title in [parsed_title, resolve.and_then(|r| r.title.as_deref())].into_iter().flatten() {
        let lower = title.to_lowercase();
        let words: Vec<String> = NON_ALPHANUMERIC_RUN.split(&lower).filter(|w| !w.is_empty()).map(regex::escape).collect();
        if words.is_empty() {
            continue;
        }
        let pattern = format!("(?i)(^|[^a-z0-9]){}([^a-z0-9]|$)", words.join("[^a-z0-9]+"));
        if !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    patterns.sort_by_key(|p| std::cmp::Reverse(p.len()));
    let titles: Vec<Regex> = patterns.iter().filter_map(|p| Regex::new(p).ok()).collect();
    stream_text_sources(stream)
        .into_iter()
        // Group 2 is Kotlin's lookahead: put it back.
        .map(|text| titles.iter().fold(text, |remaining, regex| regex.replacen(&remaining, 1, " ${2}").into_owned()))
        .collect()
}

/// Case is preserved: language detection relies on it ("DE" vs "de").
fn stream_text_sources(stream: &StreamItem) -> Vec<String> {
    let resolve = stream.client_resolve.as_ref();
    let raw = resolve.and_then(|r| r.stream.as_ref()).and_then(|s| s.raw.as_ref());
    let parsed = raw.and_then(|r| r.parsed.as_ref());
    [
        stream.name.clone(),
        stream.title.clone(),
        stream.description.clone(),
        stream.behavior_hints.filename.clone(),
        stream.debrid_cache_status.as_ref().and_then(|s| s.cached_name.clone()),
        resolve.and_then(|r| r.torrent_name.clone()),
        resolve.and_then(|r| r.filename.clone()),
        raw.and_then(|r| r.torrent_name.clone()),
        raw.and_then(|r| r.filename.clone()),
        parsed.and_then(|p| p.resolution.clone()),
        parsed.and_then(|p| p.quality.clone()),
        parsed.and_then(|p| p.codec.clone()),
        parsed.map(|p| p.hdr.join(" ")),
        parsed.map(|p| p.audio.join(" ")),
    ]
    .into_iter()
    .flatten()
    .collect()
}
