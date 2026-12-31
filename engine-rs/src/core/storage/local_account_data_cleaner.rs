//! Kotlin `LocalAccountDataCleaner` and `PlatformLocalAccountDataCleaner(.desktop)`: forget everything
//! saved for the signed-in account. Call `wipe(&app)` where Kotlin calls `LocalAccountDataCleaner.wipe()`.

use crate::account::profile_models::MAX_PROFILES;
use crate::app::App;
use crate::tracking::tracking_provider_bootstrap::ensure_tracking_providers_registered;

use crate::core::build::AppFeaturePolicy;

pub fn wipe(app: &App) {
    ensure_tracking_providers_registered(app);
    let profiles: Vec<i32> = (1..=MAX_PROFILES).collect();
    app.tracking.tracking_provider_registry.remove_stored_profiles(&profiles);
    app.account.sync_manager.cancel_account_sync();
    app.watch.watch_progress_source_coordinator.clear_local_state();
    app.account.profile_settings_sync.clear_account_state();
    app.watch.continue_watching_enrichment_cache.clear_local_state();
    app.watch.watch_progress_repository.clear_local_state();
    app.watch.watched_repository.clear_local_state();
    app.library.downloads_repository.clear_local_state();
    app.library.library_repository.run_account_storage_wipe(|| wipe_platform_storage(app, || app.core.storage.wipe()));

    app.account.profile_repository.clear_in_memory();
    app.account.member_access_repository.clear_local_state();
    app.content.addon_repository.clear_local_state();
    app.servers.server_repository.clear_local_state();
    if AppFeaturePolicy::PLUGINS_ENABLED {
        app.streams.plugin_repository.clear_local_state();
    }
    app.home.home_repository.clear(false);
    app.home.home_catalog_settings_repository.clear_local_state();
    app.content.meta_screen_settings_repository.clear_local_state();
    app.content.episode_shuffle_repository.clear_local_state();
    app.library.library_repository.clear_local_state();
    app.library.library_display_settings_repository.clear_local_state();
    app.watch.continue_watching_preferences_repository.clear_local_state();
    app.social.episode_release_notifications_repository.clear_local_state();
    app.home.collection_mobile_settings_repository.clear_local_state();
    app.home.collection_repository.clear_local_state();
    app.account.theme_settings_repository.clear_local_state();
    app.social.poster_card_style_repository.clear_local_state();
    app.social.card_depth_style_repository.clear_local_state();
    app.home.custom_poster_url_repository.clear_local_state();
    app.tracking.tracking_provider_registry.clear_local_state();
    app.tracking.tracking_settings_repository.clear_local_state();
    app.player_settings.player_settings_repository.clear_local_state();
    app.debrid.debrid_settings_repository.clear_local_state();
    app.metadata.tmdb_settings_repository.clear_local_state();
    app.metadata.mdb_list_settings_repository.clear_local_state();
    app.streams.stream_badge_settings_repository.clear_local_state();
    app.library.download_filter_settings_repository.clear_local_state();
    app.social.data_saver_settings_repository.clear_local_state();
    app.social.data_saver_playback_repository.clear_local_state();
    app.debrid.p2p_settings_repository.clear_local_state();
    app.home.catalog_repository.clear();
    app.streams.streams_repository.clear();
    app.content.meta_details_repository.clear();
    app.home.search_repository.reset();
    app.player_settings.subtitle_repository.clear();
    app.streams.stream_context_store.clear();
}

/// The enrichment cache is cleared even when wiping the files fails.
pub fn wipe_platform_storage(app: &App, wipe_storage: impl FnOnce()) {
    wipe_storage();
    app.watch.continue_watching_enrichment_cache.clear_local_state();
}

#[cfg(test)]
mod tests {
    //! Port of `LocalAccountWipeTest.kt`.
    use crate::debrid::DebridProviders;

    #[tokio::test]
    async fn signing_out_forgets_the_accounts_service_keys() {
        let app = crate::testing::test_app(None);
        app.debrid.debrid_settings_repository.set_provider_api_key(DebridProviders::TORBOX_ID, "old-debrid");
        app.metadata.tmdb_settings_repository.set_api_key("old-tmdb");
        app.metadata.mdb_list_settings_repository.set_api_key("old-mdblist");
        assert_eq!(app.metadata.tmdb_settings_repository.snapshot().api_key, "old-tmdb");

        super::wipe(&app);

        let debrid = app.debrid.debrid_settings_repository.snapshot();
        assert_eq!(debrid.api_key_for(Some(DebridProviders::TORBOX_ID)), "");
        assert_eq!(app.metadata.tmdb_settings_repository.snapshot().api_key, "");
        assert_eq!(app.metadata.mdb_list_settings_repository.snapshot().api_key, "");
    }
}
