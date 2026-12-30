//! Kotlin features/discordrpc/* (DiscordActivity, DiscordIpcClient, DiscordPresenceManager).

use std::sync::Arc;

use crate::core::Core;

use super::appearance::PresenceSnapshot;

#[derive(Clone, Debug, PartialEq)]
pub struct DiscordActivity {
    pub details: Option<String>,
    pub state: Option<String>,
    pub large_image: Option<String>,
    pub large_text: Option<String>,
    pub start_timestamp: Option<i64>,
    pub end_timestamp: Option<i64>,
}

pub fn to_discord_activity(snapshot: &PresenceSnapshot) -> DiscordActivity { let _ = snapshot; todo!() }

pub struct DiscordPresenceManager {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl DiscordPresenceManager {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn start(&self) { todo!() }
    pub fn shutdown(&self) { todo!() }
}
