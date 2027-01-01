# library

Evidence: `blood check` clean; `blood test engine/library` from `blood/` (native), 43 pass. `--engine vm`: 42 pass, 1 refused (needs the native engine).

| Rust file | Blood file | State |
| --- | --- | --- |
| data_use_preset.rs | data_use_preset.blood | done |
| download_filter_models.rs | download_filter_models.blood | rules done; takes a `QualityStream` (text, known size, downloadable), and the adapter from `StreamItem` and `download_stream_filter` over add-on groups are not written |
| download_filter_settings_repository.rs | download_filter_settings_repository.blood | done except a caller's own default rules and the first-load copy from an older rule set (`load_legacy`); the profile number is a parameter |
| library_models.rs | library_models.blood | done |
| library_display_settings.rs | library_display_settings.blood, bridge.blood | done |
| library_local_state.rs | library_local_state.blood | done; an upload job is an id, and the caller cancels the one handed back |
| library_sync.rs | library_sync.blood, library_service.blood | done |
| library_repository.rs | library_service.blood, library_watched.blood | local and Nuvio Sync library done; tracking-provider libraries, list membership and add-on library events are not |
| cloud_library_models.rs | cloud_library_models.blood | done (provider and UI state in cloud_library_state.blood) |
| cloud_library_repository.rs | cloud_library_items.blood, cloud_library_state.blood, cloud_library_service.blood | done (Torbox, Premiumize, refresh, playback address); a refresh answers when finished instead of first sending a loading state |
| downloads_models.rs | downloads_models.blood | done; watch status takes the progress entry; the subtitle request type is repeated here until player_settings has it |
| downloads_repository.rs | downloads_repository.blood | saved form, file names, link checks and how transfer reports change an item done; the service, transfers, file removal and subtitle jobs are not |
| downloads_platform_downloader.rs | - | not ported |
| download_subtitles.rs | - | not ported |
| download_quality_options_loader.rs | - | not ported |
| library_extras_bridge.rs | bridge.blood | `library.extras/setLayout/setSort/snapshot/remove` done; `cloud.snapshot/refresh` done; `library.add` (needs metadata service) is not |
| downloads_bridge.rs | - | not ported |

Notes
- `package.blood` gained the `regex` dependency.
- Tests are ported for what is ported; the Rust tests of the unported services are not.
