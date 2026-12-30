//! Area `subsync_auto`: automatic subtitle sync (Kotlin `features/autosync`, the analysis half).
//! See engine-rs/PORTING.md before adding code here.
//! Stage 1: interfaces only; bodies are `todo!()`.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod auto_sync_ass_dialogue_filter;
pub mod auto_sync_delay_preflight;
pub mod auto_sync_mpv_coordinator;
pub mod auto_sync_no_fit_tracker;
pub mod auto_sync_player_contracts;
pub mod auto_sync_reference_consistency;
pub mod auto_sync_run_policy;
pub mod auto_sync_sdh_cue_filter;
pub mod auto_sync_timeline_retime;
pub mod auto_sync_timeline_time_mapper;
pub mod automatic_subtitle_sync;

pub use auto_sync_ass_dialogue_filter::AutoSyncAssDialogueFilter;
pub use auto_sync_delay_preflight::AutoSyncDelayPreflight;
pub use auto_sync_mpv_coordinator::{
    retimed_subtitle_extension, AutoSyncMpvAudioFallback, AutoSyncMpvCoordinator, AutoSyncMpvPlatform,
    DesktopAutoSyncMpvPlatform, LIBMPV_AUTOSYNC_FILE_PREFIX,
};
pub use auto_sync_no_fit_tracker::AutoSyncNoFitTracker;
pub use auto_sync_player_contracts::{AppliedListener, AutoSyncPlayerController, AutoSyncSubtitleCandidate};
pub use auto_sync_reference_consistency::AutoSyncReferenceConsistency;
pub use auto_sync_run_policy::{decide_auto_sync_start, AutoSyncCandidateScope, AutoSyncStartAction};
pub use auto_sync_sdh_cue_filter::AutoSyncSdhCueFilter;
pub use auto_sync_timeline_retime::{
    prefer_tighter_fit_on_disagreement, ActivityCandidate, ActivityTimeline, AutoSyncCueGroup,
    AutoSyncDelayOnlyAlignment, AutoSyncRetimePhaseTimings, AutoSyncRetimedCue, AutoSyncTimelineRetimeResult,
    AutoSyncTimelineRetimer, DelayOnlySearchEvidence, DelayOnlySearchSeed, PreparedActivity,
};
pub use auto_sync_timeline_time_mapper::{AutoSyncTimelineTimeMapper, SubtitleTimeMapping};
pub use automatic_subtitle_sync::{
    AutoSyncAnalysisOutcome, AutoSyncResolvedTimeline, AutomaticSubtitleSync, ReferenceTrack,
};

/// Kotlin throws `CancellationException` from a `cancellationCheck`; here it returns `Err`.
pub type CancellationCheck<'a> = Option<&'a (dyn Fn() -> anyhow::Result<()> + Send + Sync)>;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    /// Kotlin `object AutomaticSubtitleSync` (reference caches, the search itself).
    pub automatic_subtitle_sync: Arc<AutomaticSubtitleSync>,
    /// Kotlin `object DesktopAutoSyncMpvPlatform` (writes retimed files to `<cache>/subtitles`).
    pub desktop_auto_sync_mpv_platform: Arc<DesktopAutoSyncMpvPlatform>,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            automatic_subtitle_sync: Arc::new(AutomaticSubtitleSync::new(core.clone())),
            desktop_auto_sync_mpv_platform: Arc::new(DesktopAutoSyncMpvPlatform::new(core.clone())),
            core,
        }
    }
}

/// Called once at startup. This area has no bridge methods or topics of its own (the player
/// runtime and the playback settings bridge drive it).
pub fn register(_app: &Arc<App>, _bridge: &Bridge) {}
