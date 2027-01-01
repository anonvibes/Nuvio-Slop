# player_runtime (skip/*, the small player files and the other session_* files)

Covers skip/*, chapter_skip_intervals, parental_guide_repository, playback_match_text, player_chapters,
player_loading_status, player_models, player_still_watching, player_streams_repository, sleep_timer and
session_skip, session_sleep, session_still_watching, session_next_episode, session_episodes, session_info,
session_extras, session_presence, session_party. The rest is in `player_runtime.md`.

Evidence (2027-01-02): `blood check` and `blood build` clean. These files' tests: 108 of 108 pass natively.
With `--engine vm`, 104 pass and 4 stubbed-HTTP skip service tests are refused (they need native).
Nothing here has driven a real player or been run against a real service.

The session_* files hold state and rules and return what the host has to do. No host performs those effects
yet, so none of this is reachable from the running app.

## Left out

- Timers, background tasks and cancelling them: sleep, countdowns, the party tick, live stats polling.
- `playback.*` bridge methods.
- Running searches: the stream panels' search jobs, the next episode's wait for a stream, debrid resolve and
  source fallback, the episode shuffle, reading the series' details.
- Skip interval requests run one after another (Rust runs them together); the 4 s overall timeout and the
  TMDB lookup for movie ids are the caller's job. The IntroDB base URL is passed in.
- Party repository and player calls, including publishing after a seek, rate change or sleep timer, sharing
  the stream, and the clipboard copy of the invite.
- Reading chapters and media info from the player, picture-in-picture, display sleep.
- Rows of an episode's stream list (passed in as JSON), blur and watched answers (passed in).

## Rust tests not ported

Those that need a whole `App`, a live session or async jobs. Where possible the same decision is tested
against the rules.
