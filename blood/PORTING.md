# Porting Nuvio to Blood

Target: the whole app in Blood (compiler 0.0.30, pinned; never update it). Only libmpv stays C.
Source of truth for behaviour: the Rust code in `engine-rs/` (engine), `desktop-ui/` (screens and
shell), `player/` (player). Same behaviour, same JSON byte for byte, same storage format, same messages.

## Layout
One package `nuvio` at `blood/engine`. `engine-rs/src/<area>/<file>.rs` -> `blood/engine/<area>/<file>.blood`,
first line `namespace nuvio.<area>` (subfolders: `nuvio.<area>.<sub>`). Rust tests go in `<file>_tests.blood`.
`core/` is shared: only the core owner edits it.

## Rules
- Read the Blood skill first (`share/blood/skill/SKILL.md` in the install, `blood guide <topic>`, `blood map --sig`). Nobody knows this language from memory.
- Evidence is `blood check` clean and `blood test --engine vm` passing for your files. Commit only then.
- No stubs that pretend to work, no skipped behaviour silently. What you leave out, list in `blood/status/<area>.md`.
- Practice mode only: never real accounts, never real service calls in tests. No secrets in files.
- Edit only your own files. Shared branch is `blood`: publish with `git pull --rebase origin blood - Edit only your own files. One branch for everyone: `blood`. `git pull --rebase` then `git push`. Never push `main`.- Edit only your own files. One branch for everyone: `blood`. `git pull --rebase` then `git push`. Never push `main`. git push origin HEAD:blood`. Commit and push small pieces often (every few files). Never push `main`.
- Commit as anonvibes <anonvibes@users.noreply.github.com>.
- Order: types and pure logic with their tests first, then services on top of `core/`, then bridge methods.

## Spend the time on code, not on waiting

- While coding, run only what you touched: `blood test engine -k "words in the test name" --dev`. After a failure: `--failed`.
- Run all tests of the part you changed (engine, app or player) once, just before the commit. Not the other parts.
  For the engine on Windows: `powershell -File tools/test-engine.ps1 <blood.exe>` runs everything in three groups at once.
- Build only the part you changed, with `--dev`. `--release` is for measuring speed and for the copy the owner opens.
- One build or test at a time on a computer. Never clear the caches or `target` folders.
- On Windows leave out `--engine vm`: tests that draw, use files or call Windows are refused there.
- Search sends a request on every letter on purpose. Do not add a delay.
