//! DebridStreamPresentationTest.kt

use std::collections::BTreeMap;

use nuvio_engine::debrid::{
    DebridProviders, DebridSettings, DebridStreamAudioTag as Audio, DebridStreamCodecFilter, DebridStreamEncode as Encode,
    DebridStreamFormatter, DebridStreamLanguage as Lang, DebridStreamMetadata, DebridStreamMinimumQuality,
    DebridStreamPreferences, DebridStreamPresentation, DebridStreamQuality as Quality, DebridStreamResolution as Resolution,
    DebridStreamSortCriterion, DebridStreamSortMode,
};
use nuvio_engine::streams::{AddonStreamGroup, StreamBadge, StreamItem};
use serde_json::{json, Value};

fn item(value: Value) -> StreamItem {
    serde_json::from_value(value).expect("stream")
}

fn torbox(name: &str, filename: &str, size: i64) -> StreamItem {
    torbox_state(name, filename, size, "CACHED")
}

fn torbox_state(name: &str, filename: &str, size: i64, state: &str) -> StreamItem {
    let hash: String = format!("abcdef1234567890abcdef1234567890abcdef12{size}").chars().take(40).collect();
    item(json!({
        "name": name,
        "infoHash": hash,
        "addonName": "Addon",
        "addonId": "addon:test",
        "behaviorHints": { "filename": filename, "videoSize": size },
        "debridCacheStatus": {
            "providerId": DebridProviders::TORBOX_ID,
            "providerName": "Torbox",
            "state": state,
            "cachedName": filename,
            "cachedSize": size,
        },
    }))
}

fn premiumize(name: &str, filename: &str, size: i64, title: Option<&str>) -> StreamItem {
    item(json!({
        "name": name,
        "addonName": "Torrentio",
        "addonId": "addon:torrentio",
        "clientResolve": {
            "type": "debrid",
            "service": DebridProviders::PREMIUMIZE_ID,
            "filename": filename,
            "title": title,
            "isCached": true,
            "stream": { "raw": { "filename": filename, "size": size, "parsed": { "resolution": "2160p" } } },
        },
    }))
}

fn keys(provider: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(provider.to_string(), "key".to_string())])
}

fn with_torbox() -> DebridSettings {
    DebridSettings { enabled: true, provider_api_keys: keys(DebridProviders::TORBOX_ID), ..Default::default() }
}

fn with_preferences(preferences: DebridStreamPreferences) -> DebridSettings {
    DebridSettings { stream_preferences: preferences, ..with_torbox() }
}

fn group(streams: Vec<StreamItem>) -> Vec<AddonStreamGroup> {
    serde_json::from_value(json!([{ "addonName": "Addon", "addonId": "addon:test", "streams": streams }])).expect("group")
}

fn presented(streams: Vec<StreamItem>, settings: &DebridSettings) -> Vec<StreamItem> {
    let mut groups = DebridStreamPresentation::apply(&group(streams), settings, None);
    assert_eq!(groups.len(), 1);
    groups.remove(0).streams
}

fn names(streams: &[StreamItem]) -> Vec<&str> {
    streams.iter().map(|s| s.name.as_deref().unwrap_or("")).collect()
}

fn quality_trio() -> Vec<StreamItem> {
    vec![
        torbox("Low", "Movie.720p.BluRay.x264-GRP.mkv", 4_000_000_000),
        torbox("Large", "Movie.2160p.BluRay.REMUX.HEVC-GRP.mkv", 40_000_000_000),
        torbox("Mid", "Movie.1080p.WEB-DL.HEVC-GRP.mkv", 10_000_000_000),
    ]
}

#[test]
fn any_minimum_quality_requires_no_resolution() {
    let settings = DebridSettings { stream_max_results: 5, ..Default::default() };
    assert!(DebridStreamMetadata::effective_preferences(&settings).required_resolutions.is_empty());
    let saved = DebridStreamPreferences {
        required_resolutions: vec![
            Resolution::P2160, Resolution::P1440, Resolution::P1080, Resolution::P720, Resolution::P576,
            Resolution::P480, Resolution::P360,
        ],
        ..Default::default()
    };
    assert!(saved.without_implied_resolution_rule().required_resolutions.is_empty());
}

