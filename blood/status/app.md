# Screens (`blood/app`)

Drawn and checked against the engine in practice mode, without an account: profile chooser, home,
search, library, title page (play, episodes, cast, trailers), stream list, player, sign-in, PIN dialogs,
profile editor, person page, every settings page, library (Saved, Watched, Cloud), Discover, Random title,
calendar, downloads and the download filter.

## Not ported
- Profile editor: avatar pictures and backgrounds, Kids settings, importing add-ons or settings from another profile.
- Stream list: badges, provider logos, right-click menu, quality menu, download button, auto-play.
- The player draws in its own window, not inside the app window.
- Home: hero auto-rotation, continue watching actions, collections.
- Title page: related titles, watched marks, ratings sources. Trailers open in the browser (no video element).
- Settings: search, drag to reorder (Move up/down buttons instead), custom theme colours beyond the presets, hidden
  password fields, automatic checking of a debrid sign-in code (a "Check" button), badge and poster previews,
  plugin scraper options, the community member pop-up.
- Translations (not wanted), animations. Arrow keys are not spatial, and the page does not scroll to follow keyboard focus.

## Not checked
- The tests cover reading the engine's answers and state changes, not drawing or networking.
- Only tried with test data from Cinemeta, at 1280x800 and one high-resolution screen.
- Real window (posted mouse and key messages, not a hand on the mouse): sign-in typing and refusal, Tab, Left/Right, Up/Down, Escape, wheel, resizing, create and delete a profile, PIN keypad, Play, Stop.
- Playing: only a local test file from a stand-in add-on, with `NUVIO_PLAYER_BRIDGE_DIR` pointing at the player's DLLs.
- Never run with a real account, so a successful sign-in, a PIN that saves or unlocks, and "Forgot PIN" are untried (the engine refuses PINs without an account).
- People pages need a TMDB key: only the layout was checked, with made-up facts. The trailer row was seen with data; opening a trailer was not tried.
- Closing the player with its own X was not tried (the app may stay on "Playing"). Arrow keys do nothing
  inside dialogs. The "too many PIN attempts" wait is not shown.

## Not checked: settings and the extra pages
- Looked at as pictures only; no button, switch, list or text field on them was used in a real window.
- Every settings page, Calendar, Downloads and Watched were pictured next to React with practice data. Long pages were
  seen only down to 800 px. Cloud was seen only with no service connected. The show view, the delete question, the
  vertical library grid and Escape in these pop-ups were never seen or pressed.
- Watched posters have no tick. Media servers and Supporters show their forms and Load buttons at once, unlike React.

## Differs from the React screens
- Profiles: no background glow.
- Settings: plain lists and switches where React has cards and previews (the download filter most of all). Title page: "132 min", not "2h 12m"; the stream list is its own screen.

## Added 2027-01-02, none of it tried in a real window
- Library status lists, poster hover preview, watched artwork, custom posters, next page on scroll, calendar to
  stream list, game controller (XInput).
- Hover preview: no video in the card. The page is only told where a poster is while the pointer moves over it.
- Next page on scroll: it is the mouse wheel over the grid that notices the end; the "Show more" button stays for
  keyboard and controller.
- Controller: never run with a controller or built for Windows. It acts like the keyboard (A is Enter), with no
  spatial focus, button hints, sounds or long press, and nothing in the player.

## Added 2027-01-02 (batch 6), none of it tried in a real window
- Settings search, custom theme editor, settings samples, interface size, profile backgrounds.
- Settings search: its list is hand-kept in `app/settings_search.blood`; a new setting needs a line there. It opens
  the page, without marking the row.
- Custom theme: hex field and presets only; no hue sliders and no gradient editing.
- Interface size: 75 to 200 (the drawing library goes no lower), kept in a file of this device. The Ctrl keys and the
  scaling itself have not been tried on Windows.
- Stream badge sample: badge names and colours, not the badge pictures.
- Profile background: on "Who's watching?" only, not on the profile loading screen.
- Still slow, not changed: the main loop asks for every screen picture again on each pass (`app/pictures.blood`).
