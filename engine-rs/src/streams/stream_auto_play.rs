//! Port of StreamAutoPlayModels.kt, StreamAutoPlayPolicy.kt, StreamAutoPlaySelector.kt, StreamAutoPlayLoadingPolicy.kt.
use std::collections::{BTreeSet, HashMap};

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use super::stream_helpers::StreamTitlePreference;
use super::stream_models::{AddonStreamGroup, StreamDebridCacheState, StreamItem, P2P_ENABLED};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum StreamAutoPlayMode { #[default] MANUAL, FIRST_STREAM, REGEX_MATCH }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum StreamAutoPlaySource { #[default] ALL_SOURCES, INSTALLED_ADDONS_ONLY, ENABLED_PLUGINS_ONLY }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct StreamAutoPlayEvaluation {
    pub stream: Option<StreamItem>,
    pub ready_streams: Vec<StreamItem>,
    pub has_pending_debrid_candidate: bool,
}

/// Kotlin `Regex(pattern, IGNORE_CASE)` for patterns the user supplies. The `regex` crate has no
/// look-around or back references; patterns that need them run on QuickJS's RegExp, which does.
pub(crate) enum PatternRegex {
    Plain(Regex),
    /// Source and flags for `new RegExp`.
    Script(String, String),
}

thread_local! {
    static SCRIPT_REGEX: Option<(rquickjs::Runtime, rquickjs::Context)> = {
        rquickjs::Runtime::new()
            .ok()
            .and_then(|runtime| rquickjs::Context::full(&runtime).ok().map(|context| (runtime, context)))
    };
}

/// Runs a `(pattern, flags, text) => ..` function; None when the pattern does not compile.
fn run_script_regex(function: &str, pattern: &str, flags: &str, text: &str) -> Option<bool> {
    SCRIPT_REGEX.with(|script| {
        let (_, context) = script.as_ref()?;
        context.with(|ctx| {
            let result = ctx
                .eval::<rquickjs::Function, _>(function)
                .and_then(|f| f.call::<_, bool>((pattern, flags, text)));
            if result.is_err() {
                // Leave no pending exception behind for the next pattern.
                let _ = ctx.catch();
            }
            result.ok()
        })
    })
}

const SCRIPT_TEST: &str = "(p, f, s) => new RegExp(p, f).test(s)";

impl PatternRegex {
    pub(crate) fn new(pattern: &str, ignore_case: bool) -> Option<Self> {
        if let Ok(plain) = RegexBuilder::new(pattern).case_insensitive(ignore_case).build() {
            return Some(Self::Plain(plain));
        }
        // Java allows flags at the start of the pattern; RegExp takes them separately.
        let mut source = pattern;
        let mut flags = if ignore_case { String::from("i") } else { String::new() };
        while let Some((inline, rest)) = source.strip_prefix("(?").and_then(|r| r.split_once(')')) {
            if inline.is_empty() || !inline.chars().all(|c| "ims".contains(c)) {
                break;
            }
            for flag in inline.chars() {
                if !flags.contains(flag) {
                    flags.push(flag);
                }
            }
            source = rest;
        }
        // Unicode mode first (for p{..} classes); it is stricter about escapes, so fall back without it.
        [format!("{flags}u"), flags]
            .into_iter()
            .find(|f| run_script_regex(SCRIPT_TEST, source, f, "").is_some())
            .map(|f| Self::Script(source.to_string(), f))
    }

    pub(crate) fn is_match(&self, text: &str) -> bool {
        match self {
            Self::Plain(r) => r.is_match(text),
            Self::Script(source, flags) => run_script_regex(SCRIPT_TEST, source, flags, text).unwrap_or(false),
        }
    }
}

