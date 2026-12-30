//! Port of features/profiles/KidsCatalogPolicy.kt and desktop-bridge KidsBridge.kt.

use serde_json::Value;

use super::NuvioProfile;

/// Kotlin `NuvioProfile.kidsManifestUrl()`.
pub fn kids_manifest_url(_profile: &NuvioProfile) -> Option<String> { todo!() }
/// Kotlin `NuvioProfile.kidsOwnerSessionToken` helper.
pub fn kids_owner_session_token(_profile: &NuvioProfile) -> Option<String> { todo!() }
/// Kotlin `List<ManagedAddon>.forKidsCatalogs(profile)`.
pub fn for_kids_catalogs(_addons: &[crate::content::ManagedAddon], _profile: Option<&NuvioProfile>) -> Vec<crate::content::ManagedAddon> { todo!() }

/// KidsBridge: filtering every area applies to bridge calls/events while a kids profile is active.
pub struct KidsBridge;
impl KidsBridge {
    /// Err = refused for a kids profile.
    pub fn authorize(_app: &crate::app::App, _method: &str, _params: &Value) -> Result<(), crate::bridge::BridgeError> { todo!() }
    pub fn sanitize_reply(_app: &crate::app::App, _method: &str, _result: Value) -> Value { todo!() }
    pub fn sanitize_topic(_app: &crate::app::App, _topic: &str, _data: Value) -> Option<Value> { todo!() }
}
