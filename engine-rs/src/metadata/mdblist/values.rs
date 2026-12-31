//! MdbListResponseValues, MdbListSyncModels, MdbListSyncDecoders, MdbListWatchedDecoder,
//! MdbListUserRatingDecoder, MdbListMediaIndex.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use super::library::MdbListLibrarySnapshot;

#[derive(Debug, thiserror::Error)]
#[error("MDBList returned an incomplete response")]
pub struct MdbListDecodingException;

pub type Decoded<T> = Result<T, MdbListDecodingException>;

/// A map that keeps insertion order (Kotlin's `LinkedHashMap`) and reads/writes as a JSON object.
#[derive(Clone, Debug, PartialEq)]
pub struct OrderedMap<V>(pub Vec<(String, V)>);

impl<V> Default for OrderedMap<V> {
    fn default() -> Self { Self(Vec::new()) }
}
impl<V> OrderedMap<V> {
    pub fn get(&self, key: &str) -> Option<&V> { self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v) }
    pub fn contains_key(&self, key: &str) -> bool { self.get(key).is_some() }
    pub fn insert(&mut self, key: String, value: V) {
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = value,
            None => self.0.push((key, value)),
        }
    }
    pub fn remove(&mut self, key: &str) { self.0.retain(|(k, _)| k != key); }
    pub fn values(&self) -> impl Iterator<Item = &V> { self.0.iter().map(|(_, v)| v) }
    pub fn iter(&self) -> impl Iterator<Item = &(String, V)> { self.0.iter() }
}
impl<V: Serialize> Serialize for OrderedMap<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(k, v)| (k, v)))
    }
}
impl<'de, V: Deserialize<'de>> Deserialize<'de> for OrderedMap<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Entries<V>(std::marker::PhantomData<V>);
        impl<'de, V: Deserialize<'de>> serde::de::Visitor<'de> for Entries<V> {
            type Value = OrderedMap<V>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("a map") }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = OrderedMap::default();
                while let Some((k, v)) = map.next_entry::<String, V>()? {
                    out.insert(k, v);
                }
                Ok(out)
            }
        }
        deserializer.deserialize_map(Entries(std::marker::PhantomData))
    }
}

// ---- MdbListResponseValues.kt ----

