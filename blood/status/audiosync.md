# audiosync (Rust `engine-rs/src/audiosync` -> `blood/engine/audiosync`)

Evidence: `blood check` clean; `blood test engine/audiosync/*_tests.blood` (native) 56 passed, 0 failed.

## Ported
Same file names as the Rust: audio_sync_languages (from desktop/mpv helpers), audio_sync_settings,
audio_sync_status, subtitle_sync_status (`SpeechModelState` only), audio_sync_tracker, asr (asr_tokens,
asr_model_files, asr_sync_engine, subtitle_bridge, word_anchor_matcher, speech_segmenter),
dialogue_spot_planner, fft, playlist_cost, silero_vad, speech_analyzer, speech_timeline,
subtitle_audio_aligner, subtitle_candidate_pool, subtitle_speech_track, spot_audio_sync_engine,
and `SyncModelTimeMapping` from mpv_spot_audio_sync_fallback (sync_model_mapping).

## Not ported
- libmpv_spot_reader, sherpa_ffi, desktop_speech_recognizer: native library (FFI) code.
- desktop_asr_model (model download), desktop_audio_sync_fallback, the rest of
  mpv_spot_audio_sync_fallback, and the platform/thread/clock parts: these wire the engines to the
  app and the FFI above. Nothing calls the Blood engines yet (no bridge methods).
- `SubtitleSyncStatus` state holder.

## Differences
- No threads: `SpotAudioSyncEngine` queues `SpotEffect`s and the owner performs them and reports back;
  `AsrSyncEngine` returns locks instead of calling callbacks. The owner supplies the clock (`now_ms`).
- Log lines are collected (not called back); a few number formats in them differ from Rust.
- The FFT cache and the per-reference local-shift cache are not kept (speed only).
- Rust regexes in playlist_cost are hand-written scans.
- The non-word split uses `std.text.is_alphanumeric`.
- The tests need the native engine (too heavy for the VM).