#[test]
fn formats_cached_addon_torrent_streams_with_custom_templates() {
    let stream = torbox("Torrent", "Lost.S01E01.2160p.WEB-DL.H265.AAC-NAKSU.mkv", 8_589_934_592);
    let settings = DebridSettings {
        stream_name_template: "{stream.resolution} {service.shortName} {service.cached::istrue[\"Ready\"||\"Not Ready\"]}".into(),
        stream_description_template: "{stream.quality} {stream.encode}\n{stream.size::bytes}\n{stream.filename}".into(),
        ..with_torbox()
    };
    let formatted = DebridStreamFormatter::default().format(&stream, &settings, None);
    assert_eq!(formatted.name.as_deref(), Some("2160p TB Ready"));
    let description = formatted.description.unwrap_or_default();
    assert!(description.contains("WEB-DL HEVC"), "{description}");
    assert!(description.contains("8 GB"), "{description}");
    assert!(description.contains("Lost.S01E01.2160p.WEB-DL.H265.AAC-NAKSU.mkv"), "{description}");
}

#[test]
fn blank_templates_preserve_the_original_name_and_description() {
    let mut stream = torbox("Original torrent", "Movie.2026.1080p.WEB-DL.H265-GRP.mkv", 4_000_000_000);
    stream.description = Some("Original addon details".into());
    let settings = DebridSettings {
        stream_name_template: String::new(),
        stream_description_template: String::new(),
        ..with_torbox()
    };
    let formatted = DebridStreamFormatter::default().format(&stream, &settings, None);
    assert_eq!(formatted.name.as_deref(), Some("Original torrent"));
    assert_eq!(formatted.description.as_deref(), Some("Original addon details"));
}

#[test]
fn formats_existing_stream_badges_in_template_values() {
    let mut stream = torbox("Torrent", "Movie.2024.2160p.BluRay.REMUX.TrueHD.7.1-GRP.mkv", 40_000_000_000);
    let badge: StreamBadge =
        serde_json::from_value(json!({ "name": "TRUEHD", "imageURL": "https://example.test/truehd.png" })).unwrap();
    stream.badges = vec![badge];
    let settings = DebridSettings {
        stream_name_template: "{stream.rseMatched::join(' | ')}".into(),
        stream_description_template: "{stream.regexMatched::~TRUEHD[\"has-truehd\"||\"missing-truehd\"]}".into(),
        ..with_torbox()
    };
    let formatted = DebridStreamFormatter::default().format(&stream, &settings, None);
    assert_eq!(formatted.name.as_deref(), Some("TRUEHD"));
    assert_eq!(formatted.description.as_deref(), Some("has-truehd"));
    assert_eq!(formatted.badges.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), vec!["TRUEHD"]);
    assert_eq!(
        formatted.badges.iter().map(|b| b.image_url.as_str()).collect::<Vec<_>>(),
        vec!["https://example.test/truehd.png"]
    );
}

#[test]
fn default_formatter_replaces_addon_source_labels_for_managed_streams() {
    let stream = premiumize(
        "[P2P] Torrentio 2160p - PM Instant",
        "The.Boys.S03E01.Payback.2160p.WEB-DL.H265.mkv",
        12_000_000_000,
        None,
    );
    let settings = DebridSettings {
        enabled: true,
        provider_api_keys: keys(DebridProviders::PREMIUMIZE_ID),
        ..Default::default()
    };
    let result = presented(vec![stream], &settings);
    assert_eq!(result.len(), 1);
    let name = result[0].name.clone().unwrap_or_default();
    assert_eq!(name, "2160p PM Instant");
    for word in ["p2p", "torrent", "torrentio", "comet"] {
        assert!(!name.to_lowercase().contains(word), "{name}");
    }
}

