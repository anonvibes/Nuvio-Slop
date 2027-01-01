# player (the video player DLL, `player/native/windows`, in Blood)

`blood/player` builds `player_bridge.dll` with the C++ DLL's exports. libmpv, WebView2 and Windows are the
only outside parts. Nothing in the app uses it yet: the C++ DLL is still the one in use.

Build (from `blood/`, `BLOOD_CC` set): `blood build player --emit cdylib -o <folder>/player_bridge.dll`.
Put `libmpv-2.dll` and `WebView2Loader.dll` beside it.

Evidence: `blood check player` ok; `blood test player --engine native` 17 pass;
`blood test engine/native --engine native` 42 pass with `NUVIO_PLAYER_BRIDGE_DIR` on the Blood DLL.

## Seen side by side with the C++ DLL (own test window, local files, same results)

Video with sound track and subtitle selection, external subtitles and their styling, controls page,
pause/seek/speed/volume/resize, borderless fullscreen, picture-in-picture, moving to a second window,
seek-bar thumbnails, warm-up, end of file, closing, a missing file, 50 open/close cycles.
HDR10, Dolby Vision 5 and 8.1, HLG: same video settings and screenshots (screen was SDR).
Plain HTTP from this PC with custom headers and `demuxer-lavf-o`.
Controls were driven by page scripts and window messages.
Read-back in a running player covered only the fast GPU profile (this PC); the other profile is covered by tests.
The order of the `hideChrome` events varies from run to run in both DLLs. One early small-window screenshot
showed Blood's controls still up; three reruns of that step showed them hidden in both.
The options test was seen to fail on a changed `tone-mapping` value.

## Not tried

A real HDR display; real mouse and keyboard (including F11 inside the controls page); dragging or resizing
picture-in-picture by hand; playing inside the Nuvio app; internet streams and HLS; whether sound is audible.

## Differences from the C++

- `NUVIO_PLAYER_DATA_DIR`, if set, replaces `%LOCALAPPDATA%\Nuvio` (added for testing).
- The DLL's global handle is kept in a process environment variable `NUVIO_BLOOD_PLAYER_<pid>_<module>`.
- Extra exports beside the C++ ones: `blood_*` and `nuvio_cb_*`.