/// Kotlin `object StreamAutoPlayPolicy`.
pub struct StreamAutoPlayPolicy;
impl StreamAutoPlayPolicy {
    pub fn is_effectively_enabled(settings: &crate::player_settings::PlayerSettingsUiState) -> bool {
        if settings.stream_reuse_last_link_enabled { return true; }
        if settings.stream_auto_play_reuse_binge_group && settings.stream_auto_play_prefer_binge_group { return true; }
        match settings.stream_auto_play_mode {
            StreamAutoPlayMode::MANUAL => false,
            StreamAutoPlayMode::FIRST_STREAM => true,
            StreamAutoPlayMode::REGEX_MATCH => Self::is_regex_selection_configured(&settings.stream_auto_play_regex),
        }
    }
    pub fn is_regex_selection_configured(regex_pattern: &str) -> bool {
        let pattern = regex_pattern.trim();
        if pattern.is_empty() || !pattern.chars().any(char::is_alphanumeric) { return false; }
        PatternRegex::new(pattern, true).is_some()
    }
}

/// Kotlin `List<AddonStreamGroup>.areAutoPlaySourcesLoaded(...)`.
pub fn are_auto_play_sources_loaded(
    groups: &[AddonStreamGroup],
    source: StreamAutoPlaySource,
    installed_addon_ids: &BTreeSet<String>,
) -> bool {
    !groups.iter().any(|group| {
        group.is_loading && match source {
            StreamAutoPlaySource::ALL_SOURCES => true,
            StreamAutoPlaySource::INSTALLED_ADDONS_ONLY => installed_addon_ids.contains(&group.addon_id),
            StreamAutoPlaySource::ENABLED_PLUGINS_ONLY => !installed_addon_ids.contains(&group.addon_id),
        }
    })
}

fn matches_resolver(value: Option<&str>, active: Option<&str>) -> bool {
    let active = active.map(str::trim).unwrap_or("");
    active.is_empty() || value.map_or(true, |v| v.to_lowercase() == active.to_lowercase())
}

fn is_auto_playable(stream: &StreamItem, debrid_enabled: bool, active: Option<&str>) -> bool {
    stream.playable_direct_url().is_some()
        || stream.server_target.is_some()
        || (P2P_ENABLED
            && stream.needs_local_debrid_resolve()
            && stream.p2p_info_hash().is_some()
            && !is_pending_debrid(stream, debrid_enabled, active))
        || (debrid_enabled && stream.is_addon_debrid_candidate() && is_ready_debrid(stream, active))
}

fn is_ready_debrid(stream: &StreamItem, active: Option<&str>) -> bool {
    if stream.is_direct_debrid_stream() {
        matches_resolver(stream.client_resolve.as_ref().and_then(|c| c.service.as_deref()), active)
    } else if stream.is_cached_debrid_torrent_stream() {
        matches_resolver(stream.debrid_cache_status.as_ref().map(|s| s.provider_id.as_str()), active)
    } else {
        false
    }
}

fn is_pending_debrid(stream: &StreamItem, debrid_enabled: bool, active: Option<&str>) -> bool {
    if !debrid_enabled || !stream.is_installed_addon_stream() || !stream.needs_local_debrid_resolve() { return false; }
    if !matches_resolver(stream.debrid_cache_status.as_ref().map(|s| s.provider_id.as_str()), active) { return false; }
    matches!(stream.debrid_cache_status.as_ref().map(|s| s.state), None | Some(StreamDebridCacheState::CHECKING))
}

