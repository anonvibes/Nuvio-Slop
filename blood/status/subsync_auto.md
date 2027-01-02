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
| auto_sync_mpv_coordinator.rs | auto_sync_mpv_platform, service, `player_runtime/session_subsync.blood` | service_tests, driver_tests | ported, without the audio fallback |
| mod.rs (Service) | service | service_tests | ported |

Not ported:
- The audio fallback (listening to the video when no subtitle track can serve as reference): it needs the
  `audiosync` engines wired to the native libraries.
- Only tried against made-up videos and subtitles; not on Windows with a real player.

Differences from Rust:
- Downloads and pair matching run one at a time (Rust: 6 and 2), in the same priority order, on one thread.
  A cancelled run stops at its next step (Rust aborts at once), so the next run can wait for one download.
- The search returns its outcome instead of calling a listener; the list of other subtitles is a trait.
- Prepared references are rebuilt for each search (Rust caches two videos and warms them on prefetch).
- `dp_ms` timing is replaced by a pass count; scaled activity timelines are not cached.
- `tests.rs` cases not ported: external SDH end to end, ASS fansub end to end, the request count of the tail scan.
