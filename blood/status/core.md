# core + bridge status

Done (version 1): storage (.properties), HTTP client, log redaction, time, config, `Core` startup and folder
rules, protocol types, event hub, router (`app.blood`, `routes.blood`).

Not yet: the server (POST /rpc, WS /events, handshake), Supabase client, network/*, test-account sign-in,
diagnostics, format, synced settings, account-data cleaner, episode release times.

Differences from Rust: no StateFlow (use `std.sync.Mutex`); `time.local` offset stands in for %Z in the
properties header comment; build-time values come from `core/gen_config.sh` instead of build.rs.

Evidence: `blood test engine/core engine/bridge`, 12 pass (native; `--engine vm` refuses the file tests).
`blood check` of the whole package was clean when version 1 was pushed.
