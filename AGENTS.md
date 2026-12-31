# Nuvio-Slop

A personal, vibe-coded desktop media app: a fork of [Nuvio Desktop But Better](https://github.com/MichaelCommitsAt3AM/NuvioDesktopButBetter), itself a fork of [Nuvio Desktop](https://github.com/NuvioMedia/NuvioDesktop). The owner is not a developer. It is not actively maintained and nothing here is contributed back unless the owner asks.

`CLAUDE.md` and `AGENTS.md` carry the same guidance; change both together.

## How the app is put together

- `desktop-ui/`: the React screens and the Rust/Tauri shell. This is the app.
- `desktop-bridge/`: connects the screens to the Kotlin backend. Its contract is `desktop-bridge/contract/schema.json`.
- `composeApp/`: the Kotlin backend and native video player. Kotlin owns sign-in, sync, storage, stream lookup and playback; do not duplicate that logic in React or Rust.
- Only Windows and Apple Silicon Mac are built. The Android, iOS and old Compose screen code has been removed; `iosApp/Configuration/Version.xcconfig` stays because every desktop build reads it.

## Working on it

- Change whatever serves the owner. There is no upstream compatibility, parity, sync schedule or PR rule to follow.
- The app signs in to the official Nuvio service (`OfficialServerMode.kt`). A few writes that need the parent fork's own server are switched off; keep them off.
- Settings and collections are uploaded by observers started in `DesktopBridgeRuntime.updateProfileSync`.
- In-app updates are off on purpose.
- Screen tests: `npx vitest run` in `desktop-ui`. Check an isolated profile before running any Kotlin test.
- Plain language for anything a user reads.

## Pull requests

This is a fork with several remotes, so T3's `pull_request_*` tools and a plain `gh pr ...` act on the parent project. Do not use them here. Push with `git push origin <branch>`, then `gh pr create -R anonvibes/Nuvio-Slop --base slop --head <branch>`, then link that URL.

## Spending less compute

On a modest laptop a full Kotlin build takes about 10 minutes, and much longer when other work is running. After that only what changed is rebuilt, in 1 to 3 minutes.

- Batch Kotlin edits and compile once. Screen-only changes do not need the engine build.
- In a new work folder, copy `local.properties` from the folder that built this code last (never commit it) and build once before changing any Kotlin. Gradle then fetches the stored result instead of compiling, and your own changes build quickly. With other settings it compiles everything.
- Quick Kotlin builds can, rarely, report an error that is not there or accept code that a full build refuses. If an error makes no sense, or a release fails on code that built here, delete `composeApp/build/kotlin` and build with `--no-build-cache`.
- Run long builds and CI waits once in the background and let the exit notice wake you. No sleep loops or repeated status checks.
- Helpers inside a workflow are the exception. Ending their turn to wait ends them and stops what they started in the background. They run a long command as one ordinary call (not `run_in_background`) with `timeout` at about twice the time they expect, up to 3600000 (an hour); it returns the moment the command ends. To wait for someone else's job they use one such call with a loop that also ends on failure, such as `until grep -qsE 'BUILD (SUCCESSFUL|FAILED)' C:/full/path/build.log; do sleep 5; done`. Never one long `sleep`.
- When you plan a workflow, give all builds and timed runs to one helper: this laptop does one at a time.
- Some player files are thousands of lines. Search first, then read line ranges.
- One thread per shipped item. Start a new one with a short handoff when the context gets large.
- Use at most 3 or 4 helper agents, on a lighter model for searching and mechanical work.
- Search text with the Grep tool and file names with Glob, several calls in one message. On the command line use `git grep`; `grep -r` takes several times as long. Grep skips what git ignores, such as build output and logs, and `git grep` also skips files not yet added: to search those, give Grep that file or folder as its path.
- While iterating run only the affected tests; run the whole screen suite once at the end.

## Releases

`.github/workflows/slop-release.yml`, run by hand with a tag. It builds Windows and macOS downloads from the `slop` branch using the `NUVIO_LOCAL_PROPERTIES` secret, which holds only the Nuvio sign-in settings and the Simkl app ID and name (the owner chose to publish them, 2026-12-30). Never add other keys to it or commit `local.properties`: they would be published. Release notes are in `docs/releases/slop.md`.

If GitHub has no Mac free, `retry-missing-machines.yml` asks again by itself for about 6 hours. Do not start the run again by hand; cancel it to stop the asking.

The repository is public. Publish only when the owner asks.
