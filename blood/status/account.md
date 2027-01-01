# account port status

Done (pure parts, tested): auth_models, profile_models, settings choices and community parsing,
membership rules and saved shapes, kids rating rules, profile_repository rules and saved shapes,
avatar_repository rules. json_support.blood holds this area's serde-like JSON helpers.

Differences from Rust, on purpose or by limit:
- Lower-casing and "alphanumeric" checks are ASCII only (community sort and keys, avatar cache names).
- avatar address check treats only ASCII whitespace as whitespace.
- AccountError stands in for the bridge's BridgeError until there is a shared one.

Not done: theme functions (need social's AppTheme/CustomThemeColors), everything needing core (storage,
HTTP, state, services), app icon shortcut update, CommunityConfig compile-time addresses.
