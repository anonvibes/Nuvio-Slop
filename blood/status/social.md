# social

Evidence: `blood test engine/social` from `blood/` (native), all pass; `blood check` clean.

| Rust file | Blood file | Blood tests | State |
| --- | --- | --- | --- |
| data_saver.rs, data_saver_tests.rs | social/data_saver.blood | 12 | targets and ranking done; playback setting saved (data_saver_store.blood); stream list rules in data_saver_filter.blood (the single-setting setters are not offered) |
| appearance.rs | social/appearance.blood | 4 (Rust 2) | done; stateless load/change functions, profile number is a parameter |
| party_models.rs, party_models_tests.rs | social/party_models.blood | 4 (Rust 4) | done |
| party_sync.rs, party_sync_tests.rs | social/party_sync.blood | 11 (Rust 19, grouped) | done; clock takes the times as arguments; party code rules from party_repository.rs included |
| party_chat.rs, party_chat_tests.rs | social/party_chat.blood | 6 (Rust 5) | state and rules done; sending and fetching are in party_api.blood but not joined up yet |
| notifications.rs | social/notifications.blood | shared 1 | done |
| controller_sound.rs, controller_sound_tests.rs | social/controller_sound.blood | shared 1 | done (uses core BoolSetting) |
| appearance_bridge.rs, data_saver_bridge.rs, party_bridge.rs, mod.rs | - | 0 | not ported: see the bridge note below; most of the appearance bridge is account, home and watch state |
| discord_presence_manager.rs, its tests | social/discord_activity.blood | 3 (Rust 6) | activity mapping only; the pipe to Discord, retry over it and following the setting are not ported |
| party_api.rs | social/party_api.blood | 1 | done; stub server only |
| party_channel.rs, party_repository.rs | - | 0 | not ported: the live channel (websocket) and the repository that runs it (party code rules are in party_sync.blood) |

Notes
- No bridge methods: `nuvio.App` holds no profile repository (checked at commit 21f381521), so a handler cannot know the active profile. Nothing here is in `routes.blood`; it has only run in tests.
- `AppTheme` and `CustomThemeColors` now exist (social/appearance.blood); the account area was waiting for them.
