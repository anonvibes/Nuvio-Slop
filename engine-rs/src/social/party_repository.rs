//! Kotlin features/party/PartyRepository.kt (+ PartyApi, PartyChannel, PartyClock, PartySync, PartyChat).

use std::sync::Arc;

use crate::core::{Core, StateFlow};

use super::party_models::*;

pub const PARTY_CODE_LENGTH: usize = 6;

pub struct PartyRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub state: StateFlow<PartyUiState>,
    pub playback: StateFlow<Option<PartyPlayback>>,
    pub shared_stream: StateFlow<Option<PartyStream>>,
    pub available: StateFlow<bool>,
}

impl PartyRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            state: StateFlow::new(PartyUiState::default()),
            playback: StateFlow::new(None),
            shared_stream: StateFlow::new(None),
            available: StateFlow::new(false),
        }
    }
    pub fn now_ms(&self) -> i64 { todo!() }
    pub async fn create(&self, media: PartyMedia) -> Option<PartyError> { let _ = media; todo!() }
    pub async fn join(&self, code: &str) -> Option<PartyError> { let _ = code; todo!() }
    pub fn leave(&self) { todo!() }
    pub fn end(&self) { todo!() }
    pub fn remove_member(&self, member_id: &str) { let _ = member_id; todo!() }
    pub fn set_host_only(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_sharing(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn share_stream(&self, stream: Option<PartyStream>) { let _ = stream; todo!() }
    pub fn publish_playback(&self, paused: bool, position_ms: i64, rate: f32) { let _ = (paused, position_ms, rate); todo!() }
    pub fn publish_media(&self, media: PartyMedia, position_ms: i64) { let _ = (media, position_ms); todo!() }
    pub fn set_local_status(&self, status: PartyMemberStatus, media_key: Option<&str>, behind_ms: Option<i64>) { let _ = (status, media_key, behind_ms); todo!() }
}

pub fn normalize_party_code(input: &str) -> String { let _ = input; todo!() }
pub fn is_valid_party_code(input: &str) -> bool { normalize_party_code(input).chars().count() == PARTY_CODE_LENGTH }
pub fn format_party_code(code: &str) -> String { let _ = code; todo!() }
