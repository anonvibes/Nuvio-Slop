# player_runtime (the session_* files and mod)

Evidence: `blood check` clean and `blood test engine/player_runtime` (native) all pass (188 tests on 2027-01-02),
and `blood build` links. A built engine answered `playback.*` calls over HTTP (no stream to play).
Nothing here has driven a real player or been run against a real service.

| Rust file | Blood file | Blood tests | State |
| --- | --- | --- | --- |
| mod.rs | mod.blood | - | constants and the `Player` service (the native area implements it) |
| session_state.rs | session_state.blood | 5 | done |
| session_controls.rs | session_controls.blood | 4 | payload fields, theme, party rows done |
| session.rs | session.blood | 14 | playback state, attach request, controls payload done; the session loop is in driver.blood and session_run.blood |
| session_events.rs | session_events.blood | 6 | done; sent by `notices.blood` |
| session_engine.rs | session_engine.blood | - | auto sync candidates only |
| session_style.rs | session_style.blood | 4 | cue lines, fonts, style events done |
| session_tracks.rs | session_tracks.blood | 17 | done, tested with a recording player |
| session_addon_subtitles.rs | session_addon_subtitles.blood | 1 | merge and filter rules done; fetching is in jobs.blood |
| session_sources.rs | session_sources.blood | 3 | panel rows done; loading is in jobs.blood |
| session_fallback.rs | session_fallback.blood | 14 | decisions done; searching and resolving are in session_moves.blood |
| session_switch.rs | session_switch.blood | 5 | source and episode field changes done; the switch is in session_moves.blood |
| session_host.rs | session_host.blood | 4 | messages, headers, saved link, launch arguments, status event done |

| session.rs, session_host.rs (running parts) | driver.blood, session_run.blood, session_moves.blood, session_input.blood, jobs.blood | driver 3 | start, stop, timers, progress, panels, next episode, fallback |
| the `playback.*` bridge methods | bridge.blood, playback.blood | driver, bridge | start, stop, restoreFromPip, hostFullscreenChanged |
| crate::native calls | host.blood, native_host.blood | fake in driver_tests | Windows only; not run on Windows |

## Playing from the screens

`streams.load` registers every listed stream with the player, so `playback.start` accepts its id. A Kids
profile is also checked in `playback.start`.

## Watch party and presence

`session_party_host.blood` runs the sync rules against the player, gates play, seek, speed and next episode,
handles the panel's party events, and reports what plays for Discord. One test plays a guest over the fake
player (2027-01-02); hosting and episode changes inside the player have no end-to-end test.

## Left out

- in-app YouTube;
- for the external player: mpv and VLC are followed (resume point, watched mark, scrobble, forwarded
  subtitles), but only against a fake link. Never run: mpv's named pipe (Windows calls), starting VLC and
  reading its log with Blood's process tools, VLC's control port. One player is followed at a time: starting
  another ends the first's following. The last scrobble and account push may be lost if the app closes while a
  player is still followed
  comes from them; subtitles are not forwarded to them; the binge group is saved when it takes over (tests only);
- copying the party invite (there is no clipboard here; the party code is shown instead);
- debrid presentation in the panels, Data Saver in auto-play;
- auto sync's audio fallback (see `subsync_auto.md`), theme colours, seek previews;
- blur of the episode streams header, the stream info panel and sending a submitted intro;
- the app language comes from the saved setting only.

## Rust tests not ported

The media server's plain-words failure. Lookups running beside a live session
(next episode, fallback, subtitles) have no end-to-end test; only start, stop, progress and start failures do.
