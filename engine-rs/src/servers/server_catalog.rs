//! Port of ServerCatalog.kt.

use std::sync::Arc;

use crate::content::{enabled_addons, AddonManifest};
use crate::core::Core;
use crate::home::{CatalogPage, CatalogTarget, HomeCatalogDefinition, HomeCatalogSection, MetaPreview};

use super::server_matcher::catalog_ids;
use super::server_models::*;
use super::server_provider::{supports, ServerCapability, ServerResult};

pub const SERVER_CATALOG_PAGE_SIZE: i32 = 50;
pub const SERVER_SEARCH_LIMIT: i32 = 30;

const HOME_KEY_PREFIX: &str = "server:";
const RESUME_ID: &str = "resume";
const SEARCH_PREFIX: &str = "search.";
const SEARCH_KINDS: [ServerMediaKind; 2] = [ServerMediaKind::Movie, ServerMediaKind::Series];
const RESUME_ROW: &str = "Continue watching";

#[derive(Clone, Debug, PartialEq)]
pub struct ServerLibraryRef {
    pub connection: ServerConnection,
    pub library: ServerLibrary,
}

impl ServerLibraryRef {
    pub fn title(&self) -> String {
        format!("{} \u{b7} {}", self.connection.name, self.library.name)
    }

    pub fn target(&self) -> CatalogTarget {
        CatalogTarget::Server {
            connection_id: self.connection.id.clone(),
            library_id: Some(self.library.id.clone()),
            content_type: self.library.kind.content_type().to_string(),
            collection_id: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerSearchRef {
    pub connection: ServerConnection,
    pub kind: ServerMediaKind,
}

/// Kotlin `ServerTitle.catalogPreview(manifests)`.
pub fn catalog_preview(title: &ServerTitle, manifests: &[AddonManifest]) -> MetaPreview {
    if title.preview.r#type == ServerMediaKind::Collection.content_type() {
        return title.preview.clone();
    }
    let ids = catalog_ids(&title.external_ids);
    let id = manifests
        .iter()
        .find_map(|manifest| ids.iter().find(|id| manifest.supports_resource("meta", &title.preview.r#type, id)))
        .or_else(|| ids.iter().find(|id| id.starts_with("tmdb:")));
    match id {
        Some(id) => MetaPreview { id: id.clone(), ..title.preview.clone() },
        None => title.preview.clone(),
    }
}

pub struct ServerCatalog {
    core: Arc<Core>,
}

impl ServerCatalog {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    fn meta_manifests(&self) -> Vec<AddonManifest> {
        let addons = self.core.app().content.addon_repository.ui_state.value().addons;
        enabled_addons(&addons).into_iter().filter_map(|a| a.manifest).collect()
    }

    fn present(&self, connection: &ServerConnection, titles: Vec<ServerTitle>) -> Vec<MetaPreview> {
        if !connection.use_catalog_metadata {
            return titles.into_iter().map(|t| t.preview).collect();
        }
        let manifests = self.meta_manifests();
        titles.iter().map(|t| catalog_preview(t, &manifests)).collect()
    }

    pub fn libraries(&self) -> Vec<ServerLibraryRef> {
        self.core
            .app()
            .servers
            .server_repository
            .enabled_connections()
            .into_iter()
            .flat_map(|connection| {
                connection
                    .selected_libraries_all()
                    .into_iter()
                    .map(move |library| ServerLibraryRef { connection: connection.clone(), library })
            })
            .collect()
    }

    pub fn title_libraries(&self) -> Vec<ServerLibraryRef> {
        self.libraries().into_iter().filter(|r| r.library.kind != ServerMediaKind::Collection).collect()
    }

    pub fn search_targets(&self) -> Vec<ServerSearchRef> {
        let app = self.core.app();
        let repository = &app.servers.server_repository;
        repository
            .enabled_connections()
            .into_iter()
            .filter(|c| repository.provider(c).is_some_and(|p| supports(p.as_ref(), ServerCapability::Search)))
            .flat_map(|connection| {
                SEARCH_KINDS
                    .iter()
                    .filter(|kind| !connection.selected_libraries(**kind).is_empty())
                    .map(|kind| ServerSearchRef { connection: connection.clone(), kind: *kind })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    pub fn collection_target(&self, meta: &MetaPreview) -> Option<CatalogTarget> {
        if meta.r#type != ServerMediaKind::Collection.content_type() {
            return None;
        }
        let r = ServerItemRef::parse(Some(&meta.id))?;
        Some(CatalogTarget::Server {
            connection_id: r.connection_id,
            library_id: None,
            content_type: meta.r#type.clone(),
            collection_id: Some(r.item_id),
        })
    }

    pub fn source_label(&self, target: &CatalogTarget) -> String {
        let CatalogTarget::Server { connection_id, .. } = target else { return String::new() };
        let app = self.core.app();
        let repository = &app.servers.server_repository;
        repository.connection(connection_id).map(|c| repository.source_label(&c)).unwrap_or_default()
    }

    pub fn home_definitions(&self) -> Vec<HomeCatalogDefinition> {
        let mut definitions = self.resume_definitions();
        let app = self.core.app();
        for r in self.libraries() {
            definitions.push(HomeCatalogDefinition {
                key: home_key(&r.connection.id, &r.library.id),
                default_title: r.title(),
                catalog_name: r.title(),
                addon_name: app.servers.server_repository.source_label(&r.connection),
                manifest_url: String::new(),
                r#type: r.library.kind.content_type().to_string(),
                catalog_id: r.library.id.clone(),
                supports_pagination: true,
                descriptor_signature: format!(
                    "{}|{}|{}|{}",
                    r.connection.address,
                    r.connection.name,
                    r.library.name,
                    self.meta_signature(&r.connection)
                ),
                server_connection_id: Some(r.connection.id.clone()),
                genre: None,
            });
        }
        definitions
    }

    fn resume_definitions(&self) -> Vec<HomeCatalogDefinition> {
        let app = self.core.app();
        let repository = &app.servers.server_repository;
        repository
            .enabled_connections()
            .into_iter()
            .filter(|c| {
                !c.selected_libraries_all().is_empty()
                    && repository.provider(c).is_some_and(|p| supports(p.as_ref(), ServerCapability::UserStateRead))
            })
            .map(|connection| {
                let title = format!("{} \u{b7} {RESUME_ROW}", connection.name);
                HomeCatalogDefinition {
                    key: home_key(&connection.id, RESUME_ID),
                    default_title: title.clone(),
                    catalog_name: title,
                    addon_name: repository.source_label(&connection),
                    manifest_url: String::new(),
                    r#type: ServerMediaKind::Movie.content_type().to_string(),
                    catalog_id: RESUME_ID.to_string(),
                    supports_pagination: false,
                    descriptor_signature: format!(
                        "{}|{}|resume|{}",
                        connection.address,
                        connection.name,
                        self.meta_signature(&connection)
                    ),
                    server_connection_id: Some(connection.id.clone()),
                    genre: None,
                }
            })
            .collect()
    }

    fn meta_signature(&self, connection: &ServerConnection) -> String {
        if !connection.use_catalog_metadata {
            return String::new();
        }
        // Kotlin list toString: "[a, b]".
        let list = |values: &[String]| format!("[{}]", values.join(", "));
        self.meta_manifests()
            .iter()
            .map(|manifest| {
                let resources: String = manifest
                    .resources
                    .iter()
                    .filter(|r| r.name == "meta")
                    .map(|r| format!("{}{}", list(&r.types), list(&r.id_prefixes)))
                    .collect();
                format!("{}{resources}", manifest.id)
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn is_server_key(key: &str) -> bool {
        key.starts_with(HOME_KEY_PREFIX)
    }

    /// `limit` defaults to SERVER_CATALOG_PAGE_SIZE in Kotlin.
    pub async fn page(&self, target: &CatalogTarget, skip: i32, limit: i32) -> ServerResult<CatalogPage> {
        let not_found = || ServerException::new(ServerFailure::NotFound, None);
        let CatalogTarget::Server { connection_id, library_id, collection_id, .. } = target else {
            return Err(not_found());
        };
        let app = self.core.app();
        let repository = &app.servers.server_repository;
        let connection = repository.connection(connection_id).ok_or_else(not_found)?;
        if let Some(collection_id) = collection_id {
            let collection_id = collection_id.clone();
            let page = repository
                .call(connection_id, move |provider, session| {
                    let id = collection_id.clone();
                    async move { provider.collection_page(&session, &id, skip, limit).await }
                })
                .await?;
            return Ok(self.page_of(&connection, skip, limit, page));
        }
        if library_id.as_deref() == Some(RESUME_ID) {
            let titles = if skip > 0 {
                Vec::new()
            } else {
                repository
                    .call(connection_id, move |provider, session| async move { provider.resume_items(&session, limit).await })
                    .await?
            };
            let items = self.present(&connection, titles);
            let count = items.len() as i32;
            return Ok(CatalogPage { items, raw_item_count: count, next_skip: None });
        }
        let library = connection
            .libraries
            .iter()
            .find(|l| Some(&l.id) == library_id.as_ref())
            .cloned()
            .ok_or_else(not_found)?;
        let page = repository
            .call(connection_id, move |provider, session| {
                let library = library.clone();
                async move { provider.library_page(&session, &library, skip, limit).await }
            })
            .await?;
        Ok(self.page_of(&connection, skip, limit, page))
    }

    fn page_of(&self, connection: &ServerConnection, skip: i32, limit: i32, page: ServerPage<ServerTitle>) -> CatalogPage {
        let size = page.items.len() as i32;
        let loaded = skip + size;
        let has_more = size > 0 && page.total_count.map(|total| loaded < total).unwrap_or(size >= limit);
        CatalogPage {
            items: self.present(connection, page.items),
            raw_item_count: size,
            next_skip: has_more.then_some(loaded),
        }
    }

    pub async fn library_section(&self, r: &ServerLibraryRef, limit: i32) -> ServerResult<HomeCatalogSection> {
        let target = r.target();
        let page = self.page(&target, 0, limit).await?;
        let label = self.core.app().servers.server_repository.source_label(&r.connection);
        Ok(HomeCatalogSection {
            key: home_key(&r.connection.id, &r.library.id),
            title: r.title(),
            subtitle: label.clone(),
            addon_name: label,
            target,
            items: page.items,
            available_item_count: page.raw_item_count,
            has_more: page.next_skip.is_some(),
        })
    }

    pub async fn search(&self, r: &ServerSearchRef, query: &str) -> ServerResult<Vec<MetaPreview>> {
        let kind = r.kind;
        let libraries = r.connection.selected_libraries(kind);
        let query = query.to_string();
        let titles = self
            .core
            .app()
            .servers
            .server_repository
            .call(&r.connection.id, move |provider, session| {
                let libraries = libraries.clone();
                let query = query.clone();
                async move {
                    if !supports(provider.as_ref(), ServerCapability::Search) {
                        return Err(ServerException::new(ServerFailure::Unsupported, None));
                    }
                    provider.search(&session, kind, &libraries, &query, SERVER_SEARCH_LIMIT).await
                }
            })
            .await?;
        Ok(self.present(&r.connection, titles))
    }

    pub async fn search_section(&self, r: &ServerSearchRef, query: &str) -> ServerResult<HomeCatalogSection> {
        let items = self.search(r, query).await?;
        let label = self.core.app().servers.server_repository.source_label(&r.connection);
        let kind_label = if r.kind == ServerMediaKind::Series { "Series" } else { "Movies" };
        let count = items.len() as i32;
        Ok(HomeCatalogSection {
            key: format!(
                "{}:{}",
                home_key(&r.connection.id, &format!("{SEARCH_PREFIX}{}", r.kind.content_type())),
                query.to_lowercase()
            ),
            title: format!("{} \u{b7} {kind_label}", r.connection.name),
            subtitle: label.clone(),
            addon_name: label,
            target: CatalogTarget::Server {
                connection_id: r.connection.id.clone(),
                library_id: None,
                content_type: r.kind.content_type().to_string(),
                collection_id: None,
            },
            items,
            // Kotlin HomeCatalogSection defaults: availableItemCount = items.size, hasMore = false.
            available_item_count: count,
            has_more: false,
        })
    }

    pub async fn details(&self, r: &ServerItemRef) -> ServerResult<ServerItemDetails> {
        let item_id = r.item_id.clone();
        self.core
            .app()
            .servers
            .server_repository
            .call(&r.connection_id, move |provider, session| {
                let item_id = item_id.clone();
                async move { provider.details(&session, &item_id).await }
            })
            .await
    }
}

fn home_key(connection_id: &str, library_id: &str) -> String {
    format!("{HOME_KEY_PREFIX}{connection_id}:{library_id}")
}
