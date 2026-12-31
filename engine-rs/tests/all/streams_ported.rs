//! StreamClearKeysTest, StreamTitlePreferenceTest, StreamLinkCacheRepositoryTest and
//! StreamAutoPlayLoadingPolicyTest.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use nuvio_engine::debrid::{DebridProviders, DebridSettings, DebridStreamPreferences, DebridStreamPresentation};
use nuvio_engine::player_settings::clear_key_lavf_options;
use nuvio_engine::streams::{
    are_auto_play_sources_loaded, to_stream_clear_keys, AddonStreamGroup, CachedStreamLink, StreamAutoPlayEvaluation,
    StreamAutoPlayMode, StreamAutoPlaySelector, StreamAutoPlaySource, StreamItem, StreamLinkCacheRepository,
    StreamParser, StreamTitlePreference, ExtractSingleUrl, YouTubeStreamResolver,
};
use parking_lot::Mutex;
use serde_json::{json, Value};

const KID: &str = "00112233445566778899aabbccddeeff";
const KEY: &str = "ffeeddccbbaa99887766554433221100";

#[test]
fn addon_streams_accept_the_object_array_and_string_clear_key_shapes() {
    let mut object = serde_json::Map::new();
    object.insert(KID.to_uppercase(), json!(KEY));
    let payload = json!({"streams": [
        {"url": "https://a/1.mpd", "behaviorHints": {"clearKeys": Value::Object(object)}},
        {"url": "https://a/2.mpd", "behaviorHints": {"clearKeys": [
            {"kid": "ABEiM0RVZneImaq7zN3u_w", "k": "_-7dzLuqmYh3ZlVEMyIRAA"},
            {"kid": "broken", "k": KEY}
        ]}},
        {"url": "https://a/3.mpd", "behaviorHints": {"clearKeys": "00112233-4455-6677-8899-aabbccddeeff:/+7dzLuqmYh3ZlVEMyIRAA=="}},
        {"url": "https://a/4.mp4"}
    ]});
    let streams = StreamParser::parse(&payload.to_string(), "Addon", "addon", None).expect("streams");
    let pair = Some(format!("{KID}:{KEY}"));
    let keys: Vec<Option<String>> = streams.iter().map(|s| s.behavior_hints.clear_keys.clone()).collect();
    assert_eq!(keys, vec![pair.clone(), pair.clone(), pair, None]);
}

#[test]
fn invalid_or_duplicate_clear_key_pairs_are_dropped() {
    let text = json!(format!(" {KID}:{KEY} , {KID}:{KEY};nokey "));
    assert_eq!(to_stream_clear_keys(Some(&text)), Some(format!("{KID}:{KEY}")));
    let mut short = serde_json::Map::new();
    short.insert(KID.to_string(), json!("0011"));
    assert_eq!(to_stream_clear_keys(Some(&Value::Object(short))), None);
    assert_eq!(to_stream_clear_keys(Some(&json!(42))), None);
    assert_eq!(to_stream_clear_keys(None), None);
}

#[test]
fn libmpv_gets_the_pairs_as_an_ffmpeg_dictionary_in_mpv_length_quoting() {
    let dict = format!("{KID}={KEY}:{KEY}={KID}");
    let segment = format!("decryption_keys={KID}\\={KEY}\\:{KEY}\\={KID}");
    assert_eq!(
        clear_key_lavf_options(&format!("{KID}:{KEY},{KEY}:{KID}")),
        format!(
            "cenc_decryption_keys=%{}%{dict},decryption_keys=%{}%{dict},seg_format_options=%{}%{segment}",
            dict.len(),
            dict.len(),
            segment.len()
        )
    );
}

#[test]
fn a_single_pair_is_also_given_as_the_one_key_options() {
    let options = clear_key_lavf_options(&format!("{KID}:{KEY}"));
    assert!(options.ends_with(&format!(",cenc_decryption_key={KEY},decryption_key={KEY}")));
    assert!(!clear_key_lavf_options(&format!("{KID}:{KEY},{KEY}:{KID}")).contains("decryption_key="));
}

