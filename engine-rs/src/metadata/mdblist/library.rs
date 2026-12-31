//! MdbListLibraryModels, Decoder, Mutation, Projection, Remote, Sorter, Writer, Service.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::auth::{account_changed, is_cancelled, MdbListAuthError, MdbListAuthException, MdbListAuthScope};
use super::http::{query, retry_at_of, MdbListApiException};
use super::sync::{to_sync_error, AUTOMATIC_INTERVAL_MS, ERROR_RETRY_MS};
use super::values::*;
use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};
use crate::library::{LibraryItem, LibrarySection};
use crate::tracking::{
    extract_tracking_year, ChangeSignal, LibraryListPrivacy, TrackingLibrarySnapshot, TrackingLibrarySorter,
    TrackingLibraryTab, TrackingLibraryTabKind, TrackingListManagementCapabilities, TrackingListManager,
    TrackingProviderId, TrackingRefreshGate, TrackingRefreshIntent,
};

pub const WATCHLIST_KEY: &str = "mdblist:watchlist";
const LIST_PREFIX: &str = "mdblist:list:";
const EXTERNAL_PREFIX: &str = "mdblist:external:";
const DYNAMIC_PREFIX: &str = "mdblist:dynamic:";
const LIKED_PREFIX: &str = "mdblist:liked:";
/// Bumped when list items are requested in a different order, so cached lists are downloaded again.
const ITEMS_ORDER: i32 = 1;
/// Cached next to the added orders ("asc"/"desc") of each list, oldest release first.
const RELEASED_ORDER_KEY: &str = "released_oldest";

fn supported_content_types(media_type: Option<MdbListItemType>) -> Vec<String> {
    let movie = ["movie"];
    let show = ["series", "show", "tv", "anime"];
    let types: Vec<&str> = match media_type {
        Some(MdbListItemType::Movie) => movie.to_vec(),
        Some(MdbListItemType::Show) => show.to_vec(),
        _ => movie.into_iter().chain(show).collect(),
    };
    types.into_iter().map(str::to_string).collect()
}

