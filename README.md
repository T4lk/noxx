<p align="center">
  <img src="brand/noxx-icon-512.png" width="128" alt="noxx logo">
</p>

<h1 align="center">noxx</h1>

<p align="center">
  A fast music player for SoundCloud, YouTube and YouTube Music. Native, written in Rust.<br>
  <a href="https://github.com/T4lk/noxx/releases/latest"><b>Download for Windows and Linux</b></a> ·
  <a href="https://t4lk.github.io/noxx/">Website</a>
</p>

<p align="center">
  <img src="docs/screenshot.png" width="860" alt="noxx home with your artists, the album glow behind the app and the playing song with its queue in the right panel">
</p>

## noxx 0.2.0: now native

noxx 0.2.0 is a full rewrite. The app is now native Rust drawn with [GPUI](https://www.gpui.rs) (GPU-rendered, no web view, no WebView2), so it starts fast, uses little memory and stays smooth. It uses the same data folder as before, so your library and sign-ins carry over, and existing installs update in place through the built-in updater.

The earlier Tauri (web UI) version is archived on the [`tauri-legacy`](https://github.com/T4lk/noxx/tree/tauri-legacy) branch and the [`tauri-final`](https://github.com/T4lk/noxx/releases/tag/tauri-final) tag. Android stays on that version.

## Features

- **Sources:** SoundCloud (search, trending, your likes and playlists), YouTube and YouTube Music, with a source switch in the search bar. YouTube Music searches also show albums.
- **Likes in one place:** your noxx likes, SoundCloud likes and Spotify Liked songs in one list, without duplicates, with chips to show one service.
- **Radio and My Wave:** start radio from any song and it keeps adding songs like it. My Wave on Discover picks songs for you.
- **Imports:** paste a Spotify, Apple Music, SoundCloud or YouTube link. Each song is matched to a playable one, with live progress (found, not found, skipped) and a Stop button. Sign in to Spotify in Settings to import your Liked songs too.
- **The noxx look:** minimal black and white by default, with the same feel as noxx-switcher. Pick an accent colour and a palette style, and the album glow, a moving mesh gradient or your own picture sits behind glass cards. Two layouts (Minimal and Full) and custom themes.
- **Shaped covers and visualizers:** covers in morphing shapes with a progress ring, and visualizers in the player bar, around the cover and in karaoke mode.
- **Sound panel:** enhancer, speed and pitch, reverb / distortion / echo, tone controls and a 10-band EQ, presets (save your own), volume gain and a sleep timer. Crossfade between songs.
- **Lyrics:** synced lyrics with karaoke word highlighting, a full-screen mode, translation into 130 languages, and an offset nudge when they run early or late.
- **Mini player:** a small always-on-top window with a spinning record or wavy cover, a progress ring, a visualizer and like / skip buttons. It can open when you minimize noxx.
- **Settings you can find:** grouped by what you want to do, with a search across every tab. Settings that depend on another one appear when it is on.
- **Smooth, your way:** every animation is under 200 ms. Pick the animation frame rate (30, 60, 120 or your display's), or use Reduce motion or Performance mode.
- **Offline:** songs you play are cached (up to a size you pick), liked songs can download in the background, downloads, and your own music folders.
- **Picks up where you left off:** your queue, song and window come back after a restart.
- **Desktop:** rebindable shortcuts and system-wide keys, media keys and the system media controls, taskbar buttons on Windows, tray, Discord Rich Presence and keep the screen awake while playing.

## Screenshots

<p align="center">
  <img src="docs/screenshot-colour.png" width="420" alt="Now playing with a shaped cover, synced lyrics and an orange accent">
  <img src="docs/screenshot-search.png" width="420" alt="YouTube Music search in noxx with albums, artists and tracks">
</p>
<p align="center">
  <img src="docs/screenshot-sound.png" width="420" alt="The sound panel open on the 10-band equalizer">
  <img src="docs/screenshot-settings.png" width="420" alt="Settings search for glow, with matches from several tabs">
</p>
<p align="center">
  <img src="docs/screenshot-wave.png" width="420" alt="Discover with My Wave and a peach accent">
</p>

## Install

Everything is on the [latest release](https://github.com/T4lk/noxx/releases/latest). Already have noxx? It updates itself in place, from the Tauri version too.

**Windows** (10 or 11)

- **Installer:** `noxx_0.2.0_x64-setup.exe` installs noxx and adds Start menu and desktop shortcuts.
- **Portable:** `noxx_0.2.0_x64-portable.zip` needs no install. Unzip it anywhere (even a USB stick) and run `noxx.exe`. Your library, login and settings stay in the `data` folder next to it. To use the normal `%APPDATA%` location instead, delete the `portable` file.

**Linux**

- **AppImage:** `noxx_0.2.0_amd64.AppImage` runs on most distros. Make it executable (`chmod +x`) and run it.
- **Debian / Ubuntu:** `sudo apt install ./noxx_0.2.0_amd64.deb`.

**Android:** no native build. The last Android app is on the archived [`tauri-final`](https://github.com/T4lk/noxx/releases/tag/tauri-final) release.

Every push to `main` is built for Windows and Linux by GitHub Actions; the builds are under the run's artifacts. Pushing a `v*` tag publishes a release.

## Build from source

You need [Rust](https://rustup.rs) (the version is pinned in `rust-toolchain.toml`). On Linux you also need the ALSA, fontconfig, xkbcommon, Wayland/X11 and Vulkan development packages (see `.github/workflows/build.yml`).

```sh
cargo run                                          # run it (debug build)
cargo build --release                              # optimised build in target/release
powershell -File scripts/package.ps1               # Windows: installer + portable zip into dist/
scripts/package-linux.sh                           # Linux: AppImage + .deb into dist/
```

`NOXX_BACKEND=demo` runs the app on built-in demo data (no network, no sound). `NOXX_DATA_DIR=<folder>` keeps all data in that folder instead of your real profile.

## Layout

| Path | What |
| --- | --- |
| `src/` | The GPUI app: `ui/` has one module per screen (home, search, now playing, lyrics, settings, sound panel, mini player…), `system/` the OS services (tray, media keys, hotkeys, single instance) |
| `crates/noxx-core` | Backend: SoundCloud, YouTube, library, imports, lyrics, downloads, cache, settings, updater |
| `crates/noxx-audio` | Audio engine: decoding (symphonia), output (cpal) and the DSP (EQ, effects, speed and pitch) |
| `scripts/` | Packaging for Windows and Linux |
| `brand/`, `assets/` | Logo and bundled fonts |

## Credits

- Inspired by riff.
- [GPUI](https://www.gpui.rs) (Apache-2.0) for the UI.
- [Inter](https://rsms.me/inter/) (SIL OFL) for the UI font and [UnifrakturCook](https://fonts.google.com/specimen/UnifrakturCook) (SIL OFL) for the wordmark on the website.

## License

[PolyForm Noncommercial 1.0.0](LICENSE): you can use, change and share noxx for personal and other non-commercial purposes. Commercial use needs permission.

Parts that come from riff stay MIT, and bundled fonts keep their own licenses; see [NOTICE](NOTICE). Versions up to 0.1.18 were released under MIT.