#[test]
fn a_saved_link_turns_back_into_a_playable_source() {
    let saved = CachedStreamLink {
        url: "https://example.com/a.mkv".to_string(),
        stream_name: "1080p".to_string(),
        addon_name: "Addon".to_string(),
        addon_id: "addon".to_string(),
        cached_at_ms: 1,
        request_headers: BTreeMap::from([("Referer".to_string(), "https://example.com".to_string())]),
        ..Default::default()
    };
    let stream = saved.to_stream_item().expect("stream");
    assert_eq!(stream.playable_direct_url(), Some(saved.url.clone()));
    let sent = stream.behavior_hints.proxy_headers.and_then(|h| h.request).expect("headers");
    assert_eq!(sent.get("Referer").map(String::as_str), Some("https://example.com"));
    assert_eq!(CachedStreamLink { url: String::new(), ..saved }.to_stream_item(), None);
}

#[test]
fn link_cache_keys_keep_their_shapes() {
    assert_eq!(StreamLinkCacheRepository::content_key("movie", "tt123", None, None, None), "movie|tt123");
    let first = StreamLinkCacheRepository::content_key("series", "video-id", Some("tt999"), Some(1), Some(1));
    let second = StreamLinkCacheRepository::content_key("series", "video-id", Some("tt999"), Some(1), Some(2));
    assert_ne!(first, second);
    assert_eq!(first, "series|tt999|s1|e1|video-id");
}

fn group(addon_id: &str, streams: Vec<StreamItem>, is_loading: bool) -> AddonStreamGroup {
    serde_json::from_value::<AddonStreamGroup>(json!({"addonName": addon_id, "addonId": addon_id, "streams": []}))
        .map(|g| AddonStreamGroup { streams, is_loading, ..g })
        .expect("group")
}

#[test]
fn auto_play_waits_only_for_the_sources_it_uses() {
    let installed = BTreeSet::from(["addon:torrentio".to_string()]);
    let plugins_loading = vec![group("addon:torrentio", Vec::new(), false), group("plugin:comet", Vec::new(), true)];
    assert!(are_auto_play_sources_loaded(&plugins_loading, StreamAutoPlaySource::INSTALLED_ADDONS_ONLY, &installed));
    assert!(!are_auto_play_sources_loaded(&plugins_loading, StreamAutoPlaySource::ALL_SOURCES, &installed));

    let addons_loading = vec![group("addon:torrentio", Vec::new(), true), group("plugin:comet", Vec::new(), false)];
    assert!(are_auto_play_sources_loaded(&addons_loading, StreamAutoPlaySource::ENABLED_PLUGINS_ONLY, &installed));

    let both = BTreeSet::from(["addon:torrentio".to_string(), "addon:comet".to_string()]);
    let one_left = vec![
        group("addon:torrentio", Vec::new(), false),
        group("addon:comet", Vec::new(), true),
        group("plugin:mediafusion", Vec::new(), false),
    ];
    assert!(!are_auto_play_sources_loaded(&one_left, StreamAutoPlaySource::INSTALLED_ADDONS_ONLY, &both));
}

const CONTENT_TITLE: &str = "The Legend of Korra";
const TRANSLATED: &str = "Аватар Легенда о Корре";

fn stream_json(release: Option<&str>, binge: Option<&str>) -> Value {
    json!({
        "name": "[TB] StremThru Torz 1080p",
        "addonId": "addon:aio", "addonName": "AIOStreams",
        "url": format!("https://example.test/{}", release.unwrap_or("")),
        "behaviorHints": {"filename": release, "bingeGroup": binge},
    })
}

fn stream_in(release: Option<&str>, binge: Option<&str>) -> StreamItem {
    serde_json::from_value(stream_json(release, binge)).expect("stream")
}

fn stream(release: &str) -> StreamItem {
    stream_in(Some(release), None)
}

fn order(streams: &[StreamItem], title: Option<&str>, enabled: bool) -> Vec<StreamItem> {
    StreamTitlePreference::order(streams, title, enabled)
}

#[test]
fn a_translated_outlier_follows_matches_and_matching_order_stays_stable() {
    let outlier = stream("Аватар Легенда о Корре S03E13.mkv");
    let matching = stream("The.Legend.Of.Korra.(2012).S03E13.1080p.HEVC-GRP.mkv");
    let next = stream("The Legend of Korra S03 E13 720p.mkv");
    assert_eq!(
        order(&[outlier.clone(), matching.clone(), next.clone()], Some(CONTENT_TITLE), true),
        vec![matching, next, outlier]
    );
}

