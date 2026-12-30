//! downloads/DataUsePreset.kt

use serde::{Deserialize, Serialize};

use super::download_filter_models::StreamResolutionTier;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DataUsePreset {
    LOW,
    #[default]
    BALANCED,
    HIGH,
    CUSTOM,
}

impl DataUsePreset {
    pub fn multiplier(self) -> f64 {
        match self {
            DataUsePreset::LOW => 0.67,
            DataUsePreset::BALANCED => 1.0,
            DataUsePreset::HIGH => 2.0,
            DataUsePreset::CUSTOM => 1.0,
        }
    }
    /// `balancedKbps` scaled to this level, rounded to 100 kbps.
    pub fn scale(self, balanced_kbps: i32) -> i32 {
        ((balanced_kbps as f64 * self.multiplier()) / 100.0).round_ties_even() as i32 * 100
    }
    /// Kotlin `DataUsePreset.levels`.
    pub const LEVELS: [DataUsePreset; 3] = [DataUsePreset::LOW, DataUsePreset::BALANCED, DataUsePreset::HIGH];
}

/// Kotlin `presetTiers`.
pub const PRESET_TIERS: [StreamResolutionTier; 4] = [
    StreamResolutionTier::UHD_4K,
    StreamResolutionTier::FHD_1080,
    StreamResolutionTier::HD_720,
    StreamResolutionTier::SD,
];

/// Kotlin `settingTiers` (= presetTiers - SD).
pub const SETTING_TIERS: [StreamResolutionTier; 3] =
    [StreamResolutionTier::UHD_4K, StreamResolutionTier::FHD_1080, StreamResolutionTier::HD_720];

pub fn effective_preset(
    stored: DataUsePreset,
    values: impl Fn(StreamResolutionTier) -> i32,
    balanced: impl Fn(StreamResolutionTier) -> i32,
) -> DataUsePreset {
    if stored == DataUsePreset::CUSTOM {
        return DataUsePreset::CUSTOM;
    }
    let matches = |preset: DataUsePreset| SETTING_TIERS.iter().all(|t| values(*t) == preset.scale(balanced(*t)));
    if matches(stored) {
        return stored;
    }
    DataUsePreset::LEVELS.into_iter().find(|p| matches(*p)).unwrap_or(DataUsePreset::CUSTOM)
}

/// High's multiplier before it became 2x.
const LEGACY_HIGH_MULTIPLIER: f64 = 1.4;

pub fn is_legacy_high(
    stored: DataUsePreset,
    values: impl Fn(StreamResolutionTier) -> i32,
    balanced: impl Fn(StreamResolutionTier) -> i32,
) -> bool {
    stored == DataUsePreset::HIGH
        && SETTING_TIERS.iter().all(|t| {
            values(*t) == (balanced(*t) as f64 * LEGACY_HIGH_MULTIPLIER / 100.0).round_ties_even() as i32 * 100
        })
}
