# content: what is not ported yet

Done: `json`, `addon_models`, `meta_details_models`, `addon_manifest_parser`, `addon_manifest_cache` (the
cache itself), `meta_details_helpers` (pure parts).

Left out, and why:
- `addon_models`: `reconcile_managed_profile_addons` (needs `account::kids_manifest_url`).
- `addon_manifest_cache`: reading/writing storage and the delayed save (needs core).
- `meta_details_helpers`: `MetaDetailsParser::parse` itself (embedded streams need the streams parser);
  `is_unreleased`, `release_state`, `next_released_episode_after`, `series_primary_action`,
  `rating_reference`, `is_released_by`, `filter_unavailable_future_seasons` (need release dates,
  watch entries and tracking types).
- `MetaDetails.season_posters` is a `Map<str, str>` filled in season order (Rust: `BTreeMap<i32, String>`).

Not started: see the list of files in `engine-rs/src/content` with no `.blood` beside these.
