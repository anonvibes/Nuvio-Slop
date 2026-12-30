//! AddonRepository.kt (stage 1: signatures).
#![allow(dead_code, unused_variables)]

use std::sync::Arc;

use crate::core::{Core, StateFlow};

use super::addon_models::{AddAddonResult, AddonManifest, AddonRow, AddonsUiState};

pub struct AddonRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<AddonsUiState>,
}

impl AddonRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(AddonsUiState::default()) }
    }
    pub fn initialize(&self) { todo!() }
    pub fn on_profile_changed(&self, profile_id: i32) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn clear_local_data_for_deleted_profile(&self, profile_id: i32) { todo!() }
    pub async fn pull_from_server(&self, profile_id: i32) -> anyhow::Result<()> { todo!() }
    pub async fn await_manifests_loaded(&self) { todo!() }
    pub async fn prefetch_manifests(&self, profile_ids: &[i32]) { todo!() }
    pub async fn seed_default_addons_if_empty(&self, profile_id: i32) { todo!() }
    pub async fn install_with_tracking_consent(&self, manifest: AddonManifest) -> AddAddonResult { todo!() }
    pub async fn add_addon(&self, raw_url: &str) -> AddAddonResult { todo!() }
    pub fn remove_addon(&self, manifest_url: &str) { todo!() }
    pub fn move_addon(&self, from_index: usize, to_index: usize) -> bool { todo!() }
    pub fn set_addon_enabled(&self, manifest_url: &str, enabled: bool) { todo!() }
    pub fn refresh_all(&self) { todo!() }
    pub fn refresh_addon(&self, manifest_url: &str, force_refresh: bool) { todo!() }
    pub fn uses_primary_profile_addons(&self) -> bool { todo!() }
    pub async fn flush_pending_pushes(&self) { todo!() }
    pub async fn read_profile_addon_snapshot(&self, profile_id: i32) -> anyhow::Result<Vec<AddonRow>> { todo!() }
    pub fn apply_profile_addon_snapshot(&self, profile_ids: &[i32], rows: &[AddonRow]) { todo!() }
    pub async fn import_profile_addons(&self, profile_id: i32, imported: &[AddonRow]) -> anyhow::Result<()> { todo!() }
    pub async fn save_independent_profile_addons(&self, profile_id: i32, rows: &[AddonRow]) -> anyhow::Result<()> { todo!() }
}