#[test]
fn preserves_original_addon_order_by_default() {
    let result = presented(quality_trio(), &with_torbox());
    assert_eq!(names(&result), vec!["720p TB Instant", "2160p TB Instant", "1080p TB Instant"]);
}

#[test]
fn sorts_by_best_quality_when_quality_criteria_are_selected() {
    let settings = with_preferences(DebridStreamPreferences {
        sort_criteria: DebridStreamSortCriterion::default_order(),
        ..Default::default()
    });
    let result = presented(quality_trio(), &settings);
    assert_eq!(names(&result), vec!["2160p TB Instant", "1080p TB Instant", "720p TB Instant"]);
}

#[test]
fn preferred_language_sinks_foreign_streams_and_breaks_quality_ties() {
    let foreign = torbox("HUN 2160p", "72.HOURS.2026.2160p.NF.WEB-DL.DDP5.1.H.265.HUN-GS88.mkv", 15_000_000_000);
    let untagged4k = torbox("Untagged 2160p", "72.Hours.2026.2160p.NF.WEB-DL.DDP5.1.H.265-FLUX.mkv", 14_000_000_000);
    let untagged1080 = torbox("Untagged 1080p", "72.Hours.2026.1080p.NF.WEB-DL.DDP5.1.H.265-FLUX.mkv", 6_000_000_000);
    let english = torbox("ENG 1080p", "72.Hours.2026.1080p.NF.WEB-DL.DDP5.1.H.265.ENG-GRP.mkv", 5_000_000_000);
    let settings = with_preferences(DebridStreamPreferences { preferred_languages: vec![Lang::EN], ..Default::default() });
    let ordered = DebridStreamPresentation::apply_preferences(&[foreign, untagged1080, english, untagged4k], &settings, None);
    assert_eq!(names(&ordered), vec!["Untagged 2160p", "ENG 1080p", "Untagged 1080p", "HUN 2160p"]);
}

#[test]
fn required_language_keeps_untagged_streams_and_drops_dubs() {
    let untagged = torbox("Untagged", "Avatar.The.Last.Airbender.S03E07.1080p.BluRay.x264-CiNEFiLE.mkv", 2_000_000_000);
    let dub = torbox("HebDub", "Avatar.The.Last.Airbender.S03E07.720p.WEB-DL.h264-HebDub-TZIPORA.mkv", 500_000_000);
    let settings = with_preferences(DebridStreamPreferences { required_languages: vec![Lang::EN], ..Default::default() });
    let filtered = DebridStreamPresentation::apply_preferences(&[untagged, dub], &settings, None);
    assert_eq!(names(&filtered), vec!["Untagged"]);
}

#[test]
fn applies_debrid_sort_filters_and_limits_without_removing_normal_urls() {
    let mut streams = quality_trio();
    streams.push(item(json!({
        "name": "Resolved addon URL",
        "url": "https://example.test/video.m3u8",
        "addonName": "Addon",
        "addonId": "addon:test",
    })));
    let settings = DebridSettings {
        stream_max_results: 2,
        stream_sort_mode: DebridStreamSortMode::QUALITY_DESC,
        stream_minimum_quality: DebridStreamMinimumQuality::P1080,
        stream_codec_filter: DebridStreamCodecFilter::HEVC,
        ..with_torbox()
    };
    let result = presented(streams, &settings);
    assert_eq!(names(&result), vec!["2160p TB Instant", "1080p TB Instant", "Resolved addon URL"]);
}

#[test]
fn hides_addon_torrent_streams_that_are_not_cached() {
    let cached = torbox("Cached", "Movie.1080p.WEB-DL.HEVC-GRP.mkv", 10_000_000_000);
    let uncached = torbox_state("Uncached", "Movie.2160p.WEB-DL.HEVC-GRP.mkv", 20_000_000_000, "NOT_CACHED");
    let result = presented(vec![cached, uncached], &with_torbox());
    assert_eq!(names(&result), vec!["1080p TB Instant"]);
}

