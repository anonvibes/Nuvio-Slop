//! Port of LocalDebridAvailabilityService.kt + LocalDebridService.kt.
use std::collections::HashSet;
use std::sync::Arc;

use crate::core::Core;
use crate::streams::AddonStreamGroup;

/// Kotlin `object LocalDebridAvailabilityService`.
pub struct LocalDebridAvailabilityService { #[allow(dead_code)] core: Arc<Core> }
impl LocalDebridAvailabilityService {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn has_pending_cache_check(&self, _groups: &[AddonStreamGroup], _eligible_group_ids: Option<&HashSet<String>>) -> bool { todo!() }
    pub fn mark_checking(&self, _groups: &[AddonStreamGroup], _eligible_group_ids: Option<&HashSet<String>>) -> Vec<AddonStreamGroup> { todo!() }
    pub async fn annotate_cached_availability(&self, _groups: Vec<AddonStreamGroup>, _eligible_group_ids: Option<HashSet<String>>) -> Vec<AddonStreamGroup> { todo!() }
    pub fn cache_check_configuration(&self) -> String { todo!() }
}
