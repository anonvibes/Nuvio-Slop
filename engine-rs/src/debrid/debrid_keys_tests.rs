//! Kotlin DebridKeysAfterSettingsTest (desktop).
use super::*;
use crate::testing::test_app;

#[tokio::test]
async fn saved_switch_and_preferred_service_survive_keys_arriving_after_settings() {
    let app = test_app(None);
    let storage = &app.debrid.debrid_settings_storage;
    let repository = &app.debrid.debrid_settings_repository;
    storage.save_enabled(true);
    storage.save_preferred_resolver_provider_id("premiumize");
    repository.on_profile_changed();
    repository.set_provider_api_key("torbox", "torbox");
    repository.set_provider_api_key("premiumize", "premiumize");
    let settings = repository.snapshot();
    assert!(settings.enabled);
    assert_eq!("premiumize", settings.preferred_resolver_provider_id);
}
