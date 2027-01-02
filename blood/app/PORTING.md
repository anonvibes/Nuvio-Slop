# The screens in Blood

`blood/app` is the native version of `desktop-ui/`, drawn with Blood's `ui` package (Direct3D).
It talks to an engine over the same `/rpc` and `/events` protocol as the React screens.

## Run it

From `blood/`, with `BLOOD_CC` pointing at clang:

    blood check app
    blood test app --engine vm
    blood build nuvioapp.main -o <out>/nuvioapp.exe

    nuvioapp.exe --engine <path to nuvio-backend.exe> --data <empty folder>

- `--data` keeps practice-mode data between runs. The app refuses to start if `NUVIO_ENGINE_REAL` is set.
- Fonts: set `NUVIO_APP_FONTS` to `desktop-ui/public/fonts`.
- One screen to a picture, off screen, then quit (1280x800, same size as the React references):
  `--shot out.png --screen home|profiles|manage|editor|pin|signin|search|library|settings|calendar|downloads|details|streams|play|person|personview
  [--title movie/tt0095016] [--query matrix] [--size 1280x800] [--page <sub-page>]`.
  `--page`: a settings page such as `appearance/home` or `downloads`; `watched` or `cloud` for the library;
  `random` for the search screen.
  Exit code 1 means it saved the picture before the screen had finished loading.

## Files

| File | Holds |
|---|---|
| `main.blood` | start-up, the window loop, worker tasks, `--shot` |
| `net.blood` | engine process, `/rpc`, `/events` WebSocket, picture downloads |
| `model.blood` | reading the engine's JSON |
| `state.blood` | `State`, `Msg`, `update`, what each reply and event does |
| `theme.blood`, `widgets.blood` | colours, sizes, fonts; shared pieces (nav bar, cards, rails, buttons) |
| `pictures.blood` | which pictures a screen needs; resizing, shading, round corners |
| `screens.blood` | picks the screen to draw |
| `flows.blood` | state and actions for sign-in, PINs, profile editing, playing and people |
| `extra.blood`, `overlay.blood` | state and actions for settings, library tabs, Discover, Random title, calendar, downloads; their pop-ups |
| `rows.blood`, `pages_*.blood` | the rows settings are made of; the settings pages |
| `trailer*.blood` | trailers inside the app: rules, drawing, and the libmpv thread |
| `discover`, `calendar`, `downloads` `.blood` | one screen each (`downloads` also holds the download filter) |
| `profiles`, `home`, `search`, `library`, `details`, `streams`, `person`, `settings` `.blood` | one screen each (`profiles` also holds sign-in, PIN and editor) |

## Add a screen

1. Add a case to `Screen` and its data to `State` (`state.blood`).
2. Read its JSON in `model.blood`. Handle its topic in `State.apply_topic`, its replies in `State.apply_reply`.
3. Queue calls with `s.call(method, params)`; `main.blood` sends them.
4. Write `draw_<name>(mut v, s)` in a new file and route it in `screens.blood`.
5. Add the pictures it shows to `wanted_pictures`, or they will not be downloaded.
6. Add a `--screen <name>` step to `steer` in `main.blood`, then compare the picture with the React screen.

Look up the calls a screen makes in `desktop-ui/src/features/<screen>`. A screen often uses more than
one: the title page needs `details.load` and then `details.extras` (running time, cast).

## Things that bite

- Posted mouse moves from a test are followed at once by "the pointer left" (the real pointer is elsewhere), and the
  two arrive together. Post a button press first and move while it is held; let go to leave.
- `NUVIO_APP_TRAILER_AO=null` keeps trailers silent and `NUVIO_APP_TRAILER_STAY=1` keeps them playing when another
  program is in front, for test runs.
- Text does not wrap or trim by itself: use `paragraph` and `shorten`.
- Keys bound outside an open dialog (`overlay`) do not reach it: bind them again inside.
- Blood does not scroll to follow keyboard focus; `post_event` is how arrows become Tab or wheel.
- `button_box` puts its label at the top; use `pill` or `round_button` to centre it.
- A closure with typed parameters needs its return type: `{ (mut sh: ui.Window) -> () => ... }`.
- A window cannot draw a picture until it is uploaded, on the drawing thread.
- `v.on_input` and `v.on_input_masked` do nothing inside an open container: call them right after it closes.
- Arrow keys (`arrows.blood`) move by position. Every dialog must call `arrow_keys(mut v)` beside its Escape
  key, keep its sheet `overlay: true` and its card keyed "card". A paged row needs its buttons keyed
  "prev"/"next" in a box beside the box of cards.
- A row's title and its entry in `settings_search.blood` must match (or be listed in `row_called`): search
  results scroll to the row with that title.
- Tests should click or type in the drawn screen (see `gaps_tests`, `arrows_tests`), not only call `update`:
  features that were never connected passed tests that did only that.
- `NUVIO_APP_REPORT=<file>` makes the app write one line about what it shows (`report.blood`); automatic
  checks wait on that line, never on fixed pauses.
