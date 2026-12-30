//! cloud/CloudLibraryModels.kt

use crate::debrid::DebridProvider;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CloudLibraryItemType {
    Torrent,
    Usenet,
    WebDownload,
    File,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CloudLibraryFile {
    pub id: Option<String>,
    pub name: String,
    pub size_bytes: Option<i64>,
    pub mime_type: Option<String>,
    pub playable: bool,
    pub playback_url: Option<String>,
}

impl CloudLibraryFile {
    pub fn stable_key(&self) -> String { self.id.clone().unwrap_or_else(|| self.name.clone()) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CloudLibraryItem {
    pub provider_id: String,
    pub provider_name: String,
    pub id: String,
    pub r#type: CloudLibraryItemType,
    pub name: String,
    pub status: Option<String>,
    pub size_bytes: Option<i64>,
    pub progress_fraction: Option<f32>,
    pub files: Vec<CloudLibraryFile>,
}

impl CloudLibraryItem {
    pub fn stable_key(&self) -> String { format!("{}:{:?}:{}", self.provider_id, self.r#type, self.id) }
    pub fn playable_files(&self) -> Vec<CloudLibraryFile> { self.files.iter().filter(|f| f.playable).cloned().collect() }
    /// Kotlin `CloudLibraryItem.playbackVideoId(file)`.
    pub fn playback_video_id(&self, file: &CloudLibraryFile) -> String { format!("{}:{}", self.stable_key(), file.stable_key()) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CloudLibraryPlaybackTarget {
    pub item: CloudLibraryItem,
    pub file: CloudLibraryFile,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CloudLibraryPlaybackTargetLookupResult {
    Found { target: CloudLibraryPlaybackTarget },
    Disabled,
    NotConnected { provider_name: Option<String> },
    NotFound,
}

/// Kotlin `const val CloudLibraryContentType = "cloud"`.
#[allow(non_upper_case_globals)]
pub const CloudLibraryContentType: &str = "cloud";
pub const CLOUD_LIBRARY_CONTENT_TYPE: &str = CloudLibraryContentType;
#[allow(non_upper_case_globals)]
pub const TorboxCloudLibraryPosterUrl: &str = "https://torbox.app/assets/logo-bb7a9579.svg";
#[allow(non_upper_case_globals)]
pub const PremiumizeCloudLibraryPosterUrl: &str = "https://www.premiumize.me/icon_normal.svg";

pub fn cloud_library_provider_poster_url(provider_id_or_content_id: Option<&str>) -> Option<String> {
    match cloud_library_provider_id(provider_id_or_content_id).as_str() {
        "torbox" => Some(TorboxCloudLibraryPosterUrl.to_string()),
        "premiumize" => Some(PremiumizeCloudLibraryPosterUrl.to_string()),
        _ => None,
    }
}
pub fn cloud_library_provider_id(provider_id_or_content_id: Option<&str>) -> String {
    let value = provider_id_or_content_id.unwrap_or_default().trim();
    let value = value.strip_prefix("cloud:").unwrap_or(value);
    value.split(':').next().unwrap_or_default().to_lowercase()
}

#[derive(Clone, Debug, PartialEq)]
pub struct CloudLibraryProviderState {
    pub provider: DebridProvider,
    pub is_loading: bool,
    pub error_message: Option<String>,
    pub items: Vec<CloudLibraryItem>,
}

impl CloudLibraryProviderState {
    pub fn provider_id(&self) -> String { self.provider.id.clone() }
    pub fn provider_name(&self) -> String { self.provider.display_name.clone() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CloudLibraryUiState {
    pub is_loaded: bool,
    pub is_enabled: bool,
    pub is_refreshing: bool,
    pub providers: Vec<CloudLibraryProviderState>,
}

impl Default for CloudLibraryUiState {
    fn default() -> Self { Self { is_loaded: false, is_enabled: true, is_refreshing: false, providers: Vec::new() } }
}

impl CloudLibraryUiState {
    pub fn items(&self) -> Vec<CloudLibraryItem> { self.providers.iter().flat_map(|p| p.items.iter().cloned()).collect() }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CloudLibraryPlaybackResult {
    Success { url: String, filename: Option<String>, video_size_bytes: Option<i64> },
    MissingCredentials,
    NotPlayable,
    Failed { message: Option<String> },
}