#[test]
fn leaves_cloud_service_results_untouched_when_link_resolving_is_off() {
    let uncached = torbox_state("Uncached", "Movie.2160p.WEB-DL.HEVC-GRP.mkv", 20_000_000_000, "NOT_CACHED");
    let settings = DebridSettings { enabled: false, ..with_torbox() };
    assert_eq!(names(&presented(vec![uncached], &settings)), vec!["Uncached"]);
}

#[test]
fn formats_filtered_debrid_streams_with_the_facts_computed_while_filtering() {
    let settings = DebridSettings {
        stream_preferences: DebridStreamPreferences { excluded_encodes: vec![Encode::AVC], ..Default::default() },
        stream_name_template: "{stream.resolution} {stream.quality} {stream.encode}".into(),
        stream_description_template: "{stream.filename}".into(),
        ..with_torbox()
    };
    let passthrough = item(json!({
        "name": "Regular",
        "url": "https://example.com/movie.mkv",
        "addonName": "Addon",
        "addonId": "addon:test",
    }));
    let debrid = vec![
        torbox("Torrent", "Movie.2023.1080p.WEB-DL.DDP5.1.x265-GRP.mkv", 4_000_000_000),
        torbox("Torrent", "Movie.2023.2160p.BluRay.Remux.DV.HDR.HEVC.DTS-HD.MA-SGF.mkv", 40_000_000_000),
        torbox("Torrent", "Movie.2023.720p.WEBRip.AAC.x264-GRP.mkv", 1_000_000_000),
        torbox("Torrent", "Movie.2023.1440p.HDTV.HDR.AV1.mkv", 6_000_000_000),
    ];
    let mut all = debrid.clone();
    all.push(passthrough.clone());
    let result = presented(all, &settings);

    let formatter = DebridStreamFormatter::default();
    let mut expected: Vec<StreamItem> = DebridStreamPresentation::apply_preferences(&debrid, &settings, None)
        .iter()
        .map(|s| formatter.format(s, &settings, None))
        .collect();
    expected.push(passthrough);
    assert_eq!(result, expected);
    assert_eq!(
        names(&result[..result.len() - 1]),
        vec!["1080p WEB-DL HEVC", "2160p BluRay REMUX HEVC", "1440p HDTV AV1"]
    );
}

fn languages(stream: &StreamItem) -> Vec<Lang> {
    DebridStreamMetadata::facts(stream, &DebridStreamPreferences::default()).languages
}

#[test]
fn reads_languages_from_release_name_words() {
    let read = |filename: &str| languages(&torbox("Torrent", filename, 1_000_000_000));
    // The fork keeps language appearance order rather than enum order.
    assert_eq!(read("Movie.2023.1080p.WEB-DL.ITA.ENG.x264-GRP.mkv"), vec![Lang::IT, Lang::EN]);
    assert_eq!(read("Movie.2023.TRUEFRENCH.1080p.WEB-DL.x265-GRP.mkv"), vec![Lang::FR]);
    assert_eq!(read("Movie.2023.FRENCH.1080p.WEB-DL.x265-GRP.mkv"), vec![Lang::FR]);
    assert_eq!(read("Movie.2023.German.DL.1080p.BluRay.x264-GRP.mkv"), vec![Lang::DE]);
    assert_eq!(read("Movie (2023) [BluRay][Castellano].mkv"), vec![Lang::ES]);
    assert_eq!(read("Movie.2023.MULTI.1080p.BluRay.x264-GRP.mkv"), vec![Lang::MULTI]);
    assert_eq!(read("Por.Siempre.2023.1080p.WEB-DL.x264-GRP.mkv"), Vec::<Lang>::new());
    assert_eq!(read("Movie.2023.1080p.WEB-DL.x264-GRP.mkv"), Vec::<Lang>::new());
}

fn with_parsed(mut stream: StreamItem, change: impl FnOnce(&mut Value)) -> StreamItem {
    let mut value = serde_json::to_value(&stream).unwrap();
    change(&mut value["clientResolve"]["stream"]["raw"]["parsed"]);
    stream = item(value);
    stream
}

