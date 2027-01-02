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

Also done (2027-01-02, against stand-in servers): TMDB requests and caches, id lookups, person and company
pages, browse rails, trailers and (progressive) enrichment; MDBList sending with retries, device sign-in,
token refresh and saved sign-in; `metadata.Service` in the app.

Differences in the new parts:
- TMDB requests run one at a time, with no three-request limit; a profile change during a request is not checked.
- MDBList holds no lock across requests or refreshes; its secrets are not registered with the log redactor;
  the client id has no build setting.

Not done:
- MDBList: edits to your own lists (only the watchlist can be switched), the "added"/"released" orders asked of
  MDBList, and the ratings/metadata services, episode mapping service.
- TMDB and MDBList settings repositories with events; metadata_settings_bridge.rs.
- Rust tests that need a service or network, and the "release state" case of the release tests.

Tests condensed from Rust: the 0.00..100.00 percent loop in the progress tests is only covered by single
values; `library` and `ratings` tests are the network-free ones. `apply_enrichment` groups for
collections, trailers, season posters and "more like this" have no test of their own.

`metadata_settings_bridge` (2027-01-02): `metadataSettings.*` is ported (tested with stand-ins only).

MDBList account and sync (2027-01-02, stand-in server only): `mdblist.snapshot/set/setProviderEnabled/
connect/resume/cancel/disconnect/sync` and the `mdblist` topic. The synced history is saved (Rust's
format) but nothing in Blood reads it into watched, progress or library yet. Signing in needs an MDBList
client id, which Rust takes from local.properties; core has no setting for it, so `mdblist.connect`
answers MISSING_CLIENT_ID (`MDBLIST_CLIENT_ID` in metadata/mdblist/bridge.blood). No automatic 15-minute
sync and no background sign-in polling.

`ratings_bridge` (2027-01-02, stand-in server only): `details.rating.snapshot/set` with MDBList as the
rating service. With Simkl chosen it answers "not available" (Simkl rating writes are not ported).

MDBList lists (`library_service.blood`, stand-in server only): loaded after sign-in, on `mdblist.sync`, when
MDBList is chosen as the library and with the account pull, then every 15 minutes at the most when one of
those happens. They show as the library (`library.snapshot`/`extras`), `mdblist.setListVisible` works, and
`library.add`/`library.remove` switch the MDBList watchlist. The Watched page, calendar and "saved" marks
still read the local library.
