# library

Evidence: `blood check .` clean; `blood test library` (native), 49 pass against stand-in servers.

| Rust file | Blood file | State |
| --- | --- | --- |
| data_use_preset.rs | data_use_preset.blood | done |
| download_filter_models.rs | download_filter_models.blood | rules done; `actions_bridge.blood` builds the `QualityStream`s for quality choices; `download_stream_filter` over add-on groups is not written |
| download_filter_settings_repository.rs | download_filter_settings_repository.blood | done except a caller's own default rules and the first-load copy from an older rule set (`load_legacy`); the profile number is a parameter |
| library_models.rs | library_models.blood | done |
| library_display_settings.rs | library_display_settings.blood, bridge.blood | done |
| library_local_state.rs | library_local_state.blood | done; an upload job is an id, and the caller cancels the one handed back |
| library_sync.rs | library_sync.blood, library_service.blood | done |
| library_repository.rs | library_service.blood, library_watched.blood | local, Nuvio Sync and MDBList library done; the Simkl library, list membership and add-on library events are not |
| cloud_library_models.rs | cloud_library_models.blood | done (provider and UI state in cloud_library_state.blood) |
| cloud_library_repository.rs | cloud_library_items.blood, cloud_library_state.blood, cloud_library_service.blood | done (Torbox, Premiumize, refresh, playback address); a refresh answers when finished instead of first sending a loading state |
| downloads_models.rs | downloads_models.blood | done; watch status takes the progress entry; has its own stored subtitle request type |
| downloads_repository.rs | downloads_repository.blood, downloads_service.blood | done (list, enqueue, pause, resume, remove, subtitle saving) |
| downloads_platform_downloader.rs | downloads_service.blood | transfers done (resume, ranges, redirects, retries); opening the folder is not |
| download_subtitles.rs | download_subtitles.blood | done; saved one download at a time, Rust does two |
| download_quality_options_loader.rs | actions_bridge.blood | done |
| library_extras_bridge.rs | bridge.blood | `library.extras/setLayout/setSort/snapshot/remove` done; `cloud.snapshot/refresh` done; `library.add` done |
| downloads_bridge.rs | downloads_bridge.blood | `downloads.*`, filter settings and the "downloads" topic done |

Notes
- `package.blood` gained the `regex` dependency.
- Tests are ported for what is ported; the Rust tests of the unported services are not.

Downloads, what differs or is missing:
- At most 3 downloads run at once (threads added in `bridge/server.blood`); Rust runs them all.
- `downloads.enqueue/qualityOptions/startQuality/play` and `cloud.play` are in `actions_bridge.blood`
  (tests `download_actions_routes_tests.blood`). Playing was only checked up to its refusals: a real start
  needs the Windows player, which no test runs. A played download gets its saved subtitles.
- Custom posters are not applied.
- `downloads.openFolder` answers PLATFORM_UNAVAILABLE. The start, play and list actions follow the Kids rules.
- A failed transfer's retry count restarts when the engine restarts, as in Rust.
- The account area should call `app.library.downloads.clear_local_state()` on sign-out, and
  `ensure_loaded` on a profile change to stop the other profile's transfers at once.

Status lists (`library.setStatus`, `library_status.blood`): statuses follow watch history when a screen reads the
library or a watched mark changes (Rust watches continuously with a 1.5 s pause), and an automatic move is uploaded
with the next library push. Nuvio Sync with statuses was only tried against stand-in servers.
