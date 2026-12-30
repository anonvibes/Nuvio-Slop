# Tests

| Suite | How to run | Where |
|---|---|---|
| Screens | `npx vitest run` in `desktop-ui` | this computer |
| Kotlin | `./gradlew :composeApp:desktopTest` | this computer; on Windows and Linux storage is redirected to a throwaway folder, on a Mac it is not |
| Rust shell | `cargo test` in `desktop-ui/src-tauri` | this computer |
| Windows launcher | `node --test scripts/desktop-ui/windows-launcher.test.mjs` | the release build; skipped elsewhere until the launcher is built |

The release build on GitHub runs only the launcher tests. Nothing runs the others automatically.

## Good tests

Tests that have caught a real mistake. Do not remove them. Each has a "Good test" comment.

- `SettingsSearch.test.tsx`, "ranks specific controls, handles synonyms...": a duplicated search entry.
- `uiZoom.test.ts`, "leaves the window alone by default...": quick key presses applying zoom out of order.

## What does not belong here

A test that cannot fail, repeats what the compiler already proves, tests a library instead of this app,
only checks that a removed thing is still gone, or can never run on Windows or macOS.

Guards for things that are deliberately switched off (in-app updates, writes to the parent fork's server,
the subtitle add-on default) do belong.

## Known problems

- `WindowsPlayerPresentationTest`, "presentsUnderADifferentDpiHost...": the built-in browser engine sometimes
  fails to start on a busy computer.
- `PluginRuntimeDesktopTest`, "concurrent scraper executions": sometimes hangs for 60 seconds. It may be a real
  fault in the plugin code.
