# library

Evidence: `blood check` clean; `blood test engine/library` from `blood/` (native), 41 pass.

| Rust file | Blood file | State |
| --- | --- | --- |
| data_use_preset.rs | data_use_preset.blood | done |
| download_filter_models.rs | download_filter_models.blood | rules done; takes a `QualityStream` (text, known size, downloadable), and the adapter from `StreamItem` and `download_stream_filter` over add-on groups are not written |
| download_filter_settings_repository.rs | download_filter_settings_repository.blood | done; the profile number is a parameter |
| library_models.rs | library_models.blood | done |
| library_display_settings.rs | library_display_settings.blood | sorting and saved form done; the repository is not |
| library_local_state.rs | library_local_state.blood | done; an upload job is an id, and the caller cancels the one handed back |
| library_sync.rs | library_sync.blood | wire form done; paging and server calls are not |
| library_repository.rs | library_sync.blood (`to_library_display_title`), library_watched.blood | the repository service is not |
| cloud_library_models.rs | cloud_library_models.blood | types and posters done; provider state and UI state are not |
| cloud_library_repository.rs | cloud_library_items.blood | Torbox and Premiumize mapping and playback lookup done; provider calls, store, repository, error messages from the answers and `with_resolved_playback_url` are not |
| downloads_models.rs | downloads_models.blood | done; watch status takes the progress entry; the subtitle request type is repeated here until player_settings has it |
| downloads_repository.rs | downloads_repository.blood | saved form, file names, link checks and how transfer reports change an item done; the service, transfers, file removal and subtitle jobs are not |
| downloads_platform_downloader.rs | - | not ported |
| download_subtitles.rs | - | not ported |
| download_quality_options_loader.rs | - | not ported |
| downloads_bridge.rs, library_extras_bridge.rs, mod.rs | - | not ported (no bridge methods) |

Notes
- `package.blood` gained the `regex` dependency.
- Tests are ported for what is ported; the Rust tests of the unported services are not.
