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
| session_events.rs | session_events.blood | 6 | scrobble and add-on event rules done; sending them is the host's |
| session_engine.rs | session_engine.blood | - | auto sync candidates only |
| session_style.rs | session_style.blood | 4 | cue lines, fonts, style events done |
| session_tracks.rs | session_tracks.blood | 17 | done, tested with a recording player |
| session_addon_subtitles.rs | session_addon_subtitles.blood | 1 | merge and filter rules done; fetching is in jobs.blood |
| session_sources.rs | session_sources.blood | 3 | panel rows done; loading is in jobs.blood |
| session_fallback.rs | session_fallback.blood | 14 | decisions done; searching and resolving are in session_moves.blood |
| session_switch.rs | session_switch.blood | 5 | source and episode field changes done; the switch is in session_moves.blood |
| session_host.rs | session_host.blood | 4 | messages, headers, saved link, launch arguments, status event done |

| session.rs, session_host.rs (running parts) | driver.blood, session_run.blood, session_moves.blood, session_input.blood, jobs.blood | driver 3 | start, stop, timers, progress, panels, next episode, fallback |
| the `playback.*` bridge methods | bridge.blood, playback.blood | in driver | start, stop, restoreFromPip, hostFullscreenChanged |
| crate::native calls | host.blood, native_host.blood | fake in driver_tests | Windows only; not run on Windows |

## Play does not work from the screens yet

The screens list streams with `streams.load`, which is not ported (streams area). Whoever ports it must call
`app.player.register_stream(stream, meta, video_id, kind, content_id)` for every stream and send the returned
id to the screen; `playback.start` only accepts those ids.

## Left out

- media-server playback, in-app YouTube, plugin scrapers, downloads playback;
- external player launch and opening web links (`open_url` answers false, so the start reports a failure);
- watch party, presence, scrobbling and add-on player events;
- stream badges and debrid presentation in the panels, Data Saver in auto-play;
- resume prompt, subtitle auto sync, theme colours, seek previews;
- watched marks and blur in the episodes panel, stream info panel and the submit-intro send;
- the app language comes from the saved setting only.

## Rust tests not ported

Refused seek in a party, the media server's plain-words failure. Lookups running beside a live session
(next episode, fallback, subtitles) have no end-to-end test; only start, stop, progress and start failures do.
