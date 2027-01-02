# audiosync (Rust `engine-rs/src/audiosync` -> `blood/engine/audiosync`)

Evidence: `blood check` clean; `blood test engine/audiosync` (native) 70 passed, 0 failed. The end-to-end
case is `engine/player_runtime/session_audio_tests.blood` (fake sound and recogniser; the delay reaches
the player). **Nothing here has run against the real DLLs or on Windows.**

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

## Only Windows can prove (assumptions about the DLLs)
1. `libmpv-2.dll` and `sherpa-onnx-c-api.dll` (v1.13.8, with the DLLs it depends on) sit in one of the
   folders searched for player_bridge.dll. Loaded with LOAD_WITH_ALTERED_SEARCH_PATH. No fallback to the
   system search path (the Rust has one) and NUVIO_PLAYER_BRIDGE_DIR is not honoured (as for the player).
2. x86-64. The exported names are as listed in sound_native and have the signatures of the libmpv client
   API and of sherpa v1.13.8 `c-api.h`.
3. `mpv_event` starts with `int event_id`; the ids used are 1, 7, 8 and 21. `mpv_command` takes a
   NULL-terminated array of `char*`. Strings are UTF-8.
4. The second mpv writes raw 32-bit float, mono, 16 kHz sound to a file that can be read and measured
   while mpv still has it open.
5. `mpv_terminate_destroy` returns quickly.
6. The recogniser config is 608 bytes with the offsets in sherpa_layout (taken from the Rust structs,
   not from the C header). In the result, timestamps is at byte 8, count at 16, the token array at 32;
   timestamps are 32-bit floats.
7. The provider string is `cpu:<cpu.conf path>`, as in the Rust.
8. Loading the model and decoding one stretch of speech block the listening thread, so closing a film
   during a model load can take longer than a second. The player thread is not blocked.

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
