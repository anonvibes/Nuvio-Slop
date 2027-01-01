# home: what is not ported yet

Done: `home_models` (models, catalog parser, catalog definitions, hero merge, unreleased filter), `catalog`
(pure parts), `poster` (rules and saved settings), `search` (models, catalog rules, search history).

Left out, and why:
- `all_home_catalog_definitions` (needs the media servers service).
- `catalog`: fetching, the repository and `watched_catalog_state` (need core, library and watch).
- `CatalogTarget.Watched.sort_option` is the option's name as text until the library area has the type;
  `CatalogTarget.Addon.supports_pagination` is called `paginates`.

`collection`: done are the models, catalog resolving and naming, the save-preserving merge and the import
checks. Left out: storage, repositories, sync, editor, folder detail and the TMDB resolver (need core and
the metadata service). `CollectionFolder.mobile_focus_gif_enabled` (never stored) is not in the struct
because std.Json has no way to skip a field. The "Invalid JSON: ..." detail differs from serde's.

`home_catalog_settings`: ported as a state object (`HomeCatalogSettings`). Left out: reading/writing the
stored file, the active-profile key, publishing to Home and the server pull (need core and account). The
caller passes row definitions in and stores what `persist` returns.

`poster`: the repository's refresh of Home after a change is left out (needs the home repository).
`search`: `SearchRepository` (loading search and Discover) is left out, as are the server library choices.
`home_repository`, `bridge` and `mod` are not started.
