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
- Server work: sign-in and session upkeep, profile push and switch, avatar/background catalogue
  download, all sync pulls and pushes, kids configure (apply_setup, revoke).
- bridge.rs methods and routes (none registered in the app).
- ProfileSyncStep / ProfileSyncResult.
- Some Rust tests were condensed or left out (download snapshot case, part of the four-feature loop,
  kids TMDB set, some theme cases).
- server_connection_controller.
- App icon shortcut repaint, CommunityConfig build-time addresses (callers pass them), saved avatar
  `file:` address, authorize/sanitize wiring into the bridge.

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
- After sign-in the account's saved settings, provider keys, plugins, collections and Home layout are now
  fetched (`account/profile_sync.blood`, `home/collection_repository.blood`, `home/home_settings_sync.blood`).
  A setting or key changed here is uploaded by the next sync (start, sign-in, profile switch), not at once.
  No periodic re-sync and no device registration; media servers belong to the servers area.
- `profiles.addons.snapshot`, `profiles.kids.configure`, `authOptions.deviceStart/deviceCancel`,
  `advanced.clearContinueWatchingCache` are missing; copying add-ons or settings to a new profile answers
  "not available".
- The Home settings list no rows, so hiding, renaming and reordering rows is missing.
- No player lookup or speech model in `playbackSettings.snapshot`.
- No periodic re-sync; member avatars are not downloaded; profile errors are not logged.
- Playback does not check Kids rules yet (`streams.load` does, once it exists).

### Compare run, 2027-01-02 (`tools/compare.mjs`)

119 replies identical, 11 different, 1 missing (the deliberate unknown method). Blood has 137 of 303 Rust method names; 82 were compared.

Fixed after the first run: a new guest now gets the built-in catalogue add-on; Home settings list one row per
catalogue (collection rows still not); banner titles get their details; a data load cancelled by another
sign-in or profile change is asked for again; screens are told the new profile after a switch.

Still different:
- Home now loads catalogues in parallel: about 5 seconds for a new guest (was about 40).
- `playbackSettings.snapshot`: no speech model or external players; the topic is not sent at start.
- `about.snapshot` and `session.guest`: timing of membership and status in the first reply.
- Not compared: the Kids part of the script. Rust answers "Profile does not exist" when asked to pick the Kids
  profile after signing in again, so its later replies are for an adult profile. See `status/kids.md`.
- Topics not sent at start: playbackSettings, discover, catalog, party, homeExtras, homeWatched, servers, plugins.
- After sign-in Blood does not fetch the account's saved settings, provider keys, collections, Home layout or
  plugins, and does not register the device; Rust does.
- After several calls Blood sends a different set of updates than Rust (run the script for the list).

The script lets both engines fetch the public catalogue add-on (catalog.nuvio.tv); no account is used.

2027-01-02 (stand-in servers only, nothing tried against real accounts or on Windows):
`profiles.kids.configure`, `profiles.addons.snapshot`, `authOptions.deviceStart/deviceCancel` and
`app.openExternal` are served. Differences from Rust: deviceStart answers once the code is there (no
"starting" reply first), the server is told the device is called "Windows device", and the waiting
sign-in is asked about from the download threads, so three long downloads at once delay it. Kids setup
has a test for a rating change only; turning Kids on with a TMDB key and the TMDB preference upload
have none. `app.openExternal` needs the Windows player thread; elsewhere it answers that the browser
could not be opened. `playbackSettings.speechModel` and `playbackSettings.chooseExternalPlayer` answer
"This setting is not available yet": the speech model and the file picker are not ported.
