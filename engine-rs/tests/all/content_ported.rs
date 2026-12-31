//! AddonModelsTest, AddonManifestParserCatalogTest, AddonSyncEligibilityTest, ManagedProfileAddonsTest,
//! MetaDetailsReleaseStatusTest, ShuffleProjectionTest, EpisodeShuffleTest and RandomEpisodePickerTest.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use nuvio_engine::account::{AuthState, NuvioProfile};
use nuvio_engine::content::*;
use nuvio_engine::watch::WatchProgressEntry;
use serde_json::{json, Value};

fn manifest(id: &str) -> AddonManifest {
    serde_json::from_value(json!({
        "id": id, "name": id, "description": "", "version": "1.0.0",
        "resources": [{"name": "catalog", "types": ["movie"]}], "types": ["movie"],
        "catalogs": [{"type": "movie", "id": "popular", "name": "Popular"}],
        "transportUrl": format!("https://{id}.example/manifest.json"),
    }))
    .expect("manifest")
}

fn addon(url: &str) -> ManagedAddon {
    ManagedAddon {
        manifest_url: url.to_string(),
        manifest: None,
        user_set_name: None,
        enabled: true,
        is_refreshing: false,
        error_message: None,
    }
}

#[test]
fn a_disabled_addon_is_installed_but_not_active() {
    let disabled = ManagedAddon { manifest: Some(manifest("addon")), enabled: false, ..addon("https://example.test/manifest.json") };
    assert!(!disabled.is_active());
    let enabled = ManagedAddon { manifest: Some(manifest("enabled")), ..addon("https://enabled.example/manifest.json") };
    assert!(enabled.is_active());
    assert_eq!(enabled_addons(&[enabled.clone(), disabled]), vec![enabled]);
}

#[test]
fn pending_manifest_helpers_only_consider_enabled_unresolved_addons() {
    let pending = ManagedAddon { is_refreshing: true, ..addon("https://pending.example/manifest.json") };
    let disabled = ManagedAddon { enabled: false, is_refreshing: true, ..addon("https://disabled.example/manifest.json") };
    let both = vec![pending.clone(), disabled];
    assert!(has_pending_enabled_manifests(&both));
    assert!(is_waiting_for_first_enabled_manifest(&both));
    let loaded = ManagedAddon { manifest: Some(manifest("loaded")), ..addon("https://loaded.example/manifest.json") };
    assert!(!is_waiting_for_first_enabled_manifest(&[pending, loaded]));
}

#[test]
fn the_manifest_error_ignores_disabled_and_resolved_addons() {
    let disabled = ManagedAddon {
        enabled: false,
        error_message: Some("Disabled failure".to_string()),
        ..addon("https://disabled.example/manifest.json")
    };
    let resolved = ManagedAddon {
        manifest: Some(manifest("resolved")),
        error_message: Some("Stale refresh failure".to_string()),
        ..addon("https://resolved.example/manifest.json")
    };
    let failed = ManagedAddon {
        error_message: Some("Manifest failure".to_string()),
        ..addon("https://failed.example/manifest.json")
    };
    assert_eq!(first_enabled_manifest_error(&[disabled, resolved, failed]), Some("Manifest failure".to_string()));
}

fn parse_catalogs(catalogs: Value) -> Vec<AddonCatalog> {
    let payload = json!({
        "id": "test.addon", "name": "Test", "version": "1.0.0",
        "resources": ["catalog"], "types": ["movie"], "catalogs": catalogs,
    });
    AddonManifestParser::parse("https://example.test/manifest.json", &payload.to_string()).expect("manifest").catalogs
}

#[test]
fn a_site_root_logo_resolves_against_the_host() {
    let manifest = AddonManifestParser::parse(
        "https://example.test/config/manifest.json",
        r#"{"id":"a","name":"A","version":"1","resources":[],"types":[],"catalogs":[],"logo":"/logo.png"}"#,
    )
    .expect("manifest");
    assert_eq!(manifest.logo_url.as_deref(), Some("https://example.test/logo.png"));
}

