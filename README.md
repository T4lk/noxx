<p align="center">
  <img src="brand/noxx-icon-512.png" width="128" alt="noxx logo">
</p>

<h1 align="center">noxx</h1>

<p align="center">
  A fast music player for SoundCloud, YouTube and YouTube Music, written in Rust.<br>
  <a href="https://github.com/T4lk/noxx/releases/latest"><b>Download for Windows, Linux and Android</b></a> ·
  <a href="https://t4lk.github.io/noxx/">Website</a>
</p>

<p align="center">
  <img src="docs/screenshot.png" width="860" alt="noxx playing a song: home with trending tracks, the album glow behind the app and the queue in the right panel">
</p>

## Features

- **SoundCloud:** search, trending, your playlists and likes. Likes sync on launch and every 30 minutes, keep SoundCloud's order, and keep tracks you only hearted in noxx. You stay signed in: noxx renews SoundCloud's day-long sign-in by itself, so a restart never asks you to log in again.
- **YouTube and YouTube Music:** search and play from either, with a source switch in the search bar. YouTube Music searches also show albums, which open with their tracks, cover and year.
- **Radio and My Wave:** start radio from any song and it keeps adding songs in the same genre as you listen, even after a restart or when you skip a lot. It leaves out remixes, covers and AI songs unless you started from one, and never plays songs or artists you've blocked.
- **Playlist imports:** paste a Spotify, Apple Music, SoundCloud or YouTube link. Each track is matched to a playable one and saved as a local playlist. Spotify playlists import in full (thousands of tracks) without logging in.
- **Spotify Liked songs:** sign in to Spotify inside noxx (a free account is enough, no developer app) and import your Liked songs. noxx checks the sign-in and shows it in Settings and the top bar.
- **Mini player:** a floating, always-on-top player with a spinning record or wavy cover, a progress ring, a live visualizer and like / skip buttons. It can open by itself when you minimize noxx.
- **Offline:** songs you play are cached (up to a size you pick) so they start instantly and play without internet; liked songs can download in the background. When the connection drops, noxx plays what's on your PC and skips the rest.
- **Picks up where you left off:** your queue, song and position come back after a restart, and so does the window's size and position.
- **Keyboard:** every shortcut can be changed, and any action can get a system-wide key that works while noxx is in the background. On Windows, the taskbar preview has previous / play / next buttons.
- **Lyrics:** synced lyrics with karaoke word highlighting, a full-screen karaoke mode and translation into 130+ languages. Lyrics running early or late can be nudged, for one song or all of them.
- **Sound:** EQ, effects, tempo and pitch, presets, crossfade, sleep timer.
- **Looks:** a minimal black-and-white look by default; pick an accent colour and it turns into a Colour look with Material You palettes. Glass cards with blur, card opacity, album glow and background darkening, custom themes, banner and background images or videos, a CSS editor. Settings that depend on another one say so, instead of silently doing nothing. Every animation is under 200 ms.
- **Android:** the same app on your phone, with a phone layout, full-screen now playing, background playback and lock-screen controls.
- **Also:** Discover (mixes, artist pages), history, downloads for offline play, local files (drag them onto the window), recent searches, album audio instead of the music-video version when YouTube Music has it, pause when headphones disconnect, keep the screen awake while playing, Discord Rich Presence, media keys, minimize to tray, and plugins.

## Screenshots

<p align="center">
  <img src="docs/screenshot-search.png" width="420" alt="YouTube Music search in noxx with album results and tracks">
  <img src="docs/screenshot-colour.png" width="420" alt="noxx Discover page with My Wave in the Colour look, purple accent">
</p>
<p align="center">
  <img src="docs/screenshot-settings.png" width="420" alt="noxx settings, theme tab with blur, card opacity, album glow and darken background">
</p>

## Install

Everything is on the [latest release](https://github.com/T4lk/noxx/releases/latest).

**Windows**

- **Installer:** `noxx_x.y.z_x64-setup.exe` installs noxx and adds Start menu and desktop shortcuts.
- **Portable:** `noxx_x.y.z_x64-portable.zip` needs no install. Unzip it anywhere (even a USB stick) and run `noxx.exe`. Your library, login and settings stay in the `data` folder next to it. To use the normal `%APPDATA%` location instead, delete the `portable` file.

Both need Windows 10 or 11 with the WebView2 runtime, which Windows 11 already has.

**Linux**

- **AppImage:** `noxx_x.y.z_amd64.AppImage` runs on most distros. Make it executable (`chmod +x`) and run it.
- **Debian / Ubuntu:** `sudo apt install ./noxx_x.y.z_amd64.deb`.

**Android**

- `noxx_x.y.z_android-arm64.apk`: open it on your phone and allow installing from your browser when Android asks. Needs a 64-bit phone running Android 7 or newer.

Every push to `main` is built for Windows, Linux and Android by GitHub Actions; the builds are under the run's artifacts. Pushing a `v*` tag publishes a release.

## Build from source

You need [Rust](https://rustup.rs) and Node.js (only for the Tauri CLI).

```sh
cd src-tauri
cargo run --release                          # run it
powershell -File ../scripts/package.ps1      # installer + portable zip into dist/
```

Tests: `cargo test` runs offline. `cargo test -- --ignored --nocapture` runs against the real services.
`RIFF_SELFTEST=1` runs the in-app self-test at startup and prints the results.

## Layout

| Path | What |
| --- | --- |
| `src-tauri/src/soundcloud.rs` | SoundCloud API client (client_id refresh, batched track hydration, stream ranking) |
| `src-tauri/src/library.rs` | Likes mirror, favourites, local playlists |
| `src-tauri/src/features/` | One module per feature: youtube, imports, lyrics, discover, downloads, themes, system and more |
| `ui/` | Plain HTML/CSS/JS frontend; each feature has its own file in `ui/features/` |
| `brand/` | Logo source files |

## Credits

- Inspired by riff.
- [hls.js](https://github.com/video-dev/hls.js) (MIT) for HLS playback.
- [UnifrakturCook](https://fonts.google.com/specimen/UnifrakturCook) (SIL OFL) for the wordmark.

## License

[PolyForm Noncommercial 1.0.0](LICENSE): you can use, change and share noxx for personal and other non-commercial purposes. Commercial use needs permission.

Parts that come from riff stay MIT, and the bundled hls.js (MIT) and UnifrakturCook font (SIL OFL 1.1) keep their own licenses; see [NOTICE](NOTICE). Versions up to 0.1.18 were released under MIT.
