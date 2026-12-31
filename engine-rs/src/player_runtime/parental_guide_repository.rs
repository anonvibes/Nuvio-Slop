//! Port of `features/player/ParentalGuideRepository.kt`.

use std::collections::HashMap;
use std::sync::Arc;

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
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
    core: Arc<Core>,
    pub base_url: String,
    cache: Mutex<HashMap<String, Option<ParentalGuideResult>>>,
}

impl ParentalGuideRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, base_url: PARENTAL_GUIDE_BASE_URL.to_string(), cache: Mutex::new(HashMap::new()) }
    }

    pub async fn get_parental_guide(&self, imdb_id: &str) -> Option<ParentalGuideResult> {
        let normalized_imdb_id = extract_parental_guide_imdb_id(Some(imdb_id))?;

        {
            let cache = self.cache.lock();
            if let Some(cached) = cache.get(&normalized_imdb_id) {
                return cached.clone();
            }
        }

        // Kotlin httpRequestRaw(GET, followRedirects = true).
        let url = format!("{}/titles/{normalized_imdb_id}/parentsGuide", self.base_url);
        let request = self.core.http.raw_following().get(&url).header("Accept", "application/json");
        let result: Result<Option<ParentalGuideResult>, String> = match self.core.http.send(request).await {
            Err(error) => Err(error.to_string()),
            // Only a real answer is remembered; a server that could not answer is asked again.
            Ok(response) if response.status == 404 => Ok(None),
            Ok(response) => {
                let body = response.text();
                if !(200..=299).contains(&response.status) || body.trim().is_empty() {
                    Err(format!("HTTP {}", response.status))
                } else {
                    match serde_json::from_str::<ImdbApiParentsGuideResponse>(&body) {
                        Ok(parsed) => {
                            let categories = parsed.parents_guide;
                            Ok(if categories.is_empty() { None } else { Some(map_parental_guide_categories_to_result(&categories)) })
                        }
                        Err(_) => Err("invalid response".to_string()),
                    }
                }
            }
        };
        let result = match result {
            Ok(result) => result,
            Err(reason) => {
                crate::core::log::line("ParentalGuide", &format!("Failed to fetch parental guide for {normalized_imdb_id}: {reason}"));
                return None;
            }
        };
        self.cache.lock().insert(normalized_imdb_id, result.clone());
        result
    }
}

pub fn map_parental_guide_categories_to_result(categories: &[ImdbApiParentsGuideCategory]) -> ParentalGuideResult {
    // associateBy: the last category with a given name wins.
    let mut category_map: HashMap<String, &ImdbApiParentsGuideCategory> = HashMap::new();
    for category in categories {
        category_map.insert(category.category.to_uppercase(), category);
    }
    let get = |key: &str| category_map.get(key).copied();
    ParentalGuideResult {
        nudity: resolve_parental_guide_severity(get("SEXUAL_CONTENT")),
        violence: resolve_parental_guide_severity(get("VIOLENCE")),
        profanity: resolve_parental_guide_severity(get("PROFANITY")),
        alcohol: resolve_parental_guide_severity(get("ALCOHOL_DRUGS")),
        frightening: resolve_parental_guide_severity(get("FRIGHTENING_INTENSE_SCENES")),
    }
}

pub fn resolve_parental_guide_severity(category: Option<&ImdbApiParentsGuideCategory>) -> Option<String> {
    let breakdowns = category?.severity_breakdowns.as_ref()?;
    // maxByOrNull: the first of the largest wins.
    let dominant = breakdowns
        .iter()
        .filter(|it| it.severity_level.to_lowercase() != "none")
        .fold(None::<&ImdbApiSeverityBreakdown>, |best, it| match best {
            Some(b) if b.vote_count >= it.vote_count => Some(b),
            _ => Some(it),
        });
    let none_votes = breakdowns.iter().find(|it| it.severity_level.to_lowercase() == "none").map(|it| it.vote_count).unwrap_or(0);
    let dominant = dominant?;
    if dominant.vote_count <= none_votes {
        return None;
    }
    Some(dominant.severity_level.to_lowercase())
}

pub fn build_parental_warnings(guide: &ParentalGuideResult, labels: &ParentalGuideLabels) -> Vec<ParentalWarning> {
    let severity_order = |s: &str| match s.to_lowercase().as_str() {
        "severe" => 0,
        "moderate" => 1,
        "mild" => 2,
        _ => 3,
    };
    let mut pairs: Vec<(&String, &String)> = [
        guide.nudity.as_ref().map(|it| (&labels.nudity, it)),
        guide.violence.as_ref().map(|it| (&labels.violence, it)),
        guide.profanity.as_ref().map(|it| (&labels.profanity, it)),
        guide.alcohol.as_ref().map(|it| (&labels.alcohol, it)),
        guide.frightening.as_ref().map(|it| (&labels.frightening, it)),
    ]
    .into_iter()
    .flatten()
    .collect();
    // Stable, like sortedBy.
    pairs.sort_by_key(|(_, severity)| severity_order(severity));
    pairs
        .into_iter()
        .map(|(label, severity)| ParentalWarning {
            label: label.clone(),
            severity: match severity.to_lowercase().as_str() {
                "severe" => labels.severe.clone(),
                "moderate" => labels.moderate.clone(),
                "mild" => labels.mild.clone(),
                _ => severity.clone(),
            },
        })
        .collect()
}

