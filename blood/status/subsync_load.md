# subsync_load

Evidence: `blood check` clean; `blood test engine/subsync_load/*_tests.blood` 33 of the 67 shared auto-sync tests, all passing (native).

| Rust file | Blood file | Tests | State |
|---|---|---|---|
| auto_sync_subtitle_cue_parser.rs | same name; subtitle_sync_cue, text_scan | yes | ported |
| auto_sync_subtitle_text_retimer.rs | same name | yes | ported |
| subtitle_charset_detector.rs | same name; legacy_decode, charset_tables (generated) | yes | ported |
| mp4_subtitle_sample_tables.rs | same name | through loader tests | ported |
| auto_sync_platform.rs | same name | yes | ported |
| auto_sync_subtitle_http.rs | same name | yes | ported |
| auto_sync_synced_label.rs | same name | yes | ported |
| auto_sync_preferences_repository.rs | same name | yes | ported |
| embedded_subtitle_timeline_loader.rs | same name; matroska_subtitle_index | yes | ported, see below |
| mod.rs (Service) | in `subsync_auto/service.blood`, preferences in `player_settings` | service_tests | ported |

Differences from Rust:
- No loader `prefetch`: Rust loads the video's index beside the subtitle download; here one thread does both in turn.
- Two loads of the same file at once both run (Rust joins them).
- A panic while parsing is not caught and cached as "no index".
- Subtitle downloads do not offer gzip.
- The preferences take the profile id from the caller and have no change listeners.
- `SubtitleSyncCue` lives here (Rust: player_settings), with a private copy of the TTML offset time parser.
- The Kotlin cancellation checks are left out.
- Loader tests answer range requests from memory instead of a local server.