#[test]
fn missing_titles_and_partial_matches_stay_neutral() {
    let streams = vec![
        stream_in(None, None),
        stream("Legend of Something Else S03E13"),
        stream("The Legend of Korra S03E13"),
    ];
    assert_eq!(order(&streams, Some(CONTENT_TITLE), true), streams);
}

#[test]
fn disabled_or_impossible_title_preference_preserves_order() {
    let streams = vec![stream(TRANSLATED), stream(CONTENT_TITLE)];
    assert_eq!(order(&streams, Some(CONTENT_TITLE), false), streams);
    assert_eq!(order(&streams, None, true), streams);
    let translated = vec![stream(TRANSLATED), stream("Another translated title")];
    assert_eq!(order(&translated, Some(CONTENT_TITLE), true), translated);
}

#[test]
fn the_folder_description_works_without_a_filename() {
    let outlier = StreamItem {
        description: Some("📁 Аватар Легенда о Корре S03 · E13\n1080p BluRay".to_string()),
        ..stream_in(None, None)
    };
    let matching = StreamItem {
        description: Some("📁 The Legend Of Korra (2012) S03 · E13\n1080p BluRay".to_string()),
        ..stream_in(None, None)
    };
    assert_eq!(order(&[outlier.clone(), matching.clone()], Some(CONTENT_TITLE), true), vec![matching, outlier]);
}

#[test]
fn list_ordering_works_with_link_resolution_enabled_or_disabled() {
    let outlier = stream("Аватар Легенда о Корре S03E13");
    let matching = stream("The Legend of Korra S03E13");
    let groups = vec![group("addon:aio", vec![outlier.clone(), matching.clone()], false)];
    for enabled in [false, true] {
        let settings = DebridSettings {
            enabled,
            provider_api_keys: BTreeMap::from([(DebridProviders::TORBOX_ID.to_string(), "key".to_string())]),
            ..Default::default()
        };
        let shown = DebridStreamPresentation::apply(&groups, &settings, Some(CONTENT_TITLE));
        assert_eq!(shown[0].streams, vec![matching.clone(), outlier.clone()]);
        let off = DebridSettings {
            stream_preferences: DebridStreamPreferences { prefer_matching_release_titles: false, ..Default::default() },
            ..settings
        };
        let shown = DebridStreamPresentation::apply(&groups, &off, Some(CONTENT_TITLE));
        assert_eq!(shown[0].streams, vec![outlier.clone(), matching.clone()]);
    }
}

#[test]
fn title_ranking_happens_before_debrid_result_limits() {
    let direct = |release: &str| -> StreamItem {
        let mut value = stream_json(Some(release), None);
        value["clientResolve"] = json!({
            "type": "debrid", "service": DebridProviders::TORBOX_ID, "infoHash": "a".repeat(40),
            "fileIdx": 0, "isCached": true,
        });
        serde_json::from_value(value).expect("stream")
    };
    let outlier = direct(TRANSLATED);
    let matching = direct(CONTENT_TITLE);
    let settings = DebridSettings {
        stream_preferences: DebridStreamPreferences { max_results: 1, ..Default::default() },
        ..Default::default()
    };
    assert_eq!(
        DebridStreamPresentation::apply_preferences(&[outlier, matching.clone()], &settings, Some(CONTENT_TITLE)),
        vec![matching]
    );
}

fn evaluate(
    streams: &[StreamItem],
    mode: StreamAutoPlayMode,
    pattern: &str,
    binge: Option<&str>,
    binge_only: bool,
    debrid: bool,
    prefer_titles: bool,
) -> StreamAutoPlayEvaluation {
    StreamAutoPlaySelector::evaluate_auto_play_stream(
        streams,
        mode,
        pattern,
        StreamAutoPlaySource::ALL_SOURCES,
        &BTreeSet::from(["AIOStreams".to_string()]),
        &BTreeSet::new(),
        &BTreeSet::new(),
        binge,
        binge.is_some(),
        binge_only,
        debrid,
        None,
        Some(CONTENT_TITLE),
        prefer_titles,
        None,
        None,
    )
}

