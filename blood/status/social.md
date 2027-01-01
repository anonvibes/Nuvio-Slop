# social

Evidence: `blood test engine/social` from `blood/` (native), 30 pass. No services yet.

| Rust file | Blood file | Blood tests | State |
| --- | --- | --- | --- |
| data_saver.rs, data_saver_tests.rs | social/data_saver.blood | 12 | targets and ranking done; repositories and storage not ported yet |
| appearance.rs | social/appearance.blood | 4 (Rust 2) | done; stateless load/change functions, profile number is a parameter |
| party_models.rs, party_models_tests.rs | social/party_models.blood | 4 (Rust 4) | done |
| party_sync.rs, party_sync_tests.rs | social/party_sync.blood | 10 (Rust 19, grouped) | done; clock takes the times as arguments; party code rules from party_repository.rs included |
