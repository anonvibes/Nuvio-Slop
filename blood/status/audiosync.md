# audiosync (Rust `engine-rs/src/audiosync` -> `blood/engine/audiosync`)

Evidence: `blood test engine/audiosync` (native) was 70 passed on Linux. On Windows with `--dev` all 71 pass; 5 heavy
alignment cases need more than the 30 s limit there (`--timeout=600000`). End-to-end with fakes:
`engine/player_runtime/session_audio_tests.blood`. **It has also run on Windows against the real DLLs, in the real
app window** (see below).

## Ported
Same file names as the Rust: audio_sync_languages (from desktop/mpv helpers), audio_sync_settings,
audio_sync_status, subtitle_sync_status (`SpeechModelState` only), audio_sync_tracker, asr (asr_tokens,
asr_model_files, asr_sync_engine, subtitle_bridge, word_anchor_matcher, speech_segmenter),
dialogue_spot_planner, fft, playlist_cost, silero_vad, speech_analyzer, speech_timeline,
subtitle_audio_aligner, subtitle_candidate_pool, subtitle_speech_track, spot_audio_sync_engine,
and `SyncModelTimeMapping` from mpv_spot_audio_sync_fallback (sync_model_mapping).

Now wired to the app:
- libmpv_spot_reader -> spot_reader (a step machine); sherpa_ffi and desktop_speech_recognizer ->
  sound_native, sherpa_layout; desktop_asr_model -> asr_model (silero_vad_v5_16k.bin -> silero_weights)
- mpv_spot_audio_sync_fallback and desktop_audio_sync_fallback -> audio_fallback, with audio_mailbox
  (what passes between threads) and audio_threads (network, model download and listening threads)
- Called from subsync_auto/service (only when the subtitle search finds no fit),
  player_runtime/session_subsync and the speech-model bridge methods.

## Files the finished app folder needs
In `backend\` (the folder with `nuvio-backend.exe`, beside `libmpv-2.dll` and the msvcp140/vcruntime140 files):
- `sherpa-onnx-c-api.dll` (v1.13.8)
- `onnxruntime.dll` (the one shipped with that sherpa build)
The speech model is not shipped: the app downloads it (74 MB) to `<data>/audiosync/asr/`.

## Proven on Windows (real window, practice mode, own stand-in add-on)
A 429 s film with Windows-voice English speech and a subtitle made 6 s late:
- The speech model downloaded from the Settings button (progress shown, then "Downloaded").
- The recogniser loaded, the second mpv sampled the sound, and the lock was -6173 ms (-6089 ms provisional).
  The retimed copy was on the player: the film showed the right line at the right time.
- The config layout (608 bytes) and the result offsets match `offsetof()` on the v1.13.8 `c-api.h` from GitHub.
- Closing the app while it was listening: both processes gone in under 1 s, the temporary sound file gone.
- Esc sent to the app window while listening, 3 of 3: film closed in about 2 s (harness overhead included),
  nothing more was logged and the temporary file was gone. Esc posted straight to the film's own web page is
  unreliable in the off-screen harness, with audio sync off too, until the film has been clicked (2 of 2 after
  a click).
- Four plays in one session: engine working set 33 MB before, 410-490 MB with the model
  loaded (no growth from play to play), 106 MB a little over 3 minutes after the last one (the rest not traced).
- Without `sherpa-onnx-c-api.dll` or `onnxruntime.dll`: "speech recognizer unavailable", the film plays and the
  engine lives. Missing only `onnxruntime.dll` used to crash the engine: Windows gave the speech library the
  old one in System32. Now the recogniser is loaded only after the one beside it (`sound_native`).

How it was run: practice mode in a fresh data folder; the two switches were set by an engine call and seen on
in Settings; the shift was read from the retimed subtitle file, not from a delay number.

## Not proven
- A real film with real actors (only Windows' synthetic voice), HLS/DASH or a remote server, sampling mode High.
- What a sync without the speech model finds for a real film (here there was no matching reference).
- Closing exactly during the model load (closing within a second of the film appearing took under 2 s).
- `NUVIO_PLAYER_BRIDGE_DIR` is not honoured and there is no fallback to the system search path (as for the player).
- An `onnxruntime.dll` of the wrong version placed beside the speech library would still crash.

## Differences
- `SpotAudioSyncEngine` queues `SpotEffect`s which audio_fallback performs; `AsrSyncEngine` returns locks
  instead of calling callbacks. The owner supplies the clock (`now_ms`).
- One listening thread and one thread for subtitle downloads (one download at a time). Playlist and size
  requests go through the auto sync HTTP service (which adds its default User-Agent).
- The fallback is given the other subtitles known when auto sync starts, not ones an add-on adds later.
- Log lines are collected (not called back); a few number formats in them differ from Rust.
- The FFT cache and the per-reference local-shift cache are not kept (speed only).
- Rust regexes in playlist_cost are hand-written scans.
- The non-word split uses `std.text.is_alphanumeric`.
- The Rust "never picks an unrelated file" case is cut to one shorter film (time limit per test).
- The tests need the native engine (too heavy for the VM).

## Not ported
- `SubtitleSyncStatus` state holder.
