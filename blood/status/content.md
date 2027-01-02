# content: what is not ported yet

Done: `json`, add-on models, parser, cache and repository (`addons.*`), title details (`details.*`,
including media server titles, watched marks, shuffle and ratings), `random.pick`, trailers, calendar
(`calendar.snapshot`), profile add-on import and shuffle rules. Tested against stand-in servers only.

Left out:
- `MetaDetails.season_posters` is a `Map<str, str>` filled in season order (Rust: `BTreeMap<i32, String>`).
- Add-ons: no background refresh or retry backoff, push not debounced, no pending-session check, only UTF-8,
  Home not reloaded after a change, no manifest prefetch. Add-ons are not told of library additions and
  removals ("watched" and player events are sent).
- Details: no MDBList ratings, no Simkl "more like this", no overall time limits, no episode progress refresh;
  TMDB is always the preferred "more like this" source.
- Trailers: addresses are probed one at a time, no two-extraction or 30 second limit, no slim HLS file is
  written for the native player (the master address is returned), no IPv6-first lookup; the player does not
  play them (the screens open them in the browser).
- Calendar: no background refresh when the lists change, no Simkl anime watched marks, no "next up" shows
  that are not yet in the stored schedule, no tracking services' sibling ids or dropped shows.
