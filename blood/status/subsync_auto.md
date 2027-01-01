# subsync_auto

Evidence: `blood check` clean; `blood test engine/subsync_load/*_tests.blood engine/subsync_auto/*_tests.blood` 67/67 (native).
The heavy retimer and search cases exceed the VM step budget, so `--engine vm` refuses them.

| Rust file | Blood file | Tests | State |
|---|---|---|---|
| auto_sync_sdh_cue_filter.rs | same name | yes | ported |
| auto_sync_ass_dialogue_filter.rs | same name | yes | ported |
| auto_sync_timeline_retime.rs | same name; activity, delay_only, timeline_dp, activity_discovery, sparse_target, timeline_finalize, retime_models | yes | ported |
| auto_sync_timeline_time_mapper.rs | same name | yes | ported |
| auto_sync_reference_consistency.rs | same name | yes | ported |
| auto_sync_no_fit_tracker.rs | same name | yes | ported |
| auto_sync_player_contracts.rs | same name | through search | ported (no applied listener) |
| auto_sync_run_policy.rs | same name | yes | ported |
| auto_sync_delay_preflight.rs | same name | through search | ported |
| automatic_subtitle_sync.rs | automatic_subtitle_sync, reference_ranking, automatic_subtitle_sync_types | yes | ported, see below |
| auto_sync_mpv_coordinator.rs | auto_sync_mpv_platform | yes | file writing only |
| mod.rs (Service) | none | none | not ported |

Not ported:
- The mpv coordinator and engine controller: they wrap the native player controller and the audio fallback,
  which have no Blood port yet.
- Nothing is wired into `App`.

Differences from Rust:
- Downloads and pair matching run one at a time (Rust: 6 and 2), in the same priority order. No cancellation.
- The search returns its outcome instead of calling a listener; the list of other subtitles is a trait.
- Prepared references are rebuilt for each search (Rust caches two videos and warms them on prefetch).
- `dp_ms` timing is replaced by a pass count; scaled activity timelines are not cached.
- `tests.rs` cases not ported: external SDH end to end, ASS fansub end to end, the request count of the tail scan.
