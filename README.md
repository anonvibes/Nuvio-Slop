# Nuvio Slop

> [!WARNING]
> **This app is entirely vibe-coded, and it will not be actively maintained.**
> I am not a developer. An AI (Claude Code) wrote the changes while I described what I wanted and tried the result.
> Expect bugs. There is no support, no issue tracker and no promise of updates. Use it at your own risk.

This is an unofficial project. It is not affiliated with or endorsed by NuvioMedia.

## Where it comes from

- [Nuvio Desktop](https://github.com/NuvioMedia/NuvioDesktop) by the NuvioMedia team and contributors: the original app.
- [Nuvio Desktop But Better](https://github.com/MichaelCommitsAt3AM/NuvioDesktopButBetter) by MichaelCommitsAt3AM: the React and Tauri (Rust) rewrite this is forked from. The hard work is theirs. Its [README](https://github.com/MichaelCommitsAt3AM/NuvioDesktopButBetter#readme) lists everything it already does.

## What I changed (December 2026)

**Account**
- Signs in to the official Nuvio service instead of the parent fork's own server. A few features that need that server are switched off.
- Settings and collections you change are now uploaded, so they are still there after a restart.
- Under **Settings → Advanced → DNS**, choose an encrypted DNS provider or enter your own DNS-over-HTTPS URL. This device-only setting applies after restarting Nuvio and covers add-ons, artwork and supported app services. The native video player uses system DNS.

**YouTube**
- YouTube streams and trailers play in the app, and streams start much faster.
- Links open in your normal browser.

**Player**
- Sleep timer, live stream statistics and an "ends at" time.
- Optional external player (VLC, mpv or another).

**Browsing**
- The home banner plays a trailer when you rest the mouse on it.
- Clicking anywhere on an expanded preview opens the details page.
- "In library" mark on posters (optional), a random title button and adjustable interface size.
- Fixed the wide Continue Watching card and the uneven margins in poster grids.

**Removed**
- NVIDIA-only settings.
- In-app updates.

## How well it has been checked

The screen tests pass. Much of the above has **not** been tried by hand, and the Kotlin tests have not been run for these changes. It has only been used by hand on one Windows laptop. macOS and Linux have not been tried.

## Download

Unsigned builds for Windows and macOS are on the [Releases page](https://github.com/anonvibes/Nuvio-Slop/releases/latest). Read the notes there before installing. The macOS builds have never been tried on a real Mac.

## Building

You need your own `local.properties` with the service keys (not included here); see the [build notes](docs/DESKTOP_UI_REWRITE.md#build-the-windows-preview).

## Legal

Nuvio is a client for browsing metadata and playing media from sources you add yourself. It does not host, store or distribute any media. See [Nuvio's legal page](https://nuvioapp.space/legal).

Licensed under [GPL-3.0](LICENSE), like the projects it is built on.