/// Kotlin `object StreamAutoPlaySelector`. Optional Kotlin params are plain parameters here.
pub struct StreamAutoPlaySelector;
impl StreamAutoPlaySelector {
    pub fn order_addon_streams(
        groups: &[AddonStreamGroup],
        installed_order: &[String],
        preferred_group_ids: &BTreeSet<String>,
    ) -> Vec<AddonStreamGroup> {
        if groups.is_empty() { return Vec::new(); }
        if !preferred_group_ids.is_empty() {
            let (mut preferred, rest): (Vec<_>, Vec<_>) =
                groups.iter().cloned().partition(|g| preferred_group_ids.contains(&g.addon_id));
            preferred.extend(Self::order_addon_streams(&rest, installed_order, &BTreeSet::new()));
            return preferred;
        }
        let mut rank: HashMap<&str, usize> = HashMap::new();
        for name in installed_order {
            let next = rank.len();
            rank.entry(name.as_str()).or_insert(next);
        }
        let (mut direct, remaining): (Vec<_>, Vec<_>) = groups.iter().cloned().partition(|group| {
            group.addon_id.starts_with("debrid:")
                || group.streams.iter().any(|s| s.is_addon_debrid_candidate() && s.is_direct_debrid_stream())
        });
        if installed_order.is_empty() {
            direct.extend(remaining);
            return direct;
        }
        let (mut addons, plugins): (Vec<_>, Vec<_>) =
            remaining.into_iter().partition(|g| rank.contains_key(g.addon_name.as_str()));
        addons.sort_by_key(|g| rank.get(g.addon_name.as_str()).copied().unwrap_or(usize::MAX));
        direct.extend(addons);
        direct.extend(plugins);
        direct
    }

    #[allow(clippy::too_many_arguments)]
    pub fn select_auto_play_stream(
        streams: &[StreamItem],
        mode: StreamAutoPlayMode,
        regex_pattern: &str,
        source: StreamAutoPlaySource,
        installed_addon_names: &BTreeSet<String>,
        selected_addons: &BTreeSet<String>,
        selected_plugins: &BTreeSet<String>,
        preferred_binge_group: Option<&str>,
        prefer_binge_group_in_selection: bool,
        binge_group_only: bool,
        debrid_enabled: bool,
        active_resolver_provider_id: Option<&str>,
        content_title: Option<&str>,
    ) -> Option<StreamItem> {
        // Kotlin's remaining arguments keep their defaults: no title preference, no runtime.
        // Data Saver's defaults are read from the app by `evaluate_auto_play_stream`'s caller;
        // this shorthand has no app, so it applies none.
        Self::evaluate_auto_play_stream(
            streams, mode, regex_pattern, source, installed_addon_names, selected_addons, selected_plugins,
            preferred_binge_group, prefer_binge_group_in_selection, binge_group_only, debrid_enabled,
            active_resolver_provider_id, content_title, false, None, None,
        ).stream
    }

