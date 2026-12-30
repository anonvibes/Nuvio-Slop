//! SimklMutationReceipt.kt.
use serde_json::{Map, Value};

use crate::tracking::tracking_media::{TrackingMediaKind, TrackingMediaReference};
use crate::tracking::tracking_writes::{TrackingHistoryItem, TrackingListStatus, TrackingMutationResolution, TrackingMutationResult};

use super::simkl_api_client::SimklApiResponse;
use super::simkl_scrobble_reconciliation::matches_target;
use super::simkl_scrobble_result::to_simkl_media;
use super::simkl_sync_models::{SimklListStatus, SimklMedia, SimklMediaType};

pub struct SimklMutationReceipt {
    pub result: TrackingMutationResult,
    pub mutation: SimklCommittedMutation,
    pub requires_reconciliation: bool,
}

pub enum SimklCommittedMutation {
    MoveToList(Vec<SimklResolvedListMutation>),
    AddToHistory(Vec<SimklResolvedHistoryMutation>),
    RemoveFromHistory(Vec<TrackingMediaReference>),
}

pub struct SimklResolvedListMutation {
    pub request: TrackingMediaReference,
    pub status: SimklListStatus,
    pub response_media: SimklMedia,
    pub resolved_media_type: Option<SimklMediaType>,
    pub anime_type: Option<String>,
}

pub struct SimklResolvedHistoryMutation {
    pub request: TrackingHistoryItem,
    pub status: Option<SimklListStatus>,
    pub media_type: Option<SimklMediaType>,
    pub anime_type: Option<String>,
}

type Object = Map<String, Value>;