#[test]
fn show_in_home_extra_required_and_extra_defaults_are_parsed() {
    let catalogs = parse_catalogs(json!([
        {
            "type": "movie", "id": "by-genre", "name": "By genre", "showInHome": true,
            "extra": [{ "name": "genre", "options": ["Action"], "isRequired": true, "default": "Action" }],
            "extraRequired": ["genre"]
        },
        {
            "type": "movie", "id": "by-year", "name": "By year", "showInHome": false,
            "extra": [{ "name": "year", "isRequired": true, "default": 2025 }]
        },
        {
            "type": "movie", "id": "plain", "name": "Plain",
            "extra": [
                { "name": "genre", "default": " " },
                { "name": "skip", "default": {"x": 1} },
                { "name": "year", "default": false },
                { "name": "rating", "default": null }
            ]
        }
    ]));
    assert_eq!(catalogs[0].show_in_home, Some(true));
    assert_eq!(catalogs[0].extra_required, vec!["genre".to_string()]);
    assert_eq!(catalogs[0].extra[0].default_value.as_deref(), Some("Action"));
    assert_eq!(catalogs[1].show_in_home, Some(false));
    assert!(catalogs[1].extra_required.is_empty());
    assert_eq!(catalogs[1].extra[0].default_value.as_deref(), Some("2025"));
    assert_eq!(catalogs[2].show_in_home, None);
    assert!(catalogs[2].extra.iter().all(|e| e.default_value.is_none()));
    assert_eq!(catalogs[2].extra.len(), 4);
}

#[test]
fn malformed_extra_required_entries_are_ignored() {
    let catalogs = parse_catalogs(json!([
        { "type": "movie", "id": "odd", "name": "Odd", "extraRequired": [{ "name": "genre" }, true, 1, null, "genre", " "] }
    ]));
    assert_eq!(catalogs.len(), 1);
    assert_eq!(catalogs[0].extra_required, vec!["genre".to_string()]);
}

fn signed_in(is_anonymous: bool, session_pending: bool) -> AuthState {
    AuthState::Authenticated {
        user_id: "member-id".to_string(),
        email: Some("member@example.com".to_string()),
        is_anonymous,
        session_pending,
    }
}

#[test]
fn addons_are_pushed_only_for_a_renewed_registered_login() {
    assert!(!should_push_addons_to_server(&AuthState::Loading));
    assert!(!should_push_addons_to_server(&AuthState::Unauthenticated));
    assert!(!should_push_addons_to_server(&signed_in(true, false)));
    assert!(!should_push_addons_to_server(&signed_in(false, true)));
    assert!(should_push_addons_to_server(&signed_in(false, false)));
}

fn kids() -> NuvioProfile {
    NuvioProfile {
        profile_index: 5,
        kids_enabled: true,
        kids_service_url: Some("https://kids.example".to_string()),
        kids_config_id: Some("configured".to_string()),
        kids_max_rating: "PG".to_string(),
        ..Default::default()
    }
}

fn row(url: &str, name: &str, enabled: bool, sort_order: i32) -> AddonRow {
    AddonRow { url: url.to_string(), name: Some(name.to_string()), enabled, sort_order }
}

fn stream_row() -> AddonRow {
    row("https://stream.example/manifest.json", "My provider", false, 3)
}

#[test]
fn a_missing_managed_catalog_is_recovered_without_replacing_providers() {
    let result = reconcile_managed_profile_addons(&[stream_row()], Some(&kids()));
    assert_eq!(result.first(), Some(&stream_row()));
    let last = result.last().expect("catalog");
    assert_eq!(last.url, "https://kids.example/configured/manifest.json");
    assert!(last.enabled);
    assert_eq!(last.sort_order, 4);
    assert_eq!(reconcile_managed_profile_addons(&result, Some(&kids())), result);
}

#[test]
fn the_managed_catalog_stays_enabled_in_its_position() {
    let catalog = row("https://kids.example/configured/manifest.json", "Kids", false, 0);
    let result = reconcile_managed_profile_addons(&[catalog.clone(), stream_row()], Some(&kids()));
    assert_eq!(result, vec![AddonRow { enabled: true, ..catalog }, stream_row()]);
}

