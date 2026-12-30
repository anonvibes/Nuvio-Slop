//! Port of PlayerTrackSelection.kt and SubtitleSelectionModel.kt.

use std::collections::{HashMap, HashSet};

use crate::content::{enabled_addons, AddonResource, ManagedAddon};

use super::player_language_preferences::{
    available_language_options, infer_forced_subtitle_track, language_matches_preference, normalize_language_code,
    resolve_preferred_subtitle_language_targets, AudioLanguageOption, DeviceLanguagePreferences,
    SubtitleLanguageOption,
};
use super::player_settings_repository::PlayerSettingsUiState;
use super::player_track_preference_storage::{PersistedPlayerTrackPreference, PersistedSubtitleSelectionType};
use super::subtitle_audio_models::{AddonSubtitle, AudioTrack, SubtitleFormatBadge, SubtitleTrack};
use super::subtitle_text::SubtitleLanguageMatching as Matching;

pub const SUBTITLE_OFF_LANGUAGE_KEY: &str = "__off__";
pub const SUBTITLE_UNKNOWN_LANGUAGE_KEY: &str = "__unknown__";

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleLanguageItem {
    pub key: String,
    pub count: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubtitleOptionsRailEmptyContent {
    None,
    Loading,
    NoSubtitles,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SubtitleSelectionOption {
    BuiltIn(SubtitleTrack),
    Addon(AddonSubtitle),
}

impl SubtitleSelectionOption {
    pub fn id(&self) -> String {
        match self {
            Self::BuiltIn(track) => format!("internal:{}:{}", track.index, track.id),
            Self::Addon(s) => format!(
                "addon:{}:{}:{}",
                s.addon_name.as_deref().unwrap_or("null"),
                s.id,
                addon_selection_key(s)
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubtitleAutoSelectionMode {
    ForcedOnly,
    NormalOnly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleAutoSelectionPlan {
    pub targets: Vec<String>,
    pub mode: SubtitleAutoSelectionMode,
}

fn not_blank(value: Option<&str>) -> Option<&str> {
    value.filter(|v| !v.trim().is_empty())
}

fn trimmed_lower(value: Option<&str>) -> Option<String> {
    value.map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty())
}

fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub fn build_addon_subtitle_fetch_key(addons: &[ManagedAddon], type_: Option<&str>, video_id: Option<&str>) -> Option<String> {
    let type_ = not_blank(type_)?;
    let video_id = not_blank(video_id)?;
    let mut compatible: Vec<String> = enabled_addons(addons)
        .iter()
        .filter_map(|addon| {
            let manifest = addon.manifest.as_ref()?;
            manifest
                .resources
                .iter()
                .any(|r| is_compatible_subtitle_resource(r, type_, video_id))
                .then(|| format!("{}:{}", manifest.id, manifest.transport_url))
        })
        .collect();
    if compatible.is_empty() {
        return None;
    }
    compatible.sort();
    Some(format!("{type_}|{video_id}|{}", compatible.join("|")))
}

pub fn is_compatible_subtitle_resource(resource: &AddonResource, type_: &str, video_id: &str) -> bool {
    if !resource.name.eq_ignore_ascii_case("subtitles") && !resource.name.eq_ignore_ascii_case("subtitle") {
        return false;
    }
    let request_type = if type_.eq_ignore_ascii_case("tv") { "series" } else { type_ };
    let type_matches = resource.types.is_empty() || resource.types.iter().any(|t| eq_ignore_case(t, request_type));
    type_matches && (resource.id_prefixes.is_empty() || resource.id_prefixes.iter().any(|p| video_id.starts_with(p.as_str())))
}

fn distinct(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values.into_iter().filter(|v| seen.insert(v.clone())).collect()
}

pub fn resolve_subtitle_auto_selection_plan(
    selected_audio_track: Option<&AudioTrack>,
    preferred_audio_targets: &[String],
    preferred_subtitle_targets: &[String],
    use_forced_subtitles: bool,
) -> Option<SubtitleAutoSelectionPlan> {
    if use_forced_subtitles && selected_audio_track.is_none() {
        return None;
    }
    let subtitle_targets = distinct(
        preferred_subtitle_targets.iter().map(|t| Matching::normalize_language_code(t)).filter(|t| {
            !t.trim().is_empty()
                && t != SubtitleLanguageOption::NONE
                && t != SubtitleLanguageOption::FORCED
                && t != AudioLanguageOption::DEFAULT
        }),
    );
    let forced_target = match (use_forced_subtitles, selected_audio_track, subtitle_targets.first()) {
        (true, Some(audio), Some(primary)) => {
            audio_matches_subtitle_target_for_forced(audio, primary).then(|| primary.clone())
        }
        (true, Some(audio), None) => {
            if preferred_audio_targets.iter().any(|t| audio_track_matches_language(audio, t)) {
                selected_audio_language_target(audio)
            } else {
                None
            }
        }
        _ => None,
    };
    let mode = if forced_target.is_some() {
        SubtitleAutoSelectionMode::ForcedOnly
    } else {
        SubtitleAutoSelectionMode::NormalOnly
    };
    Some(SubtitleAutoSelectionPlan {
        targets: forced_target.map(|t| vec![t]).unwrap_or(subtitle_targets),
        mode,
    })
}

pub fn audio_matches_subtitle_target_for_forced(audio: &AudioTrack, target: &str) -> bool {
    if audio_track_matches_language(audio, target) {
        return true;
    }
    let normalized = Matching::normalize_language_code(target);
    let base = normalized.split('-').next().unwrap_or("").to_string();
    if base == normalized {
        return false;
    }
    let variant = Matching::detect_track_language_variant(audio.language.as_deref(), Some(&audio.label), Some(&audio.id));
    variant == base || variant == normalized
}

fn track_variant(track: &SubtitleTrack) -> String {
    Matching::detect_track_language_variant(track.language.as_deref(), Some(&track.label), Some(&track.id))
}

fn has_any_tag(track: &SubtitleTrack, tags: &[&str]) -> bool {
    Matching::subtitle_has_any_tag(Some(&track.label), track.language.as_deref(), Some(&track.id), tags)
}

/// Returns the position in `tracks`, or -1.
pub fn find_preferred_subtitle_track_index(
    tracks: &[SubtitleTrack],
    targets: &[String],
    mode: SubtitleAutoSelectionMode,
    selected_audio_track: Option<&AudioTrack>,
) -> i32 {
    for (position, target) in targets.iter().enumerate() {
        if mode == SubtitleAutoSelectionMode::ForcedOnly {
            let forced = find_best_forced_subtitle_track_index(tracks, target, selected_audio_track);
            if forced >= 0 {
                return forced;
            }
            if position == 0 {
                return -1;
            }
            continue;
        }
        let normalized = Matching::normalize_language_code(target);
        let candidates: Vec<usize> = (0..tracks.len())
            .filter(|&i| !tracks[i].is_forced && subtitle_track_matches_language(&tracks[i], target))
            .collect();
        if candidates.is_empty() {
            let regional = match normalized.as_str() {
                "pt-br" => Some(("pt", Matching::BRAZILIAN_TAGS, Matching::EUROPEAN_PT_TAGS)),
                "es-419" => Some(("es", Matching::LATINO_TAGS, Matching::CASTILIAN_TAGS)),
                _ => None,
            };
            if let Some((base, wanted, other)) = regional {
                let found = find_regional_in_generic_tracks(tracks, base, wanted, other);
                if found >= 0 {
                    return found;
                }
                if position == 0 {
                    return -1;
                }
            }
            continue;
        }
        if candidates.len() == 1 {
            if normalized == "pt" || normalized == "es" {
                let track = &tracks[candidates[0]];
                let variant = track_variant(track);
                if variant != normalized && Some(&variant) != track.language.as_ref().map(|l| l.to_lowercase()).as_ref() {
                    continue;
                }
            }
            return candidates[0] as i32;
        }
        return match normalized.as_str() {
            "pt-br" => break_regional_tie(tracks, &candidates, Matching::BRAZILIAN_TAGS, Matching::EUROPEAN_PT_TAGS, false),
            "pt" => break_regional_tie(tracks, &candidates, Matching::EUROPEAN_PT_TAGS, Matching::BRAZILIAN_TAGS, true),
            "es-419" => break_regional_tie(tracks, &candidates, Matching::LATINO_TAGS, Matching::CASTILIAN_TAGS, false),
            "es" => break_regional_tie(tracks, &candidates, Matching::CASTILIAN_TAGS, Matching::LATINO_TAGS, true),
            _ => candidates[0] as i32,
        };
    }
    -1
}

pub fn find_best_forced_subtitle_track_index(
    tracks: &[SubtitleTrack],
    target: &str,
    selected_audio_track: Option<&AudioTrack>,
) -> i32 {
    let Some(audio) = selected_audio_track else { return -1 };
    let direct = tracks.iter().position(|t| {
        t.is_forced
            && subtitle_track_matches_language(t, target)
            && subtitle_track_matches_selected_audio_language(t, audio)
    });
    if let Some(index) = direct {
        return index as i32;
    }
    let normalized = Matching::normalize_language_code(target);
    if normalized == "pt-br" || normalized == "es-419" {
        return tracks
            .iter()
            .position(|t| {
                t.is_forced
                    && subtitle_track_matches_selected_audio_language(t, audio)
                    && track_variant(t) == normalized
            })
            .map_or(-1, |i| i as i32);
    }
    -1
}

pub fn subtitle_track_matches_language(track: &SubtitleTrack, target: &str) -> bool {
    Matching::track_matches_language(Some(&track.label), track.language.as_deref(), Some(&track.id), target)
}

pub fn audio_track_matches_language(track: &AudioTrack, target: &str) -> bool {
    Matching::track_matches_language(Some(&track.label), track.language.as_deref(), Some(&track.id), target)
}

pub fn selected_audio_language_target(track: &AudioTrack) -> Option<String> {
    if let Some(language) = track.language.as_deref() {
        if !language.trim().is_empty() && !language.eq_ignore_ascii_case("und") {
            return Some(language.to_string());
        }
    }
    let text = format!("{} {}", track.label, track.id).to_lowercase();
    available_language_options().into_iter().find_map(|option| {
        let name = Matching::language_code_to_name(&option.code);
        (Matching::language_code_appears_in_haystack(&text, &option.code.to_lowercase())
            || (!name.trim().is_empty() && text.contains(&name)))
        .then_some(option.code)
    })
}

pub fn subtitle_track_matches_selected_audio_language(track: &SubtitleTrack, audio: &AudioTrack) -> bool {
    if let Some(language) = selected_audio_language_target(audio) {
        if subtitle_track_matches_language(track, &language) {
            return true;
        }
    }
    audio_names_language(audio, track.language.as_deref())
}

fn audio_names_language(audio: &AudioTrack, subtitle_language: Option<&str>) -> bool {
    let name = subtitle_language
        .filter(|l| !l.trim().is_empty() && !l.eq_ignore_ascii_case("und"))
        .map(Matching::language_code_to_name);
    let text = [Some(audio.label.as_str()), audio.language.as_deref(), Some(audio.id.as_str())]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    name.is_some_and(|n| !n.trim().is_empty() && text.contains(&n))
}

pub fn addon_subtitle_is_forced(subtitle: &AddonSubtitle) -> bool {
    [Some(subtitle.id.as_str()), Some(subtitle.url.as_str()), subtitle.addon_name.as_deref()]
        .into_iter()
        .flatten()
        .any(|v| v.to_lowercase().contains("forced"))
}

pub fn addon_subtitle_matches_language(subtitle: &AddonSubtitle, target: &str) -> bool {
    if Matching::matches_language_code(Some(&subtitle.language), target) {
        return true;
    }
    let normalized = Matching::normalize_language_code(target);
    let name = Matching::language_code_to_name(target);
    let text = [
        Some(subtitle.language.as_str()),
        Some(subtitle.id.as_str()),
        Some(subtitle.url.as_str()),
        subtitle.addon_name.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase();
    Matching::language_code_appears_in_haystack(&text, &normalized)
        || (!name.trim().is_empty() && text.contains(&name))
}

pub fn addon_subtitle_matches_selected_audio_language(subtitle: &AddonSubtitle, audio: &AudioTrack) -> bool {
    if let Some(language) = selected_audio_language_target(audio) {
        if addon_subtitle_matches_language(subtitle, &language) {
            return true;
        }
    }
    audio_names_language(audio, Some(&subtitle.language))
}

/// The first regular track tagged only plain `base` whose name says it is the `wanted` regional variant.
fn find_regional_in_generic_tracks(tracks: &[SubtitleTrack], base: &str, wanted: &[&str], other: &[&str]) -> i32 {
    let generic: Vec<usize> = (0..tracks.len())
        .filter(|&i| {
            !tracks[i].is_forced
                && tracks[i].language.as_deref().is_some_and(|l| Matching::normalize_language_code(l) == base)
        })
        .collect();
    generic
        .iter()
        .find(|&&i| has_any_tag(&tracks[i], wanted) && !has_any_tag(&tracks[i], other))
        .or_else(|| generic.iter().find(|&&i| has_any_tag(&tracks[i], wanted)))
        .map_or(-1, |&i| i as i32)
}

/// `avoid_other`: with no `wanted` track, take one that is not tagged `other`.
fn break_regional_tie(
    tracks: &[SubtitleTrack],
    candidates: &[usize],
    wanted: &[&str],
    other: &[&str],
    avoid_other: bool,
) -> i32 {
    let found = candidates
        .iter()
        .find(|&&i| has_any_tag(&tracks[i], wanted) && !has_any_tag(&tracks[i], other))
        .or_else(|| candidates.iter().find(|&&i| has_any_tag(&tracks[i], wanted)))
        .or_else(|| {
            if avoid_other {
                candidates.iter().find(|&&i| !has_any_tag(&tracks[i], other))
            } else {
                None
            }
        })
        .copied()
        .unwrap_or(candidates[0]);
    found as i32
}

pub fn filter_addon_subtitles_for_settings(subtitles: &[AddonSubtitle], settings: &PlayerSettingsUiState) -> Vec<AddonSubtitle> {
    if !settings.subtitle_style.show_only_preferred_languages {
        return subtitles.to_vec();
    }
    let targets = preferred_subtitle_targets_for_settings(settings);
    if targets.is_empty() {
        return subtitles.to_vec();
    }
    subtitles
        .iter()
        .filter(|s| {
            subtitle_language_key(Some(&s.language)) == SUBTITLE_UNKNOWN_LANGUAGE_KEY
                || targets.iter().any(|t| Matching::matches_language_code(Some(&s.language), t))
        })
        .cloned()
        .collect()
}

pub fn preferred_subtitle_targets_for_settings(settings: &PlayerSettingsUiState) -> Vec<String> {
    preferred_subtitle_targets(
        &settings.preferred_subtitle_language,
        settings.secondary_preferred_subtitle_language.as_deref(),
    )
}

pub fn preferred_subtitle_targets(preferred: &str, secondary: Option<&str>) -> Vec<String> {
    resolve_preferred_subtitle_language_targets(preferred, secondary, &DeviceLanguagePreferences::preferred_language_codes())
        .into_iter()
        .filter(|t| t != SubtitleLanguageOption::FORCED)
        .collect()
}

pub fn has_preferred_subtitle_language(preferred: &str, secondary: Option<&str>) -> bool {
    !preferred_subtitle_targets(preferred, secondary).is_empty()
}

/// Players report ISO 639-2 tags such as "cze"; preferences are stored as ISO 639-1. Position or -1.
pub fn find_preferred_audio_track_index(tracks: &[AudioTrack], targets: &[String]) -> i32 {
    for language in targets {
        if let Some(index) = tracks.iter().position(|t| language_matches_preference(t.language.as_deref(), language)) {
            return index as i32;
        }
        let by_label = tracks.iter().position(|t| {
            normalize_language_code(t.language.as_deref()).is_none() && audio_track_matches_language(t, language)
        });
        if let Some(index) = by_label {
            return index as i32;
        }
    }
    -1
}

/// Returns the track's `index`, or -1.
pub fn find_persisted_audio_track_index(tracks: &[AudioTrack], preference: &PersistedPlayerTrackPreference) -> i32 {
    let target_id = trimmed_lower(preference.audio_track_id.as_deref());
    let target_name = trimmed_lower(preference.audio_name.as_deref());
    let target_language = normalize_language_code(preference.audio_language.as_deref());
    let strict: Vec<&AudioTrack> = tracks
        .iter()
        .filter(|t| target_language.is_none() || normalize_language_code(t.language.as_deref()) == target_language)
        .collect();
    let label = |t: &AudioTrack| t.label.trim().to_lowercase();
    if let Some(id) = &target_id {
        if let Some(track) = strict.iter().find(|t| {
            t.id.trim().to_lowercase() == *id && target_name.as_ref().map_or(true, |name| label(t).contains(name.as_str()))
        }) {
            return track.index;
        }
    }
    if let Some(name) = &target_name {
        if let Some(track) = strict.iter().find(|t| label(t) == *name) {
            return track.index;
        }
        if let Some(track) = strict.iter().find(|t| label(t).contains(name.as_str())) {
            return track.index;
        }
    }
    let Some(target_language) = target_language else { return -1 };
    let candidates: Vec<&AudioTrack> = tracks
        .iter()
        .filter(|t| language_matches_preference(t.language.as_deref(), &target_language))
        .collect();
    let variant = Matching::detect_track_language_variant(
        preference.audio_language.as_deref(),
        preference.audio_name.as_deref(),
        preference.audio_track_id.as_deref(),
    );
    candidates
        .iter()
        .find(|t| Matching::detect_track_language_variant(t.language.as_deref(), Some(&t.label), Some(&t.id)) == variant)
        .or_else(|| candidates.first())
        .map_or(-1, |t| t.index)
}

pub fn find_persisted_addon_subtitle<'a>(
    subtitles: &'a [AddonSubtitle],
    preference: &PersistedPlayerTrackPreference,
) -> Option<&'a AddonSubtitle> {
    if let Some(url) = not_blank(preference.addon_subtitle_url.as_deref()) {
        if let Some(found) = subtitles.iter().find(|s| s.url == url) {
            return Some(found);
        }
    }
    // An add-on may keep its ids stable across episodes.
    let addon_name = not_blank(preference.addon_subtitle_addon_name.as_deref());
    let same_addon = |s: &AddonSubtitle, name: &str| s.addon_name.as_deref().is_some_and(|a| eq_ignore_case(a, name));
    if let Some(id) = not_blank(preference.addon_subtitle_id.as_deref()) {
        if let Some(found) = subtitles.iter().find(|s| s.id == id && addon_name.map_or(true, |name| same_addon(s, name))) {
            return Some(found);
        }
    }
    let language = not_blank(preference.subtitle_language.as_deref())?;
    let candidates: Vec<&AddonSubtitle> =
        subtitles.iter().filter(|s| addon_subtitle_matches_language(s, language)).collect();
    let provider: Vec<&AddonSubtitle> = addon_name
        .map(|name| candidates.iter().copied().filter(|s| same_addon(s, name)).collect())
        .unwrap_or_default();
    let preferred = if provider.is_empty() { candidates } else { provider };
    preferred
        .iter()
        .find(|s| preference.subtitle_name.as_deref().is_some_and(|n| eq_ignore_case(&s.display, n)))
        .or_else(|| preferred.first())
        .copied()
}

/// Returns the track's `index`, or -1.
pub fn find_persisted_subtitle_track_index(tracks: &[SubtitleTrack], preference: &PersistedPlayerTrackPreference) -> i32 {
    // Older desktop builds saved no forced flag; the name still says it.
    let wants_forced = preference.subtitle_is_forced.unwrap_or_else(|| {
        infer_forced_subtitle_track(
            preference.subtitle_name.as_deref(),
            preference.subtitle_language.as_deref(),
            None,
            false,
        )
    });
    // Track ids are positional, so the same id can be another track in a later episode.
    let saved_language = not_blank(preference.subtitle_language.as_deref());
    if let Some(track_id) = not_blank(preference.subtitle_track_id.as_deref()) {
        let found = tracks.iter().find(|t| {
            t.id == track_id
                && (!wants_forced || t.is_forced)
                && saved_language.map_or(true, |saved| {
                    t.language.as_deref().map_or(true, |l| l.trim().is_empty())
                        || Matching::matches_language_code(t.language.as_deref(), saved)
                })
        });
        if let Some(track) = found {
            return track.index;
        }
    }
    let language_candidates: Vec<usize> = match saved_language {
        Some(language) => (0..tracks.len())
            .filter(|&i| {
                Matching::matches_language_code(tracks[i].language.as_deref(), language)
                    || subtitle_track_matches_language(&tracks[i], language)
            })
            .collect(),
        None => Vec::new(),
    };
    let filtered: Vec<usize> =
        language_candidates.into_iter().filter(|&i| !wants_forced || tracks[i].is_forced).collect();
    if filtered.len() == 1 {
        return tracks[filtered[0]].index;
    }
    if filtered.len() > 1 {
        let variant = Matching::detect_track_language_variant(
            preference.subtitle_language.as_deref(),
            preference.subtitle_name.as_deref(),
            preference.subtitle_track_id.as_deref(),
        );
        let matched = filtered.iter().copied().find(|&i| track_variant(&tracks[i]) == variant);
        return tracks[matched.unwrap_or(filtered[0])].index;
    }
    if let Some(name) = not_blank(preference.subtitle_name.as_deref()) {
        if let Some(track) = tracks.iter().find(|t| eq_ignore_case(&t.label, name) && (!wants_forced || t.is_forced)) {
            return track.index;
        }
    }
    -1
}

pub fn persisted_addon_subtitle_url_for_item(preference: &PersistedPlayerTrackPreference, item_id: &str) -> Option<String> {
    if preference.subtitle_type.as_deref() != Some(PersistedSubtitleSelectionType::ADDON) {
        return None;
    }
    let current = not_blank(Some(item_id.trim()))?;
    let stored = not_blank(preference.addon_subtitle_item_id.as_deref().map(str::trim))?;
    if current != stored {
        return None;
    }
    not_blank(preference.addon_subtitle_url.as_deref().map(str::trim)).map(str::to_string)
}

/// Kotlin `AddonSubtitle.selectionKey`.
pub fn addon_selection_key(subtitle: &AddonSubtitle) -> String {
    if !subtitle.url.trim().is_empty() {
        return subtitle.url.clone();
    }
    [subtitle.addon_name.as_deref(), Some(subtitle.id.as_str())].into_iter().flatten().collect::<Vec<_>>().join(":")
}

/// Kotlin `AddonSubtitle.formatBadge`.
pub fn addon_format_badge(subtitle: &AddonSubtitle) -> Option<SubtitleFormatBadge> {
    let path = subtitle.url.split('#').next()?.split('?').next()?.trim_end_matches('/').to_lowercase();
    (path.ends_with(".ass") || path.ends_with(".ssa")).then_some(SubtitleFormatBadge::Ass)
}

/// Kotlin `AddonSubtitle.matchesSelection`.
pub fn addon_matches_selection(subtitle: &AddonSubtitle, selected_id: Option<&str>) -> bool {
    let Some(selected) = not_blank(selected_id) else { return false };
    subtitle.url == selected || subtitle.id == selected || addon_selection_key(subtitle) == selected
}

pub fn find_selected_addon<'a>(subtitles: &'a [AddonSubtitle], selected_id: Option<&str>) -> Option<&'a AddonSubtitle> {
    let selected = not_blank(selected_id)?;
    subtitles
        .iter()
        .find(|s| s.url == selected)
        .or_else(|| subtitles.iter().find(|s| addon_selection_key(s) == selected))
        .or_else(|| subtitles.iter().find(|s| s.id == selected))
}

pub fn subtitle_tracks_structure_key(tracks: &[SubtitleTrack]) -> String {
    tracks
        .iter()
        .map(|t| {
            let badge = match t.format_badge {
                Some(SubtitleFormatBadge::Ass) => "ASS",
                Some(SubtitleFormatBadge::Pgs) => "PGS",
                Some(SubtitleFormatBadge::VobSub) => "VOBSUB",
                Some(SubtitleFormatBadge::Dvb) => "DVB",
                None => "null",
            };
            format!(
                "{}\0{}\0{}\0{}\0{}\0{badge}",
                t.index,
                t.id,
                t.language.as_deref().unwrap_or("null"),
                t.label,
                t.is_forced
            )
        })
        .collect::<Vec<_>>()
        .join("\u{1}")
}

pub fn addon_subtitles_structure_key(subtitles: &[AddonSubtitle]) -> String {
    subtitles
        .iter()
        .map(|s| {
            format!(
                "{}\0{}\0{}\0{}\0{}",
                s.id,
                addon_selection_key(s),
                s.language,
                s.addon_name.as_deref().unwrap_or("null"),
                s.display
            )
        })
        .collect::<Vec<_>>()
        .join("\u{1}")
}

pub fn build_subtitle_language_items(
    subtitle_tracks: &[SubtitleTrack],
    addon_subtitles: &[AddonSubtitle],
    preferred_languages: &[String],
    show_only_preferred_languages: bool,
    selected_language_key: &str,
) -> Vec<SubtitleLanguageItem> {
    let mut counts: Vec<(String, i32)> = Vec::new();
    let keys = subtitle_tracks
        .iter()
        .map(track_language_key)
        .chain(addon_subtitles.iter().map(|s| subtitle_language_key(Some(&s.language))));
    for key in keys {
        match counts.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 += 1,
            None => counts.push((key, 1)),
        }
    }
    let preferred = distinct(preferred_languages.iter().filter_map(|l| to_preferred_subtitle_key(l)));
    counts.retain(|(key, _)| {
        !show_only_preferred_languages
            || preferred.is_empty()
            || preferred.contains(key)
            || key == selected_language_key
            || key == SUBTITLE_UNKNOWN_LANGUAGE_KEY
    });
    counts.sort_by_key(|(key, _)| {
        let position = preferred.iter().position(|p| p == key).unwrap_or(usize::MAX);
        let name = if key == SUBTITLE_UNKNOWN_LANGUAGE_KEY { "\u{ffff}".to_string() } else { key.clone() };
        (position, name)
    });
    std::iter::once(SubtitleLanguageItem { key: SUBTITLE_OFF_LANGUAGE_KEY.to_string(), count: 0 })
        .chain(counts.into_iter().map(|(key, count)| SubtitleLanguageItem { key, count }))
        .collect()
}

pub fn build_subtitle_selection_options(
    language_key: &str,
    subtitle_tracks: &[SubtitleTrack],
    addon_subtitles: &[AddonSubtitle],
) -> Vec<SubtitleSelectionOption> {
    if language_key == SUBTITLE_OFF_LANGUAGE_KEY {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    subtitle_tracks
        .iter()
        .filter(|t| track_language_key(t) == language_key)
        .map(|t| SubtitleSelectionOption::BuiltIn(t.clone()))
        .chain(
            addon_subtitles
                .iter()
                .filter(|s| subtitle_language_key(Some(&s.language)) == language_key)
                .map(|s| SubtitleSelectionOption::Addon(s.clone()))
                .filter(|o| seen.insert(o.id())),
        )
        .collect()
}

/// Numbers options that would read identically (same source, language and forced flag).
pub fn subtitle_option_ordinals(options: &[SubtitleSelectionOption]) -> HashMap<String, i32> {
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    for option in options {
        let key = match option {
            SubtitleSelectionOption::BuiltIn(t) => {
                format!("builtin:{}:{}", subtitle_language_key(t.language.as_deref()), t.is_forced)
            }
            SubtitleSelectionOption::Addon(s) => format!(
                "addon:{}:{}",
                s.addon_name.as_deref().unwrap_or("null"),
                subtitle_language_key(Some(&s.language))
            ),
        };
        groups.entry(key).or_default().push(option.id());
    }
    groups
        .into_values()
        .filter(|group| group.len() > 1)
        .flat_map(|group| group.into_iter().enumerate().map(|(i, id)| (id, i as i32 + 1)))
        .collect()
}

pub fn subtitle_options_rail_empty_content(
    selected_language_key: &str,
    has_available_languages: bool,
    is_loading_addon_subtitles: bool,
) -> SubtitleOptionsRailEmptyContent {
    if selected_language_key == SUBTITLE_OFF_LANGUAGE_KEY && has_available_languages {
        SubtitleOptionsRailEmptyContent::None
    } else if is_loading_addon_subtitles {
        SubtitleOptionsRailEmptyContent::Loading
    } else {
        SubtitleOptionsRailEmptyContent::NoSubtitles
    }
}

fn selected_track(tracks: &[SubtitleTrack], selected_index: i32) -> Option<&SubtitleTrack> {
    tracks.iter().find(|t| t.index == selected_index).or_else(|| tracks.iter().find(|t| t.is_selected))
}

pub fn selected_subtitle_language_key(
    subtitle_tracks: &[SubtitleTrack],
    selected_subtitle_index: i32,
    selected_addon_subtitle: Option<&AddonSubtitle>,
) -> String {
    if let Some(addon) = selected_addon_subtitle {
        return subtitle_language_key(Some(&addon.language));
    }
    selected_track(subtitle_tracks, selected_subtitle_index)
        .map(track_language_key)
        .unwrap_or_else(|| SUBTITLE_OFF_LANGUAGE_KEY.to_string())
}

/// An explicit "None" wins over the engine's `is_selected` fallback, which can lag behind.
pub fn effective_subtitle_language_key(
    subtitle_tracks: &[SubtitleTrack],
    selected_subtitle_index: i32,
    selected_addon_subtitle: Option<&AddonSubtitle>,
    explicitly_off: bool,
) -> String {
    if explicitly_off {
        SUBTITLE_OFF_LANGUAGE_KEY.to_string()
    } else {
        selected_subtitle_language_key(subtitle_tracks, selected_subtitle_index, selected_addon_subtitle)
    }
}

pub fn selected_subtitle_option_id(
    subtitle_tracks: &[SubtitleTrack],
    selected_subtitle_index: i32,
    selected_addon_subtitle: Option<&AddonSubtitle>,
) -> Option<String> {
    if let Some(addon) = selected_addon_subtitle {
        return Some(SubtitleSelectionOption::Addon(addon.clone()).id());
    }
    selected_track(subtitle_tracks, selected_subtitle_index)
        .map(|t| SubtitleSelectionOption::BuiltIn(t.clone()).id())
}

pub fn effective_subtitle_option_id(
    subtitle_tracks: &[SubtitleTrack],
    selected_subtitle_index: i32,
    selected_addon_subtitle: Option<&AddonSubtitle>,
    explicitly_off: bool,
) -> Option<String> {
    if explicitly_off {
        None
    } else {
        selected_subtitle_option_id(subtitle_tracks, selected_subtitle_index, selected_addon_subtitle)
    }
}

pub fn subtitle_language_key(language: Option<&str>) -> String {
    let unknown = || SUBTITLE_UNKNOWN_LANGUAGE_KEY.to_string();
    let Some(normalized) = normalize_language_code(language) else { return unknown() };
    match normalized.as_str() {
        "und" | "unk" | "unknown" => unknown(),
        "pt-br" | "es-419" => normalized,
        _ => {
            let primary = normalized.split('-').next().unwrap_or("");
            if primary.trim().is_empty() {
                unknown()
            } else {
                primary.to_string()
            }
        }
    }
}

const BRAZILIAN_PORTUGUESE_HINTS: &[&str] =
    &["pt-br", "pt_br", "pob", "brazilian", "brazil", "brasil", "brasileiro", "(br)"];
const EUROPEAN_PORTUGUESE_HINTS: &[&str] =
    &["pt-pt", "pt_pt", "portugal", "european", "europeu", "iberian", "(eu)"];
const LATIN_AMERICAN_SPANISH_HINTS: &[&str] =
    &["es-419", "es_419", "es-la", "es-lat", "latino", "latinoamerica", "latam", "latin america"];

fn track_language_key(track: &SubtitleTrack) -> String {
    let normalized = subtitle_language_key(track.language.as_deref());
    let text = [Some(track.label.as_str()), track.language.as_deref(), Some(track.id.as_str())]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let has = |list: &[&str]| list.iter().any(|h| text.contains(h));
    match normalized.as_str() {
        "pt" if has(BRAZILIAN_PORTUGUESE_HINTS) && !has(EUROPEAN_PORTUGUESE_HINTS) => "pt-br".to_string(),
        "es" if has(LATIN_AMERICAN_SPANISH_HINTS) && !has(Matching::CASTILIAN_TAGS) => "es-419".to_string(),
        _ => normalized,
    }
}

fn to_preferred_subtitle_key(language: &str) -> Option<String> {
    let normalized = normalize_language_code(Some(language))?;
    if normalized == SubtitleLanguageOption::NONE || normalized == SubtitleLanguageOption::FORCED {
        return None;
    }
    Some(subtitle_language_key(Some(&normalized))).filter(|k| k != SUBTITLE_UNKNOWN_LANGUAGE_KEY)
}
