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
