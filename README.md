# Nuvio Slop

A Windows desktop app for browsing and playing films and series from your own add-ons, media servers and cloud accounts. It is a personal fork of Nuvio Desktop, with the engine rewritten in Rust.

## Features

**Watching**
- Built-in player with hardware decoding, HDR10 and Dolby Vision (Windows HDR is switched on for those films and off afterwards), plus picture-in-picture.
- Intro skipping, subtitle auto sync, pictures on the timeline and a choice of playback speed.
- Sleep timer, live stream statistics and an "ends at" time.
- Optional external player: VLC, mpv or another.
- YouTube streams and trailers play inside the app.
- Watch parties: watch along with others using a code.

**Finding something to watch**
- Home with Continue Watching, collections and a banner that plays trailers.
- Search, library, release calendar and a random title button.
- Extra details and artwork from TMDB, and ratings from MDBList.

**Sources**
- Nuvio add-ons and plugins.
- Plex, Jellyfin, Emby and Silo media servers.
- TorBox and Premiumize, including the files already in your cloud library.
- Downloads for offline viewing, saved with their subtitles.

**Account and settings**
- Signs in to the official Nuvio service and keeps your library, progress, collections and settings in sync.
- Simkl tracking, kids profiles and Discord status.
- Top bar or sidebar, adjustable interface size, controller support and a data saver.
- Encrypted DNS under **Settings → Advanced → DNS**. It applies after a restart. The video player itself uses the system DNS.
- Translated into 29 languages and regional variants, with some screens still in English.

## What is different from the app it was forked from

- The engine is now Rust. The old Kotlin and Java engine is gone; its last version is kept under the tag `kotlin-final`.
- It uses the official Nuvio service instead of the parent fork's server.
- Windows only.
- Removed: Trakt, torrent playback, in-app updates and the NVIDIA-only settings.

## How it is put together

| Folder | What it holds |
|---|---|
| `desktop-ui` | The screens (React) and the Windows shell (Tauri) |
| `engine-rs` | The engine: sign-in, sync, storage, finding streams, playback control (Rust) |
| `player` | The video player and its on-screen controls (C++, built on mpv) |
| `contract` | What the screens and the engine agree on |
| `locales` | Screen text and translations |

## Building

You need Windows and your own `local.properties` file with the service keys. Follow the [build notes](docs/DESKTOP_UI_REWRITE.md#build-the-windows-preview). To run the tests, see [Tests](docs/TESTS.md).

## Credits

- [Nuvio Desktop](https://github.com/NuvioMedia/NuvioDesktop) by NuvioMedia and contributors: the original app.
- [Nuvio Desktop But Better](https://github.com/MichaelCommitsAt3AM/NuvioDesktopButBetter) by MichaelCommitsAt3AM: the React and Tauri version this is forked from.

## License

[GPL-3.0](LICENSE), like the projects it is built on.
