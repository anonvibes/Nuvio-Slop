//! LibraryStatusRules.kt and LibraryStatusTabs.kt: the five status lists of the Nuvio library.

use std::collections::BTreeSet;

use crate::tracking::TrackingListStatus;
use crate::watch::watch_progress_models::WatchProgressEntry;
use crate::watch::watched_models::{watched_item_keys, WatchedItem};

use super::library_models::{LibraryItem, LibrarySection};

pub const STATUS_DEBOUNCE_MS: u64 = 1_500;
const SERIES_TYPES: [&str; 5] = ["series", "tv", "show", "tvshow", "anime"];

#[derive(Clone, Debug, PartialEq)]
pub struct LibraryStatusChange {
    pub content_id: String,
    pub content_type: String,
    pub status: TrackingListStatus,
    pub status_updated_at: i64,
}

fn is_series(r#type: &str) -> bool {
    SERIES_TYPES.contains(&r#type.trim().to_lowercase().as_str())
}

/// Watching and On Hold only make sense for something with episodes.
pub fn status_allowed(status: TrackingListStatus, r#type: &str) -> bool {
    !matches!(status, TrackingListStatus::Watching | TrackingListStatus::OnHold) || is_series(r#type)
}

pub fn status_title(status: TrackingListStatus) -> &'static str {
    match status {
        TrackingListStatus::Watching => "Watching",
        TrackingListStatus::PlanToWatch => "Plan to Watch",
        TrackingListStatus::OnHold => "On Hold",
        TrackingListStatus::Completed => "Completed",
        TrackingListStatus::Dropped => "Dropped",
    }
}

pub fn local_status_sections(items: &[LibraryItem]) -> Vec<LibrarySection> {
    TrackingListStatus::ENTRIES
        .into_iter()
        .filter_map(|status| {
            let listed: Vec<LibraryItem> = items.iter().filter(|i| i.effective_status() == status).cloned().collect();
            (!listed.is_empty()).then(|| LibrarySection {
                r#type: format!("local:status:{}", status.wire_value()),
                display_title: status_title(status).to_string(),
                items: listed,
            })
        })
        .collect()
}

/// The moves that watch history calls for. Only activity newer than the last status change counts.
pub fn library_status_changes(
    items: &[LibraryItem],
    progress: &[WatchProgressEntry],
    watched: &[WatchedItem],
    fully_watched_series_keys: &BTreeSet<String>,
) -> Vec<LibraryStatusChange> {
    items
        .iter()
        .filter_map(|item| {
            let is_movie = item.r#type.eq_ignore_ascii_case("movie");
            if !is_movie && !is_series(&item.r#type) {
                return None;
            }
            let entries = || progress.iter().filter(|e| e.parent_meta_id == item.id);
            let completed_at = watched
                .iter()
                .filter(|w| w.id == item.id)
                .map(|w| w.marked_at_epoch_ms)
                .chain(entries().filter(|e| e.is_effectively_completed()).map(|e| e.last_updated_epoch_ms))
                .max()
                .unwrap_or(0);
            let played_at = entries()
                .filter(|e| {
                    !e.is_effectively_completed()
                        && (e.last_position_ms > 0 || e.normalized_progress_percent().is_some_and(|p| p > 0.0))
                })
                .map(|e| e.last_updated_epoch_ms)
                .max()
                .unwrap_or(0);
            let activity_at = completed_at.max(played_at);
            if activity_at <= 0 {
                return None;
            }
            let fully = watched_item_keys(&item.r#type, &item.id, None, None)
                .iter()
                .any(|k| fully_watched_series_keys.contains(k));
            let target = if is_movie {
                (completed_at >= played_at).then_some(TrackingListStatus::Completed)?
            } else if fully {
                TrackingListStatus::Completed
            } else {
                TrackingListStatus::Watching
            };
            let current = item.effective_status();
            if target == current {
                return None;
            }
            let status_updated_at = if activity_at > item.status_updated_at {
                activity_at
            } else if activity_at == item.status_updated_at
                && current == TrackingListStatus::Watching
                && target == TrackingListStatus::Completed
            {
                activity_at + 1
            } else {
                return None;
            };
            Some(LibraryStatusChange {
                content_id: item.id.clone(),
                content_type: item.r#type.clone(),
                status: target,
                status_updated_at,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::library_models::blank_library_item;

    fn progress(id: &str, position: i64, completed: bool, at: i64) -> WatchProgressEntry {
        serde_json::from_value(serde_json::json!({
            "contentType": "series", "parentMetaId": id, "parentMetaType": "series", "videoId": id, "title": id,
            "lastPositionMs": position, "durationMs": 1_000_000, "lastUpdatedEpochMs": at, "isCompleted": completed
        }))
        .unwrap()
    }

    fn target(r#type: &str, entries: &[WatchProgressEntry], full: &BTreeSet<String>) -> Option<TrackingListStatus> {
        let item = blank_library_item("a", r#type, "A", 1);
        library_status_changes(&[item], entries, &[], full).first().map(|c| c.status)
    }

    #[test]
    fn history_moves_titles_between_lists() {
        use TrackingListStatus::*;
        let none = BTreeSet::new();
        assert_eq!(target("series", &[progress("a", 5_000, false, 10)], &none), Some(Watching));
        assert_eq!(target("series", &[progress("a", 5_000, true, 10)], &none), Some(Watching));
        assert_eq!(target("movie", &[progress("a", 5_000, true, 10)], &none), Some(Completed));
        assert_eq!(target("movie", &[progress("a", 5_000, false, 10)], &none), None);
        let full: BTreeSet<String> = watched_item_keys("series", "a", None, None).into_iter().collect();
        assert_eq!(target("series", &[progress("a", 5_000, true, 10)], &full), Some(Completed));
    }

    #[test]
    fn a_newer_manual_choice_is_left_alone() {
        let mut item = blank_library_item("a", "series", "A", 1);
        item.status = Some(TrackingListStatus::Dropped);
        item.status_updated_at = 20;
        let entries = [progress("a", 5_000, false, 10)];
        assert!(library_status_changes(&[item], &entries, &[], &BTreeSet::new()).is_empty());
    }

    #[test]
    fn watching_and_on_hold_are_for_series_only() {
        assert!(!status_allowed(TrackingListStatus::OnHold, "movie"));
        assert!(status_allowed(TrackingListStatus::OnHold, "anime"));
        assert!(status_allowed(TrackingListStatus::Dropped, "movie"));
    }
}

#[cfg(test)]
mod repository_status_tests {
    use super::*;
    use crate::library::library_models::blank_library_item;
    use crate::testing::test_app;

    #[tokio::test]
    async fn saving_starts_on_plan_to_watch_and_can_be_moved() {
        let app = test_app(None);
        let repo = &app.library.library_repository;
        repo.toggle_saved(blank_library_item("tt1", "movie", "Film", 1), Default::default()).await.unwrap();
        assert_eq!(repo.saved_item("tt1").unwrap().status, Some(TrackingListStatus::PlanToWatch));
        assert!(repo.set_status("tt1", "movie", TrackingListStatus::OnHold).is_err());
        repo.set_status("tt1", "movie", TrackingListStatus::Dropped).unwrap();
        assert_eq!(repo.saved_item("tt1").unwrap().status, Some(TrackingListStatus::Dropped));
        assert_eq!(repo.ui_state.value().sections[0].r#type, "local:status:dropped");
    }
}
