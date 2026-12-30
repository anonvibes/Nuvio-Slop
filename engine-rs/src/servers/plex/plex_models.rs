//! Port of PlexModels.kt: the public sign-in models and the server wire types.

use std::str::FromStr;

use serde::{Deserialize, Deserializer};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct PlexPin {
    pub id: i64,
    pub code: String,
    pub expires_at_ms: i64,
    pub strong: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlexPinStatus {
    Waiting,
    Expired,
    Linked { account_token: String },
}

#[derive(Clone, PartialEq)]
pub struct PlexAccount {
    pub token: String,
    pub id: String,
    pub uuid: String,
    pub name: String,
}

impl std::fmt::Debug for PlexAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PlexAccount(id={})", self.id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlexReach {
    Local,
    Remote,
    Relay,
    Offline,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlexAddress {
    pub uri: String,
    pub local: bool,
    pub relay: bool,
}

#[derive(Clone, PartialEq)]
pub struct PlexServer {
    pub machine_id: String,
    pub name: String,
    pub owned: bool,
    pub access_token: String,
    pub addresses: Vec<PlexAddress>,
    pub reach: PlexReach,
    pub address: Option<String>,
}

impl PlexServer {
    pub fn reached(&self, reach: PlexReach, address: Option<String>) -> PlexServer {
        PlexServer { reach, address, ..self.clone() }
    }
}

impl std::fmt::Debug for PlexServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PlexServer(machineId={}, reach={:?})", self.machine_id, self.reach)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlexHomeUser {
    pub id: String,
    pub uuid: String,
    pub name: String,
    pub has_pin: bool,
    pub admin: bool,
    pub restricted: bool,
}

pub(crate) const STREAM_VIDEO: i32 = 1;
pub(crate) const STREAM_AUDIO: i32 = 2;
pub(crate) const STREAM_SUBTITLE: i32 = 3;

// Plex replies differ between versions (a number in some, a string in others, sometimes null): read them leniently.

fn text(value: Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn os<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(text(Value::deserialize(d)?))
}

fn s<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(os(d)?.unwrap_or_default())
}

fn on<'de, D: Deserializer<'de>, T: FromStr>(d: D) -> Result<Option<T>, D::Error> {
    Ok(os(d)?.and_then(|v| v.parse().ok()))
}

fn n<'de, D: Deserializer<'de>, T: FromStr + Default>(d: D) -> Result<T, D::Error> {
    Ok(on(d)?.unwrap_or_default())
}

fn b<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(os(d)?.is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1"))
}

