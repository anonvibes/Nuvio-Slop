# player_settings

Evidence: `blood test engine/player_settings` from `blood/` (native), 66 pass (Rust area has 63);
`blood check` clean; `blood build` in `engine/` succeeds. All Blood files are under `engine/player_settings/`.

| Rust file | Blood file | State |
| --- | --- | --- |
| player_language_preferences.rs | player_language_preferences.blood | done; device language from LANG/LC_*, not the Windows API |
| subtitle_audio_models.rs | subtitle_audio_models.blood | done |
| subtitle_appearance.rs | subtitle_appearance.blood | done |
| playback_helpers.rs | playback_helpers.blood | done |
| subtitle_text.rs | subtitle_text.blood | done |
| player_settings_storage.rs | player_settings_storage.blood | done |
| player_track_preference_storage.rs | player_track_preference_storage.blood | done |
| player_settings_repository.rs | player_settings_repository.blood | done; see notes |
| player_track_selection.rs | player_track_selection.blood | done |
| external_player_platform.rs | external_player_platform.blood | done except the file dialog; the registry lookup is `external_player_system.blood` |
| external_playback.rs | external_playback.blood | decisions; reading the players and saving is `player_runtime/external_follow.blood` and `external_link.blood` |
| subtitle_repository.rs | subtitle_repository.blood | done except reading the installed add-ons (passed in); the caller passes the add-ons; the player runs it on its job thread |
| subtitle_fonts.rs | subtitle_fonts.blood | done |
| player_live_stats.rs | player_live_stats.blood | done |
| playback_settings_bridge.rs | bridge.blood, service.blood | partly, see below |
| mod.rs `Service` | service.blood | only the settings and auto-sync repositories |
| tests_live_stats.rs, tests_panel.rs, tests_selection.rs | *_tests.blood | done |
| tests_bridge.rs | bridge_tests.blood | partly (no speech model case) |
| external_player_command_tests.rs | external_player_platform_tests.blood, custom_player_tests.blood | mostly done |
| external_progress_tests.rs | external_playback_tests.blood, player_runtime/external_follow_tests.blood | tracker decisions and following over a fake link |

Bridge methods not ported (they answer with an error, or are not registered)
- `chooseExternalPlayer` (file dialog) and `speechModel`.
- Setting the selected add-ons or plugins (lists not wired up).
- Saving a new IntroDB key (checking it needs the skip-intro service); clearing or re-saving works.
- The snapshot reports the speech model as unsupported.
- No "integration preferences changed" marker or credential sync after an edit.
- Handlers have no environment (worker threads), so through the bridge there is no device language
  and no PATH lookup. Players are therefore looked up once when the engine starts (registry, plus the usual mpv
  and VLC places) and kept in storage: one installed later shows after a restart. The Windows registry and
  ShellExecuteW calls have only run against pretend ones.
- The active profile is read from the saved profile list.

Other notes
- Some setting types used by `player_runtime` are defined in the repository file.
- The repository and storage take the profile as a parameter and return what changed.
