# player_runtime (skip/*, the small player files and the other session_* files)

Covers skip/*, chapter_skip_intervals, parental_guide_repository, playback_match_text, player_chapters,
player_loading_status, player_models, player_still_watching, player_streams_repository, sleep_timer and
session_skip, session_sleep, session_still_watching, session_next_episode, session_episodes, session_info,
session_extras, session_presence, session_party. The rest is in `player_runtime.md`.

Evidence (2027-01-02): `blood check` and `blood build` clean. These files' tests: 108 of 108 pass natively.
With `--engine vm`, 104 pass and 4 stubbed-HTTP skip service tests are refused (they need native).
Nothing here has driven a real player or been run against a real service.

The session_* files hold state and rules; `driver.blood`, `session_run.blood`, `session_moves.blood`,
`session_party_host.blood` and `jobs.blood` perform what they ask for (see `player_runtime.md` for what is
still left out).

## Left out

- Skip interval requests run one after another (Rust runs them together), without the 4 s overall timeout.
- Blur and watched answers for episode rows; the clipboard copy of the party invite.

## Rust tests not ported

Those that need a whole `App`, a live session or async jobs. Where possible the same decision is tested
against the rules.
