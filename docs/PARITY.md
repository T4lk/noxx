# GPUI port: feature parity with the Tauri app

Branch `gpui`. The Tauri app (`src-tauri/`, `ui/`) stays in the tree as the reference until parity; `main` keeps shipping it.
Status: ✅ ported + tested · 🟡 partly / backend only · ⬜ not started · ✖ dropped on purpose · ⏸ later.

Research notes the port is based on: `docs/port/backend.md`, `docs/port/ui.md`, `docs/port/gpui-guide.md`.

## Decisions

- **Target:** Windows desktop first. Everything must also build and run on Linux (dev machine). Android stays on the Tauri app (⏸).
- **Toolchain:** Rust 1.100.1 (`rust-toolchain.toml`), `gpui-kit` 0.12 like noxx-switcher. Never depend on `gpui`/`gpui-pre` directly.
- **Layout:** `crates/noxx-core` (backend, no Tauri), `crates/noxx-audio` (symphonia + cpal engine and DSP), root package `noxx` (GPUI app, `src/`).
- **Core runtime:** `noxx-core` owns a multi-thread tokio runtime; typed async APIs replace the JSON `feature("module.cmd")` dispatch; a `broadcast<CoreEvent>` bus replaces `emit()`, a `watch` carries playback position.
- **Audio:** symphonia (mp3, aac, isomp4 incl. fragmented, flac, ogg, vorbis, wav, pcm, mkv) + cpal, our own DSP. YouTube prefers itag 140 (AAC). Opus has no pure-Rust symphonia decoder: Opus formats are skipped for now.
- **Settings:** the former webview `localStorage` prefs move into `noxx-core` settings (same names and defaults as `docs/port/ui.md` §5).
- **Look:** the default is the "noxx" minimal black-and-white look (`themes.js` + `look-noxx.css`), not the raw `style.css` numbers. Colours/motion copied from noxx-switcher's `theme.rs`/`motion.rs`.
- **Not portable:** JS plugins and the custom CSS editor (✖). Custom themes keep colour-token overrides only.
- **Webview sign-ins:** SoundCloud in-app login + silent renewal and Spotify `sp_dc` login used webview windows. Loopback/bookmarklet SoundCloud login and Spotify PKCE port as-is; the webview flows are ⏸ (possible small `wry` helper process later).
- Same data folder and file formats as the Tauri app, so an existing library, login and cache keep working.

## Backend (`crates/noxx-core`)

