# React/Tauri desktop app

`desktop-ui/` holds the React screens and `desktop-ui/src-tauri/` the Tauri shell. The engine is Rust, in `engine-rs/` (see [PORTING.md](../engine-rs/PORTING.md)), and the native video player is C++, in `player/`.

## Architecture

The shell starts the engine as a separate process, proxies requests to it and delivers its events through Tauri IPC. The web page never receives the bridge token or reaches the loopback port directly.

The canonical protocol is `contract/schema.json`. Generate TypeScript types with `node scripts/desktop-ui/generate-contract.mjs`; check generated output with `--check`. `npm run build` also precompiles standalone schema validators so the webview can validate snapshots without dynamic evaluation or weakening its CSP. Epochs isolate profile/session transitions; request IDs isolate detail/search/stream work; revisions reject older events. A recovered bridge connection refreshes snapshots.

## Build the Windows preview

You need Node.js/npm, Rust/Cargo, the Windows C++ build tools, a JDK (headers only), the WebView2 SDK and runtime, and your own `local.properties` in the repository root. Do not copy backend keys into frontend environment variables.

From the repository root in PowerShell (first set the JDK and WebView2 SDK paths at the top of the player build script):

```powershell
Push-Location engine-rs
cargo build
Pop-Location
.\engine-rs\native-build\build-player-bridge.cmd
Push-Location desktop-ui
npm ci
npm run build
Push-Location src-tauri
cargo build --features tauri/custom-protocol
Pop-Location
Pop-Location
```

Copy `libmpv-2.dll` from `player/native/windows/runtime/` into `engine-rs/native-build/`, next to the player library the script built there.

Set `NUVIO_BRIDGE_RUST_BACKEND` to the full path of `engine-rs/target/debug/nuvio-backend.exe` before starting `desktop-ui/src-tauri/target/debug/nuvio-desktop-shell.exe`; without it the shell starts `resources/backend/nuvio-backend.exe` (`NUVIO_BRIDGE_RUNTIME_DIR` changes that folder). The engine starts in practice mode.
