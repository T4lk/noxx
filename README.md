<p align="center">
  <img src="docs/banner.svg" width="100%" alt="noxx">
</p>

<p align="center">
  <a href="https://github.com/T4lk/noxx/releases/latest"><img src="https://img.shields.io/github/v/release/T4lk/noxx?style=for-the-badge&labelColor=0C0C0D&color=19191B&logoColor=ECECF0&label=release"></a>
  <img src="https://img.shields.io/badge/windows-19191B?style=for-the-badge&labelColor=0C0C0D&color=19191B&logoColor=ECECF0&logo=windows">
  <img src="https://img.shields.io/badge/linux-19191B?style=for-the-badge&labelColor=0C0C0D&color=19191B&logoColor=ECECF0&logo=linux">
  <img src="https://img.shields.io/badge/rust-19191B?style=for-the-badge&labelColor=0C0C0D&color=19191B&logoColor=ECECF0&logo=rust">
</p>

<p align="center">
  A fast, native music player for SoundCloud, YouTube and YouTube Music.<br>
  <a href="https://github.com/T4lk/noxx/releases/latest"><b>Download</b></a> · <a href="https://t4lk.github.io/noxx/">Website</a>
</p>

<p align="center">
  <img src="docs/screenshot.png" width="100%" alt="noxx home with trending songs, and the playing song over its blurred cover with the queue in the right panel">
</p>

## noxx 0.4: search everywhere, a resizable mini player

noxx 0.4.0 brings back searching your Likes and adds the same search to History, My files, Downloads and Playlists. The mini player can now be resized from any edge, remembers its size and place, and changes its layout as it grows. SoundCloud stays signed in by renewing its own login (sign in once more with the new bookmark), playback has more headroom against micro-stutters, and noxx keeps a log and crash reports (Settings, Storage, Logs).

## noxx 0.3: the Expressive look and noxx Wrapped

noxx 0.3.0 redesigns the whole app in an Expressive style: shape badges, gauges, pill controls and rounded tiles across Home, Discover, Search, Library and detail pages, Now playing and lyrics, the right panel, the playbar and Settings. **noxx Wrapped** recaps your listening for the week, month, year or all time, with a story mode and a banner on Home in December.

0.3.1 lets you resize the right panel by dragging its left edge (double-click resets it). Side panels slide smoothly while you resize them, Home no longer bounces, and the side bar and playbar corners are fixed.

## Native since 0.2.0

noxx 0.2.0 was a full rewrite. The app is native Rust drawn with [GPUI](https://www.gpui.rs) (GPU-rendered, no web view, no WebView2), so it starts fast, uses little memory and stays smooth. It uses the same data folder as before, so your library and sign-ins carry over, and existing installs update in place through the built-in updater.

The earlier Tauri (web UI) version is archived on the [`tauri-legacy`](https://github.com/T4lk/noxx/tree/tauri-legacy) branch and the [`tauri-final`](https://github.com/T4lk/noxx/releases/tag/tauri-final) tag. Android stays on that version.

## Features

| | |
| --- | --- |
| **Sources** | SoundCloud, YouTube and YouTube Music, one search bar with a source switch |
| **Likes** | noxx, SoundCloud and Spotify likes in one list, no duplicates |
| **Radio & My Wave** | endless radio from any song; My Wave picks for you |
| **Imports** | paste a Spotify, Apple Music, SoundCloud or YouTube playlist link |
| **Lyrics** | synced, karaoke highlighting, full screen, translation, offset nudge |
| **Sound** | 10-band EQ, enhancer, speed & pitch, reverb / echo, crossfade, sleep timer |
| **Look** | Expressive shapes, gauges and pills; black and white by default; accents, album glow, mesh gradient, themes |
| **Wrapped** | week, month, year and all-time listening recaps with a story mode |
| **Mini player** | always-on-top, spinning record, progress ring, visualizer |
| **Offline** | play cache, background downloads of likes, your own music folders |
| **Desktop** | rebindable and global hotkeys, media keys, tray, Discord presence |

Every animation is under 200 ms, and your queue, song and window come back after a restart.

## Screenshots

<p align="center">
  <img src="docs/screenshot-colour.png" width="420" alt="Synced lyrics with karaoke highlighting in the right panel">
  <img src="docs/screenshot-search.png" width="420" alt="Search results with albums, artists and tracks">
</p>
<p align="center">
  <img src="docs/screenshot-sound.png" width="420" alt="The sound panel open on the 10-band equalizer">
  <img src="docs/screenshot-settings.png" width="420" alt="Settings, Interface tab">
</p>
<p align="center">
  <img src="docs/screenshot-wave.png" width="420" alt="Discover with the My Wave coverflow">
</p>

## Install

Everything is on the [latest release](https://github.com/T4lk/noxx/releases/latest). Already have noxx? It updates itself in place, from the Tauri version too.

**Windows** (10 or 11)

- **Installer:** `noxx_0.4.0_x64-setup.exe` installs noxx and adds Start menu and desktop shortcuts.
- **Portable:** `noxx_0.4.0_x64-portable.zip` needs no install. Unzip it anywhere (even a USB stick) and run `noxx.exe`. Your library, login and settings stay in the `data` folder next to it. To use the normal `%APPDATA%` location instead, delete the `portable` file.

**Linux**

- **AppImage:** `noxx_0.4.0_amd64.AppImage` runs on most distros. Make it executable (`chmod +x`) and run it.
- **Debian / Ubuntu:** `sudo apt install ./noxx_0.4.0_amd64.deb`.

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