#[test]
fn ordinary_and_unconfigured_profiles_do_not_invent_catalogs() {
    let profiles = [
        None,
        Some(NuvioProfile::default()),
        Some(NuvioProfile { kids_config_id: None, ..kids() }),
        Some(NuvioProfile { kids_enabled: false, ..kids() }),
    ];
    for profile in profiles {
        assert_eq!(reconcile_managed_profile_addons(&[stream_row()], profile.as_ref()), vec![stream_row()]);
    }
}

#[test]
fn the_official_service_leaves_subtitle_addons_alone() {
    let v3 = row("https://opensubtitles-v3.strem.io/manifest.json", "OpenSubtitles v3", false, 0);
    let rows = vec![stream_row(), v3];
    assert_eq!(with_recommended_subtitles(&rows), rows);
}

#[test]
fn managed_subtitle_urls_are_recognised() {
    assert!(is_managed_subtitles_url(RECOMMENDED_SUBTITLES_URL));
    assert!(is_managed_subtitles_url("https://opensubtitlesv3-pro.dexter21767.com/manifest.json"));
    assert!(!is_managed_subtitles_url(&stream_row().url));
}

#[test]
fn kids_conflicts_are_recognised_by_url_and_custom_name() {
    let conflicting = |url: &str, name: &str| is_kids_conflicting_addon(&row(url, name, true, 0));
    assert!(conflicting("https://v3-cinemeta.strem.io/manifest.json", "Renamed"));
    assert!(conflicting("https://aiometadata.elfhosted.com/stremio/config/manifest.json", "Renamed"));
    assert!(conflicting("https://custom.example/manifest.json", "AIOMetadata"));
    assert!(conflicting("https://catalog.nuvio.tv/manifest.json", "Renamed"));
    assert!(!is_kids_conflicting_addon(&stream_row()));
    assert!(!conflicting(RECOMMENDED_SUBTITLES_URL, "OpenSubtitles Pro"));
}

const TODAY: &str = "2026-11-19";

fn now() -> i64 {
    // 2026-11-19T12:00:00Z
    1_795_089_600_000
}

fn meta(fields: Value) -> MetaDetails {
    let mut value = json!({"id": "tt1", "type": "movie", "name": "Title", "releaseInfo": "2026"});
    for (key, field) in fields.as_object().expect("object") {
        value[key.as_str()] = field.clone();
    }
    serde_json::from_value(value).expect("meta")
}

fn unreleased(fields: Value) -> Option<bool> {
    meta(fields).is_unreleased(TODAY, now())
}

fn state(fields: Value) -> Option<MetaReleaseState> {
    meta(fields).release_state(TODAY, now())
}

#[test]
fn the_release_status_follows_dates_then_status_then_year() {
    assert_eq!(unreleased(json!({"released": "2026-12-18T00:00:00.000Z"})), Some(true));
    assert_eq!(unreleased(json!({"released": "2026-03-01T00:00:00.000Z", "status": "Post Production"})), Some(false));
    for status in ["Post Production", "In Production", "Planned"] {
        assert_eq!(unreleased(json!({"status": status})), Some(true));
    }
    assert_eq!(unreleased(json!({"status": "Released"})), Some(false));
    assert_eq!(unreleased(json!({"releaseInfo": "2027"})), Some(true));
    assert_eq!(unreleased(json!({"releaseInfo": "2012"})), Some(false));
    assert_eq!(unreleased(json!({})), None);
    assert_eq!(unreleased(json!({"releaseInfo": null})), None);
    let aired = json!([{"id": "tt1:1:1", "title": "Pilot", "released": "2026-10-01T00:00:00.000Z"}]);
    assert_eq!(unreleased(json!({"type": "series", "status": "In Production", "videos": aired})), Some(false));
}

#[test]
fn there_is_no_release_state_without_tmdb_enrichment() {
    assert_eq!(state(json!({"released": "2026-12-18T00:00:00.000Z", "status": "Post Production"})), None);
    assert_eq!(state(json!({"releaseInfo": "2012"})), None);
}

