//! Area `account`. See engine-rs/PORTING.md before adding code here.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub(crate) use bridge::authorize_selection;
pub mod auth_models;
pub mod auth_repository;
pub mod avatar_repository;
pub mod bridge;
pub mod device_link_auth_repository;
pub mod kids;
pub mod membership;
pub mod profile_models;
pub mod profile_repository;
pub mod server_connection_controller;
pub mod settings;
pub mod sync;

pub use auth_models::*;
pub use auth_repository::*;
pub use avatar_repository::*;
pub use bridge::*;
pub use device_link_auth_repository::*;
pub use kids::*;
pub use membership::*;
pub use profile_models::*;
pub use profile_repository::*;
pub use server_connection_controller::*;
pub use settings::*;
pub use sync::*;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub auth_repository: AuthRepository,
    pub device_link_auth_repository: DeviceLinkAuthRepository,
    pub device_session_registration: DeviceSessionRegistration,
    pub profile_repository: ProfileRepository,
    pub avatar_repository: AvatarRepository,
    pub sync_client_identity: SyncClientIdentity,
    pub profile_settings_sync: ProfileSettingsSync,
    pub sync_manager: SyncManager,
    pub app_foreground_monitor: AppForegroundMonitor,
    pub provider_credential_sync: ProviderCredentialSync,
    pub media_server_sync: MediaServerSync,
    pub member_access_repository: MemberAccessRepository,
    pub membership_overview_repository: MembershipOverviewRepository,
    pub profile_background_repository: ProfileBackgroundRepository,
    pub member_asset_storage: MemberAssetStorage,
    pub theme_settings_repository: ThemeSettingsRepository,
    pub app_icon_repository: AppIconRepository,
    pub discord_rich_presence_repository: DiscordRichPresenceRepository,
    pub sentry_settings_repository: SentrySettingsRepository,
    pub supporters_contributors_repository: SupportersContributorsRepository,
    pub server_connection_controller: ServerConnectionController,
    pub(crate) verified_pin: parking_lot::Mutex<Option<bridge::VerifiedPin>>,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            auth_repository: AuthRepository::new(core.clone()),
            device_link_auth_repository: DeviceLinkAuthRepository::new(core.clone()),
            device_session_registration: DeviceSessionRegistration::new(core.clone()),
            profile_repository: ProfileRepository::new(core.clone()),
            avatar_repository: AvatarRepository::new(core.clone()),
            sync_client_identity: SyncClientIdentity::new(core.clone()),
            profile_settings_sync: ProfileSettingsSync::new(core.clone()),
            sync_manager: SyncManager::new(core.clone()),
            app_foreground_monitor: AppForegroundMonitor::new(),
            provider_credential_sync: ProviderCredentialSync::new(core.clone()),
            media_server_sync: MediaServerSync::new(core.clone()),
            member_access_repository: MemberAccessRepository::new(core.clone()),
            membership_overview_repository: MembershipOverviewRepository::new(core.clone()),
            profile_background_repository: ProfileBackgroundRepository::new(core.clone()),
            member_asset_storage: MemberAssetStorage::new(core.clone()),
            theme_settings_repository: ThemeSettingsRepository::new(core.clone()),
            app_icon_repository: AppIconRepository::new(core.clone()),
            discord_rich_presence_repository: DiscordRichPresenceRepository::new(core.clone()),
            sentry_settings_repository: SentrySettingsRepository::new(core.clone()),
            supporters_contributors_repository: SupportersContributorsRepository::new(core.clone()),
            server_connection_controller: ServerConnectionController::new(core.clone()),
            verified_pin: Default::default(),
            core,
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// The session.* and profiles.select methods and the sync lifecycle are the runtime's.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    register_profiles(app, bridge);
    register_auth_options(app, bridge);
    register_about(app, bridge);
}
