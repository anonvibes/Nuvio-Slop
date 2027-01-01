# social

Evidence: `blood test engine/social` from `blood/` (58, native), `blood check engine` clean and
`blood build` in `engine/` (2027-01-02). Stand-in servers only; nothing was run on Windows or against
real Discord.

| Rust file | Blood file | State |
| --- | --- | --- |
| data_saver.rs | social/data_saver.blood, data_saver_filter.blood, data_saver_store.blood | done |
| appearance.rs, notifications.rs, controller_sound.rs | same names | done |
| appearance_bridge.rs, data_saver_bridge.rs | same names (home rows also use home/preferences_bridge.blood) | every method wired |
| party_models.rs, party_sync.rs, party_chat.rs, party_api.rs | same names | done |
| party_repository.rs | party_repository.blood, party_actions.blood, party_runner.blood | done |
| party_channel.rs | party_channel.blood | done; tested against a stand-in live channel |
| party_bridge.rs, mod.rs | party_bridge.blood, service.blood | every method and snapshot wired |
| discord_presence_manager.rs | discord_activity.blood, discord_client.blood | done; tested against a stand-in on a Unix socket |

The watch party inside the player is in `player_runtime/session_party_host.blood`.

## Differences and limits

- Notifications have no bridge methods in Rust either; the one setting is synced by account.
- Party server calls run on the party thread, so a slow call delays reading the live channel.
- The server's party switch is not re-read when the app returns to the foreground.
- Discord: opening and reading the Windows named pipe has not been tried on Windows. Reading waits with
  no time limit, so a Discord that stops answering would delay app shutdown.
- `run_social` starts both the party and Discord threads: one more `fork` in `bridge.serve` fails to
  lower with Blood 0.0.30 (`BIR ownership rule UseUninit`), and `blood check` does not catch it.
