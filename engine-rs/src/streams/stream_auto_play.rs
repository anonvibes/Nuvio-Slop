//! Port of StreamAutoPlayModels.kt, StreamAutoPlayPolicy.kt, StreamAutoPlaySelector.kt, StreamAutoPlayLoadingPolicy.kt.
use std::collections::BTreeSet;
use serde::{Deserialize, Serialize};
use super::stream_models::{AddonStreamGroup, StreamItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum StreamAutoPlayMode { #[default] MANUAL, FIRST_STREAM, REGEX_MATCH }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum StreamAutoPlaySource { #[default] ALL_SOURCES, INSTALLED_ADDONS_ONLY, ENABLED_PLUGINS_ONLY }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct StreamAutoPlayEvaluation {
    pub stream: Option<StreamItem>,
    pub ready_streams: Vec<StreamItem>,
    pub has_pending_debrid_candidate: bool,
}

/// Kotlin `object StreamAutoPlayPolicy`.
pub struct StreamAutoPlayPolicy;
impl StreamAutoPlayPolicy {
    pub fn is_effectively_enabled(_settings: &crate::player_settings::PlayerSettingsUiState) -> bool { todo!() }
    pub fn is_regex_selection_configured(_regex_pattern: &str) -> bool { todo!() }
}

/// Kotlin `object StreamAutoPlaySelector`. Optional Kotlin params are plain parameters here.
pub struct StreamAutoPlaySelector;
impl StreamAutoPlaySelector {
    pub fn order_addon_streams(
        _groups: &[AddonStreamGroup],
        _installed_order: &[String],
        _preferred_group_ids: &BTreeSet<String>,
    ) -> Vec<AddonStreamGroup> { todo!() }

    #[allow(clippy::too_many_arguments)]
    pub fn select_auto_play_stream(
        _streams: &[StreamItem],
        _mode: StreamAutoPlayMode,
        _regex_pattern: &str,
        _source: StreamAutoPlaySource,
        _installed_addon_names: &BTreeSet<String>,
        _selected_addons: &BTreeSet<String>,
        _selected_plugins: &BTreeSet<String>,
        _preferred_binge_group: Option<&str>,
        _prefer_binge_group_in_selection: bool,
        _binge_group_only: bool,
        _debrid_enabled: bool,
        _active_resolver_provider_id: Option<&str>,
        _content_title: Option<&str>,
    ) -> Option<StreamItem> { todo!() }

    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_auto_play_stream(
        _streams: &[StreamItem],
        _mode: StreamAutoPlayMode,
        _regex_pattern: &str,
        _source: StreamAutoPlaySource,
        _installed_addon_names: &BTreeSet<String>,
        _selected_addons: &BTreeSet<String>,
        _selected_plugins: &BTreeSet<String>,
        _preferred_binge_group: Option<&str>,
        _prefer_binge_group_in_selection: bool,
        _binge_group_only: bool,
        _debrid_enabled: bool,
        _active_resolver_provider_id: Option<&str>,
        _content_title: Option<&str>,
        _prefer_matching_release_titles: bool,
        _data_saver_targets: Option<&crate::social::DataSaverPlaybackConfig>,
        _runtime_seconds: Option<i64>,
    ) -> StreamAutoPlayEvaluation { todo!() }
}
