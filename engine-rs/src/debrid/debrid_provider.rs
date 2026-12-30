//! Port of DebridProvider.kt.
use super::DebridSettings;

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum DebridProviderCapability { ClientResolve, LocalTorrentCacheCheck, LocalTorrentResolve, CloudLibrary }

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DebridProviderAuthMethod { ApiKey, DeviceCode }

#[derive(Clone, Debug, PartialEq)]
pub struct DebridProvider {
    pub id: String,
    pub display_name: String,
    pub short_name: String,
    pub visible_in_ui: bool,
    pub auth_method: DebridProviderAuthMethod,
    pub capabilities: Vec<DebridProviderCapability>,
}

impl DebridProvider {
    pub fn supports(&self, _capability: DebridProviderCapability) -> bool { todo!() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DebridServiceCredential {
    pub provider: DebridProvider,
    pub api_key: String,
}

/// Kotlin `object DebridProviders`.
pub struct DebridProviders;

impl DebridProviders {
    pub const TORBOX_ID: &'static str = "torbox";
    pub const PREMIUMIZE_ID: &'static str = "premiumize";
    pub const REAL_DEBRID_ID: &'static str = "realdebrid";
    pub fn torbox() -> DebridProvider { todo!() }
    pub fn premiumize() -> DebridProvider { todo!() }
    pub fn real_debrid() -> DebridProvider { todo!() }
    pub fn all() -> Vec<DebridProvider> { todo!() }
    pub fn visible() -> Vec<DebridProvider> { todo!() }
    pub fn by_id(_id: Option<&str>) -> Option<DebridProvider> { todo!() }
    pub fn is_visible(_id: Option<&str>) -> bool { todo!() }
    pub fn display_name(_id: Option<&str>) -> String { todo!() }
    pub fn short_name(_id: Option<&str>) -> String { todo!() }
    pub fn configured_services(_settings: &DebridSettings) -> Vec<DebridServiceCredential> { todo!() }
    pub fn configured_resolver_services(_settings: &DebridSettings) -> Vec<DebridServiceCredential> { todo!() }
    pub fn preferred_resolver_service(_settings: &DebridSettings) -> Option<DebridServiceCredential> { todo!() }
}
