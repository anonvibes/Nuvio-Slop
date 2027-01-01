# Tests

| Suite | How to run | Where |
|---|---|---|
| Screens | `npx vitest run` in `desktop-ui` | this computer |
| Engine | `cargo test` in `engine-rs` | this computer |
| Rust shell | `cargo test` in `desktop-ui/src-tauri` | this computer |

Nothing runs the tests automatically.

## Good tests

Tests that have caught a real mistake. Do not remove them. Each has a "Good test" comment.

- `SettingsSearch.test.tsx`, "ranks specific controls, handles synonyms...": a duplicated search entry.
- `uiZoom.test.ts`, "leaves the window alone by default...": quick key presses applying zoom out of order.

## What does not belong here

A test that cannot fail, repeats what the compiler already proves, tests a library instead of this app,
only checks that a removed thing is still gone, or can never run on Windows.

Guards for things that are deliberately switched off (writes to the parent fork's server,
the subtitle add-on default) do belong.

## Known problems

- `desktop_runtime_handles_concurrent_scraper_executions` (`engine-rs/src/streams/plugin_tests.rs`): the Kotlin version of
  this test sometimes hung for 60 seconds. Whether this one does has not been tested.