static IMDB_ID_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"tt[0-9]+").expect("regex"));

pub fn extract_parental_guide_imdb_id(value: Option<&str>) -> Option<String> {
    value.and_then(|v| IMDB_ID_PATTERN.find(v)).map(|m| m.as_str().to_string())
}

pub fn extract_parental_guide_tmdb_id(value: Option<&str>) -> Option<i32> {
    let normalized = value.map(str::trim).filter(|s| !s.is_empty())?;
    if normalized.chars().all(|c| c.is_ascii_digit()) {
        return normalized.parse::<i32>().ok();
    }
    if normalized.len() >= 5 && normalized.is_char_boundary(5) && normalized[..5].eq_ignore_ascii_case("tmdb:") {
        let after = normalized.split_once(':').map(|(_, rest)| rest).unwrap_or(normalized);
        let before = after.split(':').next().unwrap_or(after);
        return before.parse::<i32>().ok();
    }
    let tokens: Vec<&str> = normalized.split([':', '/', '|']).collect();
    // indexOfFirst gives -1 when absent, so Kotlin then reads tokens[0].
    let tmdb_index: i64 = tokens.iter().position(|t| t.eq_ignore_ascii_case("tmdb")).map(|i| i as i64).unwrap_or(-1);
    tokens.get((tmdb_index + 1) as usize).and_then(|t| t.parse::<i32>().ok())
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

#[cfg(test)]
mod tests {
    //! ParentalGuideRepositoryTest.kt
    use super::*;

    fn category(votes: &[(&str, i32)]) -> ImdbApiParentsGuideCategory {
        ImdbApiParentsGuideCategory {
            category: "VIOLENCE".to_string(),
            severity_breakdowns: Some(
                votes
                    .iter()
                    .map(|(level, count)| ImdbApiSeverityBreakdown { severity_level: level.to_string(), vote_count: *count })
                    .collect(),
            ),
        }
    }

    #[test]
    fn none_outvoting_the_rest_means_no_severity() {
        assert_eq!(resolve_parental_guide_severity(Some(&category(&[("none", 12), ("mild", 7), ("moderate", 3)]))), None);
    }

    #[test]
    fn the_highest_voted_severity_wins() {
        let found = resolve_parental_guide_severity(Some(&category(&[("none", 2), ("mild", 5), ("severe", 9)])));
        assert_eq!(found.as_deref(), Some("severe"));
    }

    #[test]
    fn warnings_are_sorted_by_severity_and_labelled() {
        let guide = ParentalGuideResult {
            nudity: Some("mild".to_string()),
            violence: Some("severe".to_string()),
            profanity: Some("moderate".to_string()),
            alcohol: None,
            frightening: None,
        };
        let labels = ParentalGuideLabels {
            nudity: "Nudity".to_string(),
            violence: "Violence".to_string(),
            profanity: "Profanity".to_string(),
            alcohol: "Alcohol/Drugs".to_string(),
            frightening: "Frightening".to_string(),
            severe: "Severe".to_string(),
            moderate: "Moderate".to_string(),
            mild: "Mild".to_string(),
        };
        let warnings = build_parental_warnings(&guide, &labels);
        let names: Vec<&str> = warnings.iter().map(|it| it.label.as_str()).collect();
        let severities: Vec<&str> = warnings.iter().map(|it| it.severity.as_str()).collect();
        assert_eq!(names, vec!["Violence", "Profanity", "Nudity"]);
        assert_eq!(severities, vec!["Severe", "Moderate", "Mild"]);
    }

    #[test]
    fn ids_are_extracted_from_common_player_id_shapes() {
        assert_eq!(extract_parental_guide_imdb_id(Some("tt15398776:1:2")).as_deref(), Some("tt15398776"));
        assert_eq!(extract_parental_guide_imdb_id(Some("series:tt15398776:1:2")).as_deref(), Some("tt15398776"));
        assert_eq!(extract_parental_guide_tmdb_id(Some("tmdb:12345")), Some(12345));
        assert_eq!(extract_parental_guide_tmdb_id(Some("series:tmdb:12345")), Some(12345));
    }
}
