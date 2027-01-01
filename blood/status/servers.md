# Servers (Plex, Silo, Jellyfin/Emby)

`blood check` clean. `blood test engine/servers` (native): 92 of 92 pass. With `--engine vm`: 57 run and pass,
35 are refused because they need native effects (web stubs, the in-memory disk, Unicode text).
Rust has 172 server tests. The ported ones are not one for one: plex.tv sign-in 9 of 10, Plex playback 11 of 16,
Silo 18 of 28. Most service tests check the outcome and the number of requests, not the exact path, headers and
body sent.
Nothing has talked to a real Plex, Silo, Jellyfin or Emby server.

## Ported

- Models, messages, stored JSON, URL helpers, HTTP sending on core (`http_send.blood` is the sending half of
  `http_util.rs`).
- Plex: pictures, mapper, requests, plex.tv sign-in, playback provider.
- Silo: pictures (pure part), mapper, playback bodies, provider (sign-in, browsing, playback, token upkeep).
- Jellyfin/Emby: mapper and provider.
- Matcher logic (pure part), saved credentials, account sync merge, the saved server list (`server_repository`).

## Not ported

- The provider registry (an enum over the three providers) and `ServerRepository.call` / `connect`: running a
  request with a saved sign-in and renewing the token once. Everything below waits on this.
- `server_catalog`, `server_streams`, `server_playback`, `server_watched`, `server_user_state_projection`,
  the matcher service.
- `plex_sign_in_flow`, `silo_sign_in_flow`, `server_sign_in_bridge`, `servers_bridge`: no bridge methods are
  registered, so the screens cannot reach any of this yet.
- `plex_art_proxy` (core has no local web server) and Silo's artwork refresher / `fresh_artwork`.
- Nothing is wired into `nuvio.App`.

## Differences from Rust

- Requests Rust runs side by side run one after another (searches, Silo server discovery, season loading).
- Finding a Plex server tries addresses one at a time, best first, with the normal time limit: a dead address
  can make this much slower than Rust's 8-second parallel probe.
- What Rust keeps inside a provider (running plays, caches, cursors) is a `...Memory` value the caller keeps.
- Tokens are not registered with a log redactor (there is none for secrets yet).
- Plex's "is this file readable" check reads the reply (up to 16 MB) if a server ignores the one-byte request.
- Trimming or lower-casing is ASCII-only in places; the matcher treats only common punctuation as word breaks.
- The tolerant JSON reading accepts some `null`s that Rust would refuse.
