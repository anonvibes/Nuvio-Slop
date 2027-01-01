# core + bridge status

Done (version 1): storage (.properties), HTTP client, log redaction, time, config, `Core` startup and folder
rules, protocol types, event hub, router (`app.blood`, `routes.blood`).

Version 2: the server (POST /rpc, WS /events, bearer token, ready handshake, app.shutdown), tested end to end.

Not yet: Supabase client, network/*, test-account sign-in,
diagnostics, format, synced settings, account-data cleaner, episode release times.

Differences from Rust: no StateFlow (use `std.sync.Mutex`); `time.local` offset stands in for %Z in the
properties header comment; build-time values come from `core/gen_config.sh` instead of build.rs.

Evidence: `blood test engine/core engine/bridge`, 18 pass (native; `--engine vm` refuses the file tests).
`blood check` of the whole package was clean when version 1 was pushed.

Blood limits: worker threads cannot use Stdio or Env; a trap in a handler ends the process (Rust catches
panics); `blood check` misses that thread rule, so run `blood build` before pushing.
