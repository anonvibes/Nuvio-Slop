# Kids profiles (child safety)

Rust: `account/kids.rs`, `runtime/kids_publish.rs` and the places that call them.
Blood: `engine/account/kids.blood` (rules), `engine/account/kids_bridge.blood` (the bridge), wired in
`engine/routes.blood` and `engine/bridge/server.blood`.

Tests: `blood test engine/kids_routes_tests.blood` (from `blood/`), plus `engine/account/kids_tests.blood`
and `kids_bridge_tests.blood`. All against stand-in servers; no real KidsScreen, account or media server
was contacted.

Every call, reply, first snapshot and screen update passes the Kids filter. Only titles KidsScreen allowed
are shown; a title it refused, did not answer about, or could not be asked about stays hidden.

## Done

"Test" is the name after `kids:` in `kids_routes_tests.blood`.

| Place | What a Kids profile gets | Test |
| --- | --- | --- |
| Home rows and banner (`home.snapshot`, "home") | checked titles at once, the rest as they are checked (first 24 first) | home shows only judged titles...; the first home titles are sent before... |
| Home add-ons | the KidsScreen add-on only; none if it is not set up | home rows come from the KidsScreen add-on only |
| Home when a screen connects | sent progressively, not after the whole list | same two Home tests (the filter); the connect step itself has no test |
| Continue watching, home extras, resume prompt | hidden unless allowed | home shows only judged titles; every other list... |
| Title details (`details.load`, "details") | refused, or an empty page; the title is checked before anything shows | a details page checks its own title...; title details, extras... |
| More like this, collection, extras | filtered | title details, extras, person and company pages |
| Person and company pages | filtered | same |
| Every other `details.*` with a title | refused unless allowed | a call that opens or saves a title is checked first |
| Streams (`streams.load`) | refused unless allowed | a call that opens or saves... |
| Playing a stream (`playback.start`) | refused unless its title is allowed | a stream plays only if its title is allowed |
| Random pick | KidsScreen add-on only, and only an allowed title | generic reply filter; no test of its own |
| Episode shuffle | refused unless the title is allowed (a `details.*` call) | as other title calls |
| Library list | filtered | the saved library shows only allowed titles |
| Library add and remove | refused unless allowed | a call that opens or saves... |
| Downloads list | filtered | downloads show and change only allowed titles |
| Pause, resume, retry, remove a download | refused unless allowed | same |
| Download choices, starting and playing a download, playing a cloud file | refused unless allowed (cloud files always) | `download_actions_routes_tests.blood` |
| Watched, collections, folders, catalog, discover | filtered (most of these screens are not served yet) | every other list sent to the screens... |
| Calendar | filtered | same |
| Search history | emptied | cloud files and search history are emptied |
| Cloud library | emptied | same |
| Media servers | refused, shown as none | media servers are refused and shown as none |
| Plugins | as Rust: no rule of their own; their streams pass the `streams.load` and playback checks | a call that opens or saves... |
| Trailers | as Rust: no rule of their own; a trailer is reached from a title page that was checked | a call that opens or saves... |
| Rating service unreachable | everything refused or hidden | an unreachable rating service refuses everything |
| Kids setting changed on another device | loaded titles dropped, add-ons and Home read again | a changed Kids setting drops what was loaded before (the step that notices it has no test) |
| Switching profile | loaded title details dropped | none |
| New profile's default add-on | not installed for Kids | `content/addon_repository.blood`; no test of its own |
| KidsScreen add-on kept in the list | added and switched on | `content/addon_models_tests.blood` |
| Copying add-ons into a Kids profile | Cinemeta-style catalogs left out | `account/bridge_tests.blood` |
| TMDB requests | through KidsScreen's proxy | `metadata` and `account/kids_tests.blood` |
| Search, Discover, catalog pages | KidsScreen add-on only, and only allowed titles | search and Discover show allowed titles only (`browse_routes_tests.blood`) |
| TMDB extras off by default, synced choice | as Rust | `metadata/tmdb_settings*_tests.blood`, `account/sync_tests.blood` |
| Adult profiles | nothing changed, nothing asked | adult profiles are not filtered |

## Not done (closed to Kids: the method is not served, so nothing is shown)

Test: "nothing that is not served yet answers at all".

- Media servers (Plex, Silo, Jellyfin, Emby).
- Setting up a Kids profile (`profiles.kids.configure`): it has to be set up in the current app.

## Differences from Rust

- When a Kids setting changes, Rust also stops playback. Blood does not yet.
- Rust asks KidsScreen about several batches of 200 at once; Blood asks one after another.
- Rust drops an answer if the profile changed while TMDB was being asked through the proxy; Blood does not.
- The Plex art link rewriting that shares these filters in Rust is not ported.

## Not checked

- Tried once for real on Linux (built engine, stand-in add-on and rating service, Kids profile, over the
  local server): no blocked or unjudged title in any reply or screen update, and Home settled to loaded.
  Not tried on Windows.
- No run with the real KidsScreen service or a real account.
- The screens (`blood/app`) were not looked at with a Kids profile.

## Noticed, not changed

- `bridge/server.blood` closes a connection that asks for `Connection: close` before sending the reply.
