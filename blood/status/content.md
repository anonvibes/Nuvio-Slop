# content: what is not ported yet

Done: `json`, `addon_models`, `meta_details_models`, `addon_manifest_parser`, `addon_manifest_cache` (the
cache itself), `meta_details_helpers`, `profile_addon_import`, `shuffle` (picker, settings, storage;
the caller passes the profile and random generator).

`calendar` has its pure parts (schedules, days, followed shows).

Left out, and why:
- `calendar`: the repository and its storage (loading, fetching, watching for changes).
- `addon_manifest_cache`: reading/writing storage and the delayed save (not done yet).
- `MetaDetails.season_posters` is a `Map<str, str>` filled in season order (Rust: `BTreeMap<i32, String>`).

Also done (2027-01-02, against stand-in servers): `addon_platform`, `addon_repository` (`addons.*`),
`meta_details_repository` (`details.load`, `.extras`, `.person`, `.entity`, `.entity.page`), `trailer`
(`trailers.resolve`, `.resolveHover`).

Left out of those:
- KidsScreen filtering of title details and other events is NOT ported: a Kids profile is not protected there.
- Add-ons: no background refresh or retry backoff, push not debounced, no pending-session check, only UTF-8,
  Home not reloaded after a change, manifest prefetch, profile add-on import/snapshots, player and library
  events to add-ons.
- Details: no server (Plex/Jellyfin) titles, MDBList ratings, Simkl "more like this", overall time limits,
  episode progress refresh or custom poster pattern; TMDB is always the preferred "more like this" source.
- Trailers: addresses are probed one at a time, no two-extraction or 30 second limit, no slim HLS file is
  written for the native player (the master address is returned), no IPv6-first lookup; the player runtime
  does not call it yet.
- The other content/bridge.rs methods (calendar, ratings, comments, episodes, meta screen settings).

Not started: files in `engine-rs/src/content` with no `.blood` beside these.

`calendar_repository` (2027-01-02, stand-in server only): `calendar.snapshot`. Opening the screen fetches
what is due; there is no background refresh when the lists change. Left out: Simkl anime watched marks,
"next up" shows that are not yet in the stored schedule, and tracking services' sibling ids and dropped shows.

2027-01-02: `details.watched.*`, `details.shuffle.snapshot/pick/save` (`shuffle_service.blood`) and
`random.pick` (`home/random_pick.blood`) are served. Tests: `watched_routes_tests.blood`,
`shuffle_pick_routes_tests.blood`, against stand-in servers.
