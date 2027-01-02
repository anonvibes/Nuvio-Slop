# core + bridge status

Done and tested: storage (.properties), HTTP client, log redaction, time, dates, config, `Core` startup and
folder rules, Nuvio server client (sign-in, renewal, database, functions, downloads, retry/cooldown/fallback),
server choice and discovery, network probe, test-account sign-in file, diagnostics, synced settings, version,
protocol types, event hub, router,
Windows saved sign-in (registry), web view data folder, US time layout (`core.us_layout`), and the local server (POST /rpc, WS /events, token, ready handshake).

Not done:
- core/storage/local_account_data_cleaner.rs: needs the other areas' `clear_local_state`; whoever joins the
  areas writes it.
- core/network/dns.rs (user-chosen DNS servers): the system DNS is always used.
- Handshake checked against what supervisor.rs expects by a test script, not with the real shell.
- No real Nuvio server was contacted (practice mode); server calls are tested against a stub only.

Windows pieces (core/windows.blood, session_sync.blood): tested against the real registry under throwaway
`NuvioBloodTest_*` keys. The real `JavaSoft\Prefs` key has never been opened (real mode not run).

Differences from Rust: the real sign-in is held in memory and the server loop copies it to and from the
registry (`SessionSync`), because Windows calls would otherwise appear in every area's `needs`. It writes a
change within one loop turn and re-reads only before the 30 s renewal check; no StateFlow (use `std.sync.Mutex`, `session_generation()`); the sign-in is renewed by a
30 s check in the server loop; `network_status` answers per call, without its own timers; the local time
offset stands in for %Z in the properties header comment; build-time values come from `core/gen_config.sh`.

Evidence: `blood test engine/core engine/bridge` all pass (native; `--engine vm` refuses the file tests),
`blood check` clean, `blood build` of engine/ ok.

Blood limits: worker threads cannot use Stdio or Env; a trap in a handler ends the process (Rust catches
panics); `blood check` misses that thread rule, so run `blood build` before pushing.

## Note from account wiring (2027-01-02)

`routes.filter_event` now runs only on the snapshots sent to a new screen. Live events go through the Kids path
in `bridge/server.blood`, so a later filter on live events (servers area) must be added there too.

## TLS 1.2 sites (`blood/winhttp`)

Blood's TLS is 1.3 only. A refused handshake (`https://` only) is sent again through Windows' WinHTTP, which
checks certificates. Engine and screens provide it after the network client. Not covered: WebSockets (party,
Discord) and a proxy (none is used, as before). Every such request tries Blood's TLS first, then Windows.

Compiler 0.0.30 limit found here: with the client wrapped, a function that starts more than a few `fork`s fails
to build ("UseUninit" at a `fork`). `serve` therefore starts its threads in three groups.
The body is passed on piece by piece (downloads stream to disk). A Windows call holds its worker thread while
it waits; under heavy load on TLS 1.2 sites other work may pause briefly (not measured).
