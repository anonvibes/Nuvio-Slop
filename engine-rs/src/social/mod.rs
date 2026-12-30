//! Area `social`. See engine-rs/PORTING.md before adding code here.
//! Party, Data Saver, appearance (poster/card style, theme), notifications, Discord presence,
//! controller sounds. Bridges: AppearanceBridge, DataSaverBridge, PartyBridge.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::{Core, StateFlow};

pub mod app_updater;
pub mod appearance;
pub mod appearance_bridge;
pub mod controller_sound;
pub mod data_saver;
pub mod data_saver_bridge;
pub mod discord_presence_manager;
pub mod notifications;
pub mod party_api;
pub mod party_bridge;
pub mod party_channel;
pub mod party_chat;
pub mod party_models;
pub mod party_repository;
pub mod party_sync;

pub use app_updater::*;
pub use appearance::*;
pub use appearance_bridge::resolve_poster_pattern;
pub use controller_sound::*;
pub use data_saver::data_saver_stream_ranking;
pub use data_saver::*;
pub use discord_presence_manager::*;
pub use notifications::*;
pub use party_chat::*;
pub use party_models::*;
pub use party_repository::*;
pub use party_sync::*;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub party_repository: PartyRepository,
    pub party_chat: PartyChat,
    pub data_saver_playback_repository: DataSaverPlaybackRepository,
    pub data_saver_settings_repository: DataSaverSettingsRepository,
    pub data_saver_settings_storage: DataSaverSettingsStorage,
    pub data_saver_desktop_access: DataSaverDesktopAccess,
    pub poster_card_style_repository: PosterCardStyleRepository,
    pub card_depth_style_repository: CardDepthStyleRepository,
    pub app_presence_state: AppPresenceState,
    pub episode_release_notifications_repository: EpisodeReleaseNotificationsRepository,
    pub discord_presence_manager: DiscordPresenceManager,
    pub controller_sound_settings: ControllerSoundSettings,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            party_repository: PartyRepository::new(core.clone()),
            party_chat: PartyChat::new(core.clone()),
            data_saver_playback_repository: DataSaverPlaybackRepository::new(core.clone()),
            data_saver_settings_repository: DataSaverSettingsRepository::new(core.clone()),
            data_saver_settings_storage: DataSaverSettingsStorage::new(core.clone()),
            data_saver_desktop_access: DataSaverDesktopAccess::new(core.clone()),
            poster_card_style_repository: PosterCardStyleRepository::new(core.clone()),
            card_depth_style_repository: CardDepthStyleRepository::new(core.clone()),
            app_presence_state: AppPresenceState::new(),
            episode_release_notifications_repository: EpisodeReleaseNotificationsRepository::new(core.clone()),
            discord_presence_manager: DiscordPresenceManager::new(core.clone()),
            controller_sound_settings: ControllerSoundSettings::new(core.clone()),
            core,
        }
    }

    /// Kotlin `AppearanceBridge.snapshot()` / `DataSaverBridge.snapshot()` / `PartyBridge.snapshot()`.
    pub fn appearance_snapshot_json(&self) -> serde_json::Value {
        appearance_bridge::snapshot(&self.core.app())
    }
    pub fn data_saver_snapshot_json(&self) -> serde_json::Value {
        data_saver_bridge::snapshot(&self.core.app())
    }
    pub fn party_snapshot_json(&self) -> serde_json::Value {
        party_bridge::snapshot(&self.core.app())
    }
}

/// Registers appearance.*, posters.*, homePreferences.*, continueWatching.*, dataSaver.*, party.*,
/// their snapshots and observers.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    appearance_bridge::register(app, bridge);
    data_saver_bridge::register(app, bridge);
    party_bridge::register(app, bridge);

    let a = app.clone();
    bridge.register_snapshot("appearance", move || {
        let app = a.clone();
        async move { Some(app.social.appearance_snapshot_json()) }
    });
    let a = app.clone();
    bridge.register_snapshot("dataSaver", move || {
        let app = a.clone();
        async move { Some(app.social.data_saver_snapshot_json()) }
    });
    let a = app.clone();
    bridge.register_snapshot("party", move || {
        let app = a.clone();
        async move { Some(app.social.party_snapshot_json()) }
    });

    // Kotlin starts these in DesktopBridgeRuntime; spawned so startup never waits on another area.
    let a = app.clone();
    tokio::spawn(async move {
        a.social.party_repository.start_observing();
        a.social.discord_presence_manager.start();
    });
    start_observers(app);
}

/// Calls `changed` for every later value (the current one is what the snapshot already sends).
fn on_change<T: Clone + Send + Sync + 'static>(
    app: &Arc<App>,
    flow: &StateFlow<T>,
    changed: impl Fn(&Arc<App>) + Send + 'static,
) {
    let app = app.clone();
    let mut values = flow.subscribe();
    tokio::spawn(async move {
        while values.changed().await.is_ok() {
            values.borrow_and_update();
            changed(&app);
        }
    });
}

fn emit_appearance(app: &Arc<App>) {
    app.core.bridge.emit("appearance", app.social.appearance_snapshot_json());
}

fn emit_data_saver(app: &Arc<App>) {
    app.core.bridge.emit("dataSaver", app.social.data_saver_snapshot_json());
}

fn start_observers(app: &Arc<App>) {
    let theme = &app.account.theme_settings_repository;
    on_change(app, &theme.selected_theme, emit_appearance);
    on_change(app, &theme.custom_theme_colors, emit_appearance);
    on_change(app, &theme.amoled_enabled, emit_appearance);
    on_change(app, &theme.desktop_navigation_layout, emit_appearance);
    on_change(app, &theme.nav_bar_style, emit_appearance);
    on_change(app, &theme.nav_bar_glow_enabled, emit_appearance);
    on_change(app, &app.social.poster_card_style_repository.ui_state, emit_appearance);
    on_change(app, &app.social.card_depth_style_repository.ui_state, emit_appearance);
    on_change(app, &app.home.custom_poster_url_repository.pattern, emit_appearance);
    on_change(app, &app.home.custom_poster_url_repository.enabled_screens, emit_appearance);
    on_change(app, &app.content.addon_repository.ui_state, emit_appearance);
    on_change(app, &app.social.data_saver_playback_repository.ui_state, emit_data_saver);
    on_change(app, &app.social.data_saver_settings_repository.ui_state, emit_data_saver);

    // Kotlin: add-ons or collections changing rebuilds the Home catalog settings, then appearance.
    let a = app.clone();
    let mut addons = app.content.addon_repository.ui_state.subscribe();
    let mut collections = app.home.collection_repository.collections.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = addons.changed() => if changed.is_err() { return },
                changed = collections.changed() => if changed.is_err() { return },
            }
            addons.borrow_and_update();
            collections.borrow_and_update();
            // Never in the middle of a call: a profile switch may be replacing both repositories.
            let _calls = a.core.bridge.lock_calls().await;
            appearance_bridge::synchronize_home_catalogs(&a).await;
            emit_appearance(&a);
        }
    });
}
