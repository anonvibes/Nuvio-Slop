# tracking status

Done: the types and rules of `tracking/` and `tracking/simkl/`, with their Rust tests where the
inputs exist. Services: the Simkl request sender, a whole Simkl sync, and the saved files
(sign-in, sync snapshot, tracking settings). The caller passes the profile id and access token.

Not ported (needs other areas or core):
- Repositories with live state: Simkl auth (PIN sign-in, polling, disconnect), sync (refresh, commits),
  tracking settings, ratings, mutation, related titles (fetch and cache). Needs the active profile id
  (account), the Simkl client id (core/config) and fields in `app.blood`.
- Provider registry, application adapters' providers, scrobble coordinator, provider bootstrap.
- `integrations_bridge.rs` (bridge methods and events).
- Anything using `WatchedItem` / `WatchProgressEntry` (watch) or `LibraryItem` / `LibrarySection` /
  `LibrarySourceMode` (library): watched, progress and library projections, alternate watched keys,
  history push guards on items, the watched-projection log line, library source mode.
- `tracking_reads`, `tracking_library_*`, `tracking_list_manager` traits (they use those types).

Differences from Rust:
- `ids` that is not a JSON object is accepted; serde rejects it.
- Simkl replies over 32 MB fail; Rust cuts every reply at 8 MB (this port cuts at 8 MB up to 32 MB).
- ISO time formatting in the mutation code is its own formatter (could move to `core/time`).
- Lower-casing may differ on rare letters such as İ; JSON 1e21 is written "1e+21".

Evidence: `blood test engine/tracking` (native, clang), 92 pass; `blood check engine/tracking` clean.
