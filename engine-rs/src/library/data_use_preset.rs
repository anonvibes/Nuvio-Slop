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
    pub fn scale(self, balanced_kbps: i32) -> i32 { let _ = balanced_kbps; todo!() }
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
    let _ = (stored, values, balanced);
    todo!()
}

pub fn is_legacy_high(
    stored: DataUsePreset,
    values: impl Fn(StreamResolutionTier) -> i32,
    balanced: impl Fn(StreamResolutionTier) -> i32,
) -> bool {
    let _ = (stored, values, balanced);
    todo!()
}
