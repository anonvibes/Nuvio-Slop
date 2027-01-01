# streams

Evidence: `blood test --engine vm` on the files listed. `core/` does not exist yet, so no services.

| Rust file | Blood file | Blood tests | State |
| --- | --- | --- | --- |
| stream_models.rs | streams/stream_models.blood | 5 | done except `StreamsUiState` (needs library `DownloadStreamFilterMode`) |
| stream_helpers.rs | streams/stream_helpers.blood | 13 (Rust 8) | done |

Notes
- The two `torrent/debrid` enums are written with the Rust spelling (`CACHED` and so on).
- `nuvio.content.json_object` (content area) does not compile; stream_helpers has its own `object_field`.
- Blood `regex` (pure Blood, PCRE for look-arounds) replaces the Rust `regex` crate.
