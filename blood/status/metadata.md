# metadata port status

Done and tested (`blood test engine/metadata`; the settings storage test needs the native run):
language, age-rating regions, TMDB image choice, TMDB address building and names, TMDB settings
(values, sync keys, kids proxy address, saved settings and sync payload), TMDB answer types and the
mapping onto a title (ratings, release dates, credits, people, related, collections, seasons,
trailers, applying it), MDBList values and decoders, library lists, sign-in types, settings (with
saved settings and sync payload), ratings, history/scrobble payloads, progress projection, episode
mapping, the network-free half of the MDBList HTTP client, the episode-mapping season rules, and TMDB
fetch with the profile's own key (against a stub).
No real service was contacted and no real saved data was touched.

Differences from Rust:
- Kids proxy address: stricter than Rust's URL parser (an unusual spelling gets no proxy).
- MDBList timestamps: only two-digit fields are accepted.
- The talk-show host check is hand written instead of a regex.
- Request addresses do not percent-encode the path (only our own fixed paths are used).
- Saved-settings functions take the profile id and return values; the caller holds state and emits.
- Clearing the pending TMDB key reads then writes (not one locked update).
- `apply_enrichment` takes the "more like this" source preference as an argument.

Not done:
- TMDB services built on fetch (not reached yet): caches, person and company pages, browse rails, trailer fetch,
  enrichment, TmdbService id lookups, progressive enrichment; the kids-screen proxy path (needs the session).
- MDBList network (not reached yet): sending and its retry loop (needs a fakeable wait), sign-in, account, sync, tracker, library changes, ratings
  service, episode mapping service.
- Repositories with events (TMDB and MDBList settings) and their effects on other areas.
- metadata_settings_bridge.rs: it drives content's meta screen settings, which the app does not hold
  yet, so no bridge methods or routes are registered.
- Rust tests that need a service or network, and the "release state" case of the release tests.

Tests condensed from Rust: the 0.00..100.00 percent loop in the progress tests is only covered by single
values; `library` and `ratings` tests are the network-free ones. `apply_enrichment` groups for
collections, trailers, season posters and "more like this" have no test of their own.
