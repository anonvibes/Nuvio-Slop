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
- The binge group is not saved for external players. Everyday: little.
- External player (mpv, VLC): never run against the real programs. Everyday: only those who use one.

Sign-in, profiles, library, Home, search:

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
- None known. Stop and closing the window now have a channel of their own; the place in a film is saved every
  15 seconds and survives closing the app in the middle of it.

## Not checked
- The tests cover reading the engine's answers, state changes and a few real pointer actions, not how things look.
- Only tried with test data from Cinemeta, at 1280x800 and one high-resolution screen.
- Real window (posted mouse and key messages, not a hand on the mouse): sign-in typing and refusal, Tab, Left/Right,
  Up/Down, Escape, wheel, resizing, create and delete a profile, PIN keypad, Play, Stop.
- Playing: only a local test file from a stand-in add-on.
- Never run with a real account, so a successful sign-in, a PIN that saves or unlocks, and "Forgot PIN" are untried.
- Added later on 2027-01-02, tested only by clicking the drawn window in tests, never on a real screen:
  Copy stream link, Restore to main player (real picture-in-picture untried), the sign-out and add-on questions,
  catalog "Try again", the search box's X, the profile loading screen, random episode "Start from beginning",
  the debrid code asking by itself (never with a real service).
- People pages need a TMDB key: only the layout was checked. Opening a trailer was not tried.
- Closing the player with its own X was not tried. The "too many PIN
  attempts" wait is not shown.
- Settings, Calendar, Downloads and Watched were looked at as pictures; their buttons were not used in a real
  window. Cloud was seen only with no service connected.
- Added on 2027-01-02 and never tried in a real window: status lists, custom posters, next page on
  scroll, calendar to stream list, game controller, settings search, theme editor, interface size, profile backgrounds.

## Differs from the React screens
- Profiles: no background glow. The stream list is its own screen.
- Settings search: its list is hand-kept in `app/settings_search.blood`; a new setting needs a line there.
- Custom theme: hex field and presets only. Interface size: 75 to 200.
- Still slow, not changed: the main loop asks for every screen picture again on each pass (`app/pictures.blood`).
