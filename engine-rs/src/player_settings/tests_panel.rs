//! Ports of the Kotlin SubtitleSelectionModelTest and SubtitleRequestExtrasTest.

use crate::player_settings::*;
use crate::streams::StreamBehaviorHints;

fn track(index: i32, language: &str) -> SubtitleTrack {
    SubtitleTrack {
        index,
        id: format!("track-{index}"),
        label: format!("Track {index}"),
        language: Some(language.to_string()),
        ..Default::default()
    }
}

fn labelled(index: i32, language: &str, label: &str) -> SubtitleTrack {
    SubtitleTrack { label: label.to_string(), ..track(index, language) }
}

fn addon_url(id: &str, language: &str, url: &str, display: &str) -> AddonSubtitle {
    AddonSubtitle {
        id: id.to_string(),
        url: url.to_string(),
        language: language.to_string(),
        display: display.to_string(),
        addon_name: Some("Addon".to_string()),
        ..Default::default()
    }
}

fn addon(id: &str, language: &str) -> AddonSubtitle {
    addon_url(id, language, &format!("https://example.com/{id}.srt"), id)
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

fn keys(tracks: &[SubtitleTrack], preferred: &[String], only_preferred: bool, selected: &str) -> Vec<String> {
    build_subtitle_language_items(tracks, &[], preferred, only_preferred, selected)
        .into_iter()
        .map(|item| item.key)
        .collect()
}

#[test]
fn format_badge_from_codec_or_name() {
    use SubtitleFormatBadge as B;
    assert_eq!(subtitle_format_badge_for_codec(Some("hdmv_pgs_subtitle")), Some(B::Pgs));
    assert_eq!(subtitle_format_badge_from_name(&[Some("English PGS")]), Some(B::Pgs));
    assert_eq!(subtitle_format_badge_from_name(&[None, Some("English (pgs)")]), Some(B::Pgs));
    assert_eq!(subtitle_format_badge_from_name(&[Some("Signs & Songs [SSA]")]), Some(B::Ass));
    assert_eq!(subtitle_format_badge_from_name(&[Some("English VobSub")]), Some(B::VobSub));
    assert_eq!(subtitle_format_badge_from_name(&[Some("Superman Returns"), Some("Assassins"), Some("English SDH")]), None);
    assert_eq!(subtitle_format_badge_from_name(&[None]), None);
}

#[test]
fn languages_are_grouped_with_preferred_first() {
    let items = build_subtitle_language_items(
        &[track(0, "fr"), track(1, "en")],
        &[addon("es", "es"), addon("en", "en")],
        &strings(&["en", "fr"]),
        false,
        "en",
    );
    assert_eq!(
        items.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(),
        [SUBTITLE_OFF_LANGUAGE_KEY, "en", "fr", "es"]
    );
    assert_eq!(items.iter().find(|i| i.key == "en").map(|i| i.count), Some(2));
}

#[test]
fn preferred_only_mode_keeps_selected_unknown_and_device_languages() {
    assert_eq!(
        keys(&[track(0, "en"), track(1, "ja")], &strings(&["en"]), true, "ja"),
        [SUBTITLE_OFF_LANGUAGE_KEY, "en", "ja"]
    );
    assert_eq!(
        keys(&[track(0, "en"), track(1, "ja"), track(2, "und")], &strings(&["en"]), true, SUBTITLE_OFF_LANGUAGE_KEY),
        [SUBTITLE_OFF_LANGUAGE_KEY, "en", SUBTITLE_UNKNOWN_LANGUAGE_KEY]
    );
    let device = resolve_preferred_subtitle_language_targets(
        SubtitleLanguageOption::DEVICE,
        Some("pl"),
        &strings(&["en-US"]),
    );
    assert_eq!(
        keys(&[track(0, "en"), track(1, "ja"), track(2, "pl")], &device, true, SUBTITLE_OFF_LANGUAGE_KEY),
        [SUBTITLE_OFF_LANGUAGE_KEY, "en", "pl"]
    );
}

#[test]
fn regional_variants_come_from_track_labels() {
    let mut found = keys(
        &[labelled(0, "por", "Portuguese (Brazilian)"), labelled(1, "spa", "Español Latino")],
        &[],
        false,
        SUBTITLE_OFF_LANGUAGE_KEY,
    );
    found.sort();
    let mut expected = strings(&[SUBTITLE_OFF_LANGUAGE_KEY, "pt-br", "es-419"]);
    expected.sort();
    assert_eq!(found, expected);
}

#[test]
fn options_combine_tracks_and_distinct_addons() {
    let main = addon("main", "en");
    let options = build_subtitle_selection_options("en", &[track(2, "en")], &[main.clone(), main]);
    assert_eq!(options.len(), 2);
    assert!(matches!(options[0], SubtitleSelectionOption::BuiltIn(_)));
    assert!(matches!(options[1], SubtitleSelectionOption::Addon(_)));

    let first = addon_url("en", "en", "https://example.com/en-a.srt", "English");
    let second = addon_url("en", "en", "https://example.com/en-b.srt", "English");
    let both = [first.clone(), second.clone()];
    let options = build_subtitle_selection_options("en", &[], &both);
    let urls: Vec<_> = options
        .iter()
        .filter_map(|o| match o {
            SubtitleSelectionOption::Addon(s) => Some(s.url.as_str()),
            SubtitleSelectionOption::BuiltIn(_) => None,
        })
        .collect();
    assert_eq!(urls, [first.url.as_str(), second.url.as_str()]);
    assert_ne!(options[0].id(), options[1].id());
    let key = addon_selection_key(&second);
    assert_eq!(find_selected_addon(&both, Some(&key)), Some(&second));
    assert_eq!(find_selected_addon(&both, Some(&second.url)), Some(&second));
}

#[test]
fn structure_key_ignores_selection() {
    let unselected = labelled(0, "en", "English");
    let selected = SubtitleTrack { is_selected: true, ..unselected.clone() };
    assert_eq!(subtitle_tracks_structure_key(&[unselected]), subtitle_tracks_structure_key(&[selected]));
}

#[test]
fn empty_rail_content() {
    use SubtitleOptionsRailEmptyContent as E;
    let off = SUBTITLE_OFF_LANGUAGE_KEY;
    assert_eq!(subtitle_options_rail_empty_content(off, false, false), E::NoSubtitles);
    assert_eq!(subtitle_options_rail_empty_content(off, false, true), E::Loading);
    assert_eq!(subtitle_options_rail_empty_content(off, true, false), E::None);
}

#[test]
fn explicit_off_wins_over_stale_selected_track() {
    let stale = [SubtitleTrack { is_selected: true, ..track(1, "en") }];
    assert_eq!(selected_subtitle_language_key(&stale, -1, None), "en");
    assert_eq!(effective_subtitle_language_key(&stale, -1, None, true), SUBTITLE_OFF_LANGUAGE_KEY);
    assert_eq!(effective_subtitle_option_id(&stale, -1, None, true), None);

    let tracks = [track(0, "fr"), SubtitleTrack { is_selected: true, ..track(1, "en") }];
    assert_eq!(
        effective_subtitle_language_key(&tracks, -1, None, false),
        selected_subtitle_language_key(&tracks, -1, None)
    );
    assert_eq!(
        effective_subtitle_option_id(&tracks, -1, None, false),
        selected_subtitle_option_id(&tracks, -1, None)
    );
}

#[test]
fn only_identical_looking_options_are_numbered() {
    let options = build_subtitle_selection_options(
        "en",
        &[track(0, "en")],
        &[addon("a", "en"), addon("b", "eng"), addon("c", "en")],
    );
    let ordinals = subtitle_option_ordinals(&options);
    assert_eq!(ordinals.get(&options[0].id()), None);
    let numbered: Vec<_> = options[1..].iter().map(|o| ordinals.get(&o.id()).copied()).collect();
    assert_eq!(numbered, [Some(1), Some(2), Some(3)]);
}

fn extras(filename: Option<&str>, video_size: Option<i64>, video_hash: Option<&str>) -> SubtitleRequestExtras {
    SubtitleRequestExtras {
        filename: filename.map(str::to_string),
        video_size,
        video_hash: video_hash.map(str::to_string),
    }
}

fn hints(filename: Option<&str>, video_size: Option<i64>, video_hash: Option<&str>) -> StreamBehaviorHints {
    StreamBehaviorHints {
        filename: filename.map(str::to_string),
        video_size,
        video_hash: video_hash.map(str::to_string),
        ..Default::default()
    }
}

#[test]
fn extras_path_segment() {
    let segment = |e: SubtitleRequestExtras| e.to_path_segment();
    assert_eq!(
        segment(extras(
            Some("John.Wick.Chapter.4.2023.720p.WEBRip.x264.AAC-[YTS.MX].mp4"),
            Some(1_632_335_363),
            Some("9d8c1e6c3d434f50"),
        ))
        .as_deref(),
        Some("videoHash=9d8c1e6c3d434f50&videoSize=1632335363&filename=John.Wick.Chapter.4.2023.720p.WEBRip.x264.AAC-%5BYTS.MX%5D.mp4")
    );
    assert_eq!(
        segment(extras(Some("Movie.2024.1080p.mkv"), None, None)).as_deref(),
        Some("filename=Movie.2024.1080p.mkv")
    );
    assert_eq!(segment(extras(None, Some(1_632_335_363), None)).as_deref(), Some("videoSize=1632335363"));
    assert_eq!(segment(extras(None, None, Some("9d8c1e6c3d434f50"))).as_deref(), Some("videoHash=9d8c1e6c3d434f50"));
    assert_eq!(segment(extras(None, None, None)), None);
    assert_eq!(segment(extras(Some("   "), None, Some(""))), None);
    assert_eq!(segment(extras(None, Some(0), None)), None);
    assert_eq!(segment(extras(Some(" "), Some(1), None)).as_deref(), Some("videoSize=1"));
}

#[test]
fn extras_from_behavior_hints_and_url() {
    let from = |h: StreamBehaviorHints, url: Option<&str>| SubtitleRequestExtras::from(&h, url);
    assert_eq!(
        from(hints(Some("Movie.2024.mkv"), Some(42), Some("abc123")), None)
            .and_then(|e| e.to_path_segment())
            .as_deref(),
        Some("videoHash=abc123&videoSize=42&filename=Movie.2024.mkv")
    );
    assert_eq!(from(hints(None, None, None), None), None);
    assert_eq!(from(hints(Some("  "), Some(0), Some("")), None), None);
    assert_eq!(from(hints(None, Some(100), Some("prehashed")), None), Some(extras(None, Some(100), Some("prehashed"))));
    assert_eq!(
        from(hints(None, Some(42), None), Some("https://cdn.example.com/files/Movie.2024.mkv")),
        Some(extras(Some("Movie.2024.mkv"), Some(42), None))
    );
    assert_eq!(
        from(hints(Some("RealName.mkv"), Some(10), None), Some("https://cdn.example.com/files/hash123.mp4"))
            .and_then(|e| e.filename)
            .as_deref(),
        Some("RealName.mkv")
    );
    assert_eq!(from(hints(None, None, None), Some("https://cdn.example.com/")), None);
    assert_eq!(
        from(hints(None, None, None), Some("https://cdn.example.com/Episode.S01E05.720p.mkv")),
        Some(extras(Some("Episode.S01E05.720p.mkv"), None, None))
    );
}

#[test]
fn subtitle_request_urls() {
    let url = |manifest: &str, type_: &str, id: &str, e: Option<SubtitleRequestExtras>| {
        build_subtitle_request_url(manifest, type_, id, e.as_ref())
    };
    let manifest = "https://addon.example.com/manifest.json";
    assert_eq!(
        url(manifest, "tv", "tt37532893:1:5", Some(extras(Some("Episode Five.mkv"), Some(123), Some("deadbeef")))),
        "https://addon.example.com/subtitles/series/tt37532893%3A1%3A5/videoHash=deadbeef&videoSize=123&filename=Episode%20Five.mkv.json"
    );
    assert_eq!(
        url(manifest, "series", "tt37532893:1:5", Some(extras(Some("  "), None, None))),
        "https://addon.example.com/subtitles/series/tt37532893%3A1%3A5.json"
    );
    assert_eq!(url(manifest, "movie", "tt1234567", None), "https://addon.example.com/subtitles/movie/tt1234567.json");
    assert_eq!(
        url(
            "https://addon.example.com/manifest.json?key=val",
            "movie",
            "tt1234567",
            Some(extras(None, None, Some("abc"))),
        ),
        "https://addon.example.com/subtitles/movie/tt1234567/videoHash=abc.json?key=val"
    );
}

#[test]
fn local_subtitle_uris() {
    for uri in [
        "file:///storage/emulated/0/Movie.en.srt",
        "content://downloads/captions.vtt",
        "android.resource://com.nuvio.app/raw/sample",
        "/storage/emulated/0/Movie.en.srt",
    ] {
        assert!(is_local_subtitle_uri(uri), "{uri}");
    }
    assert!(!is_local_subtitle_uri("https://opensubtitles.example/download/12345"));
    assert!(!is_local_subtitle_uri("http://example.com/sub.srt"));
}

#[test]
fn remote_stream_sidecars_join_the_addon_subtitles() {
    let sidecar = |url: &str, name: &str| crate::streams::StreamSubtitle {
        url: url.to_string(),
        language: "en".to_string(),
        name: Some(name.to_string()),
        headers: None,
    };
    let fetched = [addon_url("addon-en", "en", "https://addon.example/en.srt", "English")];
    let merged = merge_stream_and_addon_subtitles(
        &fetched,
        &[
            sidecar("https://stream.example/en.srt", "Stream English"),
            sidecar("file:///storage/Movie.en.srt", "Downloaded"),
        ],
    );
    assert_eq!(
        merged.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
        ["https://stream.example/en.srt", "https://addon.example/en.srt"]
    );
}
