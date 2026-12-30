//! Area `debrid` (features/debrid, features/p2p, bridge DebridDeviceAuthFlow). See engine-rs/PORTING.md.

#![allow(non_camel_case_types)]

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod debrid_api_clients;
pub mod debrid_api_models;
pub mod debrid_device_auth_flow;
pub mod debrid_file_selectors;
pub mod debrid_magnet_builder;
pub mod debrid_provider;
pub mod debrid_settings;
pub mod debrid_settings_repository;
pub mod debrid_stream_formatter;
pub mod debrid_stream_language_detector;
mod debrid_stream_language_tables;
pub mod debrid_stream_presentation;
pub mod debrid_stream_template_engine;
pub mod debrid_url_encoding;
pub mod direct_debrid_resolver;
pub mod direct_debrid_stream_preparer;
pub mod local_debrid_availability_service;
mod p2p_engine_ffi;
pub mod p2p_streaming;

pub use debrid_api_clients::*;
pub use debrid_api_models::*;
pub use debrid_device_auth_flow::*;
pub use debrid_file_selectors::*;
pub use debrid_magnet_builder::*;
pub use debrid_provider::*;
pub use debrid_settings::*;
pub use debrid_settings_repository::*;
pub use debrid_stream_formatter::*;
pub use debrid_stream_language_detector::*;
pub use debrid_stream_presentation::*;
pub use debrid_stream_template_engine::*;
pub use debrid_url_encoding::*;
pub use direct_debrid_resolver::*;
pub use direct_debrid_stream_preparer::*;
pub use local_debrid_availability_service::*;
pub use p2p_streaming::*;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub debrid_settings_storage: DebridSettingsStorage,
    pub debrid_settings_repository: DebridSettingsRepository,
    pub torbox_api_client: TorboxApiClient,
    pub premiumize_api_client: PremiumizeApiClient,
    pub debrid_provider_apis: DebridProviderApis,
    pub direct_debrid_playback_resolver: DirectDebridPlaybackResolver,
    pub direct_debrid_stream_preparer: DirectDebridStreamPreparer,
    pub local_debrid_availability_service: LocalDebridAvailabilityService,
    pub p2p_settings_repository: P2pSettingsRepository,
    pub p2p_streaming_engine: P2pStreamingEngine,
    pub debrid_device_auth_flow: DebridDeviceAuthFlow,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            debrid_settings_storage: DebridSettingsStorage::new(core.clone()),
            debrid_settings_repository: DebridSettingsRepository::new(core.clone()),
            torbox_api_client: TorboxApiClient::new(core.clone()),
            premiumize_api_client: PremiumizeApiClient::new(core.clone()),
            debrid_provider_apis: DebridProviderApis::new(core.clone()),
            direct_debrid_playback_resolver: DirectDebridPlaybackResolver::new(core.clone()),
            direct_debrid_stream_preparer: DirectDebridStreamPreparer::new(core.clone()),
            local_debrid_availability_service: LocalDebridAvailabilityService::new(core.clone()),
            p2p_settings_repository: P2pSettingsRepository::new(core.clone()),
            p2p_streaming_engine: P2pStreamingEngine::new(core.clone()),
            debrid_device_auth_flow: DebridDeviceAuthFlow::new(core.clone()),
            core,
        }
    }
}

/// Called once at startup. This area owns no bridge methods or topics (PORTING.md §9): `debrid.*`
/// is tracking's IntegrationsBridge, `p2p.*` and the p2p snapshot are player_settings', and the
/// "p2p" observer is the desktop runtime's.
pub fn register(_app: &Arc<App>, _bridge: &Bridge) {}