#[test]
fn the_release_state_follows_the_tmdb_release_window() {
    assert_eq!(
        state(json!({"tmdbReleaseWindow": {"theatrical": "2026-10-20T00:00:00.000Z", "digital": "2027-01-10T00:00:00.000Z"}})),
        Some(MetaReleaseState::InCinemas)
    );
    assert_eq!(
        state(json!({"tmdbReleaseWindow": {"theatrical": "2026-11-01T00:00:00.000Z"}})),
        Some(MetaReleaseState::InCinemas)
    );
    assert_eq!(
        state(json!({"releaseInfo": "2012", "tmdbReleaseWindow": {"theatrical": "2012-06-29T00:00:00.000Z"}})),
        Some(MetaReleaseState::Released)
    );
    assert_eq!(
        state(json!({"tmdbReleaseWindow": {"theatrical": "2026-08-01T00:00:00.000Z", "digital": "2026-10-15T00:00:00.000Z"}})),
        Some(MetaReleaseState::Released)
    );
    assert_eq!(
        state(json!({"status": "Post Production", "tmdbReleaseWindow": {"theatrical": "2026-12-18T00:00:00.000Z"}})),
        Some(MetaReleaseState::Unreleased)
    );
    let aired = json!([{"id": "tt1:1:1", "title": "Pilot", "released": "2026-10-01T00:00:00.000Z"}]);
    assert_eq!(
        state(json!({"type": "series", "status": "Returning Series", "videos": aired, "tmdbReleaseWindow": {}})),
        Some(MetaReleaseState::Released)
    );
    assert_eq!(
        state(json!({"type": "series", "status": "Planned", "tmdbReleaseWindow": {}})),
        Some(MetaReleaseState::Unreleased)
    );
}

#[test]
fn the_global_shuffle_toggle_pauses_saved_settings_and_only_series_shuffle() {
    let profile = EpisodeShuffleProfile {
        available: true,
        shows: BTreeMap::from([("show".to_string(), EpisodeShuffleSettings { enabled: true, ..Default::default() })]),
    };
    let paused = EpisodeShuffleProfile { available: false, ..profile.clone() };
    assert!(!paused.settings("show", "series").enabled);
    assert!(profile.settings("show", "tv").enabled);
    assert!(!profile.settings("show", "movie").enabled);
    assert!(paused.shows["show"].enabled);
}

fn episode(number: i32) -> MetaVideo {
    serde_json::from_value(json!({
        "id": format!("show:1:{number}"), "title": format!("Episode {number}"), "released": "2020-01-01",
        "season": 1, "episode": number,
    }))
    .expect("episode")
}

fn episodes(count: i32) -> Vec<MetaVideo> {
    (1..=count).map(episode).collect()
}

fn progress(number: i32, percent: f32) -> WatchProgressEntry {
    serde_json::from_value(json!({
        "contentType": "series", "parentMetaId": "show", "parentMetaType": "series", "title": "Show",
        "videoId": format!("show:1:{number}"), "seasonNumber": 1, "episodeNumber": number,
        "lastPositionMs": 0, "durationMs": 0, "lastUpdatedEpochMs": 0, "progressPercent": percent,
    }))
    .expect("progress")
}

struct Pick<'a> {
    videos: &'a [MetaVideo],
    include_watched: bool,
    watched: BTreeSet<(i32, i32)>,
    progress: BTreeMap<(i32, i32), WatchProgressEntry>,
    current: Option<(i32, i32)>,
    surface: ShuffleSurface,
    visit: i64,
    profile: i32,
    show: &'a str,
}

impl<'a> Pick<'a> {
    fn of(videos: &'a [MetaVideo]) -> Self {
        Self {
            videos,
            include_watched: true,
            watched: BTreeSet::new(),
            progress: BTreeMap::new(),
            current: None,
            surface: ShuffleSurface::Playback,
            visit: 0,
            profile: 1,
            show: "show",
        }
    }

    fn run(&self, shuffle: &EpisodeShuffle) -> Option<MetaVideo> {
        shuffle.select(
            self.profile, self.show, self.videos, self.include_watched, &self.watched, &self.progress, self.surface,
            self.current, self.visit,
        )
    }
}

