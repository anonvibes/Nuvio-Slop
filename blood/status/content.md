# content: what is not ported yet

Done: `json`, `addon_models`, `meta_details_models`, `addon_manifest_parser`, `addon_manifest_cache` (the
cache itself), `meta_details_helpers`, `profile_addon_import`, `shuffle` (picker, settings, storage;
the caller passes the profile and random generator).

`calendar` has its pure parts (schedules, days, followed shows).

Left out, and why:
- `calendar`: the repository and its storage (loading, fetching, watching for changes).
- `addon_manifest_cache`: reading/writing storage and the delayed save (not done yet).
- `MetaDetails.season_posters` is a `Map<str, str>` filled in season order (Rust: `BTreeMap<i32, String>`).

Not started: see the list of files in `engine-rs/src/content` with no `.blood` beside these.
