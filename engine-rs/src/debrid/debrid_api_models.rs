//! Port of DebridApiModels.kt (only the DTOs other areas use are listed here in stage 1; the rest come in stage 2).
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct TorboxEnvelopeDto<T> {
    #[serde(default)] pub success: Option<bool>,
    #[serde(default = "none")] pub data: Option<T>,
    #[serde(default)] pub error: Option<String>,
    #[serde(default)] pub detail: Option<String>,
}
fn none<T>() -> Option<T> { None }

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TorboxCloudItemDto {
    pub id: Option<Value>,
    pub hash: Option<String>,
    pub name: Option<String>,
    pub status: Option<String>,
    pub state: Option<String>,
    #[serde(rename = "download_state")] pub download_state: Option<String>,
    pub progress: Option<f64>,
    #[serde(rename = "download_progress")] pub download_progress: Option<f64>,
    pub size: Option<i64>,
    #[serde(rename = "total_size")] pub total_size: Option<i64>,
    pub files: Option<Vec<TorboxCloudFileDto>>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TorboxCloudFileDto {
    pub id: Option<Value>,
    pub name: Option<String>,
    #[serde(rename = "short_name")] pub short_name: Option<String>,
    #[serde(rename = "absolute_path")] pub absolute_path: Option<String>,
    #[serde(rename = "mimetype")] pub mime_type: Option<String>,
    #[serde(rename = "mime_type")] pub mime_type_alt: Option<String>,
    pub size: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PremiumizeItemListAllDto {
    pub status: Option<String>,
    pub message: Option<String>,
    pub code: Option<String>,
    pub files: Option<Vec<PremiumizeCloudFileDto>>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PremiumizeCloudFileDto {
    pub id: Option<String>,
    pub name: Option<String>,
    pub path: Option<String>,
    pub size: Option<i64>,
    #[serde(rename = "mime_type")] pub mime_type: Option<String>,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PremiumizeItemDetailsDto {
    pub status: Option<String>,
    pub message: Option<String>,
    pub code: Option<String>,
    pub id: Option<String>,
    pub name: Option<String>,
    pub size: Option<i64>,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TorboxCreateTorrentDataDto {
    #[serde(rename = "torrent_id")] pub torrent_id: Option<i32>,
    pub id: Option<i32>,
}
impl TorboxCreateTorrentDataDto {
    pub fn resolved_torrent_id(&self) -> Option<i32> { self.torrent_id.or(self.id) }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TorboxTorrentDataDto {
    pub files: Option<Vec<TorboxTorrentFileDto>>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TorboxTorrentFileDto {
    pub id: Option<i32>,
    pub name: Option<String>,
    #[serde(rename = "short_name")] pub short_name: Option<String>,
    #[serde(rename = "absolute_path")] pub absolute_path: Option<String>,
    #[serde(rename = "mimetype")] pub mime_type: Option<String>,
    pub size: Option<i64>,
}
impl TorboxTorrentFileDto {
    pub fn display_name(&self) -> String {
        [&self.name, &self.short_name, &self.absolute_path]
            .into_iter()
            .flatten()
            .find(|value| !value.trim().is_empty())
            .cloned()
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct TorboxCheckCachedRequestDto {
    pub hashes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TorboxDeviceAuthorizationDto {
    #[serde(rename = "device_code")] pub device_code: Option<String>,
    pub code: Option<String>,
    #[serde(rename = "verification_url")] pub verification_url: Option<String>,
    #[serde(rename = "friendly_verification_url")] pub friendly_verification_url: Option<String>,
    pub interval: Option<i32>,
    #[serde(rename = "expires_at")] pub expires_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct TorboxDeviceTokenRequestDto {
    #[serde(rename = "device_code")] pub device_code: String,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TorboxDeviceTokenDto {
    #[serde(rename = "access_token")] pub access_token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TorboxCachedItemDto {
    pub name: Option<String>,
    pub size: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RealDebridTorrentFileDto {
    pub id: Option<i32>,
    pub path: Option<String>,
    pub bytes: Option<i64>,
    pub selected: Option<i32>,
}
impl RealDebridTorrentFileDto {
    pub fn display_name(&self) -> String {
        let path = self.path.clone().unwrap_or_default();
        let name = path.rsplit('/').next().unwrap_or("");
        if name.trim().is_empty() { path.clone() } else { name.to_string() }
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PremiumizeDeviceAuthorizationDto {
    #[serde(rename = "device_code")] pub device_code: Option<String>,
    #[serde(rename = "user_code")] pub user_code: Option<String>,
    #[serde(rename = "verification_uri")] pub verification_uri: Option<String>,
    #[serde(rename = "verification_uri_complete")] pub verification_uri_complete: Option<String>,
    #[serde(rename = "expires_in")] pub expires_in: Option<i32>,
    pub interval: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PremiumizeDeviceTokenDto {
    #[serde(rename = "access_token")] pub access_token: Option<String>,
    #[serde(rename = "token_type")] pub token_type: Option<String>,
    pub error: Option<String>,
    #[serde(rename = "error_description")] pub error_description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PremiumizeAccountInfoDto {
    pub status: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PremiumizeDirectDownloadDto {
    pub status: Option<String>,
    pub message: Option<String>,
    pub code: Option<String>,
    pub content: Option<Vec<PremiumizeDirectDownloadFileDto>>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PremiumizeDirectDownloadFileDto {
    pub path: Option<String>,
    pub size: Option<i64>,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PremiumizeCacheCheckDto {
    pub status: Option<String>,
    pub response: Option<Vec<bool>>,
    pub filename: Option<Vec<Option<String>>>,
    pub filesize: Option<Vec<Value>>,
}
