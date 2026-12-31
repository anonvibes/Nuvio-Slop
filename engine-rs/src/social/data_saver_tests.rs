//! The DataSaverStreamRankingTest.kt and DataUsePresetTest.kt cases that the tests in data_saver.rs leave out.

use std::collections::BTreeSet;

use serde_json::json;

use super::*;
use crate::core::Core;
use crate::streams::{StreamAutoPlayMode, StreamAutoPlaySelector, StreamAutoPlaySource};

fn balanced() -> DataSaverPlaybackConfig {
    DataSaverPlaybackConfig { enabled: true, ..Default::default() }.with_data_use(DataUsePreset::BALANCED)
}

/// A stream whose file averages `mbps` over an hour.
fn stream(title: &str, mbps: f64) -> StreamItem {
    let shared: crate::social::PartyStream = serde_json::from_value(json!({
        "media_key": "movie|tt1||",
        "url": format!("https://example.com/{title}.mkv"),
        "name": title,
        "addon_name": "Test",
        "addon_id": "test",
        "video_size": (mbps * 1_000_000.0 / 8.0 * 3_600.0) as i64,
    }))
    .unwrap();
    shared.to_stream_item()
}

fn order(streams: &[&StreamItem], max: StreamResolutionTier) -> Vec<Option<String>> {
    let targets = balanced();
    let streams = streams.iter().map(|s| (*s).clone()).collect();
    data_saver_stream_ranking::order(streams, &|tier| targets.target_for(tier), Some(3_600), max)
        .into_iter()
        .map(|s| s.name)
        .collect()
}

#[test]
fn when_every_copy_is_above_the_target_the_leanest_one_wins() {
    let atv = stream("Movie.1080p.ATVP.WEB-DL.x264", 18.0);
    let bigger = stream("Movie.1080p.ATVP.WEB-DL.x264.Bigger", 24.0);
    assert_eq!(order(&[&bigger, &atv], StreamResolutionTier::FHD_1080)[0], atv.name);
}

#[test]
fn when_every_copy_is_below_the_target_the_best_looking_one_wins() {
    let tiny = stream("Old.Movie.1080p.WEB-DL.x264", 1.5);
    let better = stream("Old.Movie.1080p.BluRay.x264", 3.5);
    assert_eq!(order(&[&tiny, &better], StreamResolutionTier::FHD_1080)[0], better.name);
}

#[test]
fn a_lower_resolution_is_judged_against_its_own_target() {
    // No 1080p copy: 720p is held to its 3 Mbps target, not the 6 Mbps 1080p one.
    let bloated = stream("Movie.720p.BluRay.x264", 6.0);
    let lean = stream("Movie.720p.WEB-DL.x264", 3.2);
    assert_eq!(order(&[&bloated, &lean], StreamResolutionTier::FHD_1080)[0], lean.name);
}

#[test]
fn a_lower_maximum_resolution_moves_the_cut_off_down() {
    let hd = stream("Movie.720p.WEB-DL.x264", 3.0);
    let fhd = stream("Movie.1080p.WEB-DL.x264", 6.0);
    assert_eq!(order(&[&fhd, &hd], StreamResolutionTier::HD_720), [hd.name.clone()]);
}

#[test]
fn auto_pick_follows_the_target_only_when_data_saver_is_on() {
    let remux = stream("Movie.1080p.BluRay.REMUX.x264", 30.0);
    let near = stream("Movie.1080p.WEB-DL.x264", 6.5);
    let targets = balanced();
    let streams = [remux.clone(), near.clone()];
    let installed = BTreeSet::from(["Test".to_string()]);
    let pick = |target: Option<&DataSaverPlaybackConfig>| {
        StreamAutoPlaySelector::evaluate_auto_play_stream_capped(
            &streams,
            StreamAutoPlayMode::FIRST_STREAM,
            "",
            StreamAutoPlaySource::ALL_SOURCES,
            &installed,
            &BTreeSet::new(),
            &BTreeSet::new(),
            None,
            false,
            false,
            false,
            None,
            None,
            false,
            target,
            Some(3_600),
            StreamResolutionTier::FHD_1080,
        )
        .stream
    };
    assert_eq!(pick(Some(&targets)).and_then(|s| s.name), near.name);
    assert_eq!(pick(None).and_then(|s| s.name), remux.name);
}

#[test]
fn data_saver_defaults_to_low_at_1080p_and_the_download_filter_to_balanced() {
    assert_eq!(DataSaverPlaybackConfig::default().data_use_preset(), DataUsePreset::LOW);
    let rules = DataSaverSettingsRepository::new(Core::for_tests(None));
    assert_eq!(rules.defaults.max_resolution, StreamResolutionTier::FHD_1080);
    assert_eq!(DownloadFilterConfig::default().data_use_preset(), DataUsePreset::BALANCED);
}

#[test]
fn a_level_scales_the_download_filter_too() {
    let low = DataSaverPlaybackConfig::default().with_data_use(DataUsePreset::LOW);
    assert_eq!(low.data_use_preset(), DataUsePreset::LOW);
    let high = DownloadFilterConfig::default().with_data_use(DataUsePreset::HIGH);
    assert_eq!(high.tier_bitrate_kbps(StreamResolutionTier::FHD_1080), 12_000);
    assert_eq!(high.tier_bitrate_kbps(StreamResolutionTier::UHD_4K), 54_000);
    assert_eq!(high.data_use_preset(), DataUsePreset::HIGH);
}

#[test]
fn an_older_saved_download_limit_shows_as_custom_and_is_kept() {
    let limits = DownloadFilterConfig { max_bitrate_kbps: 8_000, ..Default::default() };
    assert_eq!(limits.data_use_preset(), DataUsePreset::CUSTOM);
    assert_eq!(limits.with_data_use(DataUsePreset::CUSTOM).tier_bitrate_kbps(StreamResolutionTier::FHD_1080), 8_000);
}

#[test]
fn a_saved_480p_maximum_moves_up_to_720p() {
    let store = FilterConfigStore::new(
        DownloadFilterConfig::default(),
        DownloadFilterConfig::MIN_MAX_SIZE_BYTES,
        Box::new(|| Some(r#"{"maxResolution":"SD"}"#.to_string())),
        Box::new(|_: &str| {}),
        None,
    );
    assert_eq!(store.snapshot().max_resolution, StreamResolutionTier::HD_720);
}

#[test]
fn custom_starts_from_the_balanced_values_on_both_pages() {
    for level in DataUsePreset::LEVELS {
        let targets = DataSaverPlaybackConfig::default().with_data_use(level).with_data_use(DataUsePreset::CUSTOM);
        assert_eq!(targets.target_for(StreamResolutionTier::FHD_1080), 6_000);
        assert_eq!(targets.target_for(StreamResolutionTier::HD_720), 3_000);
        assert_eq!(targets.data_use_preset(), DataUsePreset::CUSTOM);

        let limits = DownloadFilterConfig::default().with_data_use(level).with_data_use(DataUsePreset::CUSTOM);
        assert_eq!(limits.tier_bitrate_kbps(StreamResolutionTier::FHD_1080), 6_000);
        assert_eq!(limits.tier_bitrate_kbps(StreamResolutionTier::UHD_4K), 27_000);
        assert_eq!(limits.data_use_preset(), DataUsePreset::CUSTOM);
    }
}
