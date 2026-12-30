//! Kotlin `AutomaticSubtitleSync.kt` (`object AutomaticSubtitleSync` -> `app.subsync_auto.automatic_subtitle_sync`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::core::Core;
use crate::player_settings::SubtitleSyncCue;
use crate::subsync_load::IndexedEmbeddedTimeline;

use super::{AutoSyncSubtitleCandidate, AutoSyncTimelineRetimeResult, PreparedActivity};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutoSyncAnalysisOutcome {
    SubtitleUnavailable,
    NoSubtitleTracks,
    NoUsableReference,
    /// The selected subtitle clearly fits none of the video's references.
    NoFit,
    /// No confident match, but nothing shows that the selected subtitle does not fit.
    Inconclusive,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoSyncResolvedTimeline {
    pub subtitle_url: String,
    pub subtitle_headers: HashMap<String, String>,
    pub subtitle_body: Option<String>,
    pub timeline: AutoSyncTimelineRetimeResult,
}

/// Kotlin defaults: label None, selection_flags 0, role_flags 0, generation 0, estimated_end_starts_ms empty.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceTrack {
    pub key: String,
    pub language: Option<String>,
    pub cues: Vec<SubtitleSyncCue>,
    pub label: Option<String>,
    pub selection_flags: i32,
    pub role_flags: i32,
    pub generation: i64,
    pub estimated_end_starts_ms: HashSet<i64>,
}

pub type AlternativeSubtitlesProvider = Arc<dyn Fn() -> Vec<AutoSyncSubtitleCandidate> + Send + Sync>;
pub type AnalysisOutcomeListener = Arc<dyn Fn(AutoSyncAnalysisOutcome) + Send + Sync>;

pub struct AutomaticSubtitleSync {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl AutomaticSubtitleSync {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub async fn warm_indexed_references(&self, indexed_timeline: &IndexedEmbeddedTimeline) {
        let _ = indexed_timeline;
        todo!()
    }

    /// Kotlin defaults: alternative_subtitles empty, provider None, on_analysis_outcome None, source_headers empty.
    #[allow(clippy::too_many_arguments)]
    pub async fn find_timeline_retime(
        &self,
        source_key: &str,
        selected_subtitle_url: &str,
        selected_subtitle_headers: &HashMap<String, String>,
        preferred_language: Option<&str>,
        alternative_subtitles: Vec<AutoSyncSubtitleCandidate>,
        alternative_subtitles_provider: Option<AlternativeSubtitlesProvider>,
        on_analysis_outcome: Option<AnalysisOutcomeListener>,
        source_headers: &HashMap<String, String>,
    ) -> Option<AutoSyncResolvedTimeline> {
        let _ = (source_key, selected_subtitle_url, selected_subtitle_headers, preferred_language,
            alternative_subtitles, alternative_subtitles_provider, on_analysis_outcome, source_headers);
        todo!()
    }

    /// Kotlin `synchronized(referenceActivityLock)` around the cache.
    pub fn prepared_reference_activity(
        &self,
        track: &ReferenceTrack,
        cache: &mut HashMap<String, Option<Arc<PreparedActivity>>>,
    ) -> Option<Arc<PreparedActivity>> {
        let _ = (track, cache);
        todo!()
    }

    pub async fn download_subtitle_body(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
        language_hint: Option<&str>,
    ) -> anyhow::Result<String> {
        let _ = (url, headers, language_hint);
        todo!()
    }

    pub fn is_sdh_reference_track(&self, track: &ReferenceTrack) -> bool {
        let _ = track;
        todo!()
    }
}