pub fn response_element(body: &str) -> Decoded<Value> {
    serde_json::from_str(body).map_err(|_| MdbListDecodingException)
}
pub fn object(value: &Value) -> Decoded<&Map<String, Value>> {
    value.as_object().ok_or(MdbListDecodingException)
}
pub fn child<'a>(map: &'a Map<String, Value>, name: &str) -> Decoded<Option<&'a Map<String, Value>>> {
    match map.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => object(value).map(Some),
    }
}
pub fn array<'a>(map: &'a Map<String, Value>, name: &str) -> Decoded<&'a [Value]> {
    match map.get(name) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(MdbListDecodingException),
    }
}
/// Kotlin `JsonPrimitive.contentOrNull`.
pub fn content(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}
pub fn text(map: &Map<String, Value>, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        let value = content(map.get(*name)?)?;
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}
pub fn number(map: &Map<String, Value>, names: &[&str]) -> Option<i64> {
    text(map, names)?.parse().ok()
}
pub fn integer(map: &Map<String, Value>, names: &[&str]) -> Option<i32> {
    number(map, names).and_then(|n| i32::try_from(n).ok())
}
pub fn flag(map: &Map<String, Value>, name: &str) -> Option<bool> {
    let value = content(map.get(name)?)?;
    if value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

pub fn timestamp_ms(value: &str) -> Decoded<i64> {
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(value) {
        return Ok(parsed.timestamp_millis());
    }
    let local = value.trim();
    let shape = local.len() >= 19 && local.as_bytes()[10] == b' ';
    if !shape {
        return Err(MdbListDecodingException);
    }
    chrono::NaiveDateTime::parse_from_str(local, "%Y-%m-%d %H:%M:%S%.f")
        .map(|t| t.and_utc().timestamp_millis())
        .map_err(|_| MdbListDecodingException)
}
/// Kotlin `Instant.toString()` for a millisecond instant.
pub fn instant_string(epoch_ms: i64) -> String {
    let format = if epoch_ms.rem_euclid(1000) == 0 { chrono::SecondsFormat::Secs } else { chrono::SecondsFormat::Millis };
    chrono::DateTime::from_timestamp_millis(epoch_ms)
        .unwrap_or_default()
        .to_rfc3339_opts(format, true)
}
/// Kotlin `JsonObject.timestamp`: the first non-blank text, which must parse.
pub fn timestamp(map: &Map<String, Value>, names: &[&str]) -> Decoded<Option<String>> {
    match text(map, names) {
        None => Ok(None),
        Some(value) => timestamp_ms(&value).map(|_| Some(value)),
    }
}

pub fn is_imdb_id(value: &str) -> bool {
    value.strip_prefix("tt").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

pub fn decode_ids(value: &Map<String, Value>) -> Decoded<MdbListIds> {
    let ids = child(value, "ids")?.unwrap_or(value);
    let positive = |names: &[&str]| number(ids, names).filter(|n| *n > 0);
    let out = MdbListIds {
        imdb: text(ids, &["imdb", "imdbid"]).filter(|v| is_imdb_id(v)),
        tmdb: positive(&["tmdb", "tmdbid"]),
        tvdb: positive(&["tvdb", "tvdbid"]),
        trakt: positive(&["trakt", "traktid"]),
        mdblist: text(ids, &["mdblist"]),
    };
    if !out.has_any() {
        return Err(MdbListDecodingException);
    }
    Ok(out)
}
pub fn decode_media(value: &Map<String, Value>) -> Decoded<MdbListMedia> {
    Ok(MdbListMedia {
        ids: decode_ids(value)?,
        title: text(value, &["title", "name"]),
        year: integer(value, &["year"]),
        poster: image_url(text(value, &["poster"]), "w500"),
        backdrop: image_url(text(value, &["backdrop", "background"]), "w1280"),
        runtime_minutes: number(value, &["runtime"]).filter(|n| (1..=i32::MAX as i64).contains(n)).map(|n| n as i32),
    })
}
pub fn image_url(value: Option<String>, size: &str) -> Option<String> {
    let value = value?;
    if value.starts_with("https://") || value.starts_with("http://") {
        Some(value)
    } else if value.starts_with('/') && !value.starts_with("//") {
        Some(format!("https://image.tmdb.org/t/p/{size}{value}"))
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MdbListPage<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
    pub next_offset: Option<i32>,
    pub server_time: Option<String>,
    pub requires_full_sync: bool,
}
impl<T> MdbListPage<T> {
    pub fn of(items: Vec<T>) -> Self {
        Self { items, next_cursor: None, next_offset: None, server_time: None, requires_full_sync: false }
    }
}

pub fn page<T>(value: &Map<String, Value>, items: Vec<T>) -> Decoded<MdbListPage<T>> {
    let pagination = child(value, "pagination")?.unwrap_or(value);
    let cursor = text(pagination, &["next_cursor"]);
    let offset = number(pagination, &["offset"]);
    let limit = number(pagination, &["limit"]);
    let total = number(pagination, &["total"]);
    let has_more = flag(pagination, "has_more").unwrap_or_else(|| match (offset, limit, total) {
        (Some(o), Some(l), Some(t)) => o.saturating_add(l) < t,
        _ => false,
    });
    let next_offset = if has_more && cursor.is_none() {
        match (offset, limit) {
            (Some(o), Some(l)) if o >= 0 && l >= 1 && o.saturating_add(l) <= i32::MAX as i64 => Some((o + l) as i32),
            _ => return Err(MdbListDecodingException),
        }
    } else {
        None
    };
    Ok(MdbListPage {
        items,
        next_cursor: cursor,
        next_offset,
        server_time: timestamp(value, &["server_time"])?,
        requires_full_sync: false,
    })
}

// ---- MdbListSyncModels.kt ----

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MdbListIds {
    pub imdb: Option<String>,
    pub tmdb: Option<i64>,
    pub tvdb: Option<i64>,
    pub trakt: Option<i64>,
    pub mdblist: Option<String>,
}
impl MdbListIds {
    pub fn has_any(&self) -> bool {
        self.imdb.is_some() || self.tmdb.is_some() || self.tvdb.is_some() || self.trakt.is_some() || self.mdblist.is_some()
    }
    pub fn key(&self) -> String {
        if let Some(v) = &self.mdblist {
            return format!("mdblist:{v}");
        }
        self.imdb.clone()
            .or_else(|| self.tmdb.map(|v| format!("tmdb:{v}")))
            .or_else(|| self.tvdb.map(|v| format!("tvdb:{v}")))
            .or_else(|| self.trakt.map(|v| format!("trakt:{v}")))
            .unwrap_or_default()
    }
    pub fn content_id(&self) -> String {
        self.imdb.clone()
            .or_else(|| self.tmdb.map(|v| format!("tmdb:{v}")))
            .or_else(|| self.tvdb.map(|v| format!("tvdb:{v}")))
            .or_else(|| self.trakt.map(|v| format!("trakt:{v}")))
            .unwrap_or_else(|| self.key())
    }
    pub fn matches(&self, other: &MdbListIds) -> bool {
        (self.mdblist.is_some() && self.mdblist == other.mdblist)
            || (self.imdb.is_some() && self.imdb == other.imdb)
            || (self.tmdb.is_some() && self.tmdb == other.tmdb)
            || (self.tvdb.is_some() && self.tvdb == other.tvdb)
            || (self.trakt.is_some() && self.trakt == other.trakt)
    }
    pub fn merged(&self, other: &MdbListIds) -> MdbListIds {
        MdbListIds {
            imdb: self.imdb.clone().or_else(|| other.imdb.clone()),
            tmdb: self.tmdb.or(other.tmdb),
            tvdb: self.tvdb.or(other.tvdb),
            trakt: self.trakt.or(other.trakt),
            mdblist: self.mdblist.clone().or_else(|| other.mdblist.clone()),
        }
    }
    pub fn aliases(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(v) = &self.imdb {
            out.push(v.clone());
            out.push(format!("imdb:{v}"));
        }
        if let Some(v) = self.tmdb { out.push(format!("tmdb:{v}")); }
        if let Some(v) = self.tvdb { out.push(format!("tvdb:{v}")); }
        if let Some(v) = self.trakt { out.push(format!("trakt:{v}")); }
        if let Some(v) = &self.mdblist { out.push(format!("mdblist:{v}")); }
        out
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListMedia {
    pub ids: MdbListIds,
    #[serde(default)] pub title: Option<String>,
    #[serde(default)] pub year: Option<i32>,
    #[serde(default)] pub poster: Option<String>,
    #[serde(default)] pub backdrop: Option<String>,
    #[serde(default)] pub runtime_minutes: Option<i32>,
}
impl MdbListMedia {
    pub fn of(ids: MdbListIds) -> Self { Self { ids, ..Self::default() } }
    pub fn merged(&self, other: &MdbListMedia) -> MdbListMedia {
        MdbListMedia {
            ids: self.ids.merged(&other.ids),
            title: self.title.clone().or_else(|| other.title.clone()),
            year: self.year.or(other.year),
            poster: self.poster.clone().or_else(|| other.poster.clone()),
            backdrop: self.backdrop.clone().or_else(|| other.backdrop.clone()),
            runtime_minutes: self.runtime_minutes.or(other.runtime_minutes),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MdbListItemType { Movie, Show, Season, Episode }
impl MdbListItemType {
    pub const ENTRIES: [MdbListItemType; 4] = [Self::Movie, Self::Show, Self::Season, Self::Episode];
    pub fn name(self) -> &'static str {
        match self { Self::Movie => "MOVIE", Self::Show => "SHOW", Self::Season => "SEASON", Self::Episode => "EPISODE" }
    }
    pub fn lower(self) -> &'static str {
        match self { Self::Movie => "movie", Self::Show => "show", Self::Season => "season", Self::Episode => "episode" }
    }
    pub fn content_type(self) -> &'static str {
        if self == Self::Movie { "movie" } else { "series" }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListWatchedRecord {
    #[serde(rename = "type")] pub r#type: MdbListItemType,
    pub media: MdbListMedia,
    pub watched_at: String,
    #[serde(default)] pub season: Option<i32>,
    #[serde(default)] pub episode: Option<i32>,
    #[serde(default)] pub episode_title: Option<String>,
    #[serde(default)] pub episode_tmdb_id: Option<i64>,
    #[serde(default)] pub episode_tvdb_id: Option<i64>,
}
impl MdbListWatchedRecord {
    pub fn key(&self) -> String {
        format!("{}:{}:{}:{}", self.r#type.name(), self.media.ids.key(), self.season.unwrap_or(-1), self.episode.unwrap_or(-1))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListPlayback {
    pub id: Option<i64>,
    #[serde(rename = "type")] pub r#type: MdbListItemType,
    pub media: MdbListMedia,
    pub progress: f32,
    pub updated_at: String,
    #[serde(default)] pub season: Option<i32>,
    #[serde(default)] pub episode: Option<i32>,
    #[serde(default)] pub episode_title: Option<String>,
    #[serde(default)] pub episode_tmdb_id: Option<i64>,
    #[serde(default)] pub episode_tvdb_id: Option<i64>,
    #[serde(default)] pub runtime_minutes: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListRatingRecord {
    #[serde(rename = "type")] pub r#type: MdbListItemType,
    pub media: MdbListMedia,
    pub rating: f64,
    pub rated_at: String,
    #[serde(default)] pub season: Option<i32>,
    #[serde(default)] pub episode: Option<i32>,
    #[serde(default)] pub episode_tmdb_id: Option<i64>,
    #[serde(default)] pub episode_tvdb_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MdbListDroppedRecord {
    pub ids: MdbListIds,
    #[serde(default)] pub season: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListActivities {
    pub values: BTreeMap<String, Option<String>>,
    pub server_time: String,
}
impl MdbListActivities {
    fn changed(&self, previous: &Self, includes: impl Fn(&str) -> bool) -> bool {
        let keys: BTreeSet<&String> = self.values.keys().chain(previous.values.keys()).collect();
        keys.into_iter()
            .filter(|k| includes(k))
            .any(|k| self.values.get(k).and_then(|v| v.as_ref()) != previous.values.get(k).and_then(|v| v.as_ref()))
    }
    pub fn watched_changed(&self, previous: &Self) -> bool { self.changed(previous, |k| k.contains("watched") || k == "journal_at") }
    pub fn playback_changed(&self, previous: &Self) -> bool { self.changed(previous, |k| k.contains("paused")) }
    pub fn dropped_changed(&self, previous: &Self) -> bool { self.changed(previous, |k| k.contains("dropped")) }
    pub fn ratings_changed(&self, previous: &Self) -> bool { self.changed(previous, |k| k == "rated_at" || k == "journal_at") }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MdbListJournalRecord {
    pub r#type: MdbListItemType,
    pub ids: MdbListIds,
    pub removed: bool,
    pub action_at: String,
    pub watched_at: Option<String>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_tmdb_id: Option<i64>,
    pub episode_tvdb_id: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MdbListSyncBucket { Watched, Playback, Dropped, Ratings }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListSyncSnapshot {
    pub account_id: i64,
    #[serde(default)] pub watched: Vec<MdbListWatchedRecord>,
    #[serde(default)] pub playback: Vec<MdbListPlayback>,
    #[serde(default)] pub dropped: Vec<MdbListDroppedRecord>,
    #[serde(default)] pub activities: Option<MdbListActivities>,
    #[serde(default)] pub watermark: Option<String>,
    #[serde(default)] pub checked_at_epoch_ms: Option<i64>,
    #[serde(default)] pub is_initialized: bool,
    #[serde(default)] pub invalidated_buckets: BTreeSet<MdbListSyncBucket>,
    #[serde(default)] pub library: Option<MdbListLibrarySnapshot>,
    #[serde(default)] pub ratings: Option<Vec<MdbListRatingRecord>>,
}
impl MdbListSyncSnapshot {
    pub fn new(account_id: i64) -> Self { Self { account_id, ..Self::default() } }
    /// False where Kotlin's `MdbListProgressProjection(snapshot)` would throw.
    pub fn is_projectable(&self) -> bool {
        self.watched.iter().all(|r| r.media.ids.has_any() && timestamp_ms(&r.watched_at).is_ok())
            && self.playback.iter().all(|r| r.media.ids.has_any() && timestamp_ms(&r.updated_at).is_ok())
            && self.dropped.iter().all(|r| r.ids.has_any())
    }
    pub fn normalize_media(mut self) -> Self {
        let index = MdbListMediaIndex::new(&self);
        let mut watched: Vec<(String, MdbListWatchedRecord)> = Vec::new();
        let mut positions: HashMap<String, usize> = HashMap::new();
        for mut record in std::mem::take(&mut self.watched) {
            record.media = index.resolve(record.r#type, &record.media.ids);
            let key = record.key();
            match positions.get(&key) {
                Some(&at) => {
                    if timestamp_ms(&record.watched_at).unwrap_or(0) > timestamp_ms(&watched[at].1.watched_at).unwrap_or(0) {
                        watched[at].1 = record;
                    }
                }
                None => {
                    positions.insert(key.clone(), watched.len());
                    watched.push((key, record));
                }
            }
        }
        self.watched = watched.into_iter().map(|(_, r)| r).collect();
        let mut playback: Vec<MdbListPlayback> = Vec::new();
        let mut positions: HashMap<String, usize> = HashMap::new();
        for mut record in std::mem::take(&mut self.playback) {
            record.media = index.resolve(record.r#type, &record.media.ids);
            let key = match record.id {
                Some(id) => format!("id:{id}"),
                None => format!("{}:{}:{:?}:{:?}", record.r#type.name(), record.media.ids.key(), record.season, record.episode),
            };
            match positions.get(&key) {
                Some(&at) => {
                    if timestamp_ms(&record.updated_at).unwrap_or(0) > timestamp_ms(&playback[at].updated_at).unwrap_or(0) {
                        playback[at] = record;
                    }
                }
                None => {
                    positions.insert(key, playback.len());
                    playback.push(record);
                }
            }
        }
        self.playback = playback;
        self
    }
}

// ---- MdbListMediaIndex.kt ----

#[derive(Default)]
pub struct MdbListMediaIndex {
    by_alias: HashMap<(bool, String), MdbListMedia>,
}
impl MdbListMediaIndex {
    pub fn new(snapshot: &MdbListSyncSnapshot) -> Self {
        let mut index = Self::default();
        snapshot.watched.iter().for_each(|r| { index.add(r.r#type, r.media.clone()); });
        snapshot.playback.iter().for_each(|r| { index.add(r.r#type, r.media.clone()); });
        index
    }
    pub fn add(&mut self, r#type: MdbListItemType, media: MdbListMedia) -> MdbListMedia {
        let movie = r#type == MdbListItemType::Movie;
        let merged = media.ids.aliases().into_iter()
            .filter_map(|alias| self.by_alias.get(&(movie, alias)).cloned())
            .fold(media, |acc, next| acc.merged(&next));
        for alias in merged.ids.aliases() {
            self.by_alias.insert((movie, alias), merged.clone());
        }
        merged
    }
    pub fn resolve(&self, r#type: MdbListItemType, ids: &MdbListIds) -> MdbListMedia {
        let movie = r#type == MdbListItemType::Movie;
        match ids.aliases().into_iter().find_map(|alias| self.by_alias.get(&(movie, alias))) {
            Some(found) => MdbListMedia { ids: found.ids.merged(ids), ..found.clone() },
            None => MdbListMedia::of(ids.clone()),
        }
    }
}

// ---- MdbListSyncDecoders.kt ----

pub fn decode_activities(body: &str) -> Decoded<MdbListActivities> {
    let root = response_element(body)?;
    let payload = object(&root)?;
    let server_time = timestamp(payload, &["server_time"])?.ok_or(MdbListDecodingException)?;
    if !["watched_at", "episode_watched_at", "journal_at"].iter().any(|k| payload.contains_key(*k)) {
        return Err(MdbListDecodingException);
    }
    let mut values = BTreeMap::new();
    for key in payload.keys().filter(|k| k.ends_with("_at")) {
        values.insert(key.clone(), timestamp(payload, &[key.as_str()])?);
    }
    Ok(MdbListActivities { values, server_time })
}

fn episode_ids(row: Option<&Map<String, Value>>, names: &[&str]) -> Decoded<Option<i64>> {
    Ok(match row {
        Some(row) => child(row, "ids")?.and_then(|ids| number(ids, names)),
        None => None,
    })
}

pub fn decode_playback(body: &str) -> Decoded<Vec<MdbListPlayback>> {
    let root = response_element(body)?;
    let rows = root.as_array().ok_or(MdbListDecodingException)?;
    rows.iter().map(|item| {
        let row = object(item)?;
        let r#type = match text(row, &["type"]).as_deref() {
            Some("movie") => MdbListItemType::Movie,
            Some("episode") => MdbListItemType::Episode,
            _ => return Err(MdbListDecodingException),
        };
        let episode = child(row, "episode")?;
        let parent = match child(row, if r#type == MdbListItemType::Movie { "movie" } else { "show" })? {
            Some(parent) => parent,
            None => match episode { Some(e) => child(e, "show")?, None => None }.ok_or(MdbListDecodingException)?,
        };
        let media = decode_media(parent)?;
        let progress = text(row, &["progress"]).and_then(|p| p.parse::<f32>().ok())
            .filter(|p| p.is_finite() && (0.0..=100.0).contains(p))
            .ok_or(MdbListDecodingException)?;
        let updated_at = timestamp(row, &["paused_at", "updated_at"])?.ok_or(MdbListDecodingException)?;
        let season = episode.and_then(|e| integer(e, &["season"]));
        let number_ = episode.and_then(|e| integer(e, &["number", "episode"]));
        if r#type == MdbListItemType::Episode && !(season.is_some_and(|s| s >= 0) && number_.is_some_and(|n| n >= 1)) {
            return Err(MdbListDecodingException);
        }
        Ok(MdbListPlayback {
            id: Some(number(row, &["id"]).filter(|id| *id > 0).ok_or(MdbListDecodingException)?),
            r#type,
            media,
            progress,
            updated_at,
            season,
            episode: number_,
            episode_title: episode.and_then(|e| text(e, &["title", "name"])),
            episode_tmdb_id: episode_ids(episode, &["tmdb", "tmdbid"])?,
            episode_tvdb_id: episode_ids(episode, &["tvdb", "tvdbid"])?,
            runtime_minutes: integer(row, &["runtime"]).filter(|r| *r > 0),
        })
    }).collect()
}

pub fn decode_dropped(body: &str, seasons: bool) -> Decoded<MdbListPage<MdbListDroppedRecord>> {
    let root = response_element(body)?;
    let payload = object(&root)?;
    let name = if seasons { "season" } else { "show" };
    let plural = format!("{name}s");
    if !payload.contains_key(&plural) {
        return Err(MdbListDecodingException);
    }
    let items = array(payload, &plural)?.iter().map(|element| {
        let row = object(element)?;
        let target = child(row, name)?.ok_or(MdbListDecodingException)?;
        let parent = if seasons {
            match child(row, "show")? { Some(show) => Some(show), None => child(target, "show")? }
        } else {
            Some(target)
        };
        let season = if seasons {
            Some(integer(target, &["number", "season"]).filter(|n| *n >= 0).ok_or(MdbListDecodingException)?)
        } else {
            None
        };
        Ok(MdbListDroppedRecord { ids: decode_ids(parent.ok_or(MdbListDecodingException)?)?, season })
    }).collect::<Decoded<Vec<_>>>()?;
    page(payload, items)
}

pub fn decode_journal(body: &str) -> Decoded<MdbListPage<MdbListJournalRecord>> {
    let root = response_element(body)?;
    let payload = object(&root)?;
    if flag(payload, "requires_full_sync") == Some(true) {
        let mut out = MdbListPage::of(Vec::new());
        out.server_time = timestamp(payload, &["server_time"])?;
        out.requires_full_sync = true;
        return Ok(out);
    }
    if matches!(payload.get("journal"), None | Some(Value::Null)) {
        return Err(MdbListDecodingException);
    }
    let mut records = Vec::new();
    for element in array(payload, "journal")? {
        let row = object(element)?;
        match text(row, &["category"]).as_deref() {
            Some("rated") => continue,
            Some("watched") => {}
            _ => return Err(MdbListDecodingException),
        }
        let item_type = text(row, &["item_type"]).unwrap_or_default();
        let r#type = MdbListItemType::ENTRIES.into_iter()
            .find(|t| t.name().eq_ignore_ascii_case(&item_type))
            .ok_or(MdbListDecodingException)?;
        let season = integer(row, &["season"]);
        let episode = integer(row, &["episode"]);
        if matches!(r#type, MdbListItemType::Season | MdbListItemType::Episode) && !season.is_some_and(|s| s >= 0) {
            return Err(MdbListDecodingException);
        }
        if r#type == MdbListItemType::Episode && !episode.is_some_and(|e| e >= 1) {
            return Err(MdbListDecodingException);
        }
        let removed = match text(row, &["status"]).as_deref() {
            Some("added") => false,
            Some("removed") => true,
            _ => return Err(MdbListDecodingException),
        };
        let watched_at = timestamp(row, &["value_at"])?;
        if !removed && watched_at.is_none() {
            return Err(MdbListDecodingException);
        }
        records.push(MdbListJournalRecord {
            r#type,
            ids: decode_ids(child(row, "ids")?.ok_or(MdbListDecodingException)?)?,
            removed,
            action_at: timestamp(row, &["action_at"])?.ok_or(MdbListDecodingException)?,
            watched_at,
            season,
            episode,
            episode_tmdb_id: number(row, &["episode_tmdb_id"]),
            episode_tvdb_id: number(row, &["episode_tvdb_id"]),
        });
    }
    page(payload, records)
}

const BUCKETS: [&str; 4] = ["movies", "shows", "seasons", "episodes"];

// ---- MdbListWatchedDecoder.kt ----

pub fn decode_watched(body: &str) -> Decoded<MdbListPage<MdbListWatchedRecord>> {
    let root = response_element(body)?;
    let payload = object(&root)?;
    if !BUCKETS.iter().any(|k| payload.contains_key(*k)) {
        return Err(MdbListDecodingException);
    }
    let mut records = Vec::new();
    for r#type in MdbListItemType::ENTRIES {
        let name = r#type.lower();
        for item in array(payload, &format!("{name}s"))? {
            let row = object(item)?;
            let target = child(row, name)?.ok_or(MdbListDecodingException)?;
            let parent = if matches!(r#type, MdbListItemType::Season | MdbListItemType::Episode) {
                match child(row, "show")? {
                    Some(show) => show,
                    None => child(target, "show")?.ok_or(MdbListDecodingException)?,
                }
            } else {
                target
            };
            let media = decode_media(parent)?;
            records.extend(watched_record(r#type, row, target, &media, None)?);
            if r#type == MdbListItemType::Show {
                for element in array(row, "seasons")? {
                    let season = object(element)?;
                    let number_ = integer(season, &["number", "season"]).ok_or(MdbListDecodingException)?;
                    for episode in array(season, "episodes")? {
                        let target = object(episode)?;
                        records.extend(watched_record(MdbListItemType::Episode, target, target, &media, Some(number_))?);
                    }
                }
            }
        }
    }
    let mut seen = HashSet::new();
    records.retain(|r| seen.insert(r.key()));
    page(payload, records)
}

fn watched_record(
    r#type: MdbListItemType,
    row: &Map<String, Value>,
    target: &Map<String, Value>,
    media: &MdbListMedia,
    season_override: Option<i32>,
) -> Decoded<Option<MdbListWatchedRecord>> {
    let Some(watched_at) = timestamp(row, &["last_watched_at", "watched_at"])? else { return Ok(None) };
    let season = match r#type {
        MdbListItemType::Season => integer(target, &["number", "season"]),
        MdbListItemType::Episode => season_override.or_else(|| integer(target, &["season"])),
        _ => None,
    };
    let is_episode = r#type == MdbListItemType::Episode;
    let episode = if is_episode { integer(target, &["number", "episode"]) } else { None };
    if matches!(r#type, MdbListItemType::Season | MdbListItemType::Episode) && !season.is_some_and(|s| s >= 0) {
        return Err(MdbListDecodingException);
    }
    if is_episode && !episode.is_some_and(|e| e >= 1) {
        return Err(MdbListDecodingException);
    }
    let ids = child(target, "ids")?;
    Ok(Some(MdbListWatchedRecord {
        r#type,
        media: media.clone(),
        watched_at,
        season,
        episode,
        episode_title: if is_episode { text(target, &["title", "name"]) } else { None },
        episode_tmdb_id: if is_episode { ids.and_then(|i| number(i, &["tmdb", "tmdbid"])) } else { None },
        episode_tvdb_id: if is_episode { ids.and_then(|i| number(i, &["tvdb", "tvdbid"])) } else { None },
    }))
}

// ---- MdbListUserRatingDecoder.kt ----

pub fn decode_user_ratings(body: &str) -> Decoded<MdbListPage<MdbListRatingRecord>> {
    let root = response_element(body)?;
    let payload = object(&root)?;
    if !BUCKETS.iter().any(|k| payload.contains_key(*k)) {
        return Err(MdbListDecodingException);
    }
    let mut records = Vec::new();
    for r#type in MdbListItemType::ENTRIES {
        for element in array(payload, &format!("{}s", r#type.lower()))? {
            if let Ok(record) = object(element).and_then(|row| rating_record(r#type, row)) {
                records.push(record);
            }
        }
    }
    page(payload, records)
}

pub fn rating_failures(body: &str) -> Decoded<i64> {
    let root = response_element(body)?;
    let payload = object(&root)?;
    let not_found: i64 = payload.get("not_found").and_then(Value::as_object).map_or(0, |m| {
        m.values().map(|v| match v {
            Value::Array(a) => a.len() as i64,
            other => content(other).and_then(|c| c.parse::<i32>().ok()).map_or(0, i64::from),
        }).sum()
    });
    Ok(not_found + payload.get("errors").and_then(Value::as_array).map_or(0, |a| a.len() as i64))
}

fn rating_record(r#type: MdbListItemType, row: &Map<String, Value>) -> Decoded<MdbListRatingRecord> {
    let target = child(row, r#type.lower())?.unwrap_or(row);
    let parent = match r#type {
        MdbListItemType::Movie | MdbListItemType::Show => target,
        _ => match child(row, "show")? {
            Some(show) => show,
            None => child(target, "show")?.ok_or(MdbListDecodingException)?,
        },
    };
    let rating = text(row, &["rating_precise", "rating"]).and_then(|r| r.parse::<f64>().ok())
        .filter(|r| *r > 0.0 && *r <= 10.0)
        .ok_or(MdbListDecodingException)?;
    let season = match r#type {
        MdbListItemType::Season => integer(target, &["number", "season"]),
        MdbListItemType::Episode => integer(target, &["season"]),
        _ => None,
    };
    let is_episode = r#type == MdbListItemType::Episode;
    let episode = if is_episode { integer(target, &["number", "episode"]) } else { None };
    if matches!(r#type, MdbListItemType::Season | MdbListItemType::Episode) && !season.is_some_and(|s| s >= 0) {
        return Err(MdbListDecodingException);
    }
    if is_episode && !episode.is_some_and(|e| e >= 1) {
        return Err(MdbListDecodingException);
    }
    let ids = if is_episode { child(target, "ids")? } else { None };
    Ok(MdbListRatingRecord {
        r#type,
        media: decode_media(parent)?,
        rating,
        rated_at: timestamp(row, &["rated_at"])?.ok_or(MdbListDecodingException)?,
        season,
        episode,
        episode_tmdb_id: ids.and_then(|i| number(i, &["tmdb", "tmdbid"])),
        episode_tvdb_id: ids.and_then(|i| number(i, &["tvdb", "tvdbid"])),
    })
}

/// Kotlin `MdbListSyncDecoderTest`.
#[cfg(test)]
mod decoder_tests {
    use super::*;

    const AT: &str = "2026-09-01T12:00:00Z";

    #[test]
    fn watched_episodes_keep_show_identity_and_separate_episode_ids() {
        let result = decode_watched(r#"{"episodes":[{"last_watched_at":"2026-09-01T12:00:00Z","episode":{
            "season":2,"number":3,"name":"Third","ids":{"tmdb":500,"tvdb":600},
            "show":{"title":"Series","ids":{"imdb":"tt1234","tmdb":50,"mdblist":"abc"}}}}],
            "pagination":{"next_cursor":"opaque+/="}}"#)
        .expect("watched");
        assert_eq!(result.items.len(), 1);
        let episode = &result.items[0];
        assert_eq!(episode.media.ids.tmdb, Some(50));
        assert_eq!(episode.media.ids.content_id(), "tt1234");
        assert_eq!((episode.episode_tmdb_id, episode.episode_tvdb_id), (Some(500), Some(600)));
        assert_eq!((episode.season, episode.episode), (Some(2), Some(3)));
        assert_eq!(result.next_cursor.as_deref(), Some("opaque+/="));
    }

    #[test]
    fn all_watched_types_decode_without_inventing_history() {
        let result = decode_watched(r#"{
            "movies":[{"watched_at":"2026-09-01T12:00:00+00:00","movie":{"ids":{"tmdb":1}}}],
            "shows":[{"watched_at":"2026-09-01T12:00:00Z","show":{"ids":{"tmdb":2},"total_aired_episodes":100},
              "seasons":[{"number":1,"episodes":[{"number":4,"watched_at":"2026-09-01T12:00:00Z"},{"number":5}]}]}],
            "seasons":[{"watched_at":"2026-09-01T12:00:00Z","season":{"number":2,"ids":{"tmdb":200},"show":{"ids":{"tmdb":2}}}}]}"#)
        .expect("watched");
        assert_eq!(result.items.len(), 4);
        let episodes: Vec<_> = result.items.iter().filter(|i| i.r#type == MdbListItemType::Episode).map(|i| i.episode).collect();
        assert_eq!(episodes, [Some(4)]);
        let season = result.items.iter().find(|i| i.r#type == MdbListItemType::Season).expect("season");
        assert_eq!(season.media.ids.tmdb, Some(2));
    }

    #[test]
    fn incomplete_identity_coordinates_or_dates_fail() {
        for body in [
            "{}", "[]", "{broken}",
            r#"{"movies":[{"watched_at":"today","movie":{"ids":{"tmdb":1}}}]}"#,
            r#"{"movies":[{"watched_at":"2026-09-01T12:00:00Z","movie":{"ids":{"tmdb":0}}}]}"#,
            r#"{"episodes":[{"watched_at":"2026-09-01T12:00:00Z","episode":{"number":1,"ids":{"tmdb":500},"show":{"ids":{"tmdb":5}}}}]}"#,
        ] {
            assert!(decode_watched(body).is_err(), "{body}");
        }
    }

    #[test]
    fn playback_accepts_legacy_id_names_and_rejects_bad_values() {
        let result = decode_playback(r#"[{"id":7,"type":"episode","progress":42.25,"runtime":0,"updated_at":"2026-09-01T12:00:00Z",
            "show":{"title":"Series","ids":{"imdbid":"tt1234","tmdbid":50}},
            "episode":{"season":0,"number":1,"title":"Special","ids":{"tmdbid":500}}}]"#)
        .expect("playback");
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].progress, 42.25);
        assert_eq!(result[0].media.ids.tmdb, Some(50));
        assert_eq!(result[0].episode_tmdb_id, Some(500));
        assert_eq!(result[0].season, Some(0));
        assert_eq!(result[0].runtime_minutes, None);

        for progress in ["NaN", "Infinity", "-1", "101"] {
            let body = format!(r#"[{{"id":1,"type":"movie","progress":"{progress}","paused_at":"{AT}","movie":{{"ids":{{"tmdb":1}}}}}}]"#);
            assert!(decode_playback(&body).is_err(), "{progress}");
        }
        assert!(decode_playback(r#"[{"id":1,"type":"episode","progress":10,"paused_at":"2026-09-01T12:00:00Z","show":{"ids":{"tmdb":1}},"episode":{"number":1}}]"#).is_err());
    }

    #[test]
    fn dropped_seasons_use_parent_ids_and_keep_season_zero() {
        let show = decode_dropped(r#"{"shows":[{"show":{"ids":{"tmdb":5}}}]}"#, false).expect("shows");
        let season = decode_dropped(r#"{"seasons":[{"season":{"number":0,"ids":{"tmdb":500},"show":{"ids":{"tmdb":5}}}}]}"#, true).expect("seasons");
        assert_eq!((show.items[0].ids.tmdb, show.items[0].season), (Some(5), None));
        assert_eq!((season.items[0].ids.tmdb, season.items[0].season), (Some(5), Some(0)));
    }

    #[test]
    fn the_journal_separates_action_from_watch_time_and_ignores_ratings() {
        let result = decode_journal(r#"{"journal":[
            {"category":"rated"},
            {"category":"watched","item_type":"episode","ids":{"mdblist":"abc","tmdb":5},"status":"added","action_at":"2026-09-01T12:00:00Z","value_at":"2020-01-01T00:00:00Z","season":1,"episode":3,"episode_tmdb_id":500},
            {"category":"watched","item_type":"movie","ids":{"tmdb":6},"status":"removed","action_at":"2026-09-01T12:00:01Z","value_at":null}
            ],"server_time":"2026-09-01T12:00:02Z","pagination":{"has_more":false}}"#)
        .expect("journal");
        assert_eq!(result.items.len(), 2);
        assert_eq!(result.items[0].watched_at.as_deref(), Some("2020-01-01T00:00:00Z"));
        assert_eq!(result.items[0].ids.tmdb, Some(5));
        assert_eq!(result.items[0].episode_tmdb_id, Some(500));
        assert!(result.items[1].removed);

        let page = decode_journal(r#"{"journal":[{"category":"rated"}],"pagination":{"has_more":true,"next_cursor":"next"}}"#).expect("page");
        assert!(page.items.is_empty());
        assert_eq!(page.next_cursor.as_deref(), Some("next"));
        assert!(decode_journal(r#"{"requires_full_sync":true,"reason":"sync_window_expired"}"#).expect("expired").requires_full_sync);
        for body in ["{}", r#"{"journal":null}"#, r#"{"journal":[],"pagination":{"has_more":true}}"#] {
            assert!(decode_journal(body).is_err(), "{body}");
        }
    }

    #[test]
    fn activity_comparison_includes_removals_and_ignores_other_fields() {
        let previous = decode_activities(r#"{"server_time":"2026-09-01T12:00:00Z","watched_at":null,"journal_at":null,"paused_at":null,"dropped_at":null,"version":2}"#).expect("previous");
        let next = decode_activities(r#"{"server_time":"2026-09-01T12:00:10Z","watched_at":null,"journal_at":"2026-09-01T12:00:05Z","paused_at":null,"dropped_at":null,"version":3}"#).expect("next");
        assert!(next.watched_changed(&previous));
        assert!(!next.playback_changed(&previous));
        assert!(!next.dropped_changed(&previous));
        assert!(!next.values.contains_key("version"));
    }

    #[test]
    fn offset_pagination_continues_by_total_and_a_cursor_takes_priority() {
        let offset = decode_watched(r#"{"movies":[],"pagination":{"total":3000,"offset":0,"limit":1000}}"#).expect("offset");
        let cursor = decode_watched(r#"{"movies":[],"pagination":{"total":3000,"offset":0,"limit":1000,"next_cursor":"next"}}"#).expect("cursor");
        assert_eq!(offset.next_offset, Some(1000));
        assert_eq!(cursor.next_offset, None);
        assert_eq!(cursor.next_cursor.as_deref(), Some("next"));
    }
}
