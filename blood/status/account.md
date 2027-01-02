# account port status

Done and tested (`blood test engine/account`, natively: the file tests need it):
auth_models, auth_repository (keys, messages, failure checks), device_link_auth_repository (states,
code format, what is sent), profile_models, profile_repository (saved copy, offline PIN, add-on links,
server pull, PIN check/set/remove, local edits for guests), avatar_repository (saved catalogue,
addresses, names), membership (access rules, saved shapes, supporter files, access and overview
requests, theme rules), settings (choices, appearance saved per profile, theme sync payload, app icon
choice, community lists), kids (rules, filtering, planning, service calls, verdict check and cache),
sync (synced values, settings merge, provider keys, installation id, pull freshness), bridge (language
list, name/PIN/cosmetic checks, screen snapshots).
json_support.blood holds this area's serde-like JSON helpers (not a Rust file).
Server calls are tested against a stub only. No real service was contacted. The access retry delays are not exercised by a test.

Differences from Rust:
- Lower-casing and "alphanumeric" checks are ASCII only.
- avatar address check treats only ASCII whitespace as whitespace.
- kids verdict batches are asked one after another, not at once. Repositories keep no lock or events of
  their own: the caller holds the state, guards it and emits.
- The installation id is read from storage each time (no second cache).
- Community lists do not follow redirects (Rust does): core has no redirect-following client.

Not done:
- Community lists do not follow redirects; no saved-avatar `file:` address; app icon shortcut repaint.
- Some Rust tests were condensed or left out (download snapshot case, part of the four-feature loop,
  kids TMDB set, some theme cases).

## Wired into the engine (2027-01-02)

Sign-in, sign-out, guest, active profile and switching, profile create/update/delete/PIN, server
discovery, about and advanced (`account/methods.blood`, `session.blood`, `startup.blood`), plus
appearance, posters, Home switches, continue watching settings, Data Saver and search history
(`social/*_bridge.blood`, `home/preferences_bridge.blood`).

- Other areas ask `app.account` (`active_profile_id()`, `active_profile()`, `user_id()`,
  `member_access()`). Many still read the saved profile list themselves; both give the same profile.
- After a sign-in or a profile switch the server loop runs `load_profile_data` (add-ons, watched,
  progress, library, Home rows). Sign-out clears those areas and resets tracking.
- Kids rules (`account/kids_bridge.blood`): every call, reply and screen update is checked; downloads
  check the title before pause, resume, retry and remove. Screen updates for a Kids profile are checked
  beside the calls.

Compare with `node blood/tools/compare.mjs` (needs `cargo build --profile quick` in `engine-rs`).

Differs from Rust or missing:
- `session.guest` and sign-in answer after the work is done; Rust answers first and finishes later.
- A setting or key changed here is uploaded by the next sync (start, sign-in, profile switch), not at once.
  No periodic re-sync and no device registration.
- Copying add-ons or settings to a new profile answers "not available".
- Home settings list no collection rows, so they cannot be hidden, renamed or reordered there.
- `playbackSettings.snapshot` has no speech model.
- Member avatars are not downloaded; profile errors are not logged.
- Choosing a DNS provider answers "not available".

The compare script (`tools/compare.mjs`) was last run on 2027-01-02, before most areas were wired; its
numbers were dropped. Every Rust bridge method name except `test.save` now appears in the Blood engine.

Stand-in servers only, nothing tried against real accounts or on Windows: `profiles.kids.configure`,
`profiles.addons.snapshot`, `authOptions.deviceStart/deviceCancel` and `app.openExternal`. Differences from
Rust: deviceStart answers once the code is there (no "starting" reply first), the server is told the device
is called "Windows device", and the waiting sign-in is asked about from the download threads, so three long
downloads at once delay it. Kids setup has a test for a rating change only; turning Kids on with a TMDB key
and the TMDB preference upload have none. `app.openExternal` needs the Windows player thread.
`playbackSettings.speechModel` and `playbackSettings.chooseExternalPlayer` answer "This setting is not
available yet".

## Saved sign-in (2027-01-02)
The saved sign-in is read before the first call, a renewal, lost sign-in or server switch is followed, and a
sign-in the server refuses signs out (`account/session_check.blood`). Tested against a stand-in server and a
throwaway registry key (`bridge/session_flow_tests.blood`); real mode itself has not been run.
- Differs from Rust: while another app has its own account saved, ours is not renewed; this app signs out
  and leaves the data folder and that sign-in alone (Rust's automatic renewal writes over it, or empties the
  folder when refused). A refused call is acted on by the server loop, a moment later.
- Differs from Rust: a renewal signs out only when the answer names the token or session as invalid; any
  other refusal (a proxy's 403, a 408) keeps the sign-in and is tried again.
- A refused registry write is tried again after 5 s. Closing waits up to 2 s for a renewal that is out.
- A settings or key file that cannot be read stops that sync.
- Only a key typed here and not yet uploaded is sent before the pull, as in Rust.
- Coming back to the window loads the whole profile again only when the last load failed. It also pulls
  library and history 2.5 s later (at most every 2 minutes), and every 15 minutes while in front, as Rust
  does (`account/pull_schedule.blood`). Rust's 10 s minimum between whole-profile loads is not applied:
  here that load also rebuilds Home. "In front" asks Windows which window is in front, so a film that has
  the keyboard does not count as leaving; not tried in the running app.
- Rust also ends a paused film's scrobble when the window is hidden (`on_app_hidden`); not ported.
- The settings export was compared with Rust's by reading and with a written-out fixture; Rust was not run
  on it.
- The start check still signs out on any 401 from the user lookup, as Rust does.
- Differs from Rust: a server switch drops the old server's sign-in held in memory, and a refused call is
  ignored once someone has signed in again since it was made.
- Not ported: the sign-out check after a failed media server sync.
