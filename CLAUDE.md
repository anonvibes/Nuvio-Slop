# Nuvio Trash

A personal, vibe-coded desktop media app: Nuvio-Slop with its engine rewritten in Rust. The owner is not a developer. Private repository `anonvibes/Nuvio-Slop` (called Nuvio-Trash until 2027-01-01; this folder kept its name), branch `main`. GitHub Actions are switched off there.

`CLAUDE.md` and `AGENTS.md` carry the same guidance; change both together.

## How the app is put together

- `desktop-ui/`: the React screens and the Rust/Tauri shell.
- `engine-rs/`: the new Rust engine (sign-in, sync, storage, stream lookup, playback control). Read `engine-rs/PORTING.md`. The native video player is C++ (`player_bridge.dll`). Two areas are separate packages in `engine-rs/crates/`: `nuvio-replay-cache` (the player's download memory) and `nuvio-subtitle-sync` (the sums behind subtitle timing). The engine offers them under their old paths, and neither may depend on the engine (the timing package's tests do borrow `src/core/random.rs` by path).
- `player/`: the C++ video player, its on-screen controls, fonts and icons. `contract/schema.json`: what the screens and the engine agree on. `locales/`: the screen text and its translations. `version/`: the app version.
- The old Kotlin engine was removed on 2027-01-01 (the owner's call). To see how it behaved, read it from the git tag `kotlin-final`, e.g. `git show kotlin-final:composeApp/...`.
- The shell starts the engine packaged beside it (`resources/backend/nuvio-backend.exe`); `NUVIO_BRIDGE_RUST_BACKEND` points it at another one.
- Official app (`github.com/NuvioMedia/NuvioDesktop`, branch `Dev`): brought up to date through commit `39b819df2` (2027-01-02). Usenet was skipped on purpose. Start the next sync from there.

## Safety

- The engine starts in practice mode. `NUVIO_ENGINE_REAL=1` uses the real saved data and sign-in: never set it without the owner's yes.
- `NUVIO_ENGINE_TEST_ACCOUNT=1` uses the official service with a throwaway account kept inside its own data folder.
- No Trakt. Torrent/P2P was removed on purpose. Windows only: Mac support was removed on 2027-01-01 (the owner's call).
- Never commit `local.properties`. Never put keys inside anything that is shared.

## Working on it

- Engine tests: `cargo test` in `engine-rs`. Screen tests: `npx vitest run` in `desktop-ui`. Both also run on the Linux server; no copy or patching is needed. The app itself only builds and runs on Windows.
- On the server, also check the Windows code still compiles: `cargo check --target x86_64-pc-windows-gnu --tests`.
- Helpers working in the same folder share its `target` folder; never give each one its own `CARGO_TARGET_DIR`.
- Run a long build or test in the background and wait for it in one call. Never poll it in a loop of short waits.
- Search files with the Grep tool, not `grep -r`.
- Build and test only what changed: screens, engine or player, not all three. Never clean or start a fresh build folder without a reason.
- Engine for a test copy: `cargo build --profile quick` (goes to `target/quick`; a small change takes about 1.5 minutes). Engine for the copy the owner uses every day, or for a release: `cargo build --release` (about 10 minutes). Never give the owner a quick build for daily use.
- While working, test one area: `cargo test --lib <name>` for the engine, `cargo test -p <package>` for a separate package (their tests are no longer found by `--lib`). A bare `cargo test` runs everything. Before committing, run all tests of the part you changed. One builder at a time.
- Publish or release only when the owner asks.
- Plain language for anything a user reads.
