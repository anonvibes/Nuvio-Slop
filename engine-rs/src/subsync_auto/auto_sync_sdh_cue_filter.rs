//! Kotlin `AutoSyncSdhCueFilter.kt` (stateless).

use crate::player_settings::SubtitleSyncCue;

pub struct AutoSyncSdhCueFilter;

impl AutoSyncSdhCueFilter {
    pub fn dialogue_cues(cues: &[SubtitleSyncCue]) -> Vec<SubtitleSyncCue> {
        let _ = cues;
        todo!()
    }
    pub fn is_pure_sdh_cue_text(text: &str) -> bool {
        let _ = text;
        todo!()
    }
}
