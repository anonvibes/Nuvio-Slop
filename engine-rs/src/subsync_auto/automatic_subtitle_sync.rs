//! Kotlin `AutomaticSubtitleSync.kt` (`object AutomaticSubtitleSync` -> `app.subsync_auto.automatic_subtitle_sync`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use crate::core::Core;
use crate::player_settings::SubtitleSyncCue;
use crate::subsync_load::{AutoSyncTrackFlags, IndexedEmbeddedTimeline};

use super::{AutoSyncSubtitleCandidate, AutoSyncTimelineRetimeResult, AutoSyncTimelineRetimer, PreparedActivity};

const HTTP_429_RETRY_DELAY_MS: u64 = 900;
const SUBTITLE_DOWNLOAD_TIMEOUT_MS: u64 = 15_000;
const MAX_SUBTITLE_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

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
    core: Arc<Core>,
}

/// Kotlin `preparedReferenceActivity` (the cache is passed `&mut`, so the Kotlin lock is implied).
pub(crate) fn prepared_reference_activity_impl(
    track: &ReferenceTrack,
    cache: &mut HashMap<String, Option<Arc<PreparedActivity>>>,
) -> Option<Arc<PreparedActivity>> {
    if let Some(hit) = cache.get(&track.key) {
        return hit.clone();
    }
    let built = AutoSyncTimelineRetimer::prepare_unit_activity(&track.cues).map(Arc::new);
    cache.insert(track.key.clone(), built.clone());
    built
}

pub(crate) fn is_sdh_reference_track_impl(track: &ReferenceTrack) -> bool {
    if (track.role_flags & AutoSyncTrackFlags::ROLE_FLAG_DESCRIBES_MUSIC_AND_SOUND) != 0 {
        return true;
    }
    let label = track.label.clone().unwrap_or_default().to_lowercase();
    label.contains("sdh")
        || label.contains("shd")
        || label.contains("hoh")
        || label.contains("hearing impaired")
        || label.contains("hearing-impaired")
        || label.contains("closed caption")
}

#[allow(dead_code)]
pub(crate) fn is_forced_reference_track(track: &ReferenceTrack) -> bool {
    if (track.selection_flags & AutoSyncTrackFlags::SELECTION_FLAG_FORCED) != 0 {
        return true;
    }
    let label = track.label.clone().unwrap_or_default().to_lowercase();
    label.contains("forced") || label.contains("foreign only") || label.contains("signs only") || label.contains("songs only")
}

#[allow(dead_code)]
pub(crate) fn is_commentary_reference_track(track: &ReferenceTrack) -> bool {
    if (track.role_flags & AutoSyncTrackFlags::ROLE_FLAG_COMMENTARY) != 0 {
        return true;
    }
    track.label.clone().unwrap_or_default().to_lowercase().contains("commentary")
}

#[allow(dead_code)]
pub(crate) fn is_descriptive_reference_track(track: &ReferenceTrack) -> bool {
    if (track.role_flags & AutoSyncTrackFlags::ROLE_FLAG_DESCRIBES_VIDEO) != 0 {
        return true;
    }
    let label = track.label.clone().unwrap_or_default().to_lowercase();
    label.contains("audio description") || label.contains("descriptive subtitle")
}

#[allow(dead_code)]
pub(crate) fn reference_span_ms(cues: &[SubtitleSyncCue]) -> i64 {
    if cues.len() < 2 {
        0
    } else {
        cues[cues.len() - 1].end_time_ms - cues[0].start_time_ms
    }
}

struct SubtitleResponse {
    status: u16,
    body: String,
}

fn validated_subtitle_body(response: SubtitleResponse) -> anyhow::Result<String> {
    if !(200..=299).contains(&response.status) {
        anyhow::bail!("subtitle HTTP {}", response.status);
    }
    if response.body.ends_with("\n...[truncated]") {
        anyhow::bail!("subtitle response exceeded {} bytes", MAX_SUBTITLE_RESPONSE_BYTES);
    }
    if response.body.trim().is_empty() {
        anyhow::bail!("empty subtitle response");
    }
    Ok(response.body)
}

impl AutomaticSubtitleSync {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub async fn warm_indexed_references(&self, indexed_timeline: &IndexedEmbeddedTimeline) {
        let _ = indexed_timeline;
        todo!("AutomaticSubtitleSync.kt:warmIndexedReferences (prepareIndexedReferences, filterOutliersAndDeduplicate, preparedIndexedRef cache)")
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
        todo!("AutomaticSubtitleSync.kt:findTimelineRetime (scheduler, loadSelectedSubtitle, evaluatePair, reference ranking, checkpoints)")
    }

    /// Kotlin `synchronized(referenceActivityLock)` around the cache.
    pub fn prepared_reference_activity(
        &self,
        track: &ReferenceTrack,
        cache: &mut HashMap<String, Option<Arc<PreparedActivity>>>,
    ) -> Option<Arc<PreparedActivity>> {
        prepared_reference_activity_impl(track, cache)
    }

    pub async fn download_subtitle_body(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
        language_hint: Option<&str>,
    ) -> anyhow::Result<String> {
        let first = self.request_subtitle(url, headers, language_hint).await?;
        if first.status == 429 {
            tokio::time::sleep(Duration::from_millis(HTTP_429_RETRY_DELAY_MS)).await;
            return validated_subtitle_body(self.request_subtitle(url, headers, language_hint).await?);
        }
        validated_subtitle_body(first)
    }

    async fn request_subtitle(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
        language_hint: Option<&str>,
    ) -> anyhow::Result<SubtitleResponse> {
        // Kotlin `mapOf("Accept" to "*/*") + headers`: the caller's headers win.
        let mut request_headers: HashMap<String, String> = HashMap::new();
        request_headers.insert("Accept".into(), "*/*".into());
        for (k, v) in headers {
            request_headers.insert(k.clone(), v.clone());
        }
        let app = self.core.app();
        let response = tokio::time::timeout(
            Duration::from_millis(SUBTITLE_DOWNLOAD_TIMEOUT_MS),
            app.subsync_load.auto_sync_subtitle_http.get(url, &request_headers, MAX_SUBTITLE_RESPONSE_BYTES, language_hint),
        )
        .await
        .map_err(|_| anyhow::anyhow!("subtitle request timed out after {}ms", SUBTITLE_DOWNLOAD_TIMEOUT_MS))??;
        Ok(SubtitleResponse { status: response.status, body: response.body })
    }

    pub fn is_sdh_reference_track(&self, track: &ReferenceTrack) -> bool {
        is_sdh_reference_track_impl(track)
    }
}