fn tab(key: String, title: String, kind: TrackingLibraryTabKind, media_type: Option<MdbListItemType>) -> TrackingLibraryTab {
    TrackingLibraryTab {
        key,
        title,
        provider_id: Some(TrackingProviderId::Mdblist),
        kind,
        selection_group: None,
        supported_content_types: Some(supported_content_types(media_type)),
        is_membership_destination: true,
        description: None,
        privacy: None,
    }
}
/// The tab of a list whose items cannot be added or removed.
fn read_only_tab(key: String, title: &str, description: Option<&String>, media_type: Option<MdbListItemType>) -> TrackingLibraryTab {
    TrackingLibraryTab {
        description: description.cloned(),
        is_membership_destination: false,
        ..tab(key, title.to_string(), TrackingLibraryTabKind::External, media_type)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListLibraryList {
    pub id: i64,
    pub name: String,
    pub private: bool,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub media_type: Option<MdbListItemType>,
    #[serde(default)] pub updated_at: Option<String>,
}
impl MdbListLibraryList {
    pub fn key(&self) -> String { format!("{LIST_PREFIX}{}", self.id) }
    pub fn tab(&self) -> TrackingLibraryTab {
        TrackingLibraryTab {
            privacy: Some(if self.private { LibraryListPrivacy::Private } else { LibraryListPrivacy::Public }),
            description: self.description.clone(),
            ..tab(self.key(), self.name.clone(), TrackingLibraryTabKind::Personal, self.media_type)
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListDynamicList {
    pub id: i64,
    pub name: String,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub media_type: Option<MdbListItemType>,
    #[serde(default)] pub updated_at: Option<String>,
}
impl MdbListDynamicList {
    pub fn key(&self) -> String { format!("{DYNAMIC_PREFIX}{}", self.id) }
    pub fn tab(&self) -> TrackingLibraryTab { read_only_tab(self.key(), &self.name, self.description.as_ref(), self.media_type) }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListExternalList {
    pub id: i64,
    pub name: String,
    #[serde(default)] pub source: Option<String>,
    #[serde(default)] pub media_type: Option<MdbListItemType>,
    #[serde(default)] pub updated_at: Option<String>,
}
impl MdbListExternalList {
    pub fn key(&self) -> String { format!("{EXTERNAL_PREFIX}{}", self.id) }
    pub fn tab(&self) -> TrackingLibraryTab { read_only_tab(self.key(), &self.name, self.source.as_ref(), self.media_type) }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListLikedList {
    pub id: i64,
    pub name: String,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub media_type: Option<MdbListItemType>,
    #[serde(default)] pub updated_at: Option<String>,
}
impl MdbListLikedList {
    pub fn key(&self) -> String { format!("{LIKED_PREFIX}{}", self.id) }
    pub fn tab(&self) -> TrackingLibraryTab { read_only_tab(self.key(), &self.name, self.description.as_ref(), self.media_type) }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListLibraryItem {
    #[serde(rename = "type")] pub r#type: MdbListItemType,
    pub media: MdbListMedia,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub genres: Vec<String>,
    #[serde(default)] pub listed_at: i64,
    #[serde(default)] pub rank: Option<i32>,
    #[serde(default)] pub release_date: Option<String>,
}
impl MdbListLibraryItem {
    pub fn key(&self) -> String { format!("{}:{}", self.r#type.name(), self.media.ids.key()) }
    pub fn matches(&self, other: &MdbListLibraryItem) -> bool {
        self.r#type == other.r#type && self.media.ids.matches(&other.media.ids)
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MdbListLibraryOrderItem {
    #[serde(rename = "type")] pub r#type: MdbListItemType,
    pub ids: MdbListIds,
}
#[derive(Clone, Debug, PartialEq)]
pub struct MdbListLibraryListOption {
    pub key: String,
    pub name: String,
    pub visible: bool,
}

type AddedOrders = OrderedMap<BTreeMap<String, Vec<MdbListLibraryOrderItem>>>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MdbListLibrarySnapshot {
    pub lists: Vec<MdbListLibraryList>,
    pub items_by_list: OrderedMap<Vec<MdbListLibraryItem>>,
    pub checked_at_epoch_ms: Option<i64>,
    pub invalidated: bool,
    pub added_orders: AddedOrders,
    pub external_lists: Vec<MdbListExternalList>,
    pub hidden_list_keys: BTreeSet<String>,
    pub items_order: i32,
    pub dynamic_lists: Vec<MdbListDynamicList>,
    pub liked_lists: Vec<MdbListLikedList>,
}
impl MdbListLibrarySnapshot {
    /// Tabs shown in Nuvio: lists the user hid in MDBList settings are left out.
    pub fn visible_tabs(&self) -> Vec<TrackingLibraryTab> {
        self.tabs().into_iter().filter(|t| !self.hidden_list_keys.contains(&t.key)).collect()
    }
    /// Items of the visible lists only.
    pub fn visible(&self) -> MdbListLibrarySnapshot {
        let mut out = self.clone();
        self.hidden_list_keys.iter().for_each(|k| out.items_by_list.remove(k));
        out
    }
    /// Every list except the Watchlist can be hidden.
    pub fn list_options(&self) -> Vec<MdbListLibraryListOption> {
        self.tabs().into_iter()
            .filter(|t| t.kind != TrackingLibraryTabKind::Watchlist)
            .map(|t| MdbListLibraryListOption { visible: !self.hidden_list_keys.contains(&t.key), name: t.title, key: t.key })
            .collect()
    }
    pub fn tabs(&self) -> Vec<TrackingLibraryTab> {
        let watchlist = tab(WATCHLIST_KEY.into(), "Watchlist".into(), TrackingLibraryTabKind::Watchlist, None);
        std::iter::once(watchlist)
            .chain(self.lists.iter().map(MdbListLibraryList::tab))
            .chain(self.dynamic_lists.iter().map(MdbListDynamicList::tab))
            .chain(self.external_lists.iter().map(MdbListExternalList::tab))
            .chain(self.liked_lists.iter().map(MdbListLikedList::tab))
            .collect()
    }
}

// ---- MdbListLibraryDecoder.kt ----

pub fn library_type(value: &str) -> Option<MdbListItemType> {
    match value.to_lowercase().as_str() {
        "movie" => Some(MdbListItemType::Movie),
        "show" | "series" | "tv" | "anime" => Some(MdbListItemType::Show),
        _ => None,
    }
}
fn updated_at(row: &Map<String, Value>) -> Option<String> {
    text(row, &["last_updated_at", "updated_at", "updated"])
}
fn require_unique<T>(items: Vec<T>, id: impl Fn(&T) -> i64) -> Decoded<Vec<T>> {
    let unique: HashSet<i64> = items.iter().map(&id).collect();
    if unique.len() == items.len() { Ok(items) } else { Err(MdbListDecodingException) }
}
fn user_list_id(row: &Map<String, Value>) -> Decoded<i64> {
    let id = match number(row, &["id"]) {
        Some(id) => Some(id),
        None => match array(row, "ids")? {
            [only] => content(only).and_then(|c| c.parse().ok()),
            _ => None,
        },
    };
    id.filter(|id| *id > 0).ok_or(MdbListDecodingException)
}
fn positive_id(row: &Map<String, Value>) -> Decoded<i64> {
    number(row, &["id"]).filter(|id| *id > 0).ok_or(MdbListDecodingException)
}
/// Outer `None`: the row names a media type Nuvio does not show, so it is skipped.
fn list_media_type(row: &Map<String, Value>) -> Option<Option<MdbListItemType>> {
    match text(row, &["mediatype"]) {
        None => Some(None),
        Some(value) => library_type(&value).map(Some),
    }
}
fn required_name(row: &Map<String, Value>) -> Decoded<String> {
    text(row, &["name"]).ok_or(MdbListDecodingException)
}
fn rows_of(body: &str) -> Decoded<Vec<Value>> {
    match response_element(body)? {
        Value::Array(rows) => Ok(rows),
        _ => Err(MdbListDecodingException),
    }
}

pub fn decode_library_lists(body: &str, account_id: i64) -> Decoded<Vec<MdbListLibraryList>> {
    let mut out = Vec::new();
    for element in rows_of(body)? {
        let row = object(&element)?;
        if text(row, &["type"]).as_deref() != Some("static") || flag(row, "dynamic") == Some(true)
            || number(row, &["user_id"]).is_some_and(|u| u != account_id)
        {
            continue;
        }
        let Some(media_type) = list_media_type(row) else { continue };
        out.push(MdbListLibraryList {
            id: user_list_id(row)?,
            name: required_name(row)?,
            private: flag(row, "private").ok_or(MdbListDecodingException)?,
            description: text(row, &["description"]),
            media_type,
            updated_at: updated_at(row),
        });
    }
    require_unique(out, |l| l.id)
}

/// Owned lists filled by MDBList filters, read from the same response as the static lists.
pub fn decode_dynamic_lists(body: &str, account_id: i64) -> Decoded<Vec<MdbListDynamicList>> {
    let mut out = Vec::new();
    for element in rows_of(body)? {
        let row = object(&element)?;
        if flag(row, "dynamic") != Some(true) && text(row, &["type"]).as_deref() != Some("dynamic")
            || number(row, &["user_id"]).is_some_and(|u| u != account_id)
        {
            continue;
        }
        let Some(media_type) = list_media_type(row) else { continue };
        out.push(MdbListDynamicList {
            id: user_list_id(row)?,
            name: required_name(row)?,
            description: text(row, &["description"]),
            media_type,
            updated_at: updated_at(row),
        });
    }
    require_unique(out, |l| l.id)
}

/// Lists of other users the account liked; the account's own lists already come from /lists/user.
pub fn decode_liked_lists(body: &str, account_id: i64) -> Decoded<MdbListPage<MdbListLikedList>> {
    let root = response_element(body)?;
    let value = object(&root)?;
    let rows = value.get("lists").and_then(Value::as_array).ok_or(MdbListDecodingException)?;
    let mut out = Vec::new();
    for element in rows {
        let row = object(element)?;
        if number(row, &["user_id"]) == Some(account_id) {
            continue;
        }
        let Some(media_type) = list_media_type(row) else { continue };
        out.push(MdbListLikedList {
            id: positive_id(row)?,
            name: required_name(row)?,
            description: text(row, &["description"]),
            media_type,
            updated_at: updated_at(row),
        });
    }
    page(value, out)
}

pub fn decode_external_lists(body: &str) -> Decoded<Vec<MdbListExternalList>> {
    let mut out = Vec::new();
    for element in rows_of(body)? {
        let row = object(&element)?;
        let Some(media_type) = list_media_type(row) else { continue };
        out.push(MdbListExternalList {
            id: positive_id(row)?,
            name: required_name(row)?,
            source: text(row, &["source"]),
            media_type,
            updated_at: updated_at(row),
        });
    }
    require_unique(out, |l| l.id)
}

pub fn decode_library_page(body: &str) -> Decoded<MdbListPage<MdbListLibraryItem>> {
    let root = response_element(body)?;
    let mut items = Vec::new();
    let mut collect = |rows: &[Value], bucket: Option<MdbListItemType>| -> Decoded<()> {
        for row in rows {
            items.extend(decode_library_item(object(row)?, bucket)?);
        }
        Ok(())
    };
    if let Value::Array(rows) = &root {
        collect(rows, None)?;
        return Ok(MdbListPage::of(items));
    }
    let value = object(&root)?;
    if let Some(Value::Array(rows)) = value.get("items") {
        collect(rows, None)?;
    } else {
        if !["movies", "shows", "seasons", "episodes"].iter().any(|k| value.contains_key(*k)) {
            return Err(MdbListDecodingException);
        }
        collect(array(value, "movies")?, Some(MdbListItemType::Movie))?;
        collect(array(value, "shows")?, Some(MdbListItemType::Show))?;
    }
    page(value, items)
}

fn decode_library_item(row: &Map<String, Value>, bucket: Option<MdbListItemType>) -> Decoded<Option<MdbListLibraryItem>> {
    let declared = text(row, &["mediatype", "type"]);
    let declared_type = declared.as_deref().and_then(library_type);
    if matches!(declared.as_deref(), Some("season" | "episode")) {
        return Ok(None);
    }
    let Some(r#type) = declared_type.or(bucket) else { return Err(MdbListDecodingException) };
    if (declared.is_some() && declared_type.is_none()) || bucket.is_some_and(|b| b != r#type) {
        return Err(MdbListDecodingException);
    }
    let mut merged = Map::new();
    if let Some(v) = number(row, &["id"]) { merged.insert("tmdb".into(), v.into()); }
    if let Some(v) = text(row, &["imdb_id"]) { merged.insert("imdb".into(), v.into()); }
    if let Some(v) = number(row, &["tvdb_id"]) { merged.insert("tvdb".into(), v.into()); }
    if let Some(nested) = child(row, "ids")? {
        for (key, value) in nested.iter().filter(|(_, v)| !v.is_null()) {
            merged.insert(key.clone(), value.clone());
        }
    }
    let mut genres: Vec<String> = Vec::new();
    for genre in array(row, "genres")? {
        let name = match genre {
            Value::Object(map) => text(map, &["name", "slug"]),
            other => content(other),
        };
        if let Some(name) = name.filter(|n| !genres.contains(n)) {
            genres.push(name);
        }
    }
    Ok(Some(MdbListLibraryItem {
        r#type,
        media: MdbListMedia {
            ids: decode_ids(&merged)?,
            title: text(row, &["title", "name"]),
            year: integer(row, &["release_year", "year"]),
            poster: image_url(text(row, &["poster"]), "w500"),
            backdrop: image_url(text(row, &["backdrop", "background"]), "w1280"),
            runtime_minutes: None,
        },
        description: text(row, &["description", "overview"]),
        genres,
        listed_at: text(row, &["listed_at", "added_at", "watchlist_at"]).map_or(0, |v| listed_at(&v)),
        rank: integer(row, &["rank"]).filter(|r| *r >= 0),
        release_date: text(row, &["release_date", "released"]),
    }))
}

/// Only used to sort by recently added, so an unusual date must not discard the whole list.
fn listed_at(value: &str) -> i64 {
    let date: String = value.chars().take(10).collect();
    timestamp_ms(value).or_else(|_| timestamp_ms(&format!("{date}T00:00:00Z"))).unwrap_or(0)
}

// ---- MdbListLibraryMutation.kt ----

pub fn to_mdb_list_library_item(item: &LibraryItem) -> anyhow::Result<MdbListLibraryItem> {
    let r#type = library_type(&item.r#type).ok_or_else(|| anyhow::anyhow!("MDBList lists support movies and shows"))?;
    let mut ids = Map::new();
    let id = item.id.as_str();
    if id.starts_with("tt") {
        ids.insert("imdb".into(), id.into());
    } else if let Some((prefix, rest)) = id.split_once(':') {
        if matches!(prefix, "imdb" | "tmdb" | "tvdb" | "trakt") {
            ids.insert(prefix.into(), rest.into());
        }
    }
    if let Some(v) = &item.imdb_id { ids.insert("imdb".into(), v.clone().into()); }
    if let Some(v) = item.tmdb_id { ids.insert("tmdb".into(), v.into()); }
    if let Some(v) = item.trakt_id { ids.insert("trakt".into(), v.into()); }
    Ok(MdbListLibraryItem {
        r#type,
        media: MdbListMedia {
            ids: decode_ids(&ids)?,
            title: Some(item.name.clone()),
            year: extract_tracking_year(item.release_info.as_deref()),
            poster: item.poster.clone(),
            backdrop: item.banner.clone(),
            runtime_minutes: None,
        },
        description: item.description.clone(),
        genres: item.genres.clone(),
        listed_at: 0,
        rank: None,
        release_date: None,
    })
}

pub fn membership_body(item: &MdbListLibraryItem, watchlist: bool) -> anyhow::Result<String> {
    let source = &item.media.ids;
    let mut ids = Map::new();
    if let Some(v) = &source.imdb { ids.insert("imdb".into(), v.clone().into()); }
    if let Some(v) = source.tmdb { ids.insert("tmdb".into(), v.into()); }
    if let Some(v) = source.tvdb { ids.insert("tvdb".into(), v.into()); }
    if let Some(v) = source.trakt { ids.insert("trakt".into(), v.into()); }
    anyhow::ensure!(!ids.is_empty(), "An external movie or show ID is required");
    let entry = if watchlist { json!({ "ids": ids }) } else { Value::Object(ids) };
    let mut body = Map::new();
    body.insert(if item.r#type == MdbListItemType::Movie { "movies" } else { "shows" }.into(), Value::Array(vec![entry]));
    Ok(Value::Object(body).to_string())
}

pub fn verify_membership_response(body: &str, r#type: MdbListItemType, adding: bool) -> Decoded<()> {
    let root = response_element(body)?;
    let value = object(&root)?;
    let bucket = if r#type == MdbListItemType::Movie { "movies" } else { "shows" };
    let count = |key: &str| {
        value.get(key).and_then(Value::as_object).and_then(|m| number(m, &[bucket])).or_else(|| number(value, &[key]))
    };
    let changed = count(if adding { "added" } else { "removed" }).ok_or(MdbListDecodingException)?;
    let unchanged = count(if adding { "existing" } else { "not_found" }).unwrap_or(0);
    if changed < 0 || unchanged < 0 || changed.saturating_add(unchanged) != 1 || adding && count("not_found").unwrap_or(0) != 0 {
        return Err(MdbListDecodingException);
    }
    Ok(())
}

async fn invalidate_library(core: &Arc<Core>, scope: MdbListAuthScope) {
    let app = core.app();
    let _ = app.metadata.mdb_list_tracker.sync.mutate(scope, |previous| async move {
        let mut next = (*previous).clone();
        if let Some(library) = next.library.as_mut() {
            library.invalidated = true;
        }
        Ok((next, ()))
    })
    .await;
}

struct InvalidateIfDropped {
    core: Arc<Core>,
    scope: MdbListAuthScope,
    armed: bool,
}
impl Drop for InvalidateIfDropped {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (core, scope) = (self.core.clone(), self.scope);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { invalidate_library(&core, scope).await });
        }
    }
}

// ---- MdbListLibraryProjection.kt ----

pub struct MdbListLibraryProjection {
    pub entries: Vec<LibraryItem>,
    identities: HashMap<(MdbListItemType, String), usize>,
    memberships: HashMap<(MdbListItemType, String), BTreeSet<String>>,
}
impl MdbListLibraryProjection {
    pub fn new(snapshot: &MdbListLibrarySnapshot) -> Self {
        let mut index = MdbListMediaIndex::default();
        snapshot.items_by_list.values().flatten().for_each(|i| { index.add(i.r#type, i.media.clone()); });
        let mut entries: Vec<LibraryItem> = Vec::new();
        let mut positions: HashMap<String, usize> = HashMap::new();
        let mut identities = HashMap::new();
        let mut memberships = HashMap::new();
        for (list_key, items) in snapshot.items_by_list.iter() {
            for (position, item) in items.iter().enumerate() {
                let media = index.resolve(item.r#type, &item.media.ids);
                let key = format!("{}:{}", item.r#type.name(), media.ids.key());
                let at = positions.get(&key).copied();
                let previous = at.map(|i| &entries[i]);
                let mut list_keys = previous.map(|p| p.list_keys.clone()).unwrap_or_default();
                list_keys.insert(list_key.clone());
                // Items arrive in the list's saved MDBList order, which is the provider order.
                let mut ranks = previous.map(|p| p.list_ranks.clone()).unwrap_or_default();
                ranks.insert(list_key.clone(), position as i32);
                let mut genres: Vec<String> = previous.map(|p| p.genres.clone()).unwrap_or_default();
                for genre in &item.genres {
                    if !genres.contains(genre) {
                        genres.push(genre.clone());
                    }
                }
                let small = |v: Option<i64>| v.and_then(|v| i32::try_from(v).ok());
                let entry = LibraryItem {
                    id: media.ids.content_id(),
                    r#type: item.r#type.content_type().to_string(),
                    name: media.title.clone().unwrap_or_else(|| media.ids.content_id()),
                    poster: media.poster.clone(),
                    banner: media.backdrop.clone(),
                    logo: None,
                    description: previous.and_then(|p| p.description.clone()).or_else(|| item.description.clone()),
                    release_info: media.year.map(|y| y.to_string()),
                    imdb_rating: None,
                    genres,
                    poster_shape: Default::default(),
                    addon_base_url: None,
                    list_keys: list_keys.clone(),
                    list_ranks: ranks,
                    imdb_id: media.ids.imdb.clone(),
                    tmdb_id: small(media.ids.tmdb),
                    trakt_id: small(media.ids.trakt),
                    media_category: None,
                    raw_poster_url: None,
                    landscape_poster: None,
                    tracking_provider_id: Some("mdblist".into()),
                    tracking_provider_item_id: media.ids.mdblist.clone(),
                    tracking_source_url: super::projection::source_url(&media, item.r#type),
                    saved_at_epoch_ms: previous.map_or(0, |p| p.saved_at_epoch_ms).max(item.listed_at),
                };
                let at = match at {
                    Some(i) => {
                        entries[i] = entry;
                        i
                    }
                    None => {
                        positions.insert(key, entries.len());
                        entries.push(entry);
                        entries.len() - 1
                    }
                };
                for alias in media.ids.aliases() {
                    memberships.insert((item.r#type, alias.clone()), list_keys.clone());
                    identities.insert((item.r#type, alias), at);
                }
            }
        }
        Self { entries, identities, memberships }
    }
    pub fn find(&self, id: &str, r#type: Option<&str>) -> Option<LibraryItem> {
        let types: Vec<MdbListItemType> = match r#type {
            None => vec![MdbListItemType::Movie, MdbListItemType::Show],
            Some(t) => library_type(t).into_iter().collect(),
        };
        types.into_iter().find_map(|t| self.identities.get(&(t, id.to_string())).map(|i| self.entries[*i].clone()))
    }
    pub fn membership(&self, id: &str, r#type: &str) -> BTreeSet<String> {
        library_type(r#type).and_then(|t| self.memberships.get(&(t, id.to_string())).cloned()).unwrap_or_default()
    }
}

// ---- MdbListLibraryRemote.kt ----

fn prefixed_id(key: &str, prefix: &str) -> anyhow::Result<i64> {
    key.strip_prefix(prefix).and_then(|v| v.parse::<i64>().ok()).filter(|id| *id > 0)
        .ok_or_else(|| anyhow::anyhow!("Invalid MDBList list"))
}
pub fn personal_list_id(key: &str) -> anyhow::Result<i64> {
    prefixed_id(key, LIST_PREFIX)
}
pub fn library_items_path(key: &str) -> anyhow::Result<String> {
    Ok(if key == WATCHLIST_KEY {
        "/watchlist/items".into()
    } else if key.starts_with(EXTERNAL_PREFIX) {
        format!("/external/lists/{}/items", prefixed_id(key, EXTERNAL_PREFIX)?)
    } else if key.starts_with(DYNAMIC_PREFIX) {
        format!("/lists/{}/items", prefixed_id(key, DYNAMIC_PREFIX)?)
    } else if key.starts_with(LIKED_PREFIX) {
        format!("/lists/{}/items", prefixed_id(key, LIKED_PREFIX)?)
    } else {
        format!("/lists/{}/items", personal_list_id(key)?)
    })
}
/// External, dynamic and liked lists are read-only.
pub fn is_read_only_list_key(key: &str) -> bool {
    key.starts_with(EXTERNAL_PREFIX) || key.starts_with(DYNAMIC_PREFIX) || key.starts_with(LIKED_PREFIX)
}

struct Remote {
    core: Arc<Core>,
    scope: MdbListAuthScope,
}

impl Remote {
    async fn get(&self, path: &str, q: &[(String, String)]) -> anyhow::Result<super::http::MdbListHttpResponse> {
        let app = self.core.app();
        app.metadata.mdb_list_tracker.api.get(path, q, self.scope).await
    }

    /// `reload_items` downloads unchanged lists too: changing only a list's saved sort order on
    /// mdblist.com does not change its update time.
    async fn synchronize(
        &self,
        previous: Option<&MdbListLibrarySnapshot>,
        account_id: i64,
        now: i64,
        reload_items: bool,
    ) -> anyhow::Result<MdbListLibrarySnapshot> {
        let user_lists = self.get("/lists/user", &query(&[("unified", "false"), ("sort", "ranked")])).await?.body;
        let lists = decode_library_lists(&user_lists, account_id)?;
        let dynamic_lists = decode_dynamic_lists(&user_lists, account_id)?;
        let mut items: OrderedMap<Vec<MdbListLibraryItem>> = OrderedMap::default();
        items.insert(WATCHLIST_KEY.into(), self.items(WATCHLIST_KEY, None, "asc").await?);
        let reuse = !reload_items && previous.is_some_and(|p| p.items_order == ITEMS_ORDER);
        let previous_updated: HashMap<String, Option<String>> = previous.into_iter()
            .flat_map(|p| {
                p.lists.iter().map(|l| (l.key(), l.updated_at.clone()))
                    .chain(p.dynamic_lists.iter().map(|l| (l.key(), l.updated_at.clone())))
            })
            .collect();
        let mut added_orders = previous.map(|p| p.added_orders.clone()).unwrap_or_default();
        added_orders.remove(WATCHLIST_KEY);
        let hidden = previous.map(|p| p.hidden_list_keys.clone()).unwrap_or_default();
        let owned: Vec<(String, Option<String>)> = lists.iter().map(|l| (l.key(), l.updated_at.clone()))
            .chain(dynamic_lists.iter().map(|l| (l.key(), l.updated_at.clone())))
            .collect();
        for (key, updated) in owned {
            // Hidden lists are not shown anywhere, so skip downloading their items.
            if hidden.contains(&key) {
                added_orders.remove(&key);
                continue;
            }
            let before = previous_updated.get(&key).cloned().flatten();
            let fetched = self.cached_or_fetched(previous, &key, updated, before, reuse, &mut added_orders).await?;
            items.insert(key, fetched);
        }
        // External and liked lists are optional extras: if MDBList cannot serve them, keep the cached copy.
        let previous_external: Vec<MdbListExternalList> = previous.map(|p| p.external_lists.clone()).unwrap_or_default();
        let external_fetch = async {
            Ok(decode_external_lists(&self.get("/external/lists/user", &[]).await?.body)?)
        };
        let external_lists = self.optional("External", previous, previous_external, &hidden, reuse, &mut items,
            &mut added_orders, external_fetch.await, |l| (l.key(), l.updated_at.clone())).await?;
        let previous_liked: Vec<MdbListLikedList> = previous.map(|p| p.liked_lists.clone()).unwrap_or_default();
        let liked = self.liked_lists(account_id).await;
        let liked_lists = self.optional("Liked", previous, previous_liked, &hidden, reuse, &mut items,
            &mut added_orders, liked, |l| (l.key(), l.updated_at.clone())).await?;
        added_orders.0.retain(|(k, _)| items.contains_key(k));
        let mut snapshot = MdbListLibrarySnapshot {
            lists,
            items_by_list: items,
            checked_at_epoch_ms: Some(now),
            invalidated: false,
            added_orders,
            external_lists,
            hidden_list_keys: BTreeSet::new(),
            items_order: ITEMS_ORDER,
            dynamic_lists,
            liked_lists,
        };
        // Drop hidden keys of lists that were deleted in MDBList.
        let keys: HashSet<String> = snapshot.tabs().into_iter().map(|t| t.key).collect();
        snapshot.hidden_list_keys = hidden.into_iter().filter(|k| keys.contains(k)).collect();
        Ok(snapshot)
    }

    #[allow(clippy::too_many_arguments)]
    async fn optional<T: Clone>(
        &self,
        label: &str,
        previous: Option<&MdbListLibrarySnapshot>,
        previous_lists: Vec<T>,
        hidden: &BTreeSet<String>,
        reuse: bool,
        items: &mut OrderedMap<Vec<MdbListLibraryItem>>,
        added_orders: &mut AddedOrders,
        lists: anyhow::Result<Vec<T>>,
        identify: impl Fn(&T) -> (String, Option<String>),
    ) -> anyhow::Result<Vec<T>> {
        let mut fetched: Vec<(String, Vec<MdbListLibraryItem>)> = Vec::new();
        let synchronized: anyhow::Result<Vec<T>> = async {
            let lists = lists?;
            let previous_updated: HashMap<String, Option<String>> = previous_lists.iter().map(&identify).collect();
            for list in &lists {
                let (key, updated) = identify(list);
                if hidden.contains(&key) {
                    added_orders.remove(&key);
                    continue;
                }
                let before = previous_updated.get(&key).cloned().flatten();
                let value = self.cached_or_fetched(previous, &key, updated, before, reuse, added_orders).await?;
                fetched.push((key, value));
            }
            Ok(lists)
        }
        .await;
        let out = match synchronized {
            Ok(lists) => lists,
            Err(error) => {
                if is_cancelled(&error) || retry_at_of(&error).is_some() {
                    return Err(error);
                }
                crate::core::log::line("MdbListLibraryRemote", &format!("{label} lists sync failed: {error}"));
                let cached = previous.map(|p| p.items_by_list.clone()).unwrap_or_default();
                // Hidden lists have no cached items but must stay listed so they remain hidden.
                let kept: Vec<T> = previous_lists.into_iter()
                    .filter(|l| { let key = identify(l).0; cached.contains_key(&key) || hidden.contains(&key) })
                    .collect();
                for list in &kept {
                    let key = identify(list).0;
                    if let Some(value) = cached.get(&key) {
                        fetched.push((key, value.clone()));
                    }
                }
                kept
            }
        };
        fetched.into_iter().for_each(|(k, v)| items.insert(k, v));
        Ok(out)
    }

    async fn liked_lists(&self, account_id: i64) -> anyhow::Result<Vec<MdbListLikedList>> {
        let mut lists: Vec<MdbListLikedList> = Vec::new();
        let mut offset = 0;
        for _ in 0..100 {
            let q = query(&[("limit", "100"), ("offset", &offset.to_string())]);
            let page = decode_liked_lists(&self.get("/lists/liked", &q).await?.body, account_id)?;
            lists.extend(page.items);
            match page.next_offset {
                Some(next) => offset = next,
                None => {
                    let mut seen = HashSet::new();
                    lists.retain(|l| seen.insert(l.id));
                    return Ok(lists);
                }
            }
        }
        Err(MdbListDecodingException.into())
    }

    async fn cached_or_fetched(
        &self,
        previous: Option<&MdbListLibrarySnapshot>,
        key: &str,
        updated_at: Option<String>,
        previous_updated_at: Option<String>,
        reuse: bool,
        added_orders: &mut AddedOrders,
    ) -> anyhow::Result<Vec<MdbListLibraryItem>> {
        let cached = previous.and_then(|p| p.items_by_list.get(key));
        let unchanged = !previous.is_some_and(|p| p.invalidated) && updated_at.is_some() && previous_updated_at == updated_at;
        if !unchanged || cached.is_none() {
            added_orders.remove(key);
        }
        match cached {
            Some(cached) if unchanged && reuse => Ok(cached.clone()),
            _ => self.items(key, None, "asc").await,
        }
    }

    /// Without a sort, MDBList returns the list in the sort order its owner saved on mdblist.com.
    async fn items(&self, key: &str, sort: Option<&str>, order: &str) -> anyhow::Result<Vec<MdbListLibraryItem>> {
        let path = library_items_path(key)?;
        let mut initial = query(&[("limit", "1000"), ("unified", "true")]);
        match sort {
            None => initial.extend(query(&[("append_to_response", "poster,description,genres")])),
            Some(sort) => initial.extend(query(&[("sort", sort), ("order", order)])),
        }
        let mut current = initial.clone();
        let mut visited: HashSet<Vec<(String, String)>> = HashSet::new();
        let mut items: Vec<MdbListLibraryItem> = Vec::new();
        for _ in 0..1000 {
            if !visited.insert(current.clone()) {
                return Err(MdbListDecodingException.into());
            }
            let response = self.get(&path, &current).await?;
            let page = decode_library_page(&response.body)?;
            items.extend(page.items);
            let cursor = page.next_cursor
                .or_else(|| response.header("X-Next-Cursor").filter(|v| !v.trim().is_empty()).map(str::to_string));
            current = initial.clone();
            if let Some(cursor) = cursor {
                current.push(("cursor".into(), cursor));
            } else if let Some(offset) = page.next_offset {
                current.push(("offset".into(), offset.to_string()));
            } else if response.header("X-Has-More").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
                return Err(MdbListDecodingException.into());
            } else {
                let mut seen = HashSet::new();
                items.retain(|i| seen.insert(i.key()));
                return Ok(items);
            }
        }
        Err(MdbListDecodingException.into())
    }
}

// ---- MdbListLibraryService.kt ----

#[derive(Clone)]
struct LoadError {
    auth: Option<MdbListAuthError>,
    decoding: bool,
    status: Option<u16>,
    retry_at: Option<i64>,
}
impl LoadError {
    fn of(error: &anyhow::Error) -> Self {
        let api = error.downcast_ref::<MdbListApiException>();
        Self {
            auth: error.downcast_ref::<MdbListAuthException>().map(|e| e.0),
            decoding: error.is::<MdbListDecodingException>(),
            status: api.and_then(|e| e.status),
            retry_at: api.and_then(|e| e.retry_at_epoch_ms),
        }
    }
    fn to_error(&self) -> anyhow::Error {
        if let Some(auth) = self.auth {
            MdbListAuthException(auth).into()
        } else if self.decoding {
            MdbListDecodingException.into()
        } else {
            MdbListApiException::new(self.status, None, self.retry_at).into()
        }
    }
    fn message(&self) -> String {
        match self.auth {
            Some(auth) => auth.message().to_string(),
            None => to_sync_error(&self.to_error()).message().to_string(),
        }
    }
}

#[derive(Clone, Default)]
struct LibraryLoadState {
    scope: Option<MdbListAuthScope>,
    refreshing: bool,
    error: Option<LoadError>,
    attempted_at: i64,
}

/// Clears "refreshing" when the refresh ends without having set a result (Kotlin's `finally`).
struct ClearRefreshing<'a>(&'a MdbListLibraryService, MdbListAuthScope);

impl Drop for ClearRefreshing<'_> {
    fn drop(&mut self) {
        if self.0.load_state_for(self.1).is_some_and(|s| s.refreshing) {
            self.0.set_load_state(LibraryLoadState { scope: Some(self.1), ..Default::default() });
        }
    }
}

pub struct MdbListLibraryService {
    core: Arc<Core>,
    gate: TrackingRefreshGate,
    load_state: Mutex<LibraryLoadState>,
    pub changes: ChangeSignal,
    orders: Mutex<HashMap<(String, String, bool), StateFlow<Option<Vec<String>>>>>,
    /// Kotlin `LibraryProviderOrders.failed`: the last order lookup did not work.
    pub order_failed: StateFlow<bool>,
}

impl MdbListLibraryService {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            gate: TrackingRefreshGate::new(),
            load_state: Default::default(),
            changes: StateFlow::new(0),
            orders: Default::default(),
            order_failed: StateFlow::new(false),
        }
    }

    pub(crate) fn bump(&self) {
        self.changes.modify(|v| *v += 1);
    }
    fn set_load_state(&self, state: LibraryLoadState) {
        *self.load_state.lock() = state;
        self.bump();
    }
    fn load_state_for(&self, scope: MdbListAuthScope) -> Option<LibraryLoadState> {
        Some(self.load_state.lock().clone()).filter(|s| s.scope == Some(scope))
    }
    fn scope(&self) -> anyhow::Result<MdbListAuthScope> {
        self.core.app().metadata.mdb_list_tracker.sync.current_scope()
    }
    fn library(&self) -> Option<MdbListLibrarySnapshot> {
        self.core.app().metadata.mdb_list_tracker.sync.current_snapshot().and_then(|s| s.library.clone())
    }

    pub fn snapshot(&self) -> TrackingLibrarySnapshot {
        let Ok(scope) = self.scope() else { return TrackingLibrarySnapshot::default() };
        let library = self.library();
        let status = self.load_state_for(scope);
        let entries = MdbListLibraryProjection::new(&library.as_ref().map(|l| l.visible()).unwrap_or_default()).entries;
        let tabs = library.as_ref().map(|l| l.visible_tabs()).unwrap_or_default();
        let sections = tabs.iter().filter_map(|tab| {
            let items: Vec<LibraryItem> = entries.iter().filter(|e| e.list_keys.contains(&tab.key)).cloned().collect();
            (!items.is_empty()).then(|| LibrarySection { r#type: tab.key.clone(), display_title: tab.title.clone(), items })
        }).collect();
        TrackingLibrarySnapshot {
            sections,
            items: entries,
            tabs,
            has_loaded: library.is_some() || status.as_ref().is_some_and(|s| s.error.is_some()),
            is_loading: status.as_ref().is_some_and(|s| s.refreshing),
            error_message: status.and_then(|s| s.error).map(|e| e.message()),
        }
    }

    pub fn find(&self, content_id: &str, content_type: Option<&str>) -> Option<LibraryItem> {
        self.scope().ok()?;
        MdbListLibraryProjection::new(&self.library()?.visible()).find(content_id, content_type)
    }

    pub fn prepare(&self) {
        let core = self.core.clone();
        tokio::spawn(async move {
            let app = core.app();
            let _ = app.metadata.mdb_list_tracker.library.refresh(TrackingRefreshIntent::Automatic).await;
        });
    }

    pub async fn membership_snapshot(&self, input: &LibraryItem) -> anyhow::Result<BTreeMap<String, bool>> {
        let scope = self.scope()?;
        self.refresh(TrackingRefreshIntent::Automatic).await?;
        if self.scope()? != scope {
            return Err(account_changed());
        }
        let library = match self.library() {
            Some(library) => library,
            None => {
                let error = self.load_state.lock().error.clone();
                return Err(error.map_or_else(|| MdbListDecodingException.into(), |e| e.to_error()));
            }
        };
        let target = to_mdb_list_library_item(input).ok();
        let input_type = library_type(&input.r#type);
        Ok(library.visible_tabs().into_iter().map(|tab| {
            let contained = library.items_by_list.get(&tab.key).is_some_and(|items| {
                items.iter().any(|item| {
                    target.as_ref().is_some_and(|t| t.matches(item))
                        || Some(item.r#type) == input_type && item.media.ids.aliases().contains(&input.id)
                })
            });
            (tab.key, contained)
        }).collect())
    }

    pub async fn apply_membership_changes(&self, input: &LibraryItem, changes: &BTreeMap<String, bool>) -> anyhow::Result<()> {
        let scope = self.scope()?;
        self.refresh(TrackingRefreshIntent::Automatic).await?;
        let supplied = to_mdb_list_library_item(input).ok();
        let input_type = library_type(&input.r#type);
        // Kotlin writes in the order of the tabs: the watchlist first.
        let mut ordered: Vec<(&String, &bool)> = changes.iter().collect();
        ordered.sort_by_key(|(key, _)| key.as_str() != WATCHLIST_KEY);
        for (key, &desired) in ordered {
            if is_read_only_list_key(key) {
                continue;
            }
            let path = library_items_path(key)?;
            let core = self.core.clone();
            let supplied = supplied.clone();
            self.write(scope, move |mut library| async move {
                let tab = library.tabs().into_iter().find(|t| &t.key == key)
                    .ok_or_else(|| anyhow::anyhow!("This list is no longer available"))?;
                let content_type = input_type.map_or(input.r#type.clone(), |t| t.content_type().to_string());
                if !desired && !tab.supports_content_type(&content_type) {
                    return Ok(library);
                }
                anyhow::ensure!(tab.supports_content_type(&content_type), "This list does not accept this item");
                let current = library.items_by_list.get(key).cloned().unwrap_or_default();
                let resolved = supplied.or_else(|| {
                    current.iter().find(|i| Some(i.r#type) == input_type && i.media.ids.aliases().contains(&input.id)).cloned()
                });
                if resolved.is_none() && !desired {
                    return Ok(library);
                }
                let target = resolved.ok_or_else(|| anyhow::anyhow!("An external movie or show ID is required"))?;
                if current.iter().any(|i| target.matches(i)) == desired {
                    return Ok(library);
                }
                let action = if desired { "add" } else { "remove" };
                let app = core.app();
                let response = app.metadata.mdb_list_tracker.api
                    .post(&format!("{path}/{action}"), &membership_body(&target, key == WATCHLIST_KEY)?, scope, &[])
                    .await?;
                verify_membership_response(&response.body, target.r#type, desired)?;
                let next_rank = current.iter().filter_map(|i| i.rank).max().unwrap_or(0) + 1;
                let mut items: Vec<MdbListLibraryItem> = current.iter().filter(|i| !target.matches(i)).cloned().collect();
                if desired {
                    items.push(MdbListLibraryItem { listed_at: now_millis(), rank: Some(next_rank), ..target.clone() });
                }
                library.items_by_list.insert(key.clone(), items);
                library.added_orders.remove(key);
                Ok(library)
            })
            .await?;
        }
        Ok(())
    }

    pub async fn set_list_visible(&self, key: &str, visible: bool) -> anyhow::Result<()> {
        let scope = self.scope()?;
        let app = self.core.app();
        let core = self.core.clone();
        app.metadata.mdb_list_tracker.sync.mutate(scope, |previous| async move {
            let mut next = (*previous).clone();
            let mut library = next.library.clone().ok_or(MdbListDecodingException)?;
            anyhow::ensure!(library.list_options().iter().any(|o| o.key == key), "This list is no longer available");
            if !library.hidden_list_keys.contains(key) == visible {
                return Ok((next, ()));
            }
            if visible {
                // Hidden lists are not synced, so load the items before showing the list again.
                let items = Remote { core, scope }.items(key, None, "asc").await?;
                library.hidden_list_keys.remove(key);
                library.items_by_list.insert(key.to_string(), items);
            } else {
                library.hidden_list_keys.insert(key.to_string());
                library.items_by_list.remove(key);
                library.added_orders.remove(key);
            }
            next.library = Some(library);
            Ok((next, ()))
        })
        .await
    }

    pub async fn refresh(&self, intent: TrackingRefreshIntent) -> anyhow::Result<()> {
        let scope = match self.scope() {
            Ok(scope) => scope,
            Err(error) => return if intent != TrackingRefreshIntent::Automatic { Err(error) } else { Ok(()) },
        };
        self.gate
            .run_if_needed(scope.generation, || self.should_refresh(scope, intent), || async move {
                let app = self.core.app();
                let sync = &app.metadata.mdb_list_tracker.sync;
                let outcome: anyhow::Result<()> = async {
                    sync.ensure_loaded().await?;
                    if !self.should_refresh(scope, intent) {
                        return Ok(());
                    }
                    self.set_load_state(LibraryLoadState { scope: Some(scope), refreshing: true, error: None, attempted_at: now_millis() });
                    // A refresh dropped half-way must not leave the library "loading".
                    let _clear = ClearRefreshing(self, scope);
                    let core = self.core.clone();
                    sync.mutate(scope, |previous| async move {
                        let mut next = (*previous).clone();
                        let library = Remote { core, scope }
                            .synchronize(previous.library.as_ref(), previous.account_id, now_millis(),
                                intent == TrackingRefreshIntent::UserInitiated)
                            .await?;
                        next.library = Some(library);
                        Ok((next, ()))
                    })
                    .await?;
                    self.set_load_state(LibraryLoadState { scope: Some(scope), ..Default::default() });
                    Ok(())
                }
                .await;
                if let Err(error) = outcome {
                    if is_cancelled(&error) {
                        self.set_load_state(LibraryLoadState { scope: Some(scope), ..Default::default() });
                    } else {
                        self.set_load_state(LibraryLoadState {
                            scope: Some(scope), refreshing: false, error: Some(LoadError::of(&error)), attempted_at: now_millis(),
                        });
                    }
                }
            })
            .await;
        if intent != TrackingRefreshIntent::Automatic {
            if let Some(error) = self.load_state_for(scope).and_then(|s| s.error) {
                return Err(error.to_error());
            }
        }
        Ok(())
    }

    fn should_refresh(&self, scope: MdbListAuthScope, intent: TrackingRefreshIntent) -> bool {
        if self.scope().ok() != Some(scope) {
            return false;
        }
        let state = self.load_state_for(scope);
        let time = now_millis();
        let error = state.as_ref().and_then(|s| s.error.as_ref());
        if error.and_then(|e| e.retry_at).is_some_and(|at| at > time) {
            return false;
        }
        if intent != TrackingRefreshIntent::Automatic {
            return true;
        }
        if error.is_some() && state.as_ref().is_some_and(|s| (0..ERROR_RETRY_MS).contains(&(time - s.attempted_at))) {
            return false;
        }
        let Some(library) = self.library() else { return true };
        library.invalidated || library.checked_at_epoch_ms.is_none_or(|at| !(0..AUTOMATIC_INTERVAL_MS).contains(&(time - at)))
    }

    // ---- MdbListLibraryWriter.kt ----

    async fn write<F, Fut>(&self, scope: MdbListAuthScope, update: F) -> anyhow::Result<()>
    where
        F: FnOnce(MdbListLibrarySnapshot) -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<MdbListLibrarySnapshot>>,
    {
        let app = self.core.app();
        let sync = &app.metadata.mdb_list_tracker.sync;
        let core = self.core.clone();
        // A dropped write is uncertain too, so it also marks the library for a reload.
        let mut abandoned = InvalidateIfDropped { core: self.core.clone(), scope, armed: true };
        let result = sync.mutate(scope, |previous| async move {
            let mut next = (*previous).clone();
            let library = match previous.library.clone() {
                Some(library) => library,
                None => Remote { core, scope }.synchronize(None, previous.account_id, now_millis(), false).await?,
            };
            next.library = Some(update(library).await?);
            Ok((next, ()))
        })
        .await;
        abandoned.armed = false;
        if result.is_err() {
            invalidate_library(&self.core, scope).await;
        }
        result
    }

    fn metadata_body(name: &str, description: Option<&str>, privacy: LibraryListPrivacy) -> anyhow::Result<String> {
        anyhow::ensure!(!name.trim().is_empty(), "Enter a list name");
        anyhow::ensure!(description.is_none_or(|d| d.trim().is_empty()), "MDBList does not support editing list descriptions");
        anyhow::ensure!(
            matches!(privacy, LibraryListPrivacy::Private | LibraryListPrivacy::Public),
            "MDBList supports private and public lists"
        );
        Ok(json!({ "name": name.trim(), "private": privacy == LibraryListPrivacy::Private }).to_string())
    }

    // ---- MdbListLibrarySorter.kt ----

    fn observe_order(&self, list_key: &str, cache_key: &str, reversed: bool) -> StateFlow<Option<Vec<String>>> {
        let key = (list_key.to_string(), cache_key.to_string(), reversed);
        let mut orders = self.orders.lock();
        if let Some(flow) = orders.get(&key) {
            return flow.clone();
        }
        let flow: StateFlow<Option<Vec<String>>> = StateFlow::new(None);
        orders.insert(key.clone(), flow.clone());
        let core = self.core.clone();
        let out = flow.clone();
        tokio::spawn(async move {
            let (list_key, cache_key, reversed) = key;
            let mut changes = core.app().metadata.mdb_list_tracker.library.changes.subscribe();
            loop {
                changes.borrow_and_update();
                let app = core.app();
                match app.metadata.mdb_list_tracker.library.order(&list_key, &cache_key, reversed).await {
                    Ok(order) => {
                        app.metadata.mdb_list_tracker.library.order_failed.set(false);
                        out.set(order)
                    }
                    Err(error) => {
                        app.metadata.mdb_list_tracker.library.order_failed.set(true);
                        crate::core::log::line("MdbListLibrarySorter", &format!("order failed: {error}"))
                    }
                }
                drop(app);
                if changes.changed().await.is_err() {
                    return;
                }
            }
        });
        flow
    }

    async fn order(&self, list_key: &str, cache_key: &str, reversed: bool) -> anyhow::Result<Option<Vec<String>>> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let state = tracker.sync.state.value();
        let auth = tracker.store.state.value();
        let Some(scope) = state.scope.filter(|s| {
            auth.is_authenticated && *s == auth.scope && s.profile_id == tracker.active_profile_id()
        }) else {
            return Ok(None);
        };
        let Some(library) = state.snapshot.as_ref().and_then(|s| s.library.as_ref()) else { return Ok(None) };
        if !library.items_by_list.contains_key(list_key) {
            return Ok(None);
        }
        let cached = library.added_orders.get(list_key).and_then(|m| m.get(cache_key));
        if let Some(cached) = cached.filter(|_| !library.invalidated) {
            return Ok(Some(order_keys(library, cached, reversed)));
        }
        if library.invalidated {
            return Ok(None);
        }
        let core = self.core.clone();
        tracker.sync.mutate(scope, |previous| async move {
            let mut next = (*previous).clone();
            let mut current = next.library.clone().ok_or(MdbListDecodingException)?;
            if !current.items_by_list.contains_key(list_key) || current.invalidated {
                return Ok((next, None));
            }
            let mut per_list = current.added_orders.get(list_key).cloned().unwrap_or_default();
            let order = match per_list.get(cache_key) {
                Some(order) => order.clone(),
                None => {
                    let remote = Remote { core, scope };
                    let items = if cache_key == RELEASED_ORDER_KEY {
                        oldest_first(remote.items(list_key, Some("released"), "desc").await?)
                    } else {
                        remote.items(list_key, Some("added"), cache_key).await?
                    };
                    items.into_iter().map(|i| MdbListLibraryOrderItem { r#type: i.r#type, ids: i.media.ids }).collect()
                }
            };
            per_list.insert(cache_key.to_string(), order.clone());
            current.added_orders.insert(list_key.to_string(), per_list);
            let keys = order_keys(&current, &order, reversed);
            next.library = Some(current);
            Ok((next, Some(keys)))
        })
        .await
    }
}

/// The order direction is undocumented, so it is checked against the returned release dates.
fn oldest_first(mut items: Vec<MdbListLibraryItem>) -> Vec<MdbListLibraryItem> {
    let dates: Vec<String> = items.iter()
        .filter_map(|i| i.release_date.clone().or_else(|| i.media.year.map(|y| y.to_string())))
        .collect();
    if !dates.is_empty() && dates.first() > dates.last() {
        items.reverse();
    }
    items
}

fn order_keys(library: &MdbListLibrarySnapshot, order: &[MdbListLibraryOrderItem], reversed: bool) -> Vec<String> {
    let mut index = MdbListMediaIndex::default();
    library.items_by_list.values().flatten().for_each(|i| { index.add(i.r#type, i.media.clone()); });
    let mut keys: HashMap<(MdbListItemType, String), String> = HashMap::new();
    for item in library.items_by_list.values().flatten() {
        let media = index.resolve(item.r#type, &item.media.ids);
        for alias in media.ids.aliases() {
            keys.insert((item.r#type, alias), format!("{}:{}", item.r#type.content_type(), media.ids.content_id()));
        }
    }
    let key_of = |item: &MdbListLibraryOrderItem| {
        item.ids.aliases().into_iter()
            .find_map(|a| keys.get(&(item.r#type, a)).cloned())
            .unwrap_or_else(|| format!("{}:{}", item.r#type.content_type(), item.ids.content_id()))
    };
    let mut out: Vec<String> = order.iter().map(key_of).collect();
    if reversed {
        out.reverse();
    }
    out
}

/// Kotlin `library.listSorter`.
pub struct MdbListLibrarySorter {
    pub core: Arc<Core>,
}
impl TrackingLibrarySorter for MdbListLibrarySorter {
    fn observe_added_order(&self, list_key: &str, descending: bool) -> StateFlow<Option<Vec<String>>> {
        // MDBList returns the newest additions for order=asc and the oldest for order=desc.
        let direction = if descending { "asc" } else { "desc" };
        self.core.app().metadata.mdb_list_tracker.library.observe_order(list_key, direction, false)
    }
    fn observe_release_order(&self, list_key: &str, descending: bool) -> StateFlow<Option<Vec<String>>> {
        self.core.app().metadata.mdb_list_tracker.library.observe_order(list_key, RELEASED_ORDER_KEY, descending)
    }
    fn order_failure(&self) -> Option<StateFlow<bool>> {
        Some(self.core.app().metadata.mdb_list_tracker.library.order_failed.clone())
    }
}

/// Kotlin `library.listManager` (MdbListLibraryWriter).
pub struct MdbListLibraryWriter {
    pub core: Arc<Core>,
}

#[async_trait]
impl TrackingListManager for MdbListLibraryWriter {
    fn capabilities(&self) -> TrackingListManagementCapabilities {
        TrackingListManagementCapabilities {
            privacy_options: vec![LibraryListPrivacy::Private, LibraryListPrivacy::Public],
            supports_description: false,
            supports_reordering: false,
        }
    }

    async fn create_list(&self, name: &str, description: Option<&str>, privacy: LibraryListPrivacy) -> anyhow::Result<()> {
        let body = MdbListLibraryService::metadata_body(name, description, privacy)?;
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = tracker.sync.current_scope()?;
        tracker.library.write(scope, |mut library| async move {
            let response = response_element(&tracker.api.post("/lists/user/add", &body, scope, &[]).await?.body)?;
            let response = object(&response)?;
            let id = positive_id(response)?;
            let created = MdbListLibraryList {
                id,
                name: text(response, &["name"]).unwrap_or_else(|| name.trim().to_string()),
                private: privacy == LibraryListPrivacy::Private,
                description: None,
                media_type: None,
                updated_at: None,
            };
            library.items_by_list.insert(created.key(), Vec::new());
            library.lists.retain(|l| l.id != id);
            library.lists.push(created);
            Ok(library)
        })
        .await
    }

    async fn update_list(&self, key: &str, name: &str, description: Option<&str>, privacy: LibraryListPrivacy) -> anyhow::Result<()> {
        let body = MdbListLibraryService::metadata_body(name, description, privacy)?;
        let id = personal_list_id(key)?;
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = tracker.sync.current_scope()?;
        tracker.library.write(scope, |mut library| async move {
            anyhow::ensure!(library.lists.iter().any(|l| l.id == id), "This static list is no longer available");
            let response = response_element(&tracker.api.put(&format!("/lists/{id}"), &body, scope).await?.body)?;
            let response = object(&response)?;
            if flag(response, "success") != Some(true) || number(response, &["id"]) != Some(id) {
                return Err(MdbListDecodingException.into());
            }
            for list in library.lists.iter_mut().filter(|l| l.id == id) {
                list.name = text(response, &["name"]).unwrap_or_else(|| name.trim().to_string());
                list.private = flag(response, "private").unwrap_or(privacy == LibraryListPrivacy::Private);
            }
            Ok(library)
        })
        .await
    }

    async fn delete_list(&self, key: &str) -> anyhow::Result<()> {
        let id = personal_list_id(key)?;
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = tracker.sync.current_scope()?;
        tracker.library.write(scope, |mut library| async move {
            anyhow::ensure!(library.lists.iter().any(|l| l.id == id), "This static list is no longer available");
            let response = tracker.api.delete(&format!("/lists/{id}"), scope).await?;
            if response.status != 204 {
                let body = response_element(&response.body)?;
                let body = object(&body)?;
                if flag(body, "success") != Some(true) || number(body, &["id"]) != Some(id) {
                    return Err(MdbListDecodingException.into());
                }
            }
            library.lists.retain(|l| l.id != id);
            library.items_by_list.remove(key);
            library.added_orders.remove(key);
            Ok(library)
        })
        .await
    }
}
