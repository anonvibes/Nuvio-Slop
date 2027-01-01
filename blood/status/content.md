# content: what is not ported yet

Done: `json`, `addon_models`, `meta_details_models`, `addon_manifest_parser`, `addon_manifest_cache` (the
cache itself), `meta_details_helpers` (pure parts).

Left out, and why:
- `addon_manifest_cache`: reading/writing storage and the delayed save (not done yet).
- `meta_details_helpers`: `rating_reference` (needs the tracking media reference).
- `MetaDetails.season_posters` is a `Map<str, str>` filled in season order (Rust: `BTreeMap<i32, String>`).

Not started: see the list of files in `engine-rs/src/content` with no `.blood` beside these.
