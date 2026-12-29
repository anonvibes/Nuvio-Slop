# Nuvio-Slop

A personal, vibe-coded desktop media app: a fork of [Nuvio Desktop But Better](https://github.com/MichaelCommitsAt3AM/NuvioDesktopButBetter), itself a fork of [Nuvio Desktop](https://github.com/NuvioMedia/NuvioDesktop). The owner is not a developer. It is not actively maintained and nothing here is contributed back unless the owner asks.

`CLAUDE.md` and `AGENTS.md` carry the same guidance; change both together.

## How the app is put together

- `desktop-ui/`: the React screens and the Rust/Tauri shell. This is the app.
- `desktop-bridge/`: connects the screens to the Kotlin backend. Its contract is `desktop-bridge/contract/schema.json`.
- `composeApp/`: the Kotlin backend and native video player. Kotlin owns sign-in, sync, storage, stream lookup and playback; do not duplicate that logic in React or Rust. The old Compose screens are no longer used.
- `androidApp/`, `iosApp/`: not built or maintained here.

## Working on it

- Change whatever serves the owner. There is no upstream compatibility, parity, sync schedule or PR rule to follow.
- The app signs in to the official Nuvio service (`OfficialServerMode.kt`). A few writes that need the parent fork's own server are switched off; keep them off.
- Settings and collections are uploaded by observers started in `DesktopBridgeRuntime.updateProfileSync`.
- In-app updates are off on purpose.
- Screen tests: `npx vitest run` in `desktop-ui`. Check an isolated profile before running any Kotlin test.
- Plain language for anything a user reads.

## Spending less compute

On a modest laptop a change to shared Kotlin costs about 10 minutes to compile.

- Batch Kotlin edits and compile once. Screen-only changes do not need the engine build.
- Run long builds and CI waits once in the background and let the exit notice wake you. No sleep loops or repeated status checks.
- Some player files are thousands of lines. Search first, then read line ranges.
- One thread per shipped item. Start a new one with a short handoff when the context gets large.
- Use at most 3 or 4 helper agents, on a lighter model for searching and mechanical work.
- While iterating run only the affected tests; run the whole screen suite once at the end.

## Releases

`.github/workflows/slop-release.yml`, run by hand with a tag. It builds Windows and macOS downloads from the `slop` branch using the `NUVIO_LOCAL_PROPERTIES` secret, which holds only the Nuvio sign-in settings. Never add other keys to it or commit `local.properties`: they would be published. Release notes are in `docs/releases/slop.md`.

If GitHub has no Mac free, `retry-missing-machines.yml` asks again by itself for about 6 hours. Do not start the run again by hand; cancel it to stop the asking.

The repository is public. Publish only when the owner asks.
