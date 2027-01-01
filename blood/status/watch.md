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
| watch_progress_repository.rs | watch_progress_repository.blood | stored form, keys, freshness, continue-watching and merge rules done; the repository service, delta application and metadata retry are not |
| watched_repository.rs | watched_repository.blood | snapshot merge, push acknowledgement and delta rules done; loading, saving, publishing, provider sources and sync are not |
| sync.rs | sync.blood | progress and watched records only; the sync adapters are not |
| watching_actions.rs | - | not ported |
| watch_progress_source_coordinator.rs | - | not ported |
| bridge.rs, mod.rs | - | not ported (no bridge methods, nothing added to `app.blood` or `routes.blood`) |

Notes
- Repositories take the storage and the profile number as parameters; nothing is wired to the account area.
- Of the Rust tests for the unported services, none are ported.
