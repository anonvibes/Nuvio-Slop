# Screens (`blood/app`)

Drawn and checked against the engine in practice mode, without an account: profile chooser, home,
search, library, title page, stream list, player, sign-in, PIN dialogs, profile editor, person page,
settings pages, library (Saved, Watched, Cloud), Discover, Random title, calendar, downloads.

The film shows inside the app window; if that window cannot be found the engine opens its own.

## Missing (audit of 2027-01-02, `contract/schema.json` and `desktop-ui/src` against the code)

Every method in the schema has an engine handler. "Everyday" is how much an ordinary user would notice.

Playing:
- Imported subtitle fonts and the saved binge group for external players are covered by tests only.
- External player: mpv was run for real (playing, and the window keeping its stream list); VLC never. Everyday:
  only those who use one.

Everything else:
- No first-run welcome screen or launch animation. Everyday: no.

Looks: no animations; settings are plain lists where React has cards and previews.

- "Copy stream link" is always greyed out: the engine, like the Rust one, sends no link with a stream.
- The loading screen is plain: name and "Loading…", no spinner or profile background.

Left out on purpose: Trakt, torrents/P2P, translations, Mac, Usenet.

## Trailers inside the app (title page, Home banner, poster preview)
libmpv draws each picture in memory on its own thread (`app/trailer_mpv.blood`); the rules are in `app/trailer.blood`.
Seen in the real window: all three moving and the artwork back after leaving, the title page fading its text and
getting it back, holding when scrolled down or minimised. Measured on an 8-core PC over 20 seconds: about one core
while playing (title page 92%, banner 130%, preview 79%) at 19 to 24 pictures a second, with the graphics card doing
the decoding; 1-2% once stopped. Not light: converting full-HD pictures in memory and redrawing the page are the cost.
- Not checked: the sound (test runs play into nothing), the saved start point, a trailer reaching its end, the mute
  button's effect on the sound, Data Saver and the settings in the real window (tests only).
- The home banner and the preview follow "Preview Trailers", which is off until switched on, as in React.
- Finding a trailer's address sometimes takes more than ten seconds; the artwork stays until then.
- Differs from React: no fade out when a trailer ends; the title page holds at a fixed scroll distance, not at the
  season picker.

## Known faults, not fixed
- At interface size 200% the profile chooser cuts off "Manage Profiles" (it does not scroll) and the Home
  description wraps unevenly.
- The contributors list on the Community page says it could not be loaded: its address did not answer from this PC.
- A hosted watch party stayed on "Reconnecting" for over half a minute: its live connection was not made. A plain
  connection test from this PC was refused by the server too, so the cause is not settled.
- Nothing else known. Stop and closing the window now have a channel of their own; the place in a film is saved every
  15 seconds and survives closing the app in the middle of it.

## Not checked
- The tests cover reading the engine's answers, state changes and a few real pointer actions, not how things look.
- Only tried with test data from Cinemeta, at 1280x800 and one high-resolution screen.
- Real window (posted mouse and key messages, not a hand on the mouse): sign-in typing and refusal, Tab, Left/Right,
  Up/Down, Escape, wheel, resizing, create and delete a profile, PIN keypad, Play, Stop.
- Playing: only a local test file from a stand-in add-on.
- Never run with a real account (throwaway only), so a successful sign-in typed into the window is untried.
- Still only tested in the drawn window: Copy stream link, Restore to main player, random episode "Start from
  beginning", catalog "Try again", the debrid code asking by itself, status lists from a tracking service.
- People pages need a TMDB key: only the layout was checked, and no cast member could be opened.
- Exercised in the real window in a later pass on 2027-01-02, with the throwaway account and the local test files:
  profile PIN (set, wrong, right), profile loading screen and switching, library Saved/Watched/Cloud, sort, status
  selector, series page (season tabs, side-by-side episode cards, blurred unwatched, episode menu, mark watched),
  title page buttons (Resume, Start over, library, watched, download and delete, trailer), collections (create,
  open a folder, delete), the settings pages, recent and empty results, window sizes, closing and reopening, starting
  with the account server unreachable, an external player (mpv, set to open no window).
- Seen in the real window in a further pass (throwaway account): Plugins (no repository installed), Community,
  Licenses, About, theme editor, interface size 75 and 200, hover preview card (only with the button held),
  custom posters, the two tab buttons of a tab group on a series page (switching between them: tests only), long row names in a 900-wide window, Home following a renamed row,
  "Forgot PIN" with a wrong password, the debrid code (nobody signed in), joining a watch party with a wrong code, hosting a party from the player (code shown, then left).
- Still not seen in a real window: the mouse Back button, picture-in-picture (its window would show on screen),
  a game controller, no internet at all (only the account server was cut off, so the "Try again" line on Home is
  covered by a test only), people pages, a second person in a watch party.
- Tests only, because this PC or account cannot show them: "No player was found" (mpv is registered here),
  the wait after too many wrong PINs (the server asked for none after repeated tries), profile backgrounds
  (the throwaway account has none to offer), that a full tab group is not offered, and choosing a profile by clicking
  the name under its picture.
- A posted mouse move does not bring the faded title page back (same before this pass), so the test driver
  clicks the button's place instead. Whether a real mouse wakes it was not checked in this pass.
  At the final code the full run failed once on this (at "resume", the click on the faded page did nothing) and passed
  on the next run.
- Closing the player with its own X was not tried.
- Settings that were changed and read back after a restart: Home Layout, Details page, Streams, Hover Preview,
  Playback, Layout, Poster Card Style, Advanced, Continue Watching, Integrations, Content & Discovery. Account has
  no settings to change.
- Seen but left: under 900 points wide the Home text would wrap twice (the window cannot be made that small).

## Differs from the React screens
- Profiles: no background glow. The stream list is its own screen.
- Settings search: its list is hand-kept in `app/settings_search.blood`; a new setting needs a line there.
- Custom theme: hex field and presets only. Interface size: 75 to 200.
- Still slow, not changed: the main loop asks for every screen picture again on each pass (`app/pictures.blood`).