pub fn payload(body: &str) -> Object {
    match serde_json::from_str::<Value>(body) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

pub fn string_value(object: &Object, key: &str) -> Option<String> {
    let text = match object.get(key)? {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

pub fn int_value(object: &Object, key: &str) -> Option<i32> {
    string_value(object, key).and_then(|v| v.parse().ok())
}

fn object_value<'a>(object: &'a Object, key: &str) -> Option<&'a Object> {
    object.get(key).and_then(Value::as_object)
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn to_response_media(object: &Object) -> SimklMedia {
    SimklMedia {
        title: string_value(object, "title"),
        year: int_value(object, "year"),
        ids: object_value(object, "ids").cloned().unwrap_or_default(),
        ..Default::default()
    }
}

pub fn to_list_mutation_receipt(response: &SimklApiResponse, candidates: &[TrackingMediaReference]) -> SimklMutationReceipt {
    let payload = payload(&response.body);
    let result = to_tracking_mutation_result(&payload, candidates.len());
    let mut unmatched = candidates.to_vec();
    let mut accepted = Vec::new();
    if let Some(added) = object_value(&payload, "added") {
        for (bucket, value) in added {
            let expected_movie = bucket == "movies";
            for element in array(value).iter().filter_map(Value::as_object) {
                let Some(status) = string_value(element, "to").and_then(|s| to_list_status(&s)) else { continue };
                let response_media = to_response_media(element);
                let anime_type = string_value(element, "anime_type");
                let resolved_media_type = if anime_type.is_some() {
                    Some(SimklMediaType::Anime)
                } else {
                    string_value(element, "type").and_then(|t| to_media_type(&t))
                };
                let index = unmatched.iter().position(|c| {
                    (c.kind == TrackingMediaKind::Movie) == expected_movie && matches_target(&response_media, &to_simkl_media(c))
                });
                if let Some(index) = index {
                    accepted.push(SimklResolvedListMutation {
                        request: unmatched.remove(index),
                        status,
                        response_media,
                        resolved_media_type,
                        anime_type,
                    });
                }
            }
        }
    }
    let requires_reconciliation = accepted.len() + (result.not_found_count.max(0) as usize) < candidates.len();
    SimklMutationReceipt { result, mutation: SimklCommittedMutation::MoveToList(accepted), requires_reconciliation }
}

struct HistoryStatus {
    target: SimklMedia,
    status: Option<SimklListStatus>,
    media_type: Option<SimklMediaType>,
    anime_type: Option<String>,
}

pub fn to_history_mutation_receipt(response: &SimklApiResponse, candidates: &[TrackingHistoryItem]) -> SimklMutationReceipt {
    let payload = payload(&response.body);
    let result = to_tracking_mutation_result(&payload, candidates.len());
    let not_found = not_found_targets(&payload);
    let statuses = history_statuses(&payload);
    let matches = |target: &SimklMedia, media: &TrackingMediaReference| matches_target(target, &to_simkl_media(media));
    let accepted: Vec<SimklResolvedHistoryMutation> = candidates
        .iter()
        .filter(|c| !not_found.iter().any(|t| matches(t, &c.media)))
        .map(|candidate| {
            let status = statuses.iter().find(|r| matches(&r.target, &candidate.media));
            SimklResolvedHistoryMutation {
                request: candidate.clone(),
                status: status.and_then(|s| s.status),
                media_type: status.and_then(|s| s.media_type),
                anime_type: status.and_then(|s| s.anime_type.clone()),
            }
        })
        .collect();
    let requires_reconciliation = accepted.iter().any(|r| {
        r.status.is_none() || r.request.media.kind != TrackingMediaKind::Movie && r.request.media.episode.is_none()
    });
    SimklMutationReceipt { result, mutation: SimklCommittedMutation::AddToHistory(accepted), requires_reconciliation }
}

pub fn to_history_removal_receipt(response: &SimklApiResponse, candidates: &[TrackingMediaReference]) -> SimklMutationReceipt {
    let payload = payload(&response.body);
    let result = to_tracking_mutation_result(&payload, candidates.len());
    let not_found = not_found_targets(&payload);
    let accepted: Vec<_> = candidates
        .iter()
        .filter(|c| !not_found.iter().any(|t| matches_target(t, &to_simkl_media(c))))
        .cloned()
        .collect();
    let requires_reconciliation = accepted.iter().any(|c| c.kind != TrackingMediaKind::Movie && c.episode.is_some());
    SimklMutationReceipt { result, mutation: SimklCommittedMutation::RemoveFromHistory(accepted), requires_reconciliation }
}

fn to_tracking_mutation_result(payload: &Object, attempted: usize) -> TrackingMutationResult {
    let not_found_count = object_value(payload, "not_found").map_or(0, |o| o.values().map(|v| array(v).len()).sum::<usize>());
    TrackingMutationResult {
        attempted_count: attempted as i32,
        not_found_count: not_found_count as i32,
        resolutions: object_value(payload, "added").map(to_mutation_resolutions).unwrap_or_default(),
    }
}

fn not_found_targets(payload: &Object) -> Vec<SimklMedia> {
    object_value(payload, "not_found")
        .map(|o| o.values().flat_map(|v| array(v).iter().filter_map(Value::as_object).map(to_response_media)).collect())
        .unwrap_or_default()
}

fn history_statuses(payload: &Object) -> Vec<HistoryStatus> {
    let Some(statuses) = object_value(payload, "added").and_then(|a| a.get("statuses")) else { return Vec::new() };
    array(statuses)
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|item| {
            let request = object_value(item, "request")?;
            let response = object_value(item, "response")?;
            Some(HistoryStatus {
                target: to_response_media(request),
                status: string_value(response, "status").and_then(|s| to_list_status(&s)),
                media_type: string_value(response, "simkl_type").and_then(|t| to_media_type(&t)),
                anime_type: string_value(response, "anime_type"),
            })
        })
        .collect()
}

fn to_mutation_resolutions(added: &Object) -> Vec<TrackingMutationResolution> {
    let history: Vec<_> = added
        .get("statuses")
        .map(array)
        .unwrap_or(&[])
        .iter()
        .filter_map(|e| e.get("response").and_then(Value::as_object))
        .filter_map(|r| to_mutation_resolution(r, "status", None))
        .collect();
    if !history.is_empty() {
        return history;
    }
    added
        .iter()
        .flat_map(|(bucket, value)| {
            array(value)
                .iter()
                .filter_map(Value::as_object)
                .filter_map(move |e| to_mutation_resolution(e, "to", to_tracking_kind(bucket)))
        })
        .collect()
}

fn to_mutation_resolution(object: &Object, status_key: &str, fallback: Option<TrackingMediaKind>) -> Option<TrackingMutationResolution> {
    let status = TrackingListStatus::from_wire_value(string_value(object, status_key).as_deref());
    let media_kind = string_value(object, "simkl_type")
        .and_then(|t| to_tracking_kind(&t))
        .or_else(|| string_value(object, "type").and_then(|t| to_tracking_kind(&t)))
        .or(fallback);
    let provider_subtype = string_value(object, "anime_type");
    if status.is_none() && media_kind.is_none() && provider_subtype.is_none() {
        return None;
    }
    Some(TrackingMutationResolution { list_status: status, media_kind, provider_subtype })
}

fn to_list_status(value: &str) -> Option<SimklListStatus> {
    let value = value.to_lowercase();
    SimklListStatus::ENTRIES.into_iter().find(|s| s.api_value() == value)
}

fn to_media_type(value: &str) -> Option<SimklMediaType> {
    match value.to_lowercase().as_str() {
        "movie" | "movies" => Some(SimklMediaType::Movies),
        "anime" => Some(SimklMediaType::Anime),
        "tv" | "show" | "shows" => Some(SimklMediaType::Shows),
        _ => None,
    }
}

fn to_tracking_kind(value: &str) -> Option<TrackingMediaKind> {
    match value.to_lowercase().as_str() {
        "movie" | "movies" => Some(TrackingMediaKind::Movie),
        "anime" => Some(TrackingMediaKind::Anime),
        "tv" | "show" | "shows" => Some(TrackingMediaKind::Show),
        _ => None,
    }
}