fn number(video: &MetaVideo) -> (i32, i32) {
    (video.season.expect("season"), video.episode.expect("episode"))
}

fn all_eight() -> HashSet<i32> {
    (1..=8).collect()
}

#[test]
fn the_next_selection_stays_stable_as_metadata_refreshes() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let request = Pick { current: Some((1, 1)), ..Pick::of(&videos) };
    let first = request.run(&shuffle);
    for _ in 0..30 {
        assert_eq!(request.run(&shuffle), first);
    }
    let updated: Vec<MetaVideo> =
        videos.iter().map(|v| MetaVideo { title: format!("Updated {}", v.episode.unwrap_or(0)), ..v.clone() }).collect();
    let refreshed = Pick { current: Some((1, 1)), ..Pick::of(&updated) }.run(&shuffle).expect("pick");
    let first = first.expect("pick");
    assert_eq!(refreshed.id, first.id);
    assert_eq!(refreshed.title, format!("Updated {}", first.episode.unwrap_or(0)));
}

#[test]
fn a_complete_cycle_plays_without_repeating_the_current_episode() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let mut current = (1, 1);
    let mut played = vec![1];
    for _ in 0..23 {
        let next = Pick { current: Some(current), ..Pick::of(&videos) }.run(&shuffle).expect("pick");
        assert_ne!(number(&next), current);
        current = number(&next);
        played.push(current.1);
    }
    for chunk in played.chunks(8) {
        assert_eq!(chunk.iter().copied().collect::<HashSet<i32>>(), all_eight());
    }
    let next = Pick { current: Some(current), ..Pick::of(&videos) }.run(&shuffle);
    assert_ne!(next.map(|v| number(&v)), Some(current));
}

#[test]
fn an_explicitly_chosen_episode_is_honoured() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let next = Pick { current: Some((1, 6)), ..Pick::of(&videos) }.run(&shuffle).expect("pick");
    assert_ne!(next.episode, Some(6));
    let after = Pick { current: Some((1, 3)), ..Pick::of(&videos) }.run(&shuffle).expect("pick");
    assert_ne!(after.episode, Some(3));
}

#[test]
fn an_unplayed_preview_stays_eligible_after_choosing_another_episode() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(3);
    let preview = Pick { current: Some((1, 1)), ..Pick::of(&videos) }.run(&shuffle).expect("pick");
    let manual = videos.iter().find(|v| v.episode != Some(1) && v.id != preview.id).expect("manual");
    let next = Pick { current: Some(number(manual)), ..Pick::of(&videos) }.run(&shuffle).expect("pick");
    assert_eq!(next.id, preview.id);
}

#[test]
fn unwatched_stops_after_the_last_eligible_episode() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let watched: BTreeSet<(i32, i32)> = (1..=7).map(|n| (1, n)).collect();
    let unwatched = |watched: BTreeSet<(i32, i32)>, current| {
        Pick { include_watched: false, watched, current, ..Pick::of(&videos) }.run(&shuffle)
    };
    assert_eq!(unwatched(watched.clone(), None).and_then(|v| v.episode), Some(8));
    assert_eq!(unwatched(watched.clone(), Some((1, 8))), None);
    let mut all = watched;
    all.insert((1, 8));
    assert_eq!(unwatched(all, None), None);
}

#[test]
fn a_new_completion_replaces_an_unwatched_next_target() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let next = Pick { include_watched: false, ..Pick::of(&videos) }.run(&shuffle).expect("pick");
    let watched = BTreeSet::from([number(&next)]);
    let after = Pick { include_watched: false, watched, ..Pick::of(&videos) }.run(&shuffle);
    assert_ne!(after, Some(next));
}

#[test]
fn partial_progress_stays_eligible_and_completed_progress_does_not() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(2);
    let entries = BTreeMap::from([((1, 1), progress(1, 94.0)), ((1, 2), progress(2, 80.0))]);
    let pick = Pick { include_watched: false, progress: entries, ..Pick::of(&videos) }.run(&shuffle);
    assert_eq!(pick.and_then(|v| v.episode), Some(2));
}

