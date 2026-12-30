//! Kotlin `AutoSyncAssDialogueFilter.kt` (stateless).

use std::collections::HashSet;

use crate::player_settings::SubtitleSyncCue;

pub struct AutoSyncAssDialogueFilter;

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub name: String,
    pub alignment: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub start_time_ms: i64,
    pub end_time_ms: i64,
    pub style: String,
    pub name: String,
    pub effect: String,
    pub raw_text: String,
}

impl AutoSyncAssDialogueFilter {
    pub fn dialogue_events(events: &[Event], styles: &[Style]) -> Vec<Event> {
        let _ = (events, styles);
        todo!()
    }
    pub fn indexed_dialogue_cues(cues: &[SubtitleSyncCue], estimated_end_starts_ms: &HashSet<i64>) -> Vec<SubtitleSyncCue> {
        let _ = (cues, estimated_end_starts_ms);
        todo!()
    }
    pub fn has_typeset_tag(raw_text: &str) -> bool {
        let _ = raw_text;
        todo!()
    }
}