    /// `data_saver_targets` carries Data Saver's maximum resolution with it: see
    /// `evaluate_auto_play_stream_capped`; this form uses Kotlin's default cap (1080p).
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_auto_play_stream(
        streams: &[StreamItem],
        mode: StreamAutoPlayMode,
        regex_pattern: &str,
        source: StreamAutoPlaySource,
        installed_addon_names: &BTreeSet<String>,
        selected_addons: &BTreeSet<String>,
        selected_plugins: &BTreeSet<String>,
        preferred_binge_group: Option<&str>,
        prefer_binge_group_in_selection: bool,
        binge_group_only: bool,
        debrid_enabled: bool,
        active_resolver_provider_id: Option<&str>,
        content_title: Option<&str>,
        prefer_matching_release_titles: bool,
        data_saver_targets: Option<&crate::social::DataSaverPlaybackConfig>,
        runtime_seconds: Option<i64>,
    ) -> StreamAutoPlayEvaluation {
        Self::evaluate_auto_play_stream_capped(
            streams, mode, regex_pattern, source, installed_addon_names, selected_addons, selected_plugins,
            preferred_binge_group, prefer_binge_group_in_selection, binge_group_only, debrid_enabled,
            active_resolver_provider_id, content_title, prefer_matching_release_titles, data_saver_targets,
            runtime_seconds, crate::library::StreamResolutionTier::FHD_1080,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_auto_play_stream_capped(
        streams: &[StreamItem],
        mode: StreamAutoPlayMode,
        regex_pattern: &str,
        source: StreamAutoPlaySource,
        installed_addon_names: &BTreeSet<String>,
        selected_addons: &BTreeSet<String>,
        selected_plugins: &BTreeSet<String>,
        preferred_binge_group: Option<&str>,
        prefer_binge_group_in_selection: bool,
        binge_group_only: bool,
        debrid_enabled: bool,
        active_resolver_provider_id: Option<&str>,
        content_title: Option<&str>,
        prefer_matching_release_titles: bool,
        data_saver_targets: Option<&crate::social::DataSaverPlaybackConfig>,
        runtime_seconds: Option<i64>,
        data_saver_max_resolution: crate::library::StreamResolutionTier,
    ) -> StreamAutoPlayEvaluation {
        let none = StreamAutoPlayEvaluation::default;
        let active = active_resolver_provider_id;
        if streams.is_empty() { return none(); }
        let candidates: Vec<StreamItem> = streams.iter()
            .filter(|s| match source {
                StreamAutoPlaySource::ALL_SOURCES => true,
                StreamAutoPlaySource::INSTALLED_ADDONS_ONLY => {
                    s.server_target.is_some() || installed_addon_names.contains(&s.addon_name)
                }
                StreamAutoPlaySource::ENABLED_PLUGINS_ONLY => !installed_addon_names.contains(&s.addon_name),
            })
            .filter(|s| {
                if s.server_target.is_some() {
                    true
                } else if installed_addon_names.contains(&s.addon_name) {
                    selected_addons.is_empty() || selected_addons.contains(&s.addon_name)
                } else {
                    selected_plugins.is_empty() || selected_plugins.contains(&s.addon_name)
                }
            })
            .cloned()
            .collect();
        if candidates.is_empty() { return none(); }
        if mode == StreamAutoPlayMode::MANUAL && !binge_group_only { return none(); }

        let target = preferred_binge_group.map(str::trim).unwrap_or("");
        let binge: Vec<&StreamItem> = if prefer_binge_group_in_selection && !target.is_empty() {
            candidates.iter().filter(|s| s.behavior_hints.binge_group.as_deref() == Some(target)).collect()
        } else {
            Vec::new()
        };
        let playable: Vec<StreamItem> =
            candidates.iter().filter(|s| is_auto_playable(s, debrid_enabled, active)).cloned().collect();
        let preferred_ready = binge.iter().find(|s| {
            is_auto_playable(s, debrid_enabled, active)
                && !StreamTitlePreference::is_deprioritized(s, &playable, content_title, prefer_matching_release_titles)
        }).map(|s| (*s).clone());
        if binge_group_only {
            let pending = preferred_ready.is_none() && binge.iter().any(|s| is_pending_debrid(s, debrid_enabled, active));
            return StreamAutoPlayEvaluation {
                ready_streams: preferred_ready.clone().into_iter().collect(),
                stream: preferred_ready,
                has_pending_debrid_candidate: pending,
            };
        }
        let preferred = binge.iter().find(|s| is_auto_playable(s, debrid_enabled, active)).map(|s| (*s).clone());
        let matching: Vec<StreamItem> = match mode {
            StreamAutoPlayMode::MANUAL => Vec::new(),
            StreamAutoPlayMode::FIRST_STREAM => candidates.clone(),
            StreamAutoPlayMode::REGEX_MATCH => {
                let pattern = regex_pattern.trim();
                let Some(user) = PatternRegex::new(pattern, true) else { return none() };
                let exclusion_words: Vec<String> = Regex::new(r"\(\?![^)]*?\(([^)]+)\)").ok()
                    .map(|finder| {
                        finder.captures_iter(pattern)
                            .flat_map(|c| c.get(1).map_or("", |m| m.as_str()).split('|'))
                            .map(|w| w.trim().to_string())
                            .filter(|w| !w.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                let exclude = if exclusion_words.is_empty() {
                    None
                } else {
                    let joined: Vec<String> = exclusion_words.iter().map(|w| regex::escape(w)).collect();
                    RegexBuilder::new(&format!(r"\b({})\b", joined.join("|"))).case_insensitive(true).build().ok()
                };
                candidates.iter().filter(|stream| {
                    let text = format!(
                        "{} {} {} {} {}",
                        stream.addon_name,
                        stream.name.as_deref().unwrap_or(""),
                        stream.stream_label(),
                        stream.description.as_deref().unwrap_or(""),
                        stream.playable_direct_url().unwrap_or_default(),
                    );
                    user.is_match(&text) && !exclude.as_ref().is_some_and(|r| r.is_match(&text))
                }).cloned().collect()
            }
        };
        if matching.is_empty() && preferred.is_none() { return none(); }

        let mut list: Vec<StreamItem> = preferred.clone().into_iter().collect();
        list.extend(matching.iter()
            .filter(|s| is_auto_playable(s, debrid_enabled, active))
            .filter(|s| Some(*s) != preferred.as_ref())
            .cloned());
        let mut ready = StreamTitlePreference::order(&list, content_title, prefer_matching_release_titles);
        if let Some(targets) = data_saver_targets {
            // The binge group's stream stays first if Data Saver allows it, so a series keeps its source.
            let ranked = crate::social::data_saver_stream_ranking::order(
                ready, &|tier| targets.target_for(tier), runtime_seconds, data_saver_max_resolution,
            );
            let (mut kept, rest): (Vec<_>, Vec<_>) = ranked.into_iter().partition(|s| Some(s) == preferred.as_ref());
            kept.extend(rest);
            ready = kept;
        }
        let pending = ready.is_empty() && matching.iter().any(|s| is_pending_debrid(s, debrid_enabled, active));
        StreamAutoPlayEvaluation { stream: ready.first().cloned(), ready_streams: ready, has_pending_debrid_candidate: pending }
    }
}

#[cfg(test)]
mod pattern_tests {
    use super::PatternRegex;

    #[test]
    fn java_only_syntax_still_matches() {
        let behind = PatternRegex::new(r"(?<!WEB[ .])DL", true).expect("look-behind");
        assert!(behind.is_match("movie dl"));
        assert!(!behind.is_match("movie web dl"));
        let ahead = PatternRegex::new(r"(?i)^(?!.*cam).*(?=.*2160p)", false).expect("look-ahead");
        assert!(ahead.is_match("Movie 2160P"));
        assert!(!ahead.is_match("Movie CAM 2160p"));
        assert!(PatternRegex::new(r"(a)\1", false).expect("back reference").is_match("aa"));
        assert!(PatternRegex::new(r"(?<=x", false).is_none());
    }
}

/// Kotlin `StreamAutoPlaySelectorTest`.
#[cfg(test)]
mod selector_tests {
    use super::*;
    use serde_json::json;
    use StreamAutoPlayMode::{FIRST_STREAM, MANUAL, REGEX_MATCH};
    use StreamAutoPlaySource::{ALL_SOURCES, ENABLED_PLUGINS_ONLY};

    fn stream(addon: &str, url: Option<&str>, group: Option<&str>) -> StreamItem {
        serde_json::from_value(json!({
            "url": url, "name": "1080p", "addonName": addon, "addonId": format!("addon:{addon}"),
            "behaviorHints": {"bingeGroup": group},
        }))
        .expect("stream")
    }
    fn debrid(addon: &str, service: &str) -> StreamItem {
        serde_json::from_value(json!({
            "name": "TB Instant", "addonName": addon, "addonId": format!("addon:{addon}"),
            "clientResolve": {"type": "debrid", "service": service, "isCached": true, "infoHash": "hash"},
        }))
        .expect("debrid stream")
    }
    fn checking() -> StreamItem {
        serde_json::from_value(json!({
            "name": "The Show 1080p", "infoHash": "hash-pending", "addonName": "Torrentio", "addonId": "addon:Torrentio",
            "debridCacheStatus": {"providerId": "premiumize", "providerName": "Premiumize", "state": "CHECKING"},
        }))
        .expect("pending stream")
    }
    fn names(list: &[&str]) -> BTreeSet<String> { list.iter().map(|s| s.to_string()).collect() }
    #[allow(clippy::too_many_arguments)]
    fn select(streams: &[StreamItem], mode: StreamAutoPlayMode, pattern: &str, source: StreamAutoPlaySource, installed: &[&str], plugins: &[&str], group: Option<&str>) -> Option<StreamItem> {
        StreamAutoPlaySelector::select_auto_play_stream(
            streams, mode, pattern, source, &names(installed), &BTreeSet::new(), &names(plugins),
            group, group.is_some(), false, true, None, None,
        )
    }
    fn evaluate(streams: &[StreamItem], mode: StreamAutoPlayMode, pattern: &str, installed: &[&str]) -> StreamAutoPlayEvaluation {
        StreamAutoPlaySelector::evaluate_auto_play_stream(
            streams, mode, pattern, ALL_SOURCES, &names(installed), &BTreeSet::new(), &BTreeSet::new(),
            None, false, false, true, Some("premiumize"), None, false, None, None,
        )
    }

    #[test]
    fn a_matching_binge_group_comes_first_otherwise_the_mode_decides() {
        let first = stream("AddonA", Some("https://example.invalid/first.m3u8"), Some("group-a"));
        let second = stream("AddonB", Some("https://example.invalid/second.m3u8"), Some("group-b"));
        let both = [first.clone(), second.clone()];
        let installed = ["AddonA", "AddonB"];
        for (group, expected) in [("group-b", &second), ("missing-group", &first), ("   ", &first)] {
            assert_eq!(select(&both, FIRST_STREAM, "", ALL_SOURCES, &installed, &[], Some(group)).as_ref(), Some(expected), "{group}");
        }
        assert_eq!(select(&both, MANUAL, "", ALL_SOURCES, &installed, &[], Some("group-a")), None);

        let filtered = stream("AddonFilteredOut", Some("https://example.invalid/a.m3u8"), Some("same"));
        let plugin = stream("PluginAllowed", Some("https://example.invalid/p.m3u8"), Some("same"));
        let picked = select(&[filtered, plugin.clone()], FIRST_STREAM, "", ENABLED_PLUGINS_ONLY, &["AddonFilteredOut"], &["PluginAllowed"], Some("same"));
        assert_eq!(picked, Some(plugin));
    }

    #[test]
    fn browser_links_are_skipped_and_unresolved_debrid_is_allowed() {
        let instant = debrid("Torbox Instant", "torbox");
        assert_eq!(select(std::slice::from_ref(&instant), FIRST_STREAM, "", ALL_SOURCES, &[], &[], None), Some(instant));
        let external: StreamItem = serde_json::from_value(json!({
            "externalUrl": "https://example.invalid/watch", "addonName": "External Addon", "addonId": "addon:ext",
        }))
        .expect("external");
        assert_eq!(select(&[external], FIRST_STREAM, "", ALL_SOURCES, &["External Addon"], &[], None), None);
    }

    #[test]
    fn a_pending_debrid_check_keeps_the_search_open_only_without_a_direct_link() {
        let waiting = evaluate(&[checking()], REGEX_MATCH, "1080p", &["Torrentio"]);
        assert_eq!(waiting.stream, None);
        assert!(waiting.has_pending_debrid_candidate);

        let direct = stream("Direct Addon", Some("https://example.invalid/video.mp4"), None);
        let found = evaluate(&[checking(), direct.clone()], REGEX_MATCH, "1080p", &["Torrentio", "Direct Addon"]);
        assert_eq!(found.stream, Some(direct));
        assert!(!found.has_pending_debrid_candidate);

        let other_service = evaluate(&[debrid("Comet", "torbox")], FIRST_STREAM, "", &["Comet"]);
        assert_eq!(other_service.stream, None);
        assert!(!other_service.has_pending_debrid_candidate);
    }

    #[test]
    fn nested_exclusions_still_select() {
        let web = stream("Direct Addon", Some("https://example.invalid/video.mp4"), None);
        let web = StreamItem { name: Some("Movie 1080p WEB".into()), ..web };
        let pattern = r"^(?!.*\b(CAM(?!RIP)|TS)\b).*1080p";
        assert_eq!(select(std::slice::from_ref(&web), REGEX_MATCH, pattern, ALL_SOURCES, &["Direct Addon"], &[], None), Some(web));
    }
}