#[test]
fn an_unavailable_selection_is_replaced_and_an_empty_catalogue_gives_nothing() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let next = Pick::of(&videos).run(&shuffle).expect("pick");
    let updated: Vec<MetaVideo> = videos
        .iter()
        .map(|v| if v.id == next.id { MetaVideo { available: false, ..v.clone() } } else { v.clone() })
        .collect();
    assert_ne!(Pick::of(&updated).run(&shuffle).map(|v| v.id), Some(next.id));
    assert_eq!(Pick::of(&[]).run(&shuffle), None);
}

#[test]
fn a_single_episode_cannot_continue_into_itself() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(1);
    assert_eq!(Pick::of(&videos).run(&shuffle), Some(videos[0].clone()));
    assert_eq!(Pick { current: Some((1, 1)), ..Pick::of(&videos) }.run(&shuffle), None);
}

#[test]
fn home_and_detail_browsing_do_not_consume_playback_history() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let mut current = (1, 1);
    let mut played = HashSet::from([1]);
    for visit in 0..7i64 {
        for draw in 0..4i64 {
            Pick { surface: ShuffleSurface::Home, visit: visit * 4 + draw, ..Pick::of(&videos) }.run(&shuffle);
            Pick { surface: ShuffleSurface::Detail, visit: visit * 4 + draw, ..Pick::of(&videos) }.run(&shuffle);
        }
        let next = Pick { current: Some(current), ..Pick::of(&videos) }.run(&shuffle).expect("pick");
        current = number(&next);
        played.insert(current.1);
    }
    assert_eq!(played, all_eight());
}

#[test]
fn profiles_shows_and_filters_keep_independent_histories() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let mut cycles: Vec<HashSet<i32>> = vec![HashSet::new(); 4];
    for visit in 0..8i64 {
        let base = || Pick { visit, ..Pick::of(&videos) };
        let requests = [
            base(),
            Pick { profile: 2, ..base() },
            Pick { show: "other", ..base() },
            Pick { include_watched: false, ..base() },
        ];
        for (cycle, request) in cycles.iter_mut().zip(requests.iter()) {
            cycle.insert(request.run(&shuffle).and_then(|v| v.episode).expect("pick"));
        }
    }
    for cycle in cycles {
        assert_eq!(cycle, all_eight());
    }
}

#[test]
fn a_new_visit_advances_the_selection_while_repeats_keep_it() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let home = |visit| Pick { surface: ShuffleSurface::Home, visit, ..Pick::of(&videos) }.run(&shuffle);
    let first = home(1);
    assert_eq!(home(1), first);
    assert_ne!(home(2), first);
}

#[test]
fn clearing_a_selection_keeps_the_remaining_bag() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let mut picked = HashSet::new();
    for _ in 0..8 {
        picked.insert(Pick::of(&videos).run(&shuffle).and_then(|v| v.episode).expect("pick"));
        shuffle.clear_selection(1, "show", ShuffleSurface::Playback);
    }
    assert_eq!(picked, all_eight());
}

#[test]
fn late_catalogue_expansion_keeps_the_displayed_episode() {
    let shuffle = EpisodeShuffle::default();
    let videos = episodes(8);
    let first = Pick::of(&videos[..2]).run(&shuffle).expect("pick");
    assert_eq!(Pick::of(&videos).run(&shuffle), Some(first.clone()));
    let remaining: Vec<String> =
        (1..=7).map(|visit| Pick { visit, ..Pick::of(&videos) }.run(&shuffle).expect("pick").id).collect();
    assert!(!remaining.contains(&first.id));
    assert_eq!(remaining.iter().collect::<HashSet<_>>().len(), 7);
}

fn picker_with(
    videos: &[MetaVideo],
    watched: &[(i32, i32)],
    entries: &[((i32, i32), WatchProgressEntry)],
) -> RandomEpisodePicker {
    RandomEpisodePicker::new(
        "show",
        videos,
        &watched.iter().copied().collect(),
        &entries.iter().cloned().collect(),
        "2026-12-31",
    )
}

