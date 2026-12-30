# React/Tauri desktop migration

As of 2026-10-18, the React/Tauri rewrite is permanently the primary desktop application. Kotlin remains the authoritative backend and native player implementation. The desktop release workflow packages the rewrite; the Compose entry point remains available for upstream reference and development/migration comparisons. Outstanding parity and installed-app acceptance checks remain required where applicable; they do not change the chosen frontend.

## Architecture and ownership

`desktop-ui/` owns React, TypeScript, CSS, routing and presentation. Feature components use a typed bridge store rather than calling Kotlin repositories directly. `desktop-ui/src-tauri/` owns the native window, process supervision and authenticated transport. It starts a Kotlin JVM process, proxies requests, and delivers backend events through Tauri IPC. The webview never receives the bridge token or accesses its loopback port directly.

`desktop-bridge/src/main/kotlin/` adapts the existing Kotlin repositories into UI snapshots and commands. It is compiled into the existing desktop source set so the adapter can reuse internal repository and native player APIs without moving upstream files. Kotlin continues to own authentication, profiles, addons, catalog queries, library persistence, sync, stream resolution and playback progress.

The canonical protocol is `desktop-bridge/contract/schema.json`. Generate TypeScript types with `node scripts/desktop-ui/generate-contract.mjs`; check generated output with `--check`. `npm run build` also precompiles standalone schema validators so the webview can validate snapshots without dynamic evaluation or weakening its CSP. Epochs isolate profile/session transitions; request IDs isolate detail/search/stream work; revisions reject older events. A recovered bridge connection refreshes snapshots.

The application build hook is the `apply(from = ...)` at the end of `composeApp/build.gradle.kts`, backed by `gradle/fork-desktop-ui.gradle`. The only shared UI source hook changes `SupportersContributorsRepository` from private to internal so About can reuse its actual cached service. This keeps merges concentrated in an adapter layer rather than a second copy of upstream business logic.

## Preview coverage and remaining work

The preview now exposes these repository-backed flows:

- Sign-in/sign-up/guest, custom auth servers and capability-gated device login; profile chooser/editor, avatars/backgrounds, PINs and remember-profile settings.
- Configurable sidebar/top navigation; home hero controls, full-width shelves, Continue Watching and Up Next; catalog paging, discovery filters and recent searches.
- Rich details, watched title/season/episode actions, people/company/network browsing, trailers, gated comments, episode shuffle and provider-aware list membership.
- Saved and provider cloud libraries; collection editor, folder browsing, add-on/TMDB/Trakt source pickers, presets, genres, import/export validation and replacement confirmation.
- Stream providers, presentation badges, automatic selection with failure fallback, manual selection, data saver, P2P consent and download enqueue/replacement.
- Downloads grouped by title with movie/series/search/status filters, pause/resume/retry/play/removal and persisted data saver rules.
- Appearance, navigation, poster/depth/hover, home/CW, details, playback/audio/subtitles/autoplay, P2P, plugin, metadata/debrid/tracking integration and advanced settings; settings search, About and community pages.

The sign-in action has explicit white/black colors. Theme color serialization uses ARGB conversion, catalog rails extend to the content edges, and viewport/font scaling and adaptive grids increase readability. Touch users have explicit poster actions and shelf navigation controls.

Playback opens the existing native Compose player in a separate window. It preserves the current native decoder, subtitle, controls and progress implementation, with debrid/P2P context and local/cloud playback passed internally. External web streams are handed to the browser. Sensitive source URLs and request headers are excluded from ordinary UI snapshots.

The earlier migration backlog included localization, motion/transitions, trailer previews, continue-watching flows, list management, conditional screen states, player lifecycle, deep links, window bounds and strict snapshot schemas. Consult the later entries in [FORK_CHANGES.md](FORK_CHANGES.md) for current implementation and acceptance evidence rather than treating that historical backlog as current status. Release builds have a signed native updater, bundled Java and rewrite CI packaging; a source build without a signing key reports updates unavailable. Installed-app migration and update acceptance remain required where applicable.

## Build the Windows preview

Prerequisites: the repository's usual Kotlin/JDK and native dependencies, Node.js/npm, Rust/Cargo, Windows C++ build tools, and WebView2. Use the existing configured `local.properties`; do not copy backend credentials into frontend environment variables.

From the repository root in PowerShell:

```powershell
.\gradlew.bat :composeApp:stageBridgeRuntime
node scripts/desktop-ui/sync-methods.mjs
Push-Location desktop-ui
npm ci
npm run build
Push-Location src-tauri
cargo build --features custom-protocol
Pop-Location
Pop-Location
```

The debug executable is `desktop-ui/src-tauri/target/debug/nuvio-desktop-shell.exe`. It embeds the frontend assets and reads the staged Kotlin JARs and native resources from `desktop-ui/src-tauri/resources/backend/`. Development resolves Java from `NUVIO_BRIDGE_JAVA`, a staged runtime, `JAVA_HOME`, or PATH. A future release must bundle a private Java runtime; release builds do not depend on the user's Java installation.

Close the original Compose app before using the source preview: the two implementations share Kotlin storage and background services. Development keeps the separate preview Tauri identifier. Generated release configuration uses the original production identifier and Windows MSI upgrade identity. Generated JARs, native files, frontend output and Cargo output are ignored by Git. Release packages and updater signatures are produced in CI; local installer packaging is for testing only.

## Windows player check

Windows player presentation regression: run `./gradlew :composeApp:desktopTest --tests '*WindowsPlayerPresentationTest'`. This uses the real JNI/mpv/WebView2 controls with a temporary silent WAV and an offscreen native host, keeps warm-up alive under a different DPI mode, and checks initial state application, presentation acknowledgement and native surface visibility. It also requires the container to track host resizes and to heal after an out-of-band shrink without any host resize. It requires the Windows native build dependencies and installed WebView2 Runtime. The test skips other operating systems and is included in the release workflow's existing `com.nuvio.desktop.bridge.*` test filter. Windows desktop tests rebuild the DLL when necessary and track its contents as a test input.
