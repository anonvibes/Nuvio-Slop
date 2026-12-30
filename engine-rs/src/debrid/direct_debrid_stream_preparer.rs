//! Port of DirectDebridStreamPreparer.kt.
use std::collections::HashSet;
use std::sync::Arc;

use crate::core::Core;
use crate::player_settings::PlayerSettingsUiState;
use crate::streams::{AddonStreamGroup, StreamItem};

/// Kotlin `object DirectDebridStreamPreparer`.
pub struct DirectDebridStreamPreparer { #[allow(dead_code)] core: Arc<Core> }
impl DirectDebridStreamPreparer {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn prepare(
        &self,
        _streams: Vec<StreamItem>,
        _season: Option<i32>,
        _episode: Option<i32>,
        _player_settings: &PlayerSettingsUiState,
        _installed_addon_names: &HashSet<String>,
        _on_prepared: impl Fn(StreamItem, StreamItem) + Send + Sync,
    ) { todo!() }
    pub fn replace_prepared_stream(
        _groups: &[AddonStreamGroup],
        _original: &StreamItem,
        _prepared: &StreamItem,
        _eligible_group_ids: Option<&HashSet<String>>,
    ) -> Vec<AddonStreamGroup> { todo!() }
}
