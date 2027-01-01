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
