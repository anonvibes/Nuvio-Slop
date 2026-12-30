//! Port of `features/player/ParentalGuideRepository.kt`.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::core::Core;

pub const PARENTAL_GUIDE_BASE_URL: &str = "https://api.tiffara.com";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParentalGuideResult {
    pub nudity: Option<String>,
    pub violence: Option<String>,
    pub profanity: Option<String>,
    pub alcohol: Option<String>,
    pub frightening: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParentalWarning {
    pub label: String,
    pub severity: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParentalGuideLabels {
    pub nudity: String,
    pub violence: String,
    pub profanity: String,
    pub alcohol: String,
    pub frightening: String,
    pub severe: String,
    pub moderate: String,
    pub mild: String,
}

/// Kotlin `object ParentalGuideRepository` (`app.player_runtime.parental_guide_repository`).
pub struct ParentalGuideRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub base_url: String,
    #[allow(dead_code)]
    cache: Mutex<HashMap<String, Option<ParentalGuideResult>>>,
}

impl ParentalGuideRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, base_url: PARENTAL_GUIDE_BASE_URL.to_string(), cache: Mutex::new(HashMap::new()) }
    }

    pub async fn get_parental_guide(&self, imdb_id: &str) -> Option<ParentalGuideResult> {
        let _ = imdb_id;
        todo!()
    }
}

pub fn map_parental_guide_categories_to_result(categories: &[ImdbApiParentsGuideCategory]) -> ParentalGuideResult {
    let _ = categories;
    todo!()
}

pub fn resolve_parental_guide_severity(category: Option<&ImdbApiParentsGuideCategory>) -> Option<String> {
    let _ = category;
    todo!()
}

pub fn build_parental_warnings(guide: &ParentalGuideResult, labels: &ParentalGuideLabels) -> Vec<ParentalWarning> {
    let _ = (guide, labels);
    todo!()
}

pub fn extract_parental_guide_imdb_id(value: Option<&str>) -> Option<String> {
    let _ = value;
    todo!()
}

pub fn extract_parental_guide_tmdb_id(value: Option<&str>) -> Option<i32> {
    let _ = value;
    todo!()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImdbApiParentsGuideResponse {
    #[serde(rename = "parentsGuide", default)]
    pub parents_guide: Vec<ImdbApiParentsGuideCategory>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImdbApiParentsGuideCategory {
    #[serde(default)]
    pub category: String,
    #[serde(rename = "severityBreakdowns", default)]
    pub severity_breakdowns: Option<Vec<ImdbApiSeverityBreakdown>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImdbApiSeverityBreakdown {
    #[serde(rename = "severityLevel", default)]
    pub severity_level: String,
    #[serde(rename = "voteCount", default)]
    pub vote_count: i32,
}
