# home: what is not ported yet

Done: `home_models` (models, catalog parser, catalog definitions, hero merge, unreleased filter), `catalog`
(pure parts), `poster` (rules and saved settings), `search` (models, catalog rules, search history).

Left out:
- the `watched` catalog source; `CatalogTarget.Watched.sort_option` is the option's name as text;
  `CatalogTarget.Addon.supports_pagination` is called `paginates`.

`collection`: done are the models, catalog resolving and naming, the save-preserving merge and the import
checks; the rest is in `collection_repository`, `collections_bridge` and `collection_editor`. `CollectionFolder.mobile_focus_gif_enabled` (never stored) is not in the struct
because std.Json has no way to skip a field. The "Invalid JSON: ..." detail differs from serde's.

`home_catalog_settings`: ported, saved and synced. `poster`: Home is not refreshed by itself after a change.
`search`: server library choices are left out.

`browse` (2027-01-02, stand-in server only): `search.start`/`search.clear`, `discover.*` and `catalog.*`.
Each catalog is shown as it answers, and only the newest search runs on: a newer one cancels the older
one's requests (a stand-in saw the hang-up within 0.1 s; with the real service some calls took up to 0.4 s to end;
the Windows fallback for TLS 1.2 servers is untried). The app numbers its calls, so one arriving late is ignored.
The call that asked runs beside the others and replies when loading is done (Rust answers at once and
works in the background). Left out: the `watched` catalog source, and reloading
search or Discover by itself after an add-on or setting changes.
`collections_bridge` (2027-01-02, stand-in server only): `collections.snapshot/export/import/validateImport/
move/remove`, `collections.folder.*` and the collection editor (`collection_editor.blood`: all
`collections.editor.*`, the folder phone-GIF switch, TMDB presets, search and ID lookup). The editor's and folders' TMDB
questions go through KidsScreen's proxy for a Kids profile (Rust asks TMDB directly there).

Also done (2027-01-02, against a stand-in server): `home_repository` (rows, order, hidden and renamed
rows, banner and banner details) with `home.snapshot` and `home.refresh`.

Left out of those:
- Rows load in parallel (std.tasks; a guest's 25 rows take about 5 s, measured on Linux), with no quick retries; Home is only reloaded by `home.refresh` (not after add-on,
  profile or settings changes).
- TMDB folder sources show their titles (`tmdb_collection_source`), and with no catalog banner it is
  filled from collections (stand-in server only). Home's collection rows are drawn by the screens from
  the `collections` and `appearance` topics, now sent after an account download and a profile switch.
- MDBList ratings on the banner come after the titles' details, with no 5 s limit of their own. With a connected
  account (rather than an API key) the ratings request has not been tested.

`extras.blood` (2027-01-02, guest and stand-in only): `home.extras.snapshot/refresh`, the "homeExtras" topic,
`home.continueWatching.*`, `home.resumePrompt.consume`, and `advanced.clearContinueWatchingCache`. Differences:
`refresh` and the actions work out Up next before replying (Rust replies at once); Up next is not rebuilt
by itself after a sync or playback; no tracker hidden/dropped shows and no MDBList episode renumbering.
