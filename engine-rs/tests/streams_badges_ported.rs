//! StreamBadgePresentationTest.kt and StreamSourceTaskTest.kt (the cancellation case is a Kotlin
//! coroutine rule: a dropped Rust future returns nothing at all).

use nuvio_engine::streams::{
    parse_stream_badge_import, run_stream_source_task, AddonStreamGroup, StreamBadgePresentation, StreamBadgeRules,
};
use serde_json::{json, Value};

fn rules(imports: Value) -> StreamBadgeRules {
    serde_json::from_value(json!({ "imports": imports })).expect("rules")
}

fn filter(name: &str, pattern: &str, image: &str) -> Value {
    json!({ "id": "", "groupId": "", "name": name, "pattern": pattern, "imageURL": image, "isEnabled": true,
            "tagColor": "", "tagStyle": "", "textColor": "", "borderColor": "" })
}

fn group(streams: Value) -> Vec<AddonStreamGroup> {
    serde_json::from_value(json!([{ "addonName": "Mixed", "addonId": "mixed", "streams": streams }])).expect("group")
}

fn badge_names(rules: &StreamBadgeRules, groups: &[AddonStreamGroup]) -> Vec<Vec<String>> {
    let presented = StreamBadgePresentation::apply(groups, rules);
    assert_eq!(presented.len(), 1);
    presented[0].streams.iter().map(|s| s.badges.iter().map(|b| b.name.clone()).collect()).collect()
}

fn direct(name: &str) -> Value {
    json!({ "name": name, "url": "https://example.test/movie.mp4", "addonName": "Direct", "addonId": "direct" })
}

#[test]
fn parses_the_fusion_badge_url_payload_shape() {
    let payload = r##"{
      "filters": [{
        "borderColor": "#27C04F", "groupId": "media", "id": "remux",
        "imageURL": "https://example.test/remux.png", "isEnabled": true, "name": "REMUX",
        "pattern": "(?i)\\bremux\\b", "tagColor": "#27C04F", "tagStyle": "filled",
        "textColor": "#FFFFFF", "type": "filter"
      }],
      "groups": [{ "color": "#96CEB4", "id": "media", "isExpanded": true, "name": "Media Source" }]
    }"##;
    let import = parse_stream_badge_import("https://example.test/fusion-tags-ume.json", payload).expect("import");
    assert_eq!(import.source_url, "https://example.test/fusion-tags-ume.json");
    assert_eq!(import.filters.len(), 1);
    assert_eq!(import.filters[0].name, "REMUX");
    assert_eq!(import.filters[0].pattern, r"(?i)\bremux\b");
    assert_eq!(import.filters[0].image_url, "https://example.test/remux.png");
    assert_eq!(import.groups.len(), 1);
    assert_eq!(import.groups[0].name, "Media Source");
}

#[test]
fn attaches_badges_to_every_supported_stream_shape() {
    let rules = rules(json!([{
        "sourceUrl": "https://example.test/badges.json",
        "filters": [
            filter("WEB", "(?i)web-dl", "https://example.test/web.png"),
            filter("REMUX", r"(?i)\bremux\b", "https://example.test/remux.png"),
            filter("PLUGIN", "(?i)plugin-source", "https://example.test/plugin.png"),
            filter("TRUEHD", "(?i)truehd", "https://example.test/truehd.png"),
        ],
    }]));
    let groups = group(json!([
        { "name": "Movie.2026.1080p.WEB-DL-GRP", "url": "https://example.test/movie.mp4",
          "addonName": "Direct", "addonId": "direct",
          "badges": [{ "name": "EXISTING", "imageURL": "https://example.test/existing.png" }] },
        { "infoHash": "abcdef1234567890abcdef1234567890abcdef12", "addonName": "Addon", "addonId": "addon:test",
          "behaviorHints": { "filename": "Movie.2026.2160p.REMUX-GRP.mkv" } },
        { "title": "Plugin result", "externalUrl": "https://example.test/plugin.m3u8", "sourceName": "plugin-source",
          "addonName": "Plugin Source", "addonId": "plugin:test" },
        { "name": "Cached", "infoHash": "1234567890abcdef1234567890abcdef12345678",
          "addonName": "Addon", "addonId": "addon:test",
          "debridCacheStatus": { "providerId": "torbox", "providerName": "Torbox", "state": "CACHED",
                                 "cachedName": "Movie.2026.TrueHD.7.1-GRP.mkv" } },
    ]));
    assert_eq!(
        badge_names(&rules, &groups),
        vec![vec!["EXISTING", "WEB"], vec!["REMUX"], vec!["PLUGIN"], vec!["TRUEHD"]]
    );
}

#[test]
fn uses_only_the_active_badge_import() {
    let rules = rules(json!([
        { "sourceUrl": "https://example.test/inactive.json", "isActive": false,
          "filters": [filter("INACTIVE", "(?i)web-dl", "https://example.test/inactive.png")] },
        { "sourceUrl": "https://example.test/active.json", "isActive": true,
          "filters": [filter("ACTIVE", "(?i)web-dl", "https://example.test/active.png")] },
    ]));
    let groups = group(json!([direct("Movie.2026.1080p.WEB-DL-GRP")]));
    assert_eq!(badge_names(&rules, &groups), vec![vec!["ACTIVE"]]);
}

#[test]
fn applies_new_rules_after_reusing_the_previous_ones() {
    let single = |name: &str, pattern: &str| {
        rules(json!([{ "sourceUrl": "https://example.test/badges.json",
                       "filters": [filter(name, pattern, &format!("https://example.test/{name}.png"))] }]))
    };
    let groups = group(json!([direct("Movie.2026.2160p.WEB-DL.REMUX-GRP")]));
    let names = |r: &StreamBadgeRules| badge_names(r, &groups).remove(0);

    let web = single("WEB", "(?i)web-dl");
    assert_eq!(names(&web), vec!["WEB"]);
    assert_eq!(names(&web), vec!["WEB"]);
    assert_eq!(names(&single("WEB", "(?i)web-dl")), vec!["WEB"]);
    assert_eq!(names(&single("REMUX", "(?i)remux")), vec!["REMUX"]);
    assert_eq!(names(&StreamBadgeRules::default()), Vec::<String>::new());
    assert_eq!(names(&web), vec!["WEB"]);
}

#[tokio::test]
async fn a_hung_source_settles_as_an_error_instead_of_waiting_forever() {
    let result = run_stream_source_task(20, std::future::pending::<anyhow::Result<()>>()).await;
    let error = result.expect_err("timeout");
    assert_eq!(error.to_string(), "Stream source timed out. Please try again.");
}

#[tokio::test]
async fn a_failed_source_does_not_prevent_a_later_title_from_succeeding() {
    let failed = run_stream_source_task(5_000, async { Err::<i32, _>(anyhow::anyhow!("malformed response")) }).await;
    assert!(failed.is_err());
    let ok = run_stream_source_task(5_000, async { Ok(3) }).await;
    assert_eq!(ok.unwrap(), 3);
}
