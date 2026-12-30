//! Port of ServerStreams.kt.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::core::Core;
use crate::streams::{AddonStreamGroup, StreamItem};

use super::server_models::ServerItemRef;

pub type StreamLoader = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = anyhow::Result<Vec<StreamItem>>> + Send>> + Send + Sync>;

#[derive(Clone)]
pub struct ServerStreamSource {
    pub addon_id: String,
    pub addon_name: String,
    pub preferred: bool,
    loader: StreamLoader,
}

/// Kotlin compares this class by identity; here data fields plus the same loader Arc.
impl PartialEq for ServerStreamSource {
    fn eq(&self, other: &Self) -> bool {
        self.addon_id == other.addon_id
            && self.addon_name == other.addon_name
            && self.preferred == other.preferred
            && Arc::ptr_eq(&self.loader, &other.loader)
    }
}

impl std::fmt::Debug for ServerStreamSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerStreamSource")
            .field("addon_id", &self.addon_id)
            .field("addon_name", &self.addon_name)
            .field("preferred", &self.preferred)
            .finish_non_exhaustive()
    }
}

impl ServerStreamSource {
    pub fn new(addon_id: String, addon_name: String, preferred: bool, loader: StreamLoader) -> Self {
        Self { addon_id, addon_name, preferred, loader }
    }

    pub fn loading_group(&self) -> AddonStreamGroup {
        todo!()
    }

    pub async fn load(&self) -> AddonStreamGroup {
        let _ = &self.loader;
        todo!()
    }
}

pub struct ServerStreams {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl ServerStreams {
    pub const GROUP_PREFIX: &'static str = "server:";

    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn is_native_request(video_id: &str) -> bool {
        ServerItemRef::is_server_id(Some(video_id))
    }

    pub fn is_server_source_id(addon_id: Option<&str>) -> bool {
        todo!("{addon_id:?}")
    }

    /// `force_refresh` defaults to false in Kotlin.
    pub fn sources(&self, kind: &str, video_id: &str, season: Option<i32>, episode: Option<i32>, force_refresh: bool) -> Vec<ServerStreamSource> {
        todo!("{kind} {video_id} {season:?} {episode:?} {force_refresh}")
    }

    pub async fn candidates(&self, r: &ServerItemRef) -> anyhow::Result<Vec<StreamItem>> {
        todo!("{}", r.item_id)
    }
}
