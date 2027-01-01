# Known issues

Every entry was checked against the code on 2027-01-01. That check read the code; it did not try each case in the running app.

## Problems

### Media servers are saved on one computer only

Plex, Jellyfin, Emby and Silo servers are not sent to your Nuvio account. You have to add them again on another computer. Signing out also removes them from this computer, and signing back in does not bring them back.

*In the code:* `media_server_sync` is switched off in `engine-rs/src/core/network/server_configuration.rs`. The sync code exists (`MediaServerSync` in `engine-rs/src/account/sync.rs`), but the server functions it calls were missing when this was first noted. Add and test those before switching it on.

### "Resolve playable links" can stay off after a service is disconnected

If you disconnect your only connected service (TorBox or Premiumize), the switch is saved as off. Connecting a service again does not turn it back on. The same can happen when the service is disconnected on another device.

*What to do:* turn it back on under **Settings → Integrations → Connected Services**.

*In the code:* `set_provider_api_key` in `engine-rs/src/debrid/debrid_settings_repository.rs` saves "off" when no service is left. The switch was first reported as turning itself off on 2026-10-17, and the cause of that report was never confirmed. Of the two causes suspected then, incomplete synced settings no longer turn it off, and a key that loads late no longer does either.

### Folders in a shared collection can show the same unrelated titles

Some shared collections use custom lists from their author's AIOMetadata add-on. If your own AIOMetadata does not have those lists, several folders can show the same unrelated titles, with no warning.

*What to do:* adding the same lists to your own AIOMetadata, or choosing other sources for the folder, should help. Neither has been tried.

*In the code:* `find_collection_catalog` in `engine-rs/src/home/collection.rs` asks the add-on for a list even when the add-on does not offer it. That is deliberate, because some unlisted lists do work. AIOMetadata 4.1.0 answered unknown lists with one default list when tested on 2026-11-22.

### Traditional Chinese computers get Simplified Chinese

With the app language left on the device setting, a computer set to Chinese for Taiwan, Hong Kong or Macau gets Simplified Chinese.

*What to do:* in Settings, set **App language** to **Chinese (Traditional)**.

*In the code:* `pickLocale` in `desktop-ui/src/i18n/strings.ts` has no rule linking those regions to `zh-Hant`.

## Missing controls

- **Audio delay:** the sound cannot be shifted earlier or later.
- **Center mix:** dialogue cannot be made louder than the rest of the sound.

The player has no support for either yet, so both need work in the player as well as a control on screen. To make everything louder, drag the player's volume slider above 100%, up to 200%.

## Not yet tried for real

- **Plex and Silo sign-in:** there is no record of a sign-in to a real Plex or Silo server, including Plex Home PINs and Silo profile PINs.
- **Watch parties:** they were tried with one phone and one computer on the old engine. There is no record of a real party since the engine was rewritten in Rust. A guest may not get the host's link automatically; downloaded files and some media-server videos are never shared.
