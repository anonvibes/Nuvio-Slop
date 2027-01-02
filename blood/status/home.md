# home: what is not ported yet

Done: `home_models` (models, catalog parser, catalog definitions, hero merge, unreleased filter), `catalog`
(pure parts), `poster` (rules and saved settings), `search` (models, catalog rules, search history).

Left out, and why:
- `all_home_catalog_definitions` (needs the media servers service); Home uses the add-on rows only.
- `catalog`: the repository and `watched_catalog_state` (need core, library and watch).
- `CatalogTarget.Watched.sort_option` is the option's name as text until the library area has the type;
  `CatalogTarget.Addon.supports_pagination` is called `paginates`.

`collection`: done are the models, catalog resolving and naming, the save-preserving merge and the import
checks; the rest is in `collection_repository`, `collections_bridge` and `collection_editor`. `CollectionFolder.mobile_focus_gif_enabled` (never stored) is not in the struct
because std.Json has no way to skip a field. The "Invalid JSON: ..." detail differs from serde's.

`home_catalog_settings`: ported as a state object (`HomeCatalogSettings`). Left out: reading/writing the
stored file, the active-profile key, publishing to Home and the server pull (need core and account). The
caller passes row definitions in and stores what `persist` returns.

`poster`: the repository's refresh of Home after a change is left out (needs the home repository).
`search`: server library choices are left out.

`browse` (2027-01-02, stand-in server only): `search.start`/`search.clear`, `discover.*` and `catalog.*`.
The call that asked runs beside the others and replies when loading is done (Rust answers at once and
works in the background). Left out: media server results, the `watched` catalog source, and reloading
search or Discover by itself after an add-on or setting changes.
`collections_bridge` (2027-01-02, stand-in server only): `collections.snapshot/export/import/validateImport/
move/remove`, `collections.folder.*` and the collection editor (`collection_editor.blood`: all
`collections.editor.*`, the folder phone-GIF switch, TMDB presets, search and ID lookup). Left out: TMDB
sources inside a folder (they can be added, but their tab says they cannot be shown yet). The editor's TMDB
questions go through KidsScreen's proxy for a Kids profile (Rust asks TMDB directly).

Also done (2027-01-02, against a stand-in server): `home_repository` (rows, order, hidden and renamed
rows, banner and banner details) with `home.snapshot` and `home.refresh`.

Left out of those:
- Rows load in parallel (std.tasks; a guest's 25 rows take about 5 s, measured on Linux), with no quick retries; Home is only reloaded by `home.refresh` (not after add-on,
  profile or settings changes).
- No collection rows or collection banner fallback, server rows or MDBList banner ratings. Row settings are
  read but never saved back.

`extras.blood` (2027-01-02, guest and stand-in only): `home.extras.snapshot/refresh`, the "homeExtras" topic,
`home.continueWatching.*`, `home.resumePrompt.consume`, and `advanced.clearContinueWatchingCache`. Differences:
`refresh` and the actions work out Up next before replying (Rust replies at once); Up next is not rebuilt
by itself after a sync or playback; no tracker hidden/dropped shows and no MDBList episode renumbering.
