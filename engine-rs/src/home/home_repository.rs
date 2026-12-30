//! HomeRepository.kt, HomeHeroMetaRepository.kt (+ HomeCatalogLoading/Eligibility/AddonsOrder/FetchRetry helpers, internal).

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::content::ManagedAddon;
use crate::core::{Core, StateFlow};
use crate::home::{HomeHeroMeta, HomeUiState, MetaPreview};
use crate::metadata::MdbListSettings;

/// Kotlin `object HomeRepository`.
pub struct HomeRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<HomeUiState>,
}

impl HomeRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(HomeUiState::default()) }
    }
    pub fn refresh(&self, addons: &[ManagedAddon], force: bool) {
        let _ = (addons, force);
        todo!()
    }
    pub fn apply_current_settings(&self) {
        todo!()
    }
    /// Kotlin default `preserveCatalogCache = false`.
    pub fn clear(&self, preserve_catalog_cache: bool) {
        let _ = preserve_catalog_cache;
        todo!()
    }
}

/// Kotlin `internal object HomeHeroMetaRepository`.
pub struct HomeHeroMetaRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub metas: StateFlow<BTreeMap<String, HomeHeroMeta>>,
}

impl HomeHeroMetaRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, metas: StateFlow::new(BTreeMap::new()) }
    }
    pub fn clear(&self) {
        self.metas.set(BTreeMap::new());
    }
    pub async fn load(&self, items: &[MetaPreview], rating_settings: Option<&MdbListSettings>) {
        let _ = (items, rating_settings);
        todo!()
    }
}
