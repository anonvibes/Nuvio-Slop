# player_runtime (the session_* files and mod)

Evidence: `blood check` clean and `blood test engine/player_runtime` (native) all pass (180 tests on 2027-01-02),
including the other agent's files in the same folder. `blood build` was not run for this area.
Nothing here has driven a real player or been run against a real service.

| Rust file | Blood file | Blood tests | State |
| --- | --- | --- | --- |
| mod.rs | mod.blood | - | constants and the `Player` service (the native area implements it) |
| session_state.rs | session_state.blood | 5 | done |
| session_controls.rs | session_controls.blood | 4 | payload fields, theme, party rows done |
| session.rs | session.blood | 14 | playback state, attach request, controls payload done; the session loop is not |
| session_events.rs | session_events.blood | 6 | scrobble and add-on event rules done; sending them is the host's |
| session_engine.rs | session_engine.blood | - | auto sync candidates only |
| session_style.rs | session_style.blood | 4 | cue lines, fonts, style events done |
| session_tracks.rs | session_tracks.blood | 17 | done, tested with a recording player |
| session_addon_subtitles.rs | session_addon_subtitles.blood | 1 | merge and filter rules done; fetching is not |
| session_sources.rs | session_sources.blood | 3 | panel rows done; loading and watching the list is not |
| session_fallback.rs | session_fallback.blood | 14 | decisions done; searching, polling and resolving are not |
| session_switch.rs | session_switch.blood | 5 | source and episode field changes done; the switch sequence is not |
| session_host.rs | session_host.blood | 4 | messages, headers, saved link, launch arguments, status event done |

## Left out

The sequences that need the running app are not ported, so the player does not work end to end yet:

- timers, background tasks, the attach and poll loops, release and back ordering;
- `playback.*` bridge methods (none registered), start/stop/shutdown and the start cancel guard;
- resolving a stream (media server, YouTube, debrid), the external player launch and its subtitles;
- saving a link or binge group to the caches, watch progress flushing;
- party, presence, display sleep, toasts, network watcher, seek preview (Seekr) settings, theme loading;
- the font import dialog, subtitle cue download, the auto sync coordinator and engine rebuild;
- `slim_master_lavf_options` and the add-on player event dispatcher are passed in or returned to the
  caller, not ported;
- artwork signing and the list of downloaded subtitle files are passed in.

## Rust tests not ported

Those that need a whole `App` or a live session (refused seek in a party, the media server's plain-words
failure, cancelling a start). The fallback session cases are ported against the rules instead, so they
check the decision, not that a job actually runs.
