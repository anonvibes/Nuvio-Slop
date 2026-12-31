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
    pub fn supports(&self, capability: DebridProviderCapability) -> bool { self.capabilities.contains(&capability) }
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
    pub fn torbox() -> DebridProvider {
        provider(Self::TORBOX_ID, "Torbox", "TB", true, DebridProviderAuthMethod::DeviceCode, &FULL)
    }
    pub fn premiumize() -> DebridProvider {
        provider(Self::PREMIUMIZE_ID, "Premiumize", "PM", true, DebridProviderAuthMethod::DeviceCode, &FULL)
    }
    pub fn real_debrid() -> DebridProvider {
        provider(Self::REAL_DEBRID_ID, "Real-Debrid", "RD", false, DebridProviderAuthMethod::ApiKey, &[DebridProviderCapability::ClientResolve])
    }
    pub fn all() -> Vec<DebridProvider> { vec![Self::torbox(), Self::premiumize(), Self::real_debrid()] }
    pub fn visible() -> Vec<DebridProvider> { Self::all().into_iter().filter(|p| p.visible_in_ui).collect() }
    pub fn by_id(id: Option<&str>) -> Option<DebridProvider> {
        let normalized = id.map(str::trim).filter(|s| !s.is_empty())?;
        Self::all().into_iter().find(|p| p.id.eq_ignore_ascii_case(normalized))
    }
    pub fn is_visible(id: Option<&str>) -> bool { Self::by_id(id).is_some_and(|p| p.visible_in_ui) }
    pub fn display_name(id: Option<&str>) -> String {
        Self::by_id(id).map(|p| p.display_name).unwrap_or_else(|| fallback_display_name(id))
    }
    pub fn short_name(id: Option<&str>) -> String {
        Self::by_id(id)
            .map(|p| p.short_name)
            .unwrap_or_else(|| id.map(str::trim).filter(|s| !s.is_empty()).map(str::to_uppercase).unwrap_or_default())
    }
    pub fn configured_services(settings: &DebridSettings) -> Vec<DebridServiceCredential> {
        Self::all()
            .into_iter()
            .filter_map(|provider| {
                let api_key = settings.api_key_for(Some(&provider.id)).trim().to_string();
                (provider.visible_in_ui && !api_key.is_empty()).then(|| DebridServiceCredential { provider, api_key })
            })
            .collect()
    }
    pub fn configured_resolver_services(settings: &DebridSettings) -> Vec<DebridServiceCredential> {
        Self::configured_services(settings)
            .into_iter()
            .filter(|c| {
                c.provider.supports(DebridProviderCapability::ClientResolve)
                    || c.provider.supports(DebridProviderCapability::LocalTorrentResolve)
            })
            .collect()
    }
    pub fn preferred_resolver_service(settings: &DebridSettings) -> Option<DebridServiceCredential> {
        let services = Self::configured_resolver_services(settings);
        let preferred = Self::by_id(Some(&settings.preferred_resolver_provider_id)).map(|p| p.id);
        services
            .iter()
            .find(|c| Some(&c.provider.id) == preferred.as_ref())
            .or_else(|| services.first())
            .cloned()
    }
}

const FULL: [DebridProviderCapability; 4] = [
    DebridProviderCapability::ClientResolve,
    DebridProviderCapability::LocalTorrentCacheCheck,
    DebridProviderCapability::LocalTorrentResolve,
    DebridProviderCapability::CloudLibrary,
];

fn provider(id: &str, display_name: &str, short_name: &str, visible_in_ui: bool, auth_method: DebridProviderAuthMethod, capabilities: &[DebridProviderCapability]) -> DebridProvider {
    DebridProvider {
        id: id.to_string(),
        display_name: display_name.to_string(),
        short_name: short_name.to_string(),
        visible_in_ui,
        auth_method,
        capabilities: capabilities.to_vec(),
    }
}

fn fallback_display_name(id: Option<&str>) -> String {
    let Some(value) = id.map(str::trim).filter(|s| !s.is_empty()) else { return "Debrid".to_string() };
    let name = value
        .replace(['-', '_'], " ")
        .split(' ')
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            let lower = part.to_lowercase();
            let mut chars = lower.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if name.trim().is_empty() { "Debrid".to_string() } else { name }
}

/// Kotlin `DebridProviderTest`.
#[cfg(test)]
mod tests {
    use super::*;
    use DebridProviderCapability::*;

    #[test]
    fn each_service_exposes_its_capabilities() {
        for provider in [DebridProviders::torbox(), DebridProviders::premiumize()] {
            assert!(provider.visible_in_ui);
            assert_eq!(provider.auth_method, DebridProviderAuthMethod::DeviceCode);
            for capability in [ClientResolve, LocalTorrentCacheCheck, LocalTorrentResolve, CloudLibrary] {
                assert!(provider.supports(capability), "{}", provider.id);
            }
        }
        let real = DebridProviders::real_debrid();
        assert_eq!(real.auth_method, DebridProviderAuthMethod::ApiKey);
        assert!(!real.visible_in_ui);
        assert!(real.supports(ClientResolve));
        assert!(!real.supports(LocalTorrentCacheCheck));
        assert!(!real.supports(LocalTorrentResolve));
        assert!(!real.supports(CloudLibrary));
    }
}
