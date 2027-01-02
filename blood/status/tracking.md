# tracking status

Done: the types and rules of `tracking/` and `tracking/simkl/`, with their Rust tests where the
inputs exist. Services: the Simkl request sender, a whole Simkl sync, and the saved files
(sign-in, sync snapshot, tracking settings). The caller passes the profile id and access token.

Also done: Simkl PIN sign-in, cancel, disconnect, user settings and "sync now"
(`simkl/simkl_auth_service.blood`), tracking source settings, which providers are signed in, and the
`tmdb.*`, `debrid.*`, `simkl.*`, `trackingSettings.*` methods with the `tmdb`, `debrid`, `simkl` and
`tracking` topics (`integrations_bridge.blood`). The Simkl client id comes from `SIMKL_CLIENT_ID` /
`SIMKL_APP_NAME` (added to `core/gen_config.sh`; empty in the committed config).

Simkl and MDBList are told what is watched (history writes on a mark or unmark, scrobbles while playing), and
add-ons get their "watched" and player events: `player_runtime/notices.blood`. Not ported there: MDBList
episode numbering maps between add-ons.

Read back (`watch/provider_source.blood`, `library/simkl_library.blood`): with Simkl or MDBList chosen,
watch history and resume points come from it (Simkl's lists are the library too). Downloaded at start,
on choosing or signing in, after a history write or a stop, and when 15 minutes old. Removing a resume
point removes it there. Stand-in servers only.

Adding to and removing from the library changes Simkl's lists, title ratings go to Simkl when it is the
chosen rating service, and an anime episode watched under its own id counts in episode lists (without Rust's
hiding of just-unmarked ones until the next download). A removal that would also erase watched history or a
rating does nothing, as in Rust without its confirmation. Tried against stand-in servers only.

Not ported:
- Related titles, the extra watched keys under an anime's other ids, and MDBList's episode numbering maps
  between add-ons.
- Settings changes are not marked for account settings sync (TMDB, debrid; account area).
- `tracking_reads`, `tracking_library_*` and `tracking_list_manager` (putting a title on a tracker's lists).

Differences from Rust:
- No background tasks: `simkl.connect` asks for the code itself and answers with the address; the
  code is checked by the server's 30 second tick (one added line in `bridge/server.blood`), so
  "connected" can show up to about 30 seconds after approval. A sync after approval runs there too.
- Settings are read from disk on each use instead of being held.
- The Simkl client no longer writes its two diagnostic log lines (handlers cannot print).
- `ids` that is not a JSON object is accepted; serde rejects it.
- Simkl replies over 32 MB fail; Rust cuts every reply at 8 MB (this port cuts at 8 MB up to 32 MB).
- ISO time formatting in the mutation code is its own formatter (could move to `core/time`).
- Lower-casing may differ on rare letters such as İ; JSON 1e21 is written "1e+21".

Evidence: `blood test tracking` (native, clang), 95 pass against stand-in servers; `blood check .` clean.

## Simkl rewatch tracking

Done: consent, mode, runs, history and scrobble writes, the delayed read-backs, `playback.answerRewatch`,
`details.rewatch.set`, and the Up next and Play button following an open run.

Left out or different from Rust:
- The stop scrobble when the app is hidden in the background, and `playback.pause`.
- `mdblistWatchedThresholdPercent` and the matching MDBList watched-projection changes.
- The 1.5 s delayed refresh after removing a rewatch.
- The read-backs run on the player's notice thread, so their 3/10/25 s delays are approximate.
- Not tested: movie and flat-numbered rewatches, `details.rewatch.set` through the bridge, real Simkl.
- The screens do not show the question or the rewatch buttons yet.
