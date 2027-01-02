# streams

Evidence: `blood test engine/streams` from `blood/` (native), all pass; `blood check` clean. Stand-in servers only; nothing was run on Windows.

| Rust file | Blood file | Blood tests | State |
| --- | --- | --- | --- |
| stream_models.rs | streams/stream_models.blood | 5 | done |
| stream_helpers.rs | streams/stream_helpers.blood | 13 (Rust 8) | done |
| stream_badges.rs | streams/stream_badges.blood, pattern_regex.blood | 5 | rules, parser, matching done; settings in stream_badge_settings.blood |
| stream_auto_play.rs | streams/stream_auto_play.blood, stream_quality.blood | 6 (Rust 5) | done |
| plugin_models.rs | streams/plugin_models.blood | 4 | done |
| stream_link_cache.rs | streams/stream_link_cache.blood | 4 | done; the profile number is a parameter |
| plugin_crypto.rs | streams/plugin_crypto.blood | 7 | done; `plugin_get_random_values` untested (needs the real system) |
| stream_background_tests.rs | streams/stream_badge_settings.blood | 2 (Rust 4, grouped) | done; profile number is a parameter |
| streams_repository.rs | streams/stream_sources.blood, stream_search.blood | 3 + search 2 | source lists and the running search (saved link, auto play, debrid preparation, add-on, plugin and media-server groups) |
| stream_bridges.rs, `streams.load` | streams/bridge.blood, plugins_bridge.blood | 2 + 1 | done, in `routes.blood` |
| server_streams.rs | servers/server_streams.blood | 0 | media-server sources in the list; not covered by a test |
| plugin_repository.rs | streams/plugin_repository.blood, plugin_sync.blood, plugin_runner.blood | 4 | done except: background downloads, pausing plugin search during playback, and treating an unreadable settings file as incomplete |
| plugin_dom.rs | streams/plugin_dom.blood, plugin_html.blood | 2 | done; the page parser is our own (Blood `html` only handles entities), so badly nested pages may read differently from Rust |
| plugin_runtime.rs, js/ | streams/plugin_runtime.blood, quickjs/ | 3 | done with QuickJS-ng 0.19.0 built from source (`quickjs/`); the 60 s time limit and abandoned requests have no test |
| plugin_tests.rs | streams/plugin_*_tests.blood | - | repository cases partly ported; runtime cases not |

Notes
- Every listed stream is registered with the player; ids start `s-`.
- The player panels ask the same add-ons, plugins and media servers as the stream screen, and the two share each source's lookup (`streams/shared_fetch.blood`: a running one is waited for, one that found streams is kept 15 minutes, and a panel's reload asks again). Rust shares whole searches, and its panels also get debrid preparation; here the panels do not.
- Not ported in the search: lookup cache and parallel library lookups, the 20 s debrid cache-check timeout (requests rely on HTTP timeouts).
- Not tested: media-server, debrid and plugin groups inside a search, auto-play timers.
- `quickjs/nuvio_js.c` is the C face of the engine; `quickjs/scripts.h` is generated from `quickjs/js/` by `gen_scripts.py`. Rebuilding the engine adds about half a minute to a clean build.
- The two `torrent/debrid` enums are written with the Rust spelling (`CACHED` and so on).
- `nuvio.content.json_object` (content area) does not compile; stream_helpers has its own `object_field`.
- Blood `regex` (pure Blood, PCRE for look-arounds) replaces the Rust `regex` crate.
- Blood std has no plain AES block cipher (only GCM with a 12 byte nonce), so the AES modes plugins use are written in Blood and checked against Node's `crypto`.
