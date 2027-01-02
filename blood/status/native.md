# native (engine-rs/src/native)

Evidence: `blood check` clean; `blood test engine/native` from `blood/`, 42 pass with `NUVIO_PLAYER_BRIDGE_DIR` set;
`blood build` ok and `nuvio --player-check` all ok.

Ported to `blood/engine/native/`: the loader for all 48 functions of `player_bridge.dll`, the player
wrapper and its two callbacks, the host window on its own thread, the session (User-Agent retry, event
routing, volume, tracks, subtitles, resize, picture-in-picture, seek-bar previews, Seekr), the controls
page export, the player runtime's `Player` service (`PlayerNative`) and the service that ties them
together (`PlayerService`).

## Proved with the real DLL

`nuvio --player-check <folder holding player_bridge.dll>`, and the tests when `NUVIO_PLAYER_BRIDGE_DIR`
is set (without it those tests pass without doing anything):
load and C interface version; the calls to a missing player; a bad host window refused with the C++
error text; our own window opened and closed twice; `PlayerService.attach` up to that refusal; the two
callbacks, called by address from a second thread (by us, not by the DLL), arriving through `pump`.

## Never run

A real player: no video, no WebView2, no controls page in a window. So the DLL itself has never called
the event and log callbacks, and fullscreen, picture-in-picture, thumbnails from the DLL, subtitles and
`preload` are untried.

## Wiring

`main.blood` creates the `PlayerService` that the player runtime drives. Never run on Windows with a video.

## Differences from Rust

- A `Player` call made while someone else holds the parked session (for instance from inside `pump`) is
  dropped, not queued.
- No event thread or locks: one owner calls `pump`. Creating, disposing, thumbnail grabs (up to 15 s)
  and subtitle downloads block that caller.
- The controls page is read from files at run time (Blood cannot build them into the program).
- An imported subtitle font is handed to the player by its family name (tests only, not seen on a film).
- No auto-sync wrapper: the `set_subtitle_uri_with_*_auto_sync` calls load the subtitle unsynced.
- The stream warm-up is a plain struct the caller runs; it hands the result to
  `PlayerService.use_warmed_address`. Nothing runs it yet.
- The runtime dependency DLLs that fail to load are skipped without a log line.
- The socket-server tests of the stream warm-up are not ported.
