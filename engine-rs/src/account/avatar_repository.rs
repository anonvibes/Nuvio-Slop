//! Port of features/profiles/AvatarRepository.kt and AvatarStorage(.desktop).kt.

use std::sync::Arc;

use crate::core::{Core, StateFlow};

use super::{AvatarCatalogItem, NuvioProfile};

pub struct AvatarRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub avatars: StateFlow<Vec<AvatarCatalogItem>>,
}
impl AvatarRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, avatars: StateFlow::new(Vec::new()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub async fn shareable_image_url(&self, _profile: &NuvioProfile) -> Option<String> { todo!() }
    pub async fn refresh_avatars(&self, _force: bool) { todo!() }
}

pub fn profile_avatar_image_url(_profile: &NuvioProfile, _avatars: &[AvatarCatalogItem]) -> Option<String> { todo!() }
pub fn avatar_image_url(_item: &AvatarCatalogItem) -> Option<String> { todo!() }
pub fn normalized_avatar_url(_url: Option<&str>) -> Option<String> { todo!() }
