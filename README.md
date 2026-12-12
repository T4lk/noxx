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

## Features

| | |
| --- | --- |
| **Sources** | SoundCloud, YouTube and YouTube Music, one search bar with a source switch |
| **Likes** | noxx, SoundCloud and Spotify likes in one list, no duplicates; search in Likes, History, Playlists, Downloads and your files |
| **Radio & My Wave** | endless radio from any song; My Wave picks for you |
| **Imports** | paste a Spotify, Apple Music, SoundCloud or YouTube playlist link |
| **Lyrics** | synced, karaoke highlighting, full screen, translation, offset nudge |
| **Sound** | 10-band EQ, enhancer, speed & pitch, reverb / echo, crossfade, sleep timer |
| **Look** | Expressive shapes, gauges and pills; black and white by default; accents, album glow, mesh gradient, themes |
| **Wrapped** | week, month, year and all-time listening recaps with a story mode |
| **Mini player** | always-on-top, resizable from any edge, spinning record, progress ring, visualizer |
| **Offline** | play cache, background downloads of likes, your own music folders |
| **Desktop** | rebindable and global hotkeys, media keys, tray, Discord presence |

Every animation is under 200 ms, and your queue, song and window come back after a restart. noxx is native Rust drawn with [GPUI](https://www.gpui.rs) (no web view). What changed in each version is on the [releases page](https://github.com/T4lk/noxx/releases); the old Tauri version is archived on the [`tauri-legacy`](https://github.com/T4lk/noxx/tree/tauri-legacy) branch.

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

- **Installer:** `noxx_0.4.2_x64-setup.exe` installs noxx and adds Start menu and desktop shortcuts.
- **Portable:** `noxx_0.4.2_x64-portable.zip` needs no install. Unzip it anywhere (even a USB stick) and run `noxx.exe`. Your library, login and settings stay in the `data` folder next to it. To use the normal `%APPDATA%` location instead, delete the `portable` file.

**Linux**

- **AppImage:** `noxx_0.4.2_amd64.AppImage` runs on most distros. Make it executable (`chmod +x`) and run it.
- **Debian / Ubuntu:** `sudo apt install ./noxx_0.4.2_amd64.deb`.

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

[GNU GPL v3.0](LICENSE): you can use, change and share noxx, including commercially, as long as anything you distribute that is based on it is released under the GPL v3 too, with its source.

Bundled fonts keep their own licenses; see [NOTICE](NOTICE). Versions up to 0.1.18 were released under MIT, and later versions up to the switch to GPL v3 under PolyForm Noncommercial 1.0.0.