| Feature | Status |
|---|---|
| Paths: data dir, portable `data/` folder, audio/download dirs, `NOXX_DATA_DIR` | ✅ |
| Event bus (`CoreEvent`) + tokio runtime | ✅ |
| SoundCloud client: client_id scrape, search, trending, track/playlist, stream resolution (progressive + HLS) | ✅ |
| SoundCloud account: OAuth token, likes sync (30 min), playlists, like/unlike | 🟡 Like / unlike now goes out like soundcloud.com's web client (api-v2 `PUT`/`DELETE /users/{me}/track_likes/{id}` with `client_id`, `app_version` from `versions.json`, `app_locale`, `Authorization: OAuth`, `Origin`/`Referer` soundcloud.com, web `Accept`, `Content-Length: 0`); the Tauri app sent it without `Origin`/`app_version` and its likes were refused (403) too. The browser also sends its DataDome cookie (`x-datadome-clientid`); noxx has none (the sign-in bookmark only carries `oauth_token`, and DataDome binds the cookie to the browser's fingerprint), so SoundCloud's bot check can still refuse writes: that 403 is recognised and reported as "SoundCloud's bot check blocked it (DataDome)". On any refusal the core puts the heart back and the app shows one error toast (no "Added to your likes" first). Live check: `NOXX_LIKE_TRACK=<id> cargo test -p noxx-core live_like_unlike -- --ignored --nocapture` (temp copy of the session, likes then unlikes one track, prints only the outcome) |
| SoundCloud loopback/bookmarklet login (`browser_login.rs`) | ✅ |
| SoundCloud webview login + silent token renewal (core stub: "not available yet"; expiry emits `ScStatus`) | ⏸ |
| Library (likes, playlists, local playlists) | ✅ |
| YouTube / YouTube Music: InnerTube search, albums, related, stream URLs, yt-dlp fallback | ✅ |
| YouTube stream source (Read + Seek, chunked ranges, dead-link swap; replaces the localhost proxy) | ✅ (`stream/http.rs`) |
| HLS: playlist, TS demux, fMP4 (moved out of downloads); live `HlsReader` (not seekable) | ✅ |
| Audio cache (3 GB LRU, `audio-cache.json`) | ✅ |
| Downloads (2 parallel, tags via lofty) | ✅ |
| Local files (scan, rescan, tags) | ✅ |
| History | ✅ |
| Lyrics (LRCLIB, translation) | ✅ |
| Discover, mixes, radio / My Wave sources (APIs still return `serde_json::Value` for the big page shapes) | 🟡 |
| Imports: Spotify (guest, web, PKCE), Apple Music, SoundCloud/YouTube links, matcher | ✅ |
| Spotify Liked songs via `sp_dc` sign-in: pasting `sp_dc` works and is in the UI (Settings > Integrations > Spotify account: Open Spotify, Sign in = paste the cookie, Sign out, Import Liked songs, expired/unknown check on open and 20 s after start); the in-app webview sign-in stays a stub | 🟡 |
| Discord Rich Presence (one IPC worker per process, kept process-wide on purpose) | ✅ |
| Settings (backend flags + `prefs.json` for former localStorage prefs, debounced save, session 20 back / 500 ahead) | ✅ |
| Updater (minisign `latest.json`; check + download returns the verified file path; installing is the app's job) | ✅ |
| Existing tests pass in the new crate: 118 offline pass, 28 live `#[ignore]`. App-side tests (themes, global-shortcut combos, plugins, thumbbar glyphs) are not in core; `youtube_proxy_ranges` became `reads_and_seeks_in_chunks` | ✅ |

## Audio engine (`crates/noxx-audio`)

**Open:** 3 tests fail after the merge (`dsp::analyser::tests::sine_peaks_in_its_bin`, `render::tests::gapless_handoff`, `dsp::stretch::tests::tempo_changes_length_not_pitch`) and `cargo test -p noxx-audio` takes ~10 min in debug. Being fixed on `port/audio`.

| Feature | Status |
|---|---|
| cpal output, device selection, device change | 🟡 open by name / default, any channel count (stereo + silent extra channels, mono downmix), stream error → `DeviceChanged` + reopen, default-device switch polled every 2 s; only smoke-tested on Linux (ALSA/PipeWire), WASAPI compile-checked only |
| Decode: file, HTTP range source, HLS source | 🟡 symphonia mp3/aac/isomp4 (incl. fragmented)/flac/ogg/vorbis/wav/pcm/mkv over `Input::File` or `Input::Stream` (any `Read + Seek`); HTTP range / HLS readers belong to noxx-core. Tested: WAV file + stream, start offset, non-seekable skip, seek, garbage input |
| Play / pause / seek / stop / volume (cubic curve) | ✅ 10 ms play/pause fades, 8 ms seek dip, sample-accurate seek, non-seekable seek → `Error` (app reloads with `start_at`), volume = slider³ smoothed |
| Position + state + end-of-track events | ✅ `State`, `TrackStarted`, `Duration`, `Ended`, `NeedNext`, `Error`; `set_duration_hint` for streams without a length |
| Crossfade (default 4 s) and preloading the next track | ✅ equal-power sin/cos over `crossfade` s when the next track is preloaded and ready, otherwise sample-gapless handoff; `NeedNext` crossfade + 10 s before the end |
| EQ: 3-band tone (200/1k/4k) + 10 peaking bands Q 1.1 (32 Hz–16 kHz) | ✅ Chromium `BiquadFilterNode` coefficients; bands glide τ 20 ms (stepped every 32 frames) |
| Enhancer (compressor, shelves 80/2500/9000, saturation, limiter) | ✅ port of Chromium's `DynamicsCompressorKernel`; 4x-oversampled harmonic shaper (oversampling filter approximated) |
| Effects: distortion, echo (0.3 s / 0.35), reverb (0.6 s) | ✅ fx.js curves and gains; reverb = FFT convolution of a fresh 0.6 s noise impulse with Chromium's impulse normalisation; pause flushes the tails |
| Normalizer (−17 dBFS, ±9 dB), output limiter −2 dB | ✅ same meter tap, 100 ms period, 0.05 average, τ 0.8 s; turning it off glides back to 0 dB (fx.js keeps the last gain) |
| Speed (keeps pitch), speed+pitch (tape), pitch | ✅ fx.js `rateFor`; Speed = pure-Rust WSOLA (not the browser's algorithm), tape/pitch = resampler ratio |
| Visualizer FFT (size 128) | ✅ `Engine::spectrum()`: Blackman window, smoothing 0.8, −100…−30 dB → 0..1 (64 bins), tapped after the DSP chain |
| Opus decoding | ⏸ clean `Error` event (no pure-Rust Opus decoder in symphonia 0.5) |

## App (`src/`)

🟡 here = the UI is done and runs on the real backend (`src/core_backend.rs`: `noxx-core` + `noxx-audio` behind `trait Backend`; `NOXX_BACKEND=demo` or a core start failure falls back to `src/demo.rs`). OS services are wired in `src/os.rs` (media keys/SMTC, tray, thumbbar, global hotkeys, single instance, keep-awake, close to tray, window size/position restore). Gaps: the app's view prefs are in `gpui-prefs.json`, not yet mapped onto the Tauri `prefs.json`; a native YouTube channel page (core has no channel browse) and lyrics translation are not wired. Not yet in the UI: drag-and-drop of local files.

| Feature | Status |
|---|---|
| Theme tokens, fonts (Inter static weights), Lucide icons | 🟡 |
| Window: custom title bar, size/position restore, min size (`system::window`: HWND, deferred show/hide, geometry in the Tauri `.window-state.json`; title bar in the UI) | 🟡 |
| Shell: sidebar, top bar with search + source switch, main view, queue panel, playbar | 🟡 |
| Player service: queue model (context/order/pos/userQueue), shuffle, repeat, resolvers chain, retries, session restore | 🟡 |
| Home (trending) | 🟡 |
| Search: SoundCloud, YouTube, YouTube Music (albums), recent searches | 🟡 |
| Library: likes, playlists, local playlists, history | 🟡 |
| Likes page: one list of noxx likes, synced SoundCloud likes and Spotify Liked songs (`src/likes.rs`, `src/core_backend/likes.rs`); source chips All · noxx · SoundCloud · Spotify with counts and a sliding pill (only services with likes or a connected account; last pick in `prefs.json` `likes.src`); All is merged and de-duplicated (artist + title, "Artist - Title" uploads, length within 12 s) with service badges, newest like first where the time is known; header counts / length follow the chip, subtitle names the synced services; sync button (SoundCloud + Spotify) | 🟡 Differences from app.js `renderLikes`: the Tauri app had All / SoundCloud / noxx only (split by `syncedLikeIds`, kept here) and no merging (it never showed Spotify likes). Spotify likes are read with the `sp_dc` sign-in (the "Import Liked songs" reader), cached in `spotify-likes.json`, re-read when Likes opens (at most every 10 min), on sync and on Spotify sign-in; signing out drops them. Spotify gives no like dates, so Spotify-only songs follow the dated ones in Spotify's order. A Spotify entry plays through the import matcher's `alt` search (YouTube Music, then YouTube); the match is remembered. Unliking removes the song from noxx and SoundCloud; Spotify likes are read-only (the toast says to unlike it in Spotify) |
| Discover: mixes, My Wave, radio, artist pages | 🟡 My Wave coverflow slides (≈180 ms), hover play button, ambient light of the focused cover (`homeAmbient`) |
| Album / playlist / artist pages | 🟡 |
| Artist page: Popular, Albums, Singles and EPs, Playlists, All tracks (first 5), Fans also like, About, each with "Show all" opening Tauri's category page (`dc-artist-cat`): all popular songs, every upload with 50-per-page infinite scroll (`discover.artist_tracks`, "Load more" after a failed page), album / playlist / related grids. Play and Shuffle use the popular songs then every loaded upload. Not yet: banner carousel, per-track play counts, Discography chips, "About" dialog, artist "More" menu (Copy link, Refresh). YouTube artists: Tauri never opened a page for `source: youtube` artists and `noxx-core` has no YouTube channel browse, so a YouTube artist still opens by name (SoundCloud namesake plus their YouTube Music songs) | 🟡 |
| Now playing (full) + album glow: Lyrics / Up next tabs, add to playlist, radio, copy link, download, open queue, full-screen lyrics; cards About the artist (Follow, hide), Credits (Show artist, source, hide), Next in queue; right panel tabs, foldable Up next (remembered), clickable artist names (panel, queue rows, credits, TV) and titles (open the album) | 🟡 |
| Wavy progress bar (`ui::playbar::seek_bar` + `wave_points`; Settings > Interface > Player bar toggle). Played part: a sine with a 42 px wavelength and 5 px amplitude, moving at 3.5 rad/s while playing; frozen when paused or dragging; flat ends. 28 px box, `PAD` 5.5, eased position and knob, glow under the played line, knob hidden when its setting is off, rest dots on a fixed grid. Player bar and now playing seek bars | ✅ |
| Shaped covers (`src/ui/shapes.rs`: the M3 shapes of shapes.js as polar profiles, minus the heart (user request); `src/ui/cover_sprite.rs`: the Tauri canvas drawn with tiny-skia, with an anti-aliased clip, a Gaussian shadow and a dotted ring; `src/ui/covers.rs`). Player bar (`m3Cover`): 70 px shape on a 120 canvas, morphs first then holds (2 s / 1.25 s), turns 2π per 36 s, hover lift, smooth progress ring. Now playing / right panel (`npCover` Shaped): `min(100%, 264)`, 4.2 s hold with no frames, 1.2 s morph. GPUI-only "Morph shaped covers" and "Shape to keep" (Settings > Interface > Player bar; Shape to keep shows only while morphing is off). Frames are vsync-paced (30 / 60 fps, capped by the frame-rate setting). The root view still re-renders on each tick (GPUI limitation) | ✅ |
| Visualizers from `Engine::spectrum()` (`Backend::spectrum`): player-bar 12 bars (`barWave`), karaoke 28 bars (`tvkViz` / `tvkVizLyrics`), opacity / smoothness / sensitivity; frames only while playing and on screen | 🟡 |
| Lyrics: synced, karaoke highlight (line sweep + word mode), centred autoscroll, click to seek, fullscreen (own scroll), translate, offset nudge. Not ported: Edit lyrics (custom LRC) | 🟡 |
| Discover: mixes, My Wave, radio, artist pages | 🟡 My Wave coverflow per discover.css: `clamp(26vh,170,290)` cards `card+24` apart, near cards .72/.6 with a pre-blurred cross-fade for `blur(4px)`, radius 28, hover play button (scale .85→1), ambient light of the focused cover (`homeAmbient`) |
| Now playing (full) + album glow + music-reactive glow orbs (nowplaying.js, page and right panel): Lyrics / Up next tabs, add to playlist, radio, copy link, download, open queue, full-screen lyrics; cards About the artist (Follow, hide), Credits (Show artist, source, hide), Next in queue; right panel tabs, foldable Up next (remembered), clickable artist names (panel, queue rows, credits, TV) and titles (open the album) | 🟡 |
| Wavy progress bar (`ui::playbar::seek_bar` + `wave_points`; Settings > Tracks toggle: played part is a sine, 42 px wavelength, 5 px amplitude, 3.5 rad/s while playing, frozen when paused or dragging, flat ends; player bar and now playing seek bars; frames only while playing and shown) | ✅ |
| Shaped covers (`src/ui/shapes.rs`: the 25 M3 shapes of shapes.js as polar profiles; `src/ui/covers.rs`): player bar (`m3Cover`: morph 2 s, slow turn, hover lift, progress ring), now playing / right panel (`npCover` Shaped: morph 4.2 s) | 🟡 |
| Visualizers from `Engine::spectrum()` (`Backend::spectrum`): audio wave on the shaped covers' rings, player-bar 12 bars (`barWave`), karaoke 28 bars (`tvkViz` / `tvkVizLyrics`), opacity / smoothness / sensitivity; frames only while playing and on screen | 🟡 |
| Lyrics: synced, karaoke highlight (gradient sweep with the tightness feather, Words style in the accent), lines fade and scale to 1.04 on the "Lyrics animation" curve (no reflow), timed eased autoscroll, click to seek, fullscreen (own scroll, window-sized font, blur-40 backdrop), translate, offset nudge. Lyric durations are scaled to fit 200 ms. Not ported: Edit lyrics (custom LRC), TV idle mode | 🟡 |
| Queue panel: reorder, remove, play next | 🟡 |
| Context menus, toasts, modals | 🟡 |
| Settings shell (W1, `src/ui/settings/`): Tauri's tabs in Tauri's order (Interface, Theme, Banners, Tracks, Integrations, Storage, Advanced, About, Custom themes; Sound last as the Audio panel stand-in; no Plugins). Rows are grouped by what you are trying to do rather than by Tauri's sections, from one table (`settings/catalog.rs`): Theme › Background is one source choice (None / Album glow / Mesh / Picture) with only that source's sliders under it plus Blur and Darken, all glow, glass and background rows on one tab, Banners only the banner; Interface › Motion holds frame rate and Reduce motion, Performance mode sits alone. Every row has a short plain description. Rows that need a parent (banner, karaoke, translation, Discord, auto-likes, song cache, enhancer, background source) are hidden until it is on and fade in (≤ 200 ms); in search they show greyed with a hint. Settings search (multi-word, highlighted matches, cross-tab results, nav hit dots, "No settings match"), a click on a result opens its tab and flashes the row scrolled into view, last tab remembered (`settingsCat`), dropdown menus for long selects, a searchable translation-language list (130 languages), inline Discord text fields, sliders apply on release. Not yet: keyboard tab order / focus ring, rows whose prefs do not exist yet (W2) | 🟡 |
| Settings > Integrations: SoundCloud card (name + avatar, "Session expired, sign in again" + Sign in when expired/unknown, Sync likes with result toast, last synced time, Reconnect, Disconnect), Spotify account, YouTube (yt-dlp status/download, album version), Discord + customize, Import playlists rows (Spotify, YouTube, YouTube Music, SoundCloud, Apple Music → the link import modal). Not yet: the Spotify top-bar pill, the import dialog's Spotify tabs (export files, developer app / PKCE sign-in) and Apple Music export files | 🟡 |
| Sound settings UI (Settings > Sound in fx.js tab order: Enhancer incl. Normalize, Speed and pitch, Audio effects, Equalizer, Sleep, Presets, Output): crossfade lives only in Tracks now. Not yet: the floating Audio card (W6), volume gain, custom presets | 🟡 |
| Looks: accent colour (HSL), album auto-colour, card opacity, glow, darken, banner/background image | ✅ `ui/glow.rs`. Album glow = the cover (remote covers fetched over http, 300 px variant) shrunk to 96 px, blurred, `saturate(1.2) brightness(.8)`, stretched to 130% of the window, opacity Album glow × Cover background brightness (Tauri `--nx-glow` × `--cover-bg-brightness`), 200 ms cross-fade. Layers: mesh → glow → background image → frost → darken; cards see-through (Card opacity) whenever something is behind them; Performance mode drops the glow and the frost and makes cards solid (`body.perf`). Banners: Track banners, Banner fit / blur / opacity / fade, banner media replaces only the banner (not the glow) |
| Blur (glass, `backdrop-filter`) | 🟡 GPUI has no backdrop blur. Approximation: what sits behind the cards is the background image (the glow and mesh are already soft), so a second copy of it, blurred by √(bg blur² + Blur²) with `saturate(120%)` and baked on a worker, is drawn cut to each card's rect (side bar in Full, main, right panel, player) under the see-through cards. Not blurred: the glow/mesh (already soft) and anything else on the window; the copy's corners are square under the card's rounded ones |
| Background mesh gradient (Advanced: mesh, follows intensity, colour from cover) | ✅ themes.js `meshGradient` baked to a 160 px image (farthest-corner ellipses, fade to the ground); hidden under the cover background and background media like the Tauri app. No mesh brightness / point / speed editor (not in the GPUI prefs) |
| Layout: Minimal / Full (Settings > Interface > Layout) | ✅ Minimal: Home, Discover, Library (tabs), Downloads on the ground. Full: Home, Discover, Likes, Playlists, History, My files, Downloads in a glass side bar card, Library pages titled by page without tabs, back / forward in the top bar. Not ported: Queue as a side bar page (the queue is in the right panel), Home source chips |
| Sound settings UI: EQ, effects, tempo/pitch, presets, crossfade, sleep timer | 🟡 |
| Looks: accent colour (HSL), album auto-colour, card opacity, glow, darken, banner/background image | ✅ `ui/glow.rs`. Album glow = app.js `paintCoverBg`: a 64 px-wide cover-fit crop at the window aspect, blurred 3.5 px, `saturate(1.2) brightness(.8)`, stretched to 130% of the window, opacity Album glow × Cover background brightness (Tauri `--nx-glow` × `--cover-bg-brightness`), 200 ms cross-fade. Layers: mesh → glow → background image → frost → darken; cards see-through (Card opacity) whenever something is behind them; Performance mode drops the glow and the frost and makes cards solid (`body.perf`). Banners: baked at the right panel shape with zoom 1.06 and the `rpFade` stops, the whole panel under the surface wash; Track banners, blur / opacity / fade (the panel banner is always cover-fit), banner media replaces only the banner (not the glow) |
| Blur (glass, `backdrop-filter`) | 🟡 GPUI has no backdrop blur. Whatever is behind the cards (background image, album glow or mesh) is baked a second time with the glass blur stacked on and `saturate(120%)`, then drawn under each see-through card: rounded, pre-cut pieces for the image and the glow, and a clipped floating copy for the mesh. Background › Blur blurs the active source (image, album glow or mesh) |
| Background mesh gradient (mesh, follows intensity, colour from cover, brightness, Configure: points / speed / blur) | ✅ themes.js `meshGradient` baked to a 160 px image at the draggable points with the brightness alpha scale and `--mesh-blur`; `thMeshFloat` drift (adaptive frame rate, parked when the window is inactive or reduce motion is on); colour changes cross-fade 200 ms. Configure is inline in Settings › Effects rather than a modal |
| Layout: Minimal / Full (Settings > Theme) | ✅ Minimal: Home, Discover, Library (tabs), Downloads on the ground. Full: Home, Discover, Likes, Playlists, History, My files, Downloads in a glass side bar card, Library pages titled by page without tabs, back / forward in the top bar. Not ported: Queue as a side bar page (the queue is in the right panel), Home source chips |
| Background video | ⏸ |
| Imports UI | 🟡 |
| Downloads + offline mode UI | 🟡 |
| Local files (drag and drop onto the window) | ⬜ |
| File/folder pickers, open URL / path, reveal in folder (`system::dialogs`: rfd + opener) | 🟡 |
| Keyboard shortcuts (15 rebindable) | 🟡 |
| System-wide hotkeys (`system::hotkeys`, global-hotkey; X11/Windows, off on Wayland) | 🟡 |
| Media keys / SMTC (souvlaki) (`system::media`: SMTC on Windows, MPRIS on Linux) | 🟡 |
| Tray, minimize to tray (`system::tray`: Win32, ksni SNI on Linux; `system::window` hide/show) | 🟡 |
| Single instance (`system::single_instance`: mutex + pipe on Windows, flock + unix socket elsewhere; forwards args) | 🟡 |
| Taskbar thumbnail buttons (Windows) (`system::thumbbar`) | 🟡 |
| Mini player window (`ui::mini`: 430x144 frameless always-on-top tool window sharing `AppState`; record cover whose art label turns every 9 s, wavy cover cut to its turning 12-wave cookie with a shape shadow, dotted progress ring / wavy ring, live visualizer (bars / wave / dots) with Tauri's level easing, like/prev/next/seek, drag, Space/Esc, show-when-minimized, Position setting; vsync frame loop at the frame-rate setting, parked when paused and settled or hidden). Compromises: GPUI cannot rotate or path-clip images, so the turned label and the clipped wavy cover are rasterised per frame on a worker (anti-aliased, drawn 1:1 on the device grid); the wavy drop-shadow is an analytic Gaussian of the outline (normal CDF of the distance, waves damped by the blur), equal to the CSS blur within a fraction of a pixel; Inter instead of Google Sans (not bundled) | 🟡 |
| Keep screen awake (`system::keepawake`; module done), pause on headphone disconnect (not started) | 🟡 |
| Discord status in UI: Settings > Integrations > Discord on/off with live status (connected as X · showing Y / error · retrying), and under it while on (listening to, lines, big image, hover text, logo badge, time, listen button, extra button, show while paused, reset). Not yet: the live preview card | 🟡 |
| Updater UI | ⬜ |
| JS plugins, CSS editor | ✖ |
| Android | ⏸ |

### `src/system` per platform

`system::start(cfg) -> (SystemHandle, Receiver<SystemEvent>)`; everything is off for an isolated dev run (`NOXX_DATA_DIR` set). Not wired into the app yet (🟡 above).

| Piece | Windows | Linux |
|---|---|---|
| Single instance + arg forwarding | named mutex + named pipe | `flock` + unix socket in `$XDG_RUNTIME_DIR` |
| Tray | Win32 `Shell_NotifyIcon` | StatusNotifierItem (ksni); no tray host → `has_tray() == false` |
| Media controls | SMTC (souvlaki), created at `attach_window` | MPRIS on the session bus (souvlaki zbus) |
| Global hotkeys | `RegisterHotKey` (global-hotkey) | X11 only; **no-op on Wayland** (no portal-free API), `set_hotkeys` reports each one as failed |
| Taskbar thumbnail buttons | `ITaskbarList3` | **no-op** (no such thing) |
| Keep awake | `SetThreadExecutionState` | `org.freedesktop.ScreenSaver.Inhibit` (keepawake) |
| Window hide/show | `ShowWindow` via HWND, deferred 1 ms | **minimize / activate** (GPUI cannot hide a window there) |
| Dialogs, open/reveal | rfd (Win32), opener | rfd via xdg-desktop-portal, opener |
| Autostart | not ported: the Tauri app had no autostart | — |