fn picker(videos: &[MetaVideo]) -> RandomEpisodePicker {
    picker_with(videos, &[], &[])
}

fn draw(picker: &mut RandomEpisodePicker, include_watched: bool) -> Option<MetaVideo> {
    picker.pick(include_watched, None, true)
}

fn ids(videos: impl IntoIterator<Item = MetaVideo>) -> HashSet<String> {
    videos.into_iter().map(|v| v.id).collect()
}

#[test]
fn unwatched_excludes_marked_and_completed_episodes_but_keeps_partial_progress() {
    let videos = episodes(4);
    let mut picker = picker_with(&videos, &[(1, 1)], &[((1, 2), progress(2, 100.0)), ((1, 3), progress(3, 40.0))]);
    assert_eq!(picker.count(true), 4);
    assert_eq!(picker.count(false), 2);
    let drawn: HashSet<i32> = (0..2).filter_map(|_| draw(&mut picker, false).and_then(|v| v.episode)).collect();
    assert_eq!(drawn, HashSet::from([3, 4]));
    assert!(picker.is_watched(&episode(1)));
    assert!(picker.is_watched(&episode(2)));
    assert!(!picker.is_watched(&episode(3)));
}

#[test]
fn watched_episodes_need_explicit_inclusion_when_caught_up() {
    let mut picker = picker_with(&episodes(1), &[(1, 1)], &[]);
    assert_eq!(picker.count(false), 0);
    assert_eq!(draw(&mut picker, false), None);
    assert_eq!(draw(&mut picker, true), Some(episode(1)));
}

#[test]
fn every_episode_appears_before_repeats_and_the_boundary_does_not_repeat() {
    let videos = episodes(20);
    let mut picker = picker(&videos);
    let first: Vec<MetaVideo> = (0..20).filter_map(|_| draw(&mut picker, true)).collect();
    let second: Vec<MetaVideo> = (0..20).filter_map(|_| draw(&mut picker, true)).collect();
    assert_eq!(ids(first.clone()), ids(videos.clone()));
    assert_eq!(ids(second.clone()), ids(videos));
    assert_ne!(first.last(), second.first());
}

#[test]
fn changing_the_watched_filter_keeps_prior_picks_out() {
    let mut picker = picker_with(&episodes(4), &[(1, 1)], &[]);
    let first = draw(&mut picker, false).expect("pick");
    let remaining: Vec<MetaVideo> = (0..3).filter_map(|_| draw(&mut picker, true)).collect();
    assert!(!remaining.contains(&first));
    let mut all = ids(remaining);
    all.insert(first.id);
    assert_eq!(all.len(), 4);
}

#[test]
fn a_refresh_keeps_picks_made_while_new_metadata_loaded() {
    let mut original = picker(&episodes(4));
    let first = draw(&mut original, true).expect("pick");
    let renamed: Vec<MetaVideo> =
        episodes(4).into_iter().map(|v| MetaVideo { title: "Updated".to_string(), ..v }).collect();
    let mut updated = picker(&renamed);
    let second = draw(&mut original, true).expect("pick");
    updated.inherit_history_from(Some(&original));
    let next = ids((0..2).filter_map(|_| draw(&mut updated, true)));
    assert!(!next.contains(&first.id));
    assert!(!next.contains(&second.id));
    assert_eq!(next.len(), 2);
}

#[test]
fn a_refreshed_selection_resolves_current_metadata_and_the_watched_filter() {
    let updated = MetaVideo { title: "Updated title".to_string(), ..episode(1) };
    let picker = picker_with(&[updated.clone(), episode(2)], &[(1, 1)], &[]);
    assert_eq!(picker.find(&updated.id, true, None), Some(updated.clone()));
    assert_eq!(picker.find(&updated.id, false, None), None);
    assert_eq!(picker.find(&episode(3).id, true, None), None);
}

