# Screens (`blood/app`)

Drawn and checked against the engine in practice mode, without an account: profile chooser, home,
search, library, title page, stream list, player, sign-in, PIN dialogs, profile editor, person page,
settings pages, library (Saved, Watched, Cloud), Discover, Random title, calendar, downloads.

The film shows inside the app window; if that window cannot be found the engine opens its own.

## Missing (audit of 2027-01-02, `contract/schema.json` and `desktop-ui/src` against the code)

Every method in the schema has an engine handler. "Everyday" is how much an ordinary user would notice.

Playing:
- Auto sync cannot fall back to listening to the film when there is no reference subtitle. Everyday: some.
- Custom subtitle fonts fall back to a standard font. Everyday: little.
- Picture-in-picture has no "Restore to main player" button (`playback.restoreFromPip`). Everyday: little.
- Stream right-click menu has no "Copy stream link". Everyday: little.
- Next episode inside the player: the panels lack debrid badges, auto-play ignores Data Saver and the binge
  group is not saved for external players. Everyday: little.
- The stream is not warmed up before starting (built, never called). Everyday: starts may feel a bit slower.
- External player (mpv, VLC): never run against the real programs. Everyday: only those who use one.
- "Start from beginning" on a random episode does not first reset its saved position. Everyday: little.

Sign-in, profiles, library, Home, search:
- Profile editor: no "Sync settings with another profile" (add-on sync); copying once is there. Everyday: households with several profiles.
- No profile loading screen between "Who's watching?" and Home. Everyday: Home fills in visibly.
- No trailers playing in the Home banner, title banner or hover card. Everyday: noticeable to the eye.
- Catalog page has no "Try again" after a failed load. Everyday: little, go back and open it again.
- Search box has no clear (X) button. Everyday: little.

Everything else:
- Sign out and removing an add-on do not ask "are you sure" as React does (a second click on a list choice only). Everyday: a slip is possible.
- Arrow keys are not spatial and the page does not scroll to follow keyboard focus. Everyday: keyboard and controller users, a lot.
- Debrid sign-in code needs a "Check" button. Everyday: little.
- No first-run welcome screen or launch animation. Everyday: no.

Looks: no animations; settings are plain lists where React has cards and previews.

Left out on purpose: Trakt, torrents/P2P, translations, Mac, Usenet.

## Known faults, not fixed
- If the player closes in the instant between starting and the engine's answer, the app can stay on
  "Playing" until Stop is pressed.
- Stop shares three call workers with slow requests (`net.blood`, `main.blood`), so it can wait behind them.
- Closing the window while all three workers are busy can end the app before the engine is told to stop;
  progress is then only as new as the last save (once a minute).

## Not checked
- The tests cover reading the engine's answers, state changes and a few real pointer actions, not how things look.
- Only tried with test data from Cinemeta, at 1280x800 and one high-resolution screen.
- Real window (posted mouse and key messages, not a hand on the mouse): sign-in typing and refusal, Tab, Left/Right,
  Up/Down, Escape, wheel, resizing, create and delete a profile, PIN keypad, Play, Stop.
- Playing: only a local test file from a stand-in add-on.
- Never run with a real account, so a successful sign-in, a PIN that saves or unlocks, and "Forgot PIN" are untried.
- People pages need a TMDB key: only the layout was checked. Opening a trailer was not tried.
- Closing the player with its own X was not tried. Arrow keys do nothing inside dialogs. The "too many PIN
  attempts" wait is not shown.
- Settings, Calendar, Downloads and Watched were looked at as pictures; their buttons were not used in a real
  window. Cloud was seen only with no service connected.
- Added on 2027-01-02 and never tried in a real window: status lists, hover preview, custom posters, next page on
  scroll, calendar to stream list, game controller, settings search, theme editor, interface size, profile backgrounds.

## Differs from the React screens
- Profiles: no background glow. Title page: "132 min", not "2h 12m"; the stream list is its own screen.
- Settings search: its list is hand-kept in `app/settings_search.blood`; a new setting needs a line there.
- Custom theme: hex field and presets only. Interface size: 75 to 200.
- Still slow, not changed: the main loop asks for every screen picture again on each pass (`app/pictures.blood`).
