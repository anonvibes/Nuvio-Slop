//! SimklMutationReceipt.kt.
use serde_json::{Map, Value};

use crate::tracking::tracking_media::{TrackingMediaKind, TrackingMediaReference};
use crate::tracking::tracking_writes::{TrackingHistoryItem, TrackingListStatus, TrackingMutationResolution, TrackingMutationResult};

use super::simkl_api_client::SimklApiResponse;
use super::simkl_scrobble_reconciliation::matches_target;
use super::simkl_scrobble_result::to_simkl_media;
use super::simkl_sync_models::{SimklListStatus, SimklMedia, SimklMediaType};
pub use super::simkl_sync_models::id_value as string_value;

pub struct SimklMutationReceipt {
    pub result: TrackingMutationResult,
    pub mutation: SimklCommittedMutation,
    pub requires_reconciliation: bool,
}

pub enum SimklCommittedMutation {
    MoveToList(Vec<SimklResolvedListMutation>),
    AddToHistory(Vec<SimklResolvedHistoryMutation>),
    /// With a rewatch id, only that session loses the episodes; the original watch stays.
    RemoveFromHistory(Vec<TrackingMediaReference>, Option<i64>),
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
    let mut result = to_tracking_mutation_result(&payload, candidates.len());
    result.added_count = object_value(&payload, "added").and_then(|a| int_value(a, "episodes")).unwrap_or(0);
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
        r.status.is_none() || r.request.media.kind != TrackingMediaKind::Movie
    });
    SimklMutationReceipt { result, mutation: SimklCommittedMutation::AddToHistory(accepted), requires_reconciliation }
}

pub fn to_history_removal_receipt(
    response: &SimklApiResponse,
    candidates: &[TrackingMediaReference],
    rewatch_id: Option<i64>,
) -> SimklMutationReceipt {
    let payload = payload(&response.body);
    let result = to_tracking_mutation_result(&payload, candidates.len());
    let not_found = not_found_targets(&payload);
    let accepted: Vec<_> = candidates
        .iter()
        .filter(|c| !not_found.iter().any(|t| matches_target(t, &to_simkl_media(c))))
        .cloned()
        .collect();
    let requires_reconciliation = accepted.iter().any(|c| c.kind != TrackingMediaKind::Movie && c.episode.is_some());
    SimklMutationReceipt { result, mutation: SimklCommittedMutation::RemoveFromHistory(accepted, rewatch_id), requires_reconciliation }
}

fn to_tracking_mutation_result(payload: &Object, attempted: usize) -> TrackingMutationResult {
    let not_found_count = object_value(payload, "not_found").map_or(0, |o| o.values().map(|v| array(v).len()).sum::<usize>());
    TrackingMutationResult {
        attempted_count: attempted as i32,
        not_found_count: not_found_count as i32,
        added_count: 0,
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
        .filter_map(|r| to_mutation_resolution(r, "status"))
        .collect();
    if !history.is_empty() {
        return history;
    }
    added
        .values()
        .flat_map(|value| {
            array(value)
                .iter()
                .filter_map(Value::as_object)
                .filter_map(|e| to_mutation_resolution(e, "to"))
        })
        .collect()
}

fn to_mutation_resolution(object: &Object, status_key: &str) -> Option<TrackingMutationResolution> {
    let list_status = TrackingListStatus::from_wire_value(string_value(object, status_key).as_deref());
    let rewatch_status = string_value(object, "rewatch_status");
    if list_status.is_none() && rewatch_status.is_none() {
        return None;
    }
    Some(TrackingMutationResolution { list_status, rewatch_status })
}

fn to_list_status(value: &str) -> Option<SimklListStatus> {
    let value = value.to_lowercase();
    SimklListStatus::ENTRIES.into_iter().find(|s| s.wire_value() == value)
}

fn to_media_type(value: &str) -> Option<SimklMediaType> {
    match value.to_lowercase().as_str() {
        "movie" | "movies" => Some(SimklMediaType::Movies),
        "anime" => Some(SimklMediaType::Anime),
        "tv" | "show" | "shows" => Some(SimklMediaType::Shows),
        _ => None,
    }
}
