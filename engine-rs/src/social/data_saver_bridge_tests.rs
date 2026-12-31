//! Port of DataSaverBridgeTest.kt.

use serde_json::{json, Value};

use super::*;
use crate::testing::test_app;

fn params(value: Value) -> Params {
    Params(value.as_object().unwrap().clone())
}

#[tokio::test]
async fn data_saver_levels_targets_and_switch_round_trip() {
    let app = test_app(None);
    let call = |method: &str, value: Value| dispatch(&app, method, &params(value));

    let first = snapshot(&app);
    assert_eq!(first["resolutions"], json!(["uhd_4k", "fhd_1080", "hd_720"]));
    assert!(!first["choicesKbps"]["fhd_1080"].as_array().unwrap().is_empty());

    let balanced = call("dataSaver.setDataUse", json!({ "preset": "BALANCED" })).unwrap();
    assert_eq!(balanced["dataUse"], "balanced");

    let custom = call("dataSaver.setTargetKbps", json!({ "tier": "FHD_1080", "kbps": 4200 })).unwrap();
    assert_eq!(custom["dataUse"], "custom");
    assert_eq!(custom["targetsKbps"]["fhd_1080"], 4200);

    let on = call("dataSaver.setEnabled", json!({ "enabled": true })).unwrap();
    assert_eq!(on["enabled"], true);

    let capped = call("dataSaver.setMaxResolution", json!({ "tier": "HD_720" })).unwrap();
    assert_eq!(capped["maxResolution"], "hd_720");

    assert!(call("dataSaver.setMaxResolution", json!({ "tier": "SD" })).is_err());
    assert!(call("dataSaver.setDataUse", json!({ "preset": "ULTRA" })).is_err());
}

#[tokio::test]
async fn download_filter_takes_levels_and_per_resolution_limits() {
    let app = test_app(None);
    let downloads = &app.library.downloads_bridge;

    let low = downloads
        .dispatch(&app, "downloads.filter.setDataUse", &params(json!({ "preset": "LOW" })))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(low["dataUse"], "low");
    assert_eq!(low["tierLimitsKbps"]["fhd_1080"], json!(DataUsePreset::LOW.scale(6_000)));

    let custom = downloads
        .dispatch(&app, "downloads.filter.setTierBitrateKbps", &params(json!({ "tier": "UHD_4K", "kbps": 20000 })))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(custom["dataUse"], "custom");
    assert_eq!(custom["tierLimitsKbps"]["uhd_4k"], 20000);
    assert_eq!(custom["minMaxSizeBytes"], json!(3_i64 * 1024 * 1024 * 1024));
}
