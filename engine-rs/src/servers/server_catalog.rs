//! Port of ServerCatalog.kt.

use std::sync::Arc;

use crate::content::AddonManifest;
use crate::core::Core;
use crate::home::{CatalogPage, CatalogTarget, HomeCatalogDefinition, HomeCatalogSection, MetaPreview};

use super::server_models::*;
use super::server_provider::ServerResult;

pub const SERVER_CATALOG_PAGE_SIZE: i32 = 50;
pub const SERVER_SEARCH_LIMIT: i32 = 30;

#[derive(Clone, Debug, PartialEq)]
pub struct ServerLibraryRef {
    pub connection: ServerConnection,
    pub library: ServerLibrary,
}

impl ServerLibraryRef {
    pub fn title(&self) -> String {
        format!("{} \u{b7} {}", self.connection.name, self.library.name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerSearchRef {
    pub connection: ServerConnection,
    pub kind: ServerMediaKind,
}

/// Kotlin `ServerTitle.catalogPreview(manifests)`.
pub fn catalog_preview(title: &ServerTitle, manifests: &[AddonManifest]) -> MetaPreview {
    todo!("{}", manifests.len() + title.preview_len_hint())
}

impl ServerTitle {
    fn preview_len_hint(&self) -> usize {
        0
    }
}

pub struct ServerCatalog {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl ServerCatalog {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn libraries(&self) -> Vec<ServerLibraryRef> {
        todo!()
    }

    pub fn title_libraries(&self) -> Vec<ServerLibraryRef> {
        todo!()
    }

    pub fn search_targets(&self) -> Vec<ServerSearchRef> {
        todo!()
    }

    pub fn collection_target(&self, meta: &MetaPreview) -> Option<CatalogTarget> {
        let _ = meta;
        todo!()
    }

    pub fn source_label(&self, target: &CatalogTarget) -> String {
        let _ = target;
        todo!()
    }

    pub fn home_definitions(&self) -> Vec<HomeCatalogDefinition> {
        todo!()
    }

    pub fn is_server_key(key: &str) -> bool {
        todo!("{key}")
    }

    /// `limit` defaults to SERVER_CATALOG_PAGE_SIZE in Kotlin.
    pub async fn page(&self, target: &CatalogTarget, skip: i32, limit: i32) -> ServerResult<CatalogPage> {
        let _ = target;
        todo!("{skip} {limit}")
    }

    pub async fn library_section(&self, r: &ServerLibraryRef, limit: i32) -> ServerResult<HomeCatalogSection> {
        todo!("{} {limit}", r.library.id)
    }

    pub async fn search(&self, r: &ServerSearchRef, query: &str) -> ServerResult<Vec<MetaPreview>> {
        todo!("{} {query}", r.connection.id)
    }

    pub async fn search_section(&self, r: &ServerSearchRef, query: &str) -> ServerResult<HomeCatalogSection> {
        todo!("{} {query}", r.connection.id)
    }

    pub async fn details(&self, r: &ServerItemRef) -> ServerResult<ServerItemDetails> {
        todo!("{}", r.item_id)
    }
}
