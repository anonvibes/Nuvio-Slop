//! Area `social`. See engine-rs/PORTING.md before adding code here.
//! Party, Data Saver, appearance (poster/card style, theme), notifications, Discord presence,
//! controller sounds. Bridges: AppearanceBridge, DataSaverBridge, PartyBridge.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod app_updater;
pub mod appearance;
pub mod controller_sound;
pub mod data_saver;
pub mod discord_presence_manager;
pub mod notifications;
pub mod party_models;
pub mod party_repository;

pub use app_updater::*;
pub use appearance::*;
pub use controller_sound::*;
pub use data_saver::data_saver_stream_ranking;
pub use data_saver::*;
pub use discord_presence_manager::*;
pub use notifications::*;
pub use party_models::*;
pub use party_repository::*;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub party_repository: PartyRepository,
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
    pub fn appearance_snapshot_json(&self) -> serde_json::Value { todo!() }
    pub fn data_saver_snapshot_json(&self) -> serde_json::Value { todo!() }
    pub fn party_snapshot_json(&self) -> serde_json::Value { todo!() }
}

/// Registers appearance.*, posters.*, homePreferences.*, continueWatching.*, dataSaver.*, party.*
/// (Stage 2 fills this in.)
pub fn register(_app: &Arc<App>, _bridge: &Bridge) {}
