//! Ports of the Kotlin track selection, audio restore, language and subtitle parsing tests.

use crate::player_settings::*;

fn subtitle_track(index: i32, language: Option<&str>, forced: bool) -> SubtitleTrack {
    SubtitleTrack {
        index,
        id: format!("track-{index}"),
        label: format!("Track {index}"),
        language: language.map(str::to_string),
        is_forced: forced,
        ..Default::default()
    }
}

fn addon_url(id: &str, language: &str, url: &str) -> AddonSubtitle {
    AddonSubtitle {
        id: id.to_string(),
        url: url.to_string(),
        language: language.to_string(),
        display: id.to_string(),
        addon_name: Some("Addon".to_string()),
        ..Default::default()
    }
}

fn addon(id: &str, language: &str) -> AddonSubtitle {
    addon_url(id, language, &format!("https://example.com/{id}.srt"))
}

fn audio(language: &str) -> AudioTrack {
    AudioTrack {
        index: 0,
        id: "audio-0".to_string(),
        label: language.to_string(),
        language: Some(language.to_string()),
        is_selected: true,
    }
}

fn named_audio(index: i32, id: &str, label: &str, language: Option<&str>) -> AudioTrack {
    AudioTrack {
        index,
        id: id.to_string(),
        label: label.to_string(),
        language: language.map(str::to_string),
        is_selected: false,
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

const FORCED: SubtitleAutoSelectionMode = SubtitleAutoSelectionMode::ForcedOnly;
const NORMAL: SubtitleAutoSelectionMode = SubtitleAutoSelectionMode::NormalOnly;

fn plan(audio_language: &str, preferred_subtitles: &[&str], use_forced: bool) -> SubtitleAutoSelectionPlan {
    resolve_subtitle_auto_selection_plan(
        Some(&audio(audio_language)),
        &strings(&[audio_language]),
        &strings(preferred_subtitles),
        use_forced,
    )
    .expect("plan")
}

#[test]
fn forced_selection_follows_preferred_language() {
    let tracks = [
        subtitle_track(0, Some("ja"), true),
        subtitle_track(1, Some("en"), false),
        subtitle_track(2, Some("en"), true),
    ];
    let en = audio("en");
    assert_eq!(find_preferred_subtitle_track_index(&tracks, &strings(&["en"]), FORCED, Some(&en)), 2);
    assert_eq!(find_preferred_subtitle_track_index(&tracks[..2], &strings(&["en"]), FORCED, Some(&en)), -1);
}

#[test]
fn selection_plan_depends_on_audio_language() {
    let matching = plan("en", &["en", "fr"], true);
    assert_eq!((matching.targets, matching.mode), (strings(&["en"]), FORCED));

    let secondary_only = plan("fr", &["en", "fr"], true);
    assert_eq!((secondary_only.targets, secondary_only.mode), (strings(&["en", "fr"]), NORMAL));

    let no_target = plan("ja", &[], true);
    assert_eq!((no_target.targets, no_target.mode), (strings(&["ja"]), FORCED));

    let brazilian = plan("pt", &["pt-br"], true);
    assert_eq!((brazilian.targets, brazilian.mode), (strings(&["pt-br"]), FORCED));

    assert!(resolve_subtitle_auto_selection_plan(None, &strings(&["en"]), &strings(&["en"]), true).is_none());
}

#[test]
fn different_or_unforced_setting_uses_normal_subtitles() {
    let tracks = [subtitle_track(0, Some("en"), true), subtitle_track(1, Some("en"), false)];
    let other = plan("ja", &["en", "fr"], true);
    assert_eq!(other.mode, NORMAL);
    assert_eq!(find_preferred_subtitle_track_index(&tracks, &other.targets, other.mode, Some(&audio("ja"))), 1);

    let off = plan("en", &["en"], false);
    assert_eq!(off.mode, NORMAL);
    assert_eq!(find_preferred_subtitle_track_index(&tracks, &off.targets, off.mode, None), 1);
    assert_eq!(find_preferred_subtitle_track_index(&tracks[..1], &strings(&["en"]), NORMAL, None), -1);
}

#[test]
fn forced_selection_uses_labels_and_needs_matching_audio() {
    let mut labelled = subtitle_track(0, None, true);
    labelled.label = "English Forced".to_string();
    assert_eq!(find_preferred_subtitle_track_index(&[labelled], &strings(&["en"]), FORCED, Some(&audio("en"))), 0);

    let tracks = [subtitle_track(0, Some("en"), true)];
    let targets = strings(&["en"]);
    assert_eq!(find_preferred_subtitle_track_index(&tracks, &targets, FORCED, None), -1);
    assert_eq!(find_preferred_subtitle_track_index(&tracks, &targets, FORCED, Some(&audio("ja"))), -1);
    assert_eq!(find_preferred_subtitle_track_index(&tracks, &targets, FORCED, Some(&audio("en"))), 0);

    let mut brazil = subtitle_track(0, Some("pt"), false);
    brazil.label = "Portuguese (Brazil)".to_string();
    assert_eq!(find_preferred_subtitle_track_index(&[brazil], &strings(&["pt"]), NORMAL, None), -1);
}

fn internal_preference(language: &str) -> PersistedPlayerTrackPreference {
    PersistedPlayerTrackPreference {
        subtitle_type: Some(PersistedSubtitleSelectionType::INTERNAL.to_string()),
        subtitle_language: Some(language.to_string()),
        ..Default::default()
    }
}

#[test]
fn saved_subtitle_choice_respects_language_and_forced() {
    let forced = PersistedPlayerTrackPreference { subtitle_is_forced: Some(true), ..internal_preference("en") };
    let tracks = [subtitle_track(0, Some("en"), false), subtitle_track(1, Some("en"), true)];
    assert_eq!(find_persisted_subtitle_track_index(&tracks, &forced), 1);

    let reused_id = PersistedPlayerTrackPreference {
        subtitle_track_id: Some("track-1".to_string()),
        ..internal_preference("eng")
    };
    let tracks = [subtitle_track(0, Some("eng"), true), subtitle_track(1, Some("rus"), false)];
    assert_eq!(find_persisted_subtitle_track_index(&tracks, &reused_id), 0);

    let named = PersistedPlayerTrackPreference {
        subtitle_name: Some("English-FORCED-PGS".to_string()),
        subtitle_track_id: Some("track-0".to_string()),
        ..internal_preference("eng")
    };
    let tracks = [subtitle_track(0, Some("eng"), false), subtitle_track(1, Some("eng"), true)];
    assert_eq!(find_persisted_subtitle_track_index(&tracks, &named), 1);
    assert_eq!(find_persisted_subtitle_track_index(&tracks[..1], &named), -1);
}

#[test]
fn forced_addons_are_recognised() {
    let regular = addon("english", "en");
    let forced = addon_url("english-forced", "en", "https://example.com/en.forced.srt");
    assert!(!addon_subtitle_is_forced(&regular));
    assert!(addon_subtitle_is_forced(&forced));
    assert!(addon_subtitle_matches_language(&forced, "en"));
    assert!(addon_subtitle_matches_selected_audio_language(&forced, &audio("en")));
    assert!(!addon_subtitle_matches_selected_audio_language(&forced, &audio("ja")));
}

fn only_preferred(preferred: &str, secondary: Option<&str>, forced: bool) -> PlayerSettingsUiState {
    PlayerSettingsUiState {
        preferred_subtitle_language: preferred.to_string(),
        secondary_preferred_subtitle_language: secondary.map(str::to_string),
        subtitle_style: SubtitleStyleState {
            show_only_preferred_languages: true,
            use_forced_subtitles: forced,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn visible(subtitles: &[AddonSubtitle], settings: &PlayerSettingsUiState) -> Vec<String> {
    filter_addon_subtitles_for_settings(subtitles, settings).into_iter().map(|s| s.id).collect()
}

#[test]
fn preferred_only_filtering() {
    let subtitles = [addon("english", "en"), addon("japanese", "ja"), addon("untagged", ""), addon("undetermined", "und")];
    assert_eq!(visible(&subtitles, &only_preferred("en", None, false)), ["english", "untagged", "undetermined"]);

    assert_eq!(
        visible(&subtitles[..2], &only_preferred(SubtitleLanguageOption::NONE, None, false)),
        ["english", "japanese"]
    );
    assert!(!has_preferred_subtitle_language(SubtitleLanguageOption::NONE, None));
    assert!(has_preferred_subtitle_language(SubtitleLanguageOption::NONE, Some("fr")));

    let three = [addon("japanese", "ja"), addon("french", "fr"), addon("english", "en")];
    assert_eq!(visible(&three, &only_preferred("en", Some("fr"), true)), ["french", "english"]);
}

#[test]
fn saved_addon_subtitle_is_scoped_to_its_item() {
    let preference = PersistedPlayerTrackPreference {
        subtitle_type: Some(PersistedSubtitleSelectionType::ADDON.to_string()),
        addon_subtitle_id: Some("episode-1".to_string()),
        addon_subtitle_url: Some("https://example.com/episode-1.srt".to_string()),
        addon_subtitle_item_id: Some("series|1|1".to_string()),
        ..Default::default()
    };
    assert_eq!(
        persisted_addon_subtitle_url_for_item(&preference, "series|1|1").as_deref(),
        Some("https://example.com/episode-1.srt")
    );
    assert_eq!(persisted_addon_subtitle_url_for_item(&preference, "series|1|2"), None);
    let legacy = PersistedPlayerTrackPreference { addon_subtitle_item_id: None, ..preference };
    assert_eq!(persisted_addon_subtitle_url_for_item(&legacy, "series|1|2"), None);

    let subtitles = [
        addon_url("pl-first", "pol", "https://example.com/e2/a.srt"),
        addon_url("pl-second", "pol", "https://example.com/e2/b.srt"),
    ];
    let preference = PersistedPlayerTrackPreference {
        subtitle_type: Some(PersistedSubtitleSelectionType::ADDON.to_string()),
        subtitle_language: Some("pol".to_string()),
        subtitle_name: Some("Polish".to_string()),
        addon_subtitle_id: Some("pl-second".to_string()),
        addon_subtitle_url: Some("https://example.com/e1/b.srt".to_string()),
        addon_subtitle_addon_name: Some("Addon".to_string()),
        ..Default::default()
    };
    assert_eq!(find_persisted_addon_subtitle(&subtitles, &preference).map(|s| s.id.as_str()), Some("pl-second"));
}

#[test]
fn preferred_audio_track() {
    let find = |first: (&str, &str), second: (&str, &str), targets: &[&str]| {
        let tracks = [
            named_audio(0, "1", first.0, Some(first.1)),
            named_audio(1, "2", second.0, Some(second.1)),
        ];
        find_preferred_audio_track_index(&tracks, &strings(targets))
    };
    assert_eq!(find(("English 5.1", "eng"), ("CZ dabing", "cze"), &["cs", "sk"]), 1);
    assert_eq!(find(("SK dabing", "slo"), ("CZ dabing", "ces"), &["cs", "sk"]), 1);
    assert_eq!(find(("English", "eng"), ("SK dabing", "slk"), &["cs", "sk"]), 1);
    assert_eq!(find(("English", "en"), ("Portuguese Brazil", "pt-BR"), &["pt"]), 1);

    let untagged = [named_audio(0, "1", "English", Some("eng")), named_audio(1, "2", "Unknown", None)];
    assert_eq!(find_preferred_audio_track_index(&untagged, &strings(&["cs", "sk"])), -1);
}

fn audio_preference(id: Option<&str>, language: Option<&str>, name: Option<&str>) -> PersistedPlayerTrackPreference {
    PersistedPlayerTrackPreference {
        audio_track_id: id.map(str::to_string),
        audio_language: language.map(str::to_string),
        audio_name: name.map(str::to_string),
        ..Default::default()
    }
}

#[test]
fn saved_audio_choice() {
    let restore = |tracks: &[(i32, &str, &str, &str)], preference: PersistedPlayerTrackPreference| {
        let tracks: Vec<_> = tracks.iter().map(|t| named_audio(t.0, t.1, t.2, Some(t.3))).collect();
        find_persisted_audio_track_index(&tracks, &preference)
    };
    let reused = [(0, "1", "English", "en"), (1, "2", "Japanese", "ja")];
    assert_eq!(restore(&reused, audio_preference(Some("1"), Some("ja"), Some("Japanese"))), 1);

    let moved = [(0, "2", "Japanese stereo", "ja"), (1, "3", "Japanese surround", "ja")];
    assert_eq!(restore(&moved, audio_preference(Some("2"), Some("ja"), Some("Japanese surround"))), 1);

    let renamed = [(0, "1", "Japanese stereo", "ja"), (1, "2", "Japanese surround AAC", "jpn")];
    assert_eq!(restore(&renamed, audio_preference(None, Some("ja"), Some("Japanese surround"))), 1);

    let variant = [(0, "1", "Portuguese Portugal", "pt"), (1, "2", "Portuguese Brazil", "pt")];
    assert_eq!(restore(&variant, audio_preference(None, Some("pt"), Some("Brazilian dub surround"))), 1);

    let missing = [(0, "1", "Main audio", "en")];
    assert_eq!(restore(&missing, audio_preference(Some("1"), Some("ja"), Some("Main audio"))), -1);

    let id_only = [named_audio(4, "5", "Unknown language", None)];
    assert_eq!(find_persisted_audio_track_index(&id_only, &audio_preference(Some("5"), None, None)), 4);
}

#[test]
fn language_labels() {
    for option in available_language_options() {
        assert_eq!(language_label_res_for_code(Some(&option.code)), Some(option.label.as_str()), "{}", option.code);
    }
    for (code, label) in [
        ("eng", "English"),
        ("English [Forced]", "English"),
        ("pob", "Portuguese (Brazil)"),
        ("Brazilian Portuguese", "Portuguese (Brazil)"),
        ("zh_TW", "Chinese (Traditional)"),
        ("Spanish (Latin America)", "Spanish (Latin America)"),
        ("Malayalam", "Malayalam"),
        ("Malayalam SDH", "Malayalam"),
        ("English  \t SDH", "English"),
        ("en-US", "English"),
    ] {
        assert_eq!(language_label_res_for_code(Some(code)), Some(label), "{code}");
    }
    assert_eq!(language_label_res_for_code(None), None);
    assert_eq!(language_label_res_for_code(Some(" ")), None);
    assert_eq!(language_label_res_for_code(Some("xx")), None);
    assert_eq!(country_to_language_code(Some("United States")).as_deref(), Some("en"));
    assert_eq!(country_to_language_code(Some("France, Belgium")).as_deref(), Some("fr"));
    assert!(SubtitleLanguageMatching::matches_language_code(Some("es-ES"), "es"));
    assert_eq!(normalize_language_code(Some("Lao Vietnamese")).as_deref(), Some("vi"));
    assert_eq!(normalize_language_code(Some("Vietnamese Lao")).as_deref(), Some("vi"));
    assert_eq!(normalize_language_code(Some("Hindi Dutch")).as_deref(), Some("nl"));
    assert_eq!(normalize_language_code(Some("Dutch Hindi")).as_deref(), Some("nl"));
}

#[test]
fn subtitle_appearance() {
    for value in [None, Some(""), Some("{"), Some("null")] {
        assert_eq!(decode_subtitle_appearance(value), SubtitleAppearance::default(), "{value:?}");
    }
    assert_eq!(
        decode_subtitle_appearance(Some(r#"{"shadowEnabled":true,"future":1}"#)),
        SubtitleAppearance { shadow_enabled: true, ..Default::default() }
    );
    let bounded = decode_subtitle_appearance(Some(
        r#"{"fontId":"../../font.ttf","backgroundRadius":999,"shadowOpacity":-1,"shadowSize":999}"#,
    ));
    assert_eq!(bounded.font_id, "default");
    assert_eq!((bounded.background_radius, bounded.shadow_opacity, bounded.shadow_size), (24, 0, 8));

    let reset = reset_appearance(&SubtitleStyleState {
        strip_sdh: true,
        use_forced_subtitles: true,
        show_only_preferred_languages: true,
        background_color: Color(0xFFFF_0000),
        appearance: SubtitleAppearance { font_id: "serif".to_string(), shadow_enabled: true, ..Default::default() },
        ..Default::default()
    });
    assert!(reset.strip_sdh && reset.use_forced_subtitles && reset.show_only_preferred_languages);
    assert_eq!(reset.background_color, SubtitleStyleState::default().background_color);
    assert_eq!(reset.appearance, SubtitleAppearance::default());
}

#[test]
fn font_import_rejects_broken_files() {
    let truncated: Vec<u8> = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    assert!(!is_supported_subtitle_font("font.ttf", &truncated));
    assert!(!is_supported_subtitle_font("font.otf", b"this is not a font"));
    assert!(!is_supported_subtitle_font("font.woff", &truncated));
    let mut overflowing = truncated;
    overflowing.extend([0xFF; 16]);
    assert!(!is_supported_subtitle_font("font.ttf", &overflowing));
}

fn cue_tuples(cues: &[SubtitleSyncCue]) -> Vec<(i64, i64, &str)> {
    cues.iter().map(|c| (c.start_time_ms, c.end_time_ms, c.text.as_str())).collect()
}

#[test]
fn subtitle_cue_parsing() {
    let srt = "1\n00:00:01,000 --> 00:00:04,500\nHello world!\nSecond line\n\n2\n00:00:05,000 --> 00:00:08,000\nTesting sub";
    assert_eq!(
        cue_tuples(&PlayerSubtitleCueParser::parse_from_text(srt, "sub.srt")),
        [(1000, 4500, "Hello world!\nSecond line"), (5000, 8000, "Testing sub")]
    );

    let vtt = "WEBVTT\n\nSTYLE\n::cue {\n  color: yellow;\n}\n\nNOTE This is a comment\n\n00:01.000 --> 00:04.000\nVTT Cue Text";
    assert_eq!(
        cue_tuples(&PlayerSubtitleCueParser::parse_from_text(vtt, "sub.vtt")),
        [(1000, 4000, "VTT Cue Text")]
    );

    let zero = "1\n00:00:01,000 --> 00:00:01,000\nZero duration cue\n\n2\n00:00:02,000 --> 00:00:05,000\nValid cue";
    assert_eq!(cue_tuples(&PlayerSubtitleCueParser::parse_from_text(zero, "test.srt")), [(2000, 5000, "Valid cue")]);

    let ttml = "<tt>\n  <body>\n    <div>\n      <p begin=\"00:00:01.000\" end=\"00:00:04.500\">\n        Hello<br/>world\n      </p>\n    </div>\n  </body>\n</tt>";
    assert_eq!(
        cue_tuples(&PlayerSubtitleCueParser::parse(ttml, Some("sub.ttml"))),
        [(1000, 4500, "Hello\nworld")]
    );
}
