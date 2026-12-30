//! MetaDetailsRepository.kt (stage 1: signatures).
#![allow(dead_code, unused_variables)]

use std::sync::Arc;

use crate::core::{Core, StateFlow};

use super::meta_details_models::{MetaDetails, MetaDetailsUiState};

pub struct MetaDetailsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<MetaDetailsUiState>,
}

impl MetaDetailsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(MetaDetailsUiState::default()) }
    }
    pub fn load(&self, type_: &str, id: &str) { todo!() }
    pub fn peek(&self, type_: &str, id: &str) -> Option<MetaDetails> { todo!() }
    pub fn clear(&self) { todo!() }
    pub async fn reload(&self, type_: &str, id: &str) -> Option<MetaDetails> { todo!() }
    /// Kotlin default `cache_result = true`.
    pub async fn fetch(&self, type_: &str, id: &str, cache_result: bool) -> Option<MetaDetails> { todo!() }
    pub async fn fetch_card_artwork(&self, type_: &str, id: &str) -> Option<MetaDetails> { todo!() }
    pub fn find_embedded_streams(&self, video_id: &str) -> Vec<crate::streams::StreamItem> { todo!() }
}