fn v<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct PinWire {
    #[serde(deserialize_with = "n")]
    pub id: i64,
    #[serde(deserialize_with = "s")]
    pub code: String,
    #[serde(deserialize_with = "n")]
    pub expires_in: i64,
    #[serde(deserialize_with = "os")]
    pub auth_token: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct AccountWire {
    #[serde(deserialize_with = "n")]
    pub id: i64,
    #[serde(deserialize_with = "s")]
    pub uuid: String,
    #[serde(deserialize_with = "s")]
    pub username: String,
    #[serde(deserialize_with = "s")]
    pub title: String,
    #[serde(deserialize_with = "os")]
    pub auth_token: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ResourceWire {
    #[serde(deserialize_with = "s")]
    pub name: String,
    #[serde(deserialize_with = "s")]
    pub provides: String,
    #[serde(deserialize_with = "s")]
    pub client_identifier: String,
    #[serde(deserialize_with = "b")]
    pub owned: bool,
    #[serde(deserialize_with = "os")]
    pub access_token: Option<String>,
    #[serde(deserialize_with = "v")]
    pub connections: Vec<ConnectionWire>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct ConnectionWire {
    #[serde(deserialize_with = "s")]
    pub address: String,
    #[serde(deserialize_with = "n")]
    pub port: i32,
    #[serde(deserialize_with = "s")]
    pub uri: String,
    #[serde(deserialize_with = "b")]
    pub local: bool,
    #[serde(deserialize_with = "b")]
    pub relay: bool,
    #[serde(rename = "IPv6", deserialize_with = "b")]
    pub ipv6: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct HomeUsersWire {
    #[serde(deserialize_with = "v")]
    pub users: Vec<HomeUserWire>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct HomeUserWire {
    #[serde(deserialize_with = "n")]
    pub id: i64,
    #[serde(deserialize_with = "s")]
    pub uuid: String,
    #[serde(deserialize_with = "s")]
    pub title: String,
    #[serde(deserialize_with = "os")]
    pub username: Option<String>,
    #[serde(deserialize_with = "b")]
    pub admin: bool,
    #[serde(deserialize_with = "b")]
    pub restricted: bool,
    #[serde(deserialize_with = "b")]
    pub protected: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct ContainerReply {
    #[serde(rename = "MediaContainer")]
    pub container: Option<MediaContainerWire>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct MediaContainerWire {
    #[serde(deserialize_with = "on")]
    pub total_size: Option<i32>,
    #[serde(deserialize_with = "os")]
    pub machine_identifier: Option<String>,
    #[serde(deserialize_with = "on")]
    pub general_decision_code: Option<i32>,
    #[serde(deserialize_with = "os")]
    pub general_decision_text: Option<String>,
    #[serde(deserialize_with = "os")]
    pub transcode_decision_text: Option<String>,
    #[serde(rename = "Directory", deserialize_with = "v")]
    pub directories: Vec<DirectoryWire>,
    #[serde(rename = "Metadata", deserialize_with = "v")]
    pub metadata: Vec<MetadataWire>,
    #[serde(rename = "Hub", deserialize_with = "v")]
    pub hubs: Vec<HubWire>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct DirectoryWire {
    #[serde(deserialize_with = "s")]
    pub key: String,
    #[serde(deserialize_with = "s")]
    pub title: String,
    #[serde(rename = "type", deserialize_with = "s")]
    pub kind: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct HubWire {
    #[serde(rename = "Metadata", deserialize_with = "v")]
    pub metadata: Vec<MetadataWire>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct MetadataWire {
    #[serde(deserialize_with = "s")]
    pub rating_key: String,
    #[serde(deserialize_with = "s")]
    pub key: String,
    #[serde(rename = "type", deserialize_with = "s")]
    pub kind: String,
    #[serde(deserialize_with = "s")]
    pub title: String,
    #[serde(deserialize_with = "on")]
    pub year: Option<i32>,
    #[serde(deserialize_with = "os")]
    pub edition_title: Option<String>,
    #[serde(deserialize_with = "os")]
    pub summary: Option<String>,
    #[serde(deserialize_with = "os")]
    pub thumb: Option<String>,
    #[serde(deserialize_with = "os")]
    pub art: Option<String>,
    #[serde(deserialize_with = "os")]
    pub grandparent_thumb: Option<String>,
    #[serde(deserialize_with = "os")]
    pub grandparent_art: Option<String>,
    #[serde(deserialize_with = "os")]
    pub grandparent_title: Option<String>,
    #[serde(deserialize_with = "os")]
    pub grandparent_rating_key: Option<String>,
    #[serde(deserialize_with = "on")]
    pub parent_index: Option<i32>,
    #[serde(deserialize_with = "on")]
    pub index: Option<i32>,
    #[serde(deserialize_with = "on")]
    pub duration: Option<i64>,
    #[serde(deserialize_with = "on")]
    pub view_offset: Option<i64>,
    #[serde(deserialize_with = "on")]
    pub view_count: Option<i32>,
    #[serde(deserialize_with = "on")]
    pub last_viewed_at: Option<i64>,
    #[serde(deserialize_with = "os")]
    pub originally_available_at: Option<String>,
    #[serde(deserialize_with = "os")]
    pub content_rating: Option<String>,
    #[serde(deserialize_with = "on")]
    pub audience_rating: Option<f64>,
    #[serde(deserialize_with = "on")]
    pub rating: Option<f64>,
    #[serde(rename = "librarySectionID", deserialize_with = "on")]
    pub library_section_id: Option<i64>,
    #[serde(deserialize_with = "os")]
    pub guid: Option<String>,
    #[serde(rename = "Guid", deserialize_with = "v")]
    pub guids: Vec<TagWire>,
    #[serde(rename = "Genre", deserialize_with = "v")]
    pub genres: Vec<TagWire>,
    #[serde(rename = "Country", deserialize_with = "v")]
    pub countries: Vec<TagWire>,
    #[serde(rename = "Director", deserialize_with = "v")]
    pub directors: Vec<TagWire>,
    #[serde(rename = "Writer", deserialize_with = "v")]
    pub writers: Vec<TagWire>,
    #[serde(rename = "Role", deserialize_with = "v")]
    pub roles: Vec<RoleWire>,
    #[serde(rename = "Image", deserialize_with = "v")]
    pub images: Vec<ImageWire>,
    #[serde(rename = "Media", deserialize_with = "v")]
    pub media: Vec<MediaWire>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct TagWire {
    #[serde(deserialize_with = "os")]
    pub id: Option<String>,
    #[serde(deserialize_with = "os")]
    pub tag: Option<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RoleWire {
    #[serde(deserialize_with = "s")]
    pub tag: String,
    #[serde(deserialize_with = "os")]
    pub role: Option<String>,
    #[serde(deserialize_with = "os")]
    pub thumb: Option<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ImageWire {
    #[serde(rename = "type", deserialize_with = "s")]
    pub kind: String,
    #[serde(deserialize_with = "s")]
    pub url: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct MediaWire {
    #[serde(deserialize_with = "on")]
    pub duration: Option<i64>,
    #[serde(deserialize_with = "os")]
    pub video_resolution: Option<String>,
    #[serde(deserialize_with = "os")]
    pub video_codec: Option<String>,
    #[serde(deserialize_with = "os")]
    pub audio_codec: Option<String>,
    #[serde(deserialize_with = "on")]
    pub audio_channels: Option<i32>,
    #[serde(deserialize_with = "os")]
    pub container: Option<String>,
    #[serde(deserialize_with = "os")]
    pub title: Option<String>,
    #[serde(rename = "Part", deserialize_with = "v")]
    pub parts: Vec<PartWire>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct PartWire {
    #[serde(deserialize_with = "n")]
    pub id: i64,
    #[serde(deserialize_with = "s")]
    pub key: String,
    #[serde(deserialize_with = "os")]
    pub file: Option<String>,
    #[serde(deserialize_with = "on")]
    pub size: Option<i64>,
    #[serde(rename = "Stream", deserialize_with = "v")]
    pub streams: Vec<StreamWire>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct StreamWire {
    #[serde(deserialize_with = "n")]
    pub id: i64,
    #[serde(deserialize_with = "n")]
    pub stream_type: i32,
    #[serde(deserialize_with = "os")]
    pub codec: Option<String>,
    #[serde(deserialize_with = "os")]
    pub key: Option<String>,
    #[serde(deserialize_with = "os")]
    pub language: Option<String>,
    #[serde(deserialize_with = "os")]
    pub language_code: Option<String>,
    #[serde(deserialize_with = "os")]
    pub display_title: Option<String>,
    #[serde(deserialize_with = "os")]
    pub extended_display_title: Option<String>,
    #[serde(deserialize_with = "os")]
    pub title: Option<String>,
    #[serde(deserialize_with = "b")]
    pub selected: bool,
    /// In a conversion decision: "copy" when passed through, "transcode" when converted.
    #[serde(deserialize_with = "os")]
    pub decision: Option<String>,
}
