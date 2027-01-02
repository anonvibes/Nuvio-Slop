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

Not ported:
- Watched history and progress do not read from Simkl or MDBList yet, nor the library from Simkl. A chosen provider is
  saved and shown, but the app keeps using Nuvio Sync, and "refresh progress" then reports failure.
- Simkl list changes, ratings writes, related titles, the anime watched fallback, and the
  automatic refresh every 15 minutes. Only sign-in and "sync now" call `sync`.
- Settings changes are not marked for account settings sync (TMDB, debrid; account area).
- `reset(app, profile)` is there for the account area to call on sign-out and profile change.
- Anything using `WatchedItem` / `WatchProgressEntry` / `LibraryItem` projections, alternate watched
  keys, history push guards, `tracking_reads`, `tracking_library_*`, `tracking_list_manager`.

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
