# core + bridge status

Done and tested: storage (.properties), HTTP client, log redaction, time, dates, config, `Core` startup and
folder rules, Nuvio server client (sign-in, renewal, database, functions, downloads, retry/cooldown/fallback),
server choice and discovery, network probe, test-account sign-in file, diagnostics, synced settings, version,
protocol types, event hub, router, and the local server (POST /rpc, WS /events, token, ready handshake).

Not done:
- core/storage/local_account_data_cleaner.rs: needs the other areas' `clear_local_state`; whoever joins the
  areas writes it.
- core/network/dns.rs (user-chosen DNS servers): the system DNS is always used.
- Windows only: the real app's saved sign-in (registry, core/supabase.rs `RegistrySessionStore`) is not read
  or written, so real mode forgets the sign-in on exit. WebView2 data folder variable and the US date layout
  from the Windows locale are not set.
- Handshake checked against what supervisor.rs expects by a test script, not with the real shell.
- No real Nuvio server was contacted (practice mode); server calls are tested against a stub only.

Differences from Rust: no StateFlow (use `std.sync.Mutex`, `session_generation()`); the sign-in is renewed by a
30 s check in the server loop; `network_status` answers per call, without its own timers; the local time
offset stands in for %Z in the properties header comment; build-time values come from `core/gen_config.sh`.

Evidence: `blood test engine/core engine/bridge` all pass (native; `--engine vm` refuses the file tests),
`blood check` clean, `blood build` of engine/ ok.

Blood limits: worker threads cannot use Stdio or Env; a trap in a handler ends the process (Rust catches
panics); `blood check` misses that thread rule, so run `blood build` before pushing.
