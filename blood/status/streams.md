# streams

Evidence: `blood test engine/streams` from `blood/` (native), 44 pass.

| Rust file | Blood file | Blood tests | State |
| --- | --- | --- | --- |
| stream_models.rs | streams/stream_models.blood | 5 | done except `StreamsUiState` (not ported yet) |
| stream_helpers.rs | streams/stream_helpers.blood | 13 (Rust 8) | done |
| stream_badges.rs | streams/stream_badges.blood, pattern_regex.blood | 5 | rules, parser, matching done; settings repository not ported yet |
| stream_auto_play.rs | streams/stream_auto_play.blood, stream_quality.blood | 6 (Rust 5) | done |
| plugin_models.rs | streams/plugin_models.blood | 4 | done |
| stream_link_cache.rs | streams/stream_link_cache.blood | 4 | done; the profile number is a parameter |
| plugin_crypto.rs | streams/plugin_crypto.blood | 7 | done; `plugin_get_random_values` untested (needs the real system) |

Notes
- The two `torrent/debrid` enums are written with the Rust spelling (`CACHED` and so on).
- `nuvio.content.json_object` (content area) does not compile; stream_helpers has its own `object_field`.
- Blood `regex` (pure Blood, PCRE for look-arounds) replaces the Rust `regex` crate.
- Blood std has no plain AES block cipher (only GCM with a 12 byte nonce), so the AES modes plugins use are written in Blood and checked against Node's `crypto`.