#[test]
fn selection_spans_seasons_and_follows_release_availability() {
    let available = episode(1);
    let second_season = MetaVideo { id: "show:2:1".to_string(), season: Some(2), ..episode(1) };
    let mut picker = picker(&[
        available.clone(),
        second_season.clone(),
        MetaVideo { available: false, ..episode(2) },
        MetaVideo { released: Some("2999-01-01T00:00:00Z".to_string()), ..episode(3) },
        MetaVideo { season: Some(0), ..episode(4) },
        MetaVideo { season: None, ..episode(5) },
        MetaVideo { episode: None, ..episode(6) },
        episode(0),
        MetaVideo { id: " ".to_string(), ..episode(7) },
    ]);
    assert_eq!(picker.count(true), 2);
    let drawn = ids((0..2).filter_map(|_| draw(&mut picker, true)));
    assert_eq!(drawn, ids([available, second_season]));
}

#[test]
fn duplicates_do_not_bias_the_selection() {
    let first = episode(1);
    let mut picker = picker(&[
        first.clone(),
        MetaVideo { id: "alternate".to_string(), ..first.clone() },
        MetaVideo { episode: Some(2), ..first.clone() },
        episode(3),
    ]);
    assert_eq!(picker.count(true), 2);
    let drawn = ids((0..2).filter_map(|_| draw(&mut picker, true)));
    assert_eq!(drawn, ids([first, episode(3)]));
}

#[test]
fn unknown_release_dates_stay_eligible() {
    let unknown = MetaVideo { released: None, ..episode(1) };
    assert_eq!(draw(&mut picker(&[unknown.clone()]), false), Some(unknown));
}

#[test]
fn empty_and_single_episode_pools_are_safe() {
    assert_eq!(draw(&mut picker(&[]), true), None);
    let mut single = picker(&episodes(1));
    for _ in 0..3 {
        assert_eq!(draw(&mut single, false), Some(episode(1)));
    }
}

// AddonEventsTest.kt

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn a_library_event_url_encodes_ids_and_extras_and_keeps_the_manifest_query() {
    let url = build_addon_event_url(
        "https://addon.example/token/manifest.json?lang=pl",
        ADDON_LIBRARY_RESOURCE,
        "series",
        "tt0898266",
        &pairs(&[("action", "watched"), ("videoId", "tt0898266:1:1,tt0898266:1:2")]),
    );
    assert_eq!(
        url,
        "https://addon.example/token/library/series/tt0898266/action=watched&videoId=tt0898266%3A1%3A1%2Ctt0898266%3A1%3A2.json?lang=pl"
    );
}

#[test]
fn a_player_event_url_encodes_the_video_id() {
    let url = build_addon_event_url(
        "http://192.168.1.2:7000/manifest.json",
        ADDON_PLAYER_RESOURCE,
        "series",
        "kitsu:48239:1",
        &pairs(&[("action", "start"), ("currentTime", "0"), ("duration", "1465319")]),
    );
    assert_eq!(
        url,
        "http://192.168.1.2:7000/player/series/kitsu%3A48239%3A1/action=start&currentTime=0&duration=1465319.json"
    );
}

#[test]
fn video_ids_are_deduplicated_and_chunked_by_100() {
    let mut ids: Vec<String> = (1..=250).map(|n| format!("tt1:1:{n}")).collect();
    ids.push("tt1:1:1".to_string());
    ids.push(String::new());
    let chunks = library_video_id_chunks(&ids);
    assert_eq!(chunks.iter().map(Vec::len).collect::<Vec<_>>(), vec![100, 100, 50]);
    assert_eq!(chunks[0][0], "tt1:1:1");
    assert_eq!(chunks[2][49], "tt1:1:250");
}

#[test]
fn a_tracking_addon_is_detected_from_player_or_library_resources() {
    let with = |resources: &[&str]| AddonManifest {
        resources: resources
            .iter()
            .map(|name| AddonResource { name: name.to_string(), types: vec!["movie".to_string()], id_prefixes: Vec::new() })
            .collect(),
        ..manifest("org.test")
    };
    assert!(with(&["player"]).is_tracking_addon());
    assert!(with(&["library"]).is_tracking_addon());
    assert!(!with(&["stream", "meta"]).is_tracking_addon());
}