#[test]
fn automatic_selection_prefers_a_matching_title_over_a_binge_group() {
    let outlier = stream_in(Some("Аватар Легенда о Корре S03E13"), Some("previous"));
    let matching = stream("The Legend of Korra S03E13");
    for debrid in [false, true] {
        let evaluation = evaluate(
            &[outlier.clone(), matching.clone()], StreamAutoPlayMode::FIRST_STREAM, "", Some("previous"), false, debrid, true,
        );
        assert_eq!(evaluation.stream, Some(matching.clone()));
        assert_eq!(evaluation.ready_streams, vec![matching.clone(), outlier.clone()]);
    }
}

#[test]
fn regex_selection_respects_the_title_preference() {
    let outlier = stream("Аватар Легенда о Корре S03E13");
    let matching = stream("The Legend of Korra S03E13");
    for enabled in [false, true] {
        let evaluation = evaluate(
            &[outlier.clone(), matching.clone()], StreamAutoPlayMode::REGEX_MATCH, "1080p", None, false, false, enabled,
        );
        assert_eq!(evaluation.stream, Some(if enabled { matching.clone() } else { outlier.clone() }));
    }
}

#[test]
fn early_binge_selection_does_not_bypass_the_title_preference() {
    let outlier = stream_in(Some("Аватар Легенда о Корре S03E13"), Some("previous"));
    let matching = stream("The Legend of Korra S03E13");
    let evaluation = evaluate(
        &[outlier, matching], StreamAutoPlayMode::FIRST_STREAM, "", Some("previous"), true, false, true,
    );
    assert_eq!(evaluation.stream, None);
}

#[test]
fn punctuation_accents_and_technical_words_in_the_title_cause_no_penalty() {
    for (title, release) in [
        ("Spider-Man", "SpiderMan.2021.1080p.mkv"),
        ("Amélie", "Amelie.2001.BluRay.mkv"),
        ("Season of the Witch", "Season.of.the.Witch.2011.1080p.mkv"),
    ] {
        let outlier = stream("Unrelated Film 1080p");
        let matching = stream(release);
        assert_eq!(order(&[outlier.clone(), matching.clone()], Some(title), true), vec![matching, outlier]);
    }
}

#[test]
fn the_title_preference_defaults_on_and_can_be_saved_off() {
    assert!(DebridStreamPreferences::default().prefer_matching_release_titles);
    let empty: DebridStreamPreferences = serde_json::from_str("{}").expect("preferences");
    assert!(empty.prefer_matching_release_titles);
    let off: DebridStreamPreferences =
        serde_json::from_str("{\"preferMatchingReleaseTitles\":false}").expect("preferences");
    assert!(!off.prefer_matching_release_titles);
}

// YouTubeStreamResolverTest.kt and StreamYouTubeTest.kt

const VIDEO_ID: &str = "dQw4w9WgXcQ";
const WATCH_URL: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
const MANIFEST_URL: &str = "https://manifest.googlevideo.com/api/manifest/hls_variant/id/1/file/index.m3u8";

fn youtube(fields: Value) -> StreamItem {
    let mut value = json!({
        "name": "YouTube", "description": "Watch on YouTube", "ytId": VIDEO_ID,
        "addonName": "TestAddon", "addonId": "test.addon", "behaviorHints": {"bingeGroup": "yt"},
    });
    for (key, field) in fields.as_object().expect("object") {
        value[key.as_str()] = field.clone();
    }
    serde_json::from_value(value).expect("stream")
}

type Asked = Arc<Mutex<Vec<String>>>;

fn resolver(in_app: bool, answer: Option<&str>) -> (YouTubeStreamResolver, Asked) {
    let asked: Asked = Arc::default();
    let seen = asked.clone();
    let answer = answer.map(str::to_string);
    let extract: ExtractSingleUrl = Arc::new(move |url: String| -> futures::future::BoxFuture<'static, Option<String>> {
        seen.lock().push(url);
        let answer = answer.clone();
        Box::pin(async move { answer })
    });
    (YouTubeStreamResolver::new(in_app, extract), asked)
}

