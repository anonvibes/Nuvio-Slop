# watch

Evidence: `blood check` clean; `blood test engine/watch` from `blood/` (native), 46 pass. `--engine vm`: 41 pass, 5 refused (clock and file system need the native engine).

| Rust file | Blood file | State |
| --- | --- | --- |
| watching_domain.rs | watching_domain.blood | done |
| release_date.rs | release_date.blood | labels done (English) |
| watch_progress_models.rs | watch_progress_models.blood | done (`WatchProgressUiState` is in watch_progress_ui_state.blood) |
| stored_watched_payload.rs | stored_watched_payload.blood | done |
| watched_models.rs | watched_models.blood | done |
| watch_progress_metadata_projection.rs | watch_progress_metadata_projection.blood | key, enrich and "needs metadata" done; the overlay is not |
| continue_watching.rs | continue_watching.blood | preferences, enrichment cache, release alerts, today and the resume prompt's saved state done; `consume_resume_prompt`'s lookup of the item to offer is not |
| watch_progress_repository.rs | watch_progress_repository.blood, progress_service.blood | rules, and the Nuvio Sync service (load, save, record, remove, delta and full pull, push) done; tracking-provider source and add-on metadata filling are not |
| watched_repository.rs | watched_repository.blood, watched_service.blood | rules and the Nuvio Sync service done; tracking-provider source, add-on watched events and series reconciliation are not |
| sync.rs | sync.blood, sync_adapters.blood | done for Nuvio Sync |
| watching_actions.rs | watching_actions.blood | done except what is listed below |
| watch_progress_source_coordinator.rs | - | not ported |
| bridge.rs, mod.rs | bridge.blood | `watched.snapshot`, `setSort`, `loadMore`, `artwork` and the "watched" snapshot done (`artwork` looks titles up one after another before replying; the full Watched catalog page is not resent); offline retry loop is not |

Notes
- The profile number comes from the saved profile list. The account area should call `nuvio.watch.pull_all` and `nuvio.library.pull_all` after sign-in or a profile change; nothing calls them yet.
- Server calls happen on the calling thread (Rust starts them in the background); saves are immediate.
- Playback does not call `ProgressService.record_playback` yet, and finishing a title does not mark it watched.
- `details.watched.*` (`content/details_watched_bridge.blood`, tests `watched_routes_tests.blood`): history changes
  send "watched", "homeWatched" and "home". Missing: add-on "watched" events, Simkl/MDBList history writes and
  reads, the Simkl anime fallback, and sending "homeWatched" for changes made elsewhere (playback, sync).
- Only a few Rust service tests are mirrored.
