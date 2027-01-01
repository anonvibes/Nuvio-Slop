# streams

Evidence: `blood test engine/streams` from `blood/` (native), all pass; `blood check` clean.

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
| streams_repository.rs | streams/stream_sources.blood | 3 | source lists, provider grouping, plugin results, screen state rules; the running search (sessions, timeouts, debrid preparation, auto play, server sources) is not ported |
| stream_bridges.rs, mod.rs | - | 0 | not ported: needs the running search and a bridge (below) |
| plugin_repository.rs | streams/plugin_repository.blood, plugin_sync.blood | 4 | done except: background downloads and the search pause, running a scraper (needs the runtime), profiles that share profile 1's plugins (`effective_profile_id`), and treating an unreadable settings file as incomplete |
| plugin_dom.rs | - | 0 | not ported: only the JavaScript runtime calls it; Blood has an `html` package to use then |
| plugin_runtime.rs, js/ | - | 0 | not ported: needs QuickJS through FFI (below) |
| plugin_tests.rs | streams/plugin_*_tests.blood | - | repository cases partly ported; runtime cases not |

Notes
- No bridge methods: `nuvio.App` holds no profile repository (checked at commit 21f381521), so a handler cannot know the active profile. Nothing here is in `routes.blood`; it has only run in tests.
- JavaScript plugin runtime: Blood has no JavaScript engine, so the choice is to call the QuickJS C library through Blood FFI (`guide/ffi.md`). Not started; no QuickJS build is set up.
- The two `torrent/debrid` enums are written with the Rust spelling (`CACHED` and so on).
- `nuvio.content.json_object` (content area) does not compile; stream_helpers has its own `object_field`.
- Blood `regex` (pure Blood, PCRE for look-arounds) replaces the Rust `regex` crate.
- Blood std has no plain AES block cipher (only GCM with a 12 byte nonce), so the AES modes plugins use are written in Blood and checked against Node's `crypto`.
