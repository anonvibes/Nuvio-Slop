# home: what is not ported yet

Done: `home_models` (models, catalog parser, catalog definitions, hero merge), `catalog` (pure parts).

Left out, and why:
- `filter_released_items` (needs core release-date parsing).
- `all_home_catalog_definitions` (needs the media servers service).
- `catalog`: fetching, the repository and `watched_catalog_state` (need core, library and watch).
- `CatalogTarget.Watched.sort_option` is the option's name as text until the library area has the type;
  `CatalogTarget.Addon.supports_pagination` is called `paginates`.
