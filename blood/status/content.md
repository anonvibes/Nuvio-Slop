# content: what is not ported yet

Done: `json`, `addon_models`, `meta_details_models`, `addon_manifest_parser`, `addon_manifest_cache` (the
cache itself), `meta_details_helpers` (pure parts).

Left out, and why:
- (`reconcile_managed_profile_addons` and `parse_meta_details` are now done.)
- `addon_manifest_cache`: reading/writing storage and the delayed save (needs core).
- `meta_details_helpers`: in
  `is_unreleased`, `release_state`, `next_released_episode_after`, `series_primary_action`,
  `rating_reference`, `is_released_by`, `filter_unavailable_future_seasons` (need release dates,
  watch entries and tracking types).
- `MetaDetails.season_posters` is a `Map<str, str>` filled in season order (Rust: `BTreeMap<i32, String>`).

Not started: see the list of files in `engine-rs/src/content` with no `.blood` beside these.