#[test]
fn accepts_release_name_words_in_parsed_languages() {
    let stream = with_parsed(premiumize("PM Instant", "Movie.2023.2160p.WEB-DL.H265.mkv", 12_000_000_000, None), |p| {
        p["languages"] = json!(["ita", "Eng", "klingon"]);
    });
    assert_eq!(languages(&stream), vec![Lang::IT, Lang::EN]);
}

#[test]
fn required_language_keeps_streams_whose_release_name_only_has_the_language_word() {
    let italian = torbox("First", "Movie.2023.1080p.WEB-DL.ITA.x264-GRP.mkv", 1_000_000_000);
    let english = torbox("Second", "Movie.2023.1080p.WEB-DL.ENG.x264-GRP.mkv", 2_000_000_000);
    let settings = with_preferences(DebridStreamPreferences { required_languages: vec![Lang::IT], ..Default::default() });
    let result = DebridStreamPresentation::apply_preferences(&[italian, english], &settings, None);
    assert_eq!(names(&result), vec!["First"]);
}

#[test]
fn reads_resolution_quality_audio_and_release_group_from_scene_names() {
    let facts = |filename: &str| {
        DebridStreamMetadata::facts(&torbox("Torrent", filename, 1_000_000_000), &DebridStreamPreferences::default())
    };
    let web = facts("Movie.2023.1080p.UHD.WEB.EAC3.5.1.H.264-NTb.mkv");
    assert_eq!(web.resolution, Resolution::P1080);
    assert_eq!(web.quality, Quality::WEB_DL);
    assert_eq!(web.audio_tags, vec![Audio::DD_PLUS]);
    assert_eq!(web.release_group, "NTb");
    assert_eq!(facts("Movie.2023.1080p.WEB-DL.mkv").release_group, "");
}

#[test]
fn does_not_read_title_words_as_the_stream_language() {
    let read = |filename: &str, title: &str| languages(&premiumize("PM Instant", filename, 1_000_000_000, Some(title)));
    assert_eq!(read("The.French.Dispatch.2021.1080p.BluRay.x264-GRP.mkv", "The French Dispatch"), Vec::<Lang>::new());
    assert_eq!(read("The.Italian.Job.2003.1080p.BluRay.ENG.x264-GRP.mkv", "The Italian Job"), vec![Lang::EN]);
    assert_eq!(read("The Italian Job (2003) 1080p BluRay ITA AC3.mkv", "The Italian Job"), vec![Lang::IT]);
    assert_eq!(read("French.2020.FRENCH.1080p.WEB-DL.x264-GRP.mkv", "French"), vec![Lang::FR]);
}

#[test]
fn does_not_read_the_parsed_title_as_the_stream_language() {
    let stream = with_parsed(
        premiumize("PM Instant", "The.French.Dispatch.2021.1080p.BluRay.ITA.x264-GRP.mkv", 1_000_000_000, None),
        |p| p["parsedTitle"] = json!("The French Dispatch"),
    );
    assert_eq!(languages(&stream), vec![Lang::IT]);
}

#[test]
fn required_language_hides_streams_whose_title_only_has_the_language_word() {
    let title = "The Italian Job";
    let first = premiumize("First", "The.Italian.Job.2003.1080p.BluRay.ENG.x264-GRP.mkv", 1_000_000_000, Some(title));
    let second = premiumize("Second", "The.Italian.Job.2003.1080p.BluRay.ITA.x264-GRP.mkv", 2_000_000_000, Some(title));
    let settings = DebridSettings {
        enabled: true,
        provider_api_keys: keys(DebridProviders::PREMIUMIZE_ID),
        stream_preferences: DebridStreamPreferences { required_languages: vec![Lang::IT], ..Default::default() },
        ..Default::default()
    };
    let result = DebridStreamPresentation::apply_preferences(&[first, second], &settings, None);
    assert_eq!(names(&result), vec!["Second"]);
}
