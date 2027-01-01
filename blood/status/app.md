# Screens (`blood/app`)

Drawn and checked against the engine in practice mode, without an account: profile chooser, home,
search, library, title page (with cast), settings (add-ons on/off).

## Not ported
- Playing anything: no stream list, no player.
- Signing in to an account. PIN entry, editing and deleting profiles.
- Home: hero auto-rotation, continue watching actions, collections.
- Search: Discover filters, random title. Calendar, downloads, cloud library.
- Title page: trailers, people pages, related titles, watched marks, ratings sources.
- Settings pages other than the add-on list and the profile switch.
- Keyboard and gamepad navigation, translations, animations.

## Not checked
- The tests cover reading the engine's answers and state changes, not drawing or networking.
- Only tried with test data from Cinemeta, at 1280x800 and one high-resolution screen.
- Real window: choosing a profile, the menu, typing a search, opening a poster and Back work (posted mouse and key messages, not a hand on the mouse). Scrolling, resizing and the other buttons are untried.

## Differs from the React screens
- Profiles: no background glow, "Add Profile" instead of "Manage Profiles".
- Menu: no Calendar. Search: no Random title or Discover. Library: Saved only.
- Settings: add-on switches plus three rows marked not ported. Title page: "132 min", not "2h 12m"; no Play.