#[tokio::test]
async fn in_app_playback_resolves_the_watch_url_and_sets_only_the_stream_url() {
    assert_eq!(YouTubeStreamResolver::watch_url(VIDEO_ID), WATCH_URL);
    let (resolver, asked) = resolver(true, Some(MANIFEST_URL));
    let stream = youtube(json!({}));
    let resolved = resolver.resolve(&stream).await.expect("resolved");
    assert_eq!(*asked.lock(), vec![WATCH_URL.to_string()]);
    assert_eq!(resolved, StreamItem { url: Some(MANIFEST_URL.to_string()), ..stream });
    assert_eq!(resolved.playable_direct_url().as_deref(), Some(MANIFEST_URL));
    assert_eq!(resolved.you_tube_id_to_resolve(), None);
}

#[tokio::test]
async fn the_resolved_url_and_the_id_are_trimmed() {
    let padded = format!(" {MANIFEST_URL}\n");
    let (resolver, asked) = resolver(true, Some(&padded));
    let resolved = resolver.resolve(&youtube(json!({"ytId": format!("  {VIDEO_ID} ")}))).await.expect("resolved");
    assert_eq!(resolved.url.as_deref(), Some(MANIFEST_URL));
    assert_eq!(*asked.lock(), vec![WATCH_URL.to_string()]);
}

#[tokio::test]
async fn a_failed_or_blank_extraction_gives_nothing() {
    for answer in [None, Some("   ")] {
        let (resolver, _asked) = resolver(true, answer);
        assert_eq!(resolver.resolve(&youtube(json!({}))).await, None);
    }
}

#[tokio::test]
async fn without_in_app_playback_the_watch_page_opens_externally() {
    let (resolver, asked) = resolver(false, Some(MANIFEST_URL));
    let stream = youtube(json!({}));
    let resolved = resolver.resolve(&stream).await.expect("resolved");
    assert!(asked.lock().is_empty());
    assert_eq!(resolved, StreamItem { external_url: Some(WATCH_URL.to_string()), ..stream });
    assert!(resolved.should_open_externally());
    assert_eq!(resolved.external_open_url().as_deref(), Some(WATCH_URL));
    assert_eq!(resolved.you_tube_id_to_resolve(), None);
}

#[tokio::test]
async fn streams_that_need_no_resolving_are_returned_untouched() {
    let (resolver, asked) = resolver(true, Some(MANIFEST_URL));
    for stream in [
        youtube(json!({"url": "https://example.com/video.mp4"})),
        youtube(json!({"externalUrl": "https://example.com/watch"})),
        youtube(json!({"infoHash": "0123456789abcdef0123456789abcdef01234567"})),
        youtube(json!({"ytId": null, "url": "https://example.com/video.mp4"})),
    ] {
        assert_eq!(resolver.resolve(&stream).await, Some(stream));
    }
    assert!(asked.lock().is_empty());
}

#[test]
fn only_a_stream_with_nothing_but_a_youtube_id_needs_resolving() {
    let id = |fields| youtube(fields).you_tube_id_to_resolve();
    assert_eq!(id(json!({})), Some(VIDEO_ID.to_string()));
    assert_eq!(id(json!({"ytId": format!("  {VIDEO_ID}\n")})), Some(VIDEO_ID.to_string()));
    for blank in [Value::Null, json!(""), json!("   ")] {
        assert_eq!(id(json!({"ytId": blank})), None);
    }
    assert_eq!(id(json!({"url": "https://example.com/video.mp4"})), None);
    assert_eq!(id(json!({"externalUrl": "https://example.com/watch"})), None);
    assert_eq!(id(json!({"infoHash": "0123456789abcdef0123456789abcdef01234567"})), None);
    assert_eq!(id(json!({"clientResolve": {"type": "debrid", "service": "realdebrid", "isCached": true}})), None);
    assert_eq!(id(json!({"url": " ", "externalUrl": ""})), Some(VIDEO_ID.to_string()));
}

#[test]
fn a_youtube_only_stream_is_selectable_but_not_yet_playable_directly() {
    let stream = youtube(json!({}));
    assert!(stream.is_selectable_for_playback(false));
    assert!(stream.is_selectable_for_playback(true));
    assert!(stream.has_playable_source());
    assert_eq!(stream.playable_direct_url(), None);
    assert!(!stream.should_open_externally());
    assert!(!stream.is_torrent_stream());
    let nothing = youtube(json!({"ytId": null}));
    assert!(!nothing.is_selectable_for_playback(false));
    assert!(!nothing.has_playable_source());
}
