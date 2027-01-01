# account port status

Done and tested (`blood test engine/account`, 62 tests; natively, the file tests need it):
auth_models, auth_repository (keys, messages, failure checks), device_link_auth_repository (states,
code format, what is sent), profile_models, profile_repository (saved copy, offline PIN, add-on links),
avatar_repository (saved catalogue, addresses, names), membership (access rules, saved shapes, supporter
files), settings (choices, appearance saved per profile, theme sync payload, app icon choice, community
lists), kids (rules, filtering, planning, service calls, verdict check and cache), sync (synced values,
settings merge, provider keys, installation id, pull freshness).
json_support.blood holds this area's serde-like JSON helpers (not a Rust file).

Differences from Rust:
- Lower-casing and "alphanumeric" checks are ASCII only.
- avatar address check treats only ASCII whitespace as whitespace.
- kids verdict batches are asked one after another, not at once. Repositories keep no lock or events of
  their own: the caller holds the state, guards it and emits.
- The installation id is read from storage each time (no second cache).
- Community lists do not follow redirects (Rust does): core has no redirect-following client.

Not done:
- Anything needing the account service (Supabase) client, which core does not have yet: sign-in, profile
  pull/push/switch/PIN set, membership and overview refresh, avatar/background download, all sync pulls
  and pushes, kids configure (apply_setup, revoke).
- Theme choice and colours (need social's AppTheme / CustomThemeColors).
- bridge.rs methods and routes (need the above state in App); only the language list is ported.
- server_connection_controller (needs core's network code).
- App icon shortcut repaint, CommunityConfig build-time addresses (callers pass them), saved avatar
  `file:` address, authorize/sanitize wiring into the bridge.
