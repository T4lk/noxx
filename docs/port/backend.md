# noxx backend inventory (src-tauri/src) — for the GPUI port

Repo: /home/cero/Projects/noxx, crate `noxx` v0.1.24, lib name `noxx_lib` (src-tauri/Cargo.toml).
Total: 18,515 lines of Rust in 34 files. All paths below are relative to `src-tauri/src/`.

**Most important finding:** the backend has **no audio engine at all**. Playback, the EQ/FX
(Web Audio), crossfade, and HLS (vendored `ui/vendor/hls.light.min.js`, used at `ui/app.js:2120-2126`)
all run in the webview's `<audio>` element. The backend only hands the UI URLs or file paths:
SoundCloud CDN URLs, a 127.0.0.1 proxy URL for YouTube, or local paths turned into
`asset://` URLs with `convertFileSrc`. The GPUI port has to build a decoder and output
pipeline from scratch (symphonia + cpal/rodio, plus an HLS segment fetcher).

---

## 1. Files

| File | Lines | Purpose |
|---|---:|---|
| main.rs | 6 | Binary entry, calls `noxx_lib::run()`; hides the console on Windows release builds. |
| lib.rs | 554 | `AppState`, all 22 `#[tauri::command]`s, SC webview login and silent renew, 30-min likes-sync loop, portable mode, boot log, Tauri builder, plugins, WebView2/WebKit env tweaks. |
| soundcloud.rs | 1132 | SoundCloud api-v2 client: client_id scraping, OAuth session, search/trending/playlists/likes, like/unlike, hydration of stub tracks, stream resolution (transcoding ranking), shared `Track` type, `write_json` helper. |
| library.rs | 249 | Favorites (mirror of SC likes plus local hearts) and local playlists, saved to `library.json`. Pure, no tauri. |
| browser_login.rs | 203 | "Sign in with your browser": loopback HTTP server on 127.0.0.1:47231 plus a bookmarklet that posts SC's `oauth_token` cookie back. No webview. |
| features/mod.rs | 71 | Generic `feature` dispatcher (`"module.cmd"` → `module::handle`) and `setup()` fan-out. |
| features/about.rs | 75 | App info, `logs/noxx.log` writer (rotates at 2 MB), open the logs folder, log tail. |
| features/audiocache.rs | 284 | LRU song cache (`audio-cache/`, `audio-cache.json`), 3 GB default limit, background fetch queue. |
| features/discord.rs | 645 | Discord Rich Presence on a dedicated IPC thread, configurable templates, `discord.json`. |
| features/discover.rs | 1432 | Artist pages, follow, sets, "For you" system playlists, song radio, My Wave, search extras, genre-family detection. In-memory caches only. |
| features/downloads.rs | 973 | Download queue (2 parallel). Progressive and HLS fetch (segments, fMP4 rebuild, TS demux), lofty tagging, `downloads.json`, `fetch_plain` used by audiocache. |
| features/downloads/media.rs | 291 | HLS m3u8 parser, MPEG-TS demuxer to ADTS/MP3, container sniffing, ID3 stripping. |
| features/downloads/mp4.rs | 469 | Defragments HLS fMP4 (init + moof/mdat) into a plain non-fragmented `.m4a`. |
| features/history.rs | 270 | Play history (max 1000), top played, counts. `history.json`. |
| features/imports.rs | 466 | Playlist import (Spotify/Apple/SC/YT links): fetch the list, match 6 at a time to SC/YT, save a local playlist. `youtube_alt` fallback. |
| features/imports/apple.rs | 196 | Apple Music playlist/album parsing (iTunes lookup plus page JSON). |
| features/imports/matcher.rs | 146 | Title/artist normalization (with Cyrillic transliteration), similarity, best-match pick by duration. |
| features/imports/spotify.rs | 550 | Spotify: embed-page scrape, Web API via the user's own Client ID (PKCE, loopback 127.0.0.1:43827), `spotify-auth.json`. |
| features/imports/spotify/guest.rs | 512 | Spotify web-player guest/user API: TOTP secret from JS bundle, client token, GraphQL persisted queries (playlist, liked songs, profile). Own SHA1/HMAC. |
| features/imports/spotify/web.rs | 157 | Spotify in-app login: webview window, reads the `sp_dc` cookie, `spotify-web.json`. |
| features/localfiles.rs | 654 | Local folders/files library: lofty tag scan with a cache, cover extraction, `localfiles.json`, `localfiles-cache.json`, `local-covers/`. |
| features/lyrics.rs | 915 | lrclib.net lookups with candidate title cleaning, LRC parse, custom lyrics, Google Translate (unofficial endpoint), disk/mem cache under `lyrics/`. |
| features/mixes.rs | 1451 | Builds Daily/genre/era/artist/On Repeat mixes from likes and history plus SC/YT related tracks. Background rebuild loop, `mixes.json`, `mixes-sources.json`. |
| features/mixes/engine.rs | 2110 | Pure mix-building logic (clusters, plans, interleave). No I/O. 28 tests. |
| features/system.rs | 995 | settings.json (tray/mediaKeys/multiInstance/noGpu), tray, global shortcuts and media keys, window events, window-state save, cache size/clear (incl. WebView2), memory usage, mini-player window, keep-awake, JS plugins folder. |
| features/themes.rs | 301 | CSS themes in `themes/` plus `themes/index.json`, riff import, banner/background media in `media/`. |
| features/thumbbar.rs | 206 | Windows-only taskbar thumbnail buttons (ITaskbarList3 + window subclass). Emits `media-key`. |
| features/updater.rs | 74 | Self-update through tauri-plugin-updater (Windows installer and AppImage only). |
| features/youtube.rs | 1369 | YouTube/YTM `Yt` singleton: search, links, albums, trending, related radio, years/twins (`youtube-years.json`), stream resolution and cache, ranged download, yt-dlp install. |
| features/youtube/innertube.rs | 583 | InnerTube contexts, player clients (VISIONOS, ANDROID_VR), response parsers, `pick_audio`, link parsing. |
| features/youtube/music.rs | 511 | YTM watch-next radio and album/year parsing. |
| features/youtube/proxy.rs | 280 | Localhost HTTP/1.1 range proxy for googlevideo (adds CORS, chunked upstream fetch, swaps in a new link when one dies). |
| features/youtube/sha256.rs | 121 | Minimal SHA-256 used to verify the yt-dlp download. |
| features/youtube/ytdlp.rs | 264 | Finds, runs and installs yt-dlp (GitHub release plus SHA2-256SUMS). `-g` stream-URL fallback. |

---

## 2. Commands

### 2a. Real `#[tauri::command]`s (all in lib.rs, registered at lib.rs:528-551)

`Res<T> = Result<T, ScError>` (ScError serializes as a string, soundcloud.rs:49-63).

**SoundCloud account**
- `sc_status() -> Status` (lib.rs:37): `{loggedIn, expired, username, avatar}`.
- `sc_use_token(token: String) -> Res<Status>` (lib.rs:42): validates a pasted OAuth token with `/me`, saves it, then runs `after_login` (emits `sc-status` and starts a likes sync).
- `sc_login_browser() -> Result<Status,String>` (lib.rs:51): runs `browser_login::run` on a blocking thread (loopback plus bookmarklet, 10 min).
- `sc_logout()` (lib.rs:59): drops the session and writes the `sc-login-reset` marker, so the next webview login clears its cookie jar.
- `sc_login(force: bool) -> Res<Status>` (desktop, lib.rs:99; on mobile, lib.rs:91, it always errors): opens the `sc-login` webview window and polls the `oauth_token` cookie (see §3c).

**Browsing and playback**
- `search(query: String, offset: Option<u32>) -> Res<Vec<Track>>` (lib.rs:250): SoundCloud track search.
- `trending() -> Res<Vec<Track>>` (lib.rs:255): SoundCloud trending.
- `sc_playlists() -> Res<Vec<PlaylistSummary>>` (lib.rs:260): the user's own and liked SC playlists.
- `sc_playlist_tracks(id: String) -> Res<Vec<Track>>` (lib.rs:265): playlist tracks, hydrated and in order.
- `stream_url(id: String, fresh: Option<bool>) -> Res<StreamInfo>` (lib.rs:270): `{url, protocol: "progressive"|"hls", preset}`. With `fresh`, the 60 s cache is dropped first.

**Likes and library**
- `sync_likes() -> Res<SyncResult>` (lib.rs:300): pulls up to 5000 SC likes into favorites and emits `library-changed`.
- `get_library() -> LibraryData` (lib.rs:309): `{favorites, playlists, syncedLikeIds, likedAt}`.
- `toggle_favorite(track: Track) -> Res<bool>` (lib.rs:314): local heart. For SC ids it also likes/unlikes on SoundCloud in the background, then emits `library-changed` or `sc-like-error`.
- `is_favorite(id: String) -> bool` (lib.rs:340).
- `playlist_create(name: String) -> LocalPlaylist` (lib.rs:345).
- `playlist_delete(id: String)` (lib.rs:350).
- `playlist_rename(id: String, name: String)` (lib.rs:355).
- `playlist_add(id: String, track: Track) -> bool` (lib.rs:360).
- `playlist_remove(id: String, track_id: String)` (lib.rs:365).

**Misc**
- `log_js(level: String, message: String)` (lib.rs:371): writes a UI log line to `logs/noxx.log`.
- `selftest_mode() -> bool` (lib.rs:377): true when `RIFF_SELFTEST=1`.
- `feature(name: String, args: Option<Value>) -> Result<Value,String>` (lib.rs:383): generic dispatcher (features/mod.rs:35). All of §2b goes through it.

### 2b. Feature sub-commands (`feature("module.cmd", args)`, JSON in and out)

**about** (about.rs:47)
- `info` → `{name, version, os, arch, dataDir, logFile}`.
- `open_logs`: opens the logs folder with opener.
- `log_tail {lines?=60}` → string.

**audiocache** (audiocache.rs:185)
- `get {id}` → `{path, track}|null`, and marks the song as just played.
- `add {track}` → `{queued}`. Queued for a background fetch; local tracks are skipped.
- `list` → `{tracks, count, bytes, limit}`.
- `set_limit {bytes}` (minimum 250 MB), `remove {id}`, `clear` → all return `list`.

**discord** (discord.rs:174)
- `status`, `setEnabled {enabled}`, `update {payload}`, `clear`.
- `config`, `setConfig {config}`.
- `preview {..., config?}` → activity JSON. Pure; no IPC.

**discover** (discover.rs:37-55)
- `artist {id?,url?,trackId?,name?,refresh?}`, `artist_tracks {id,next?}`.
- `follow_state {id}`, `follow {id,on}`.
- `set {id}`, `for_you {refresh?}`, `system_playlist {urn}`.
- `radio {seed,played?,avoid?,limit?}`, `wave {seeds,heard?,avoid?,limit?,refresh?}`.
- `search_extras {q,artists?,albums?}`, `trending_for {...}`.
- `style {text}` → `{families, edit, notASong}`.

**downloads** (downloads.rs:217)
- `start {track|tracks, album?}`: queues downloads (2 parallel).
- `list` → `{folder, default, custom, items[{id,track,path,size,at,exists}], jobs}`.
- `get {id}` → `{path,track}|null`.
- `cancel {id?}` (no id cancels all), `remove {id, keepFile?}`.
- `folder {path?}`: get or set the download folder.
- `reveal {id?}`: shows the file or the folder in the OS file manager.
- `probe {id}`: debug; fetches the audio and reports ext/protocol/preset/bytes.

**history** (history.rs:149)
- `list {limit?}`, `add {track}`, `remove {id, playedAt?}`, `clear`.
- `top {limit?}`, `counts`.

**imports** (imports.rs:352)
- `fetch {url}` → Remote list.
- `run {job, name, items, target?, prefer}`: matches items, saves the playlist, emits `import-progress` and `library-changed`.
- `alt {title,artist,duration}` → a YouTube/YTM Track that stands in for an unplayable SC track.
- `cancel {job}`.
- In-app Spotify (sp_dc cookie): `spotify_web_status {check?}`, `spotify_web_login`, `spotify_web_logout`, `spotify_web_likes`.
- Spotify with the user's own Client ID (PKCE): `spotify_status`, `spotify_login {clientId}`, `spotify_logout`, `spotify_library {likes,playlists}`.

**localfiles** (localfiles.rs:494)
- `list` → `{folders, files, tracks, scanning}`.
- `add {folders?,files?}`, `remove {path}`, `rescan`.
- `reveal {path}`, `selftest`.

**lyrics** (lyrics.rs:156)
- `get {title,artist,duration,online?}`, `prefetch {...}`, `save {..., text}`.
- `translate {lines, to}`, `parse {text}`, `clean {title,artist}`.
- `clear_cache`, `stats`.

**mixes** (mixes.rs:209)
- `list`, `get {id}`.
- `refresh {wait?}`.
- `sources {value?: both|sc|yt}`.

**system** (system.rs:820)
- `global_keys {map}`, `show_main`, `mini {show, position}`, `thumbbar {playing}`, `keep_awake {on}`.
- `settings`, `set {key: trayOnClose|multiInstance|noGpu|mediaKeys, value}`, `restart`.
- `cache_size`, `memory`, `clear_cache {audio?, web?}`.
- `plugins_dir`, `plugins_list`, `plugins_set {file,on}`, `plugins_disable_all`, `plugins_remove {file}`, `plugins_import {paths}`, `plugins_open_folder`. These are JS UI plugins; they become irrelevant once the UI is GPUI.

**themes** (themes.rs:168)
- `list`, `import {paths}`, `importRiff`, `setEnabled {id,enabled}`, `remove {id}`.
- `importMedia {path,kind}`, `clearMedia {kind}`, `riffAvailable`. All CSS-centric, so mostly irrelevant for GPUI.

**updater** (updater.rs:28 desktop, :69 mobile)
- `check` → `{available, version?, current, notes?, manual}`.
- `install`: emits `update-progress`, then restarts.

**youtube** (youtube.rs:1003)
- `search {source, query, offset}`, `link {text}`.
- `albums {query, limit?}`, `album {id}`.
- `trending_for {genres, limit?}`, `related {id, limit?}`.
- `album_version {id,title,artist,duration}`.
- `resolve {id, fresh?}` → `{url: proxy URL, protocol: "progressive", method, itag, mime, ms}`.
- `prefetch {id}`, `download {id, path}`.
- `tools`, `install` (yt-dlp), `open {url}`.

---

## 3. Tauri coupling

### 3a. AppState / Manager / AppHandle per module

- `AppState { sc: Arc<SoundCloud>, lib: Mutex<Library>, sync_lock: tokio::Mutex<()>, data_dir }` (lib.rs:19-24). It is created in `setup` (lib.rs:507) and every feature reads it through `app.state::<crate::AppState>()`.
- Users of `AppState`, and which fields:

  | Module | Uses | Where |
  |---|---|---|
  | about | `data_dir`, `package_info` | about.rs:22,29,50 |
  | audiocache | `data_dir` | :68 |
  | discord | `data_dir` | :153 |
  | discover | `sc` | :38 |
  | downloads | `data_dir`, `sc`, `app.path().audio_dir()` / `download_dir()` | :106-107,478,496,778 |
  | history | `data_dir` | :110 |
  | imports | `sc`, `lib`, `data_dir` | :310,353 |
  | localfiles | `data_dir` | :113 |
  | lyrics | `data_dir` | :232 |
  | mixes | `data_dir`, `lib.favorites`, `sc` | :139,150,162,330,335,990,1036 |
  | system | `data_dir`, `sc.clear_caches`, `app.path().app_local_data_dir()` | :101,374,461 |
  | themes | `data_dir` | :55,94 |
  | youtube | `data_dir` (`try_state`) | :984 |
  | browser_login | `sc` | :168 |

- `tauri::async_runtime::{spawn, spawn_blocking, block_on}` appear all over. `block_on` is used in **youtube/proxy.rs:127** (the proxy's only tauri usage) and browser_login.rs:169. This is a tokio runtime underneath.
- The modules hold their own global singletons, lazily initialized from `AppHandle`:
  - `Yt` (youtube.rs:138)
  - `CACHE` (audiocache.rs:58)
  - `DL` (downloads.rs:97)
  - `SETTINGS` (system.rs:64)
  - the discord shared state
  - localfiles `inner()`
  - lyrics `memory()`
  - the mixes `BUILDING`, `AGAIN`, `LAST_ERROR` flags

### 3b. Events (`emit`), backend to UI

| Event | Payload | Emitted at |
|---|---|---|
| `sc-status` | `Status {loggedIn, expired, username, avatar}` | lib.rs:227 (renewed), :239 (after_login), :500 (on_expired callback) |
| `library-changed` | `SyncResult {added, removed, changed}` or `()` | lib.rs:295, :328; imports.rs:337 |
| `sc-like-error` | String | lib.rs:332 |
| `audiocache-changed` | `{count, bytes}` | audiocache.rs:121 |
| `download-progress` | JobView `{id, track, state: queued\|downloading\|saving\|done\|error\|cancelled, done, total, error?, path?}` | downloads.rs:178 (throttled to one per 150 ms) |
| `import-progress` | `{job, done, total, matched}` | imports.rs:315 |
| `localfiles-changed` | `{count}` | localfiles.rs:437, :487 |
| `mixes:updated` | `{builtAt, count}` or `{error}` | mixes.rs:312, :319 |
| `discord-status` | status snapshot | discord.rs:145 |
| `update-progress` | `{done, total}` | updater.rs:55 |
| `youtube-tools` | `{status, percent, error, ytdlp, target, source}` | youtube.rs:1071 |
| `media-key` | `"playpause"\|"next"\|"prev"\|"stop"` | system.rs:167; thumbbar.rs:151 |
| `global-shortcut` | action id string | system.rs:165 |

UI-only events, not emitted by the backend: `mini-state` and `mini-cmd` (main window ↔ mini window), and `tauri://drag-drop|enter|leave`.

### 3c. Webview-dependent sign-in (GPUI has no webview)

1. **SoundCloud in-app login, `sc_login`** (lib.rs:99-169)
   - Builds a hidden `WebviewWindow` labeled `sc-login` on about:blank, with its own persistent profile (`.data_directory(<data>/sc-login-webview)`, lib.rs:106-123).
   - `on_new_window` allows popups only to the SC, Google, Apple and Facebook login hosts (`is_login_host`, lib.rs:72-77). This keeps the OAuth popups in the same cookie jar.
   - If `force` is set or the `sc-login-reset` marker exists, it calls `clear_all_browsing_data()`.
   - Otherwise it first tries an existing `oauth_token` cookie from the jar (`read_oauth_cookie`, lib.rs:80-87: `win.cookies_for_url("https://soundcloud.com/")`, name `oauth_token`).
   - Then it navigates to `https://soundcloud.com/signin`, shows the window, and polls the cookie every 1 s for up to 20 min. Each new token goes to `sc.login_with_token` (GET `/me`); on success the window closes and `after_login` runs.
2. **Silent SoundCloud token renewal, `renew_session`** (lib.rs:171-230)
   - The SC OAuth token lives about 24 h. The jar also holds a long-lived `oauth_refresh_token` cookie, and soundcloud.com swaps it for a fresh `oauth_token` cookie whenever the site loads.
   - When `sc.needs_renewal(2h)` is true (JWT `exp` parsed in soundcloud.rs:786), it opens a hidden, unfocused, taskbar-less webview `sc-renew` on the same `sc-login-webview` profile. It navigates to `https://soundcloud.com/discover` and polls the cookie every 750 ms, 40 times (about 30 s).
   - It runs at startup, every 30 min (lib.rs:517-523), and from the `on_expired` callback (lib.rs:497-505).
   - **Without a webview there is no automatic renewal.** Sessions from the bookmarklet or a pasted token already lack it today (the code comment says they keep the "session expired" prompt).
3. **Browser login** (browser_login.rs): needs no webview.
   - Binds 127.0.0.1:47231 and opens `http://127.0.0.1:47231/` in the default browser with `tauri_plugin_opener::open_url` (browser_login.rs:143).
   - That page offers a bookmarklet. It checks it is on soundcloud.com, reads `oauth_token` from `document.cookie`, and redirects to `/cb#<token>`. The `/cb` page POSTs the token to `/token`. The server validates it with `sc.login_with_token` (via `tauri::async_runtime::block_on`, :169).
   - It lasts 10 min and is single-shot. **This ports as-is** once opener is swapped for the `open`/`opener` crate and `block_on` for a tokio Handle.
4. **Spotify in-app login** (imports/spotify/web.rs:93-140)
   - Opens a webview window `spotify-login` on `accounts.spotify.com/login?continue=open.spotify.com`. It has **no** `data_directory`, so it shares the main window's cookie jar, and it copies the main window's `additional_browser_args`.
   - Every 800 ms it reads cookie `sp_dc` for `https://open.spotify.com/`, on a blocking thread because it deadlocks on the Windows main thread. It gives up after 10 min.
   - It saves `{sp_dc, name, avatar}` to `spotify-web.json`. `sp_dc` then drives the guest.rs GraphQL calls (liked songs, profile).
   - Logout (web.rs:72-85) deletes the open.spotify.com, accounts.spotify.com and www.spotify.com cookies from the **main** webview's jar.
   - `sp_dc` is HttpOnly, so the bookmarklet trick cannot read it.
5. **Spotify PKCE login** (imports/spotify.rs:336-378): needs no webview. It opens the authorize URL in the system browser (`tauri_plugin_opener::open_url`, :357) and waits on loopback 127.0.0.1:43827/callback (blocking thread). The refresh token goes to `spotify-auth.json`. Ports as-is.

**GPUI replacement options**
- (a) Keep the browser bookmarklet login and the paste-token login for SC, and drop the in-app login and silent renewal. The user re-signs in about once a day.
- (b) Ship a small helper binary built on `wry`+`tao` (wry has `cookies_for_url`) that hosts the SC and Spotify login windows with a persistent data dir. It prints the cookie on stdout, and noxx-core runs it as a subprocess, both for login and for hidden renewal. This keeps the current behavior. On Linux, wry means a webkit2gtk dependency, but only in the helper.
- (c) For Spotify, offer pasting `sp_dc` by hand alongside the PKCE flow.

### 3d. App paths

- Data dir: `app.path().app_data_dir()` (lib.rs:486), or portable `<exe dir>/data` when a file `portable` sits next to the exe (lib.rs:393-397). Identifier `dev.noxx.player`. `system::early_data_dir()` (system.rs:86-98) already re-implements the dir without tauri: `%APPDATA%`, `~/Library/Application Support`, or `$XDG_DATA_HOME|~/.local/share`, plus `dev.noxx.player`.
- `app.path().audio_dir()` or `download_dir()` gives the default download folder `<Music>/noxx` (downloads.rs:107).
- `app.path().app_local_data_dir()/EBWebView/Default/{Cache,…}` is only for WebView cache size and clearing (system.rs:371-384).
- `RIFF_LIVE_SESSION_DIR` and `NOXX_DATA` are only used by tests.

### 3e. Plugins (Cargo.toml and lib.rs:460-481)

| Plugin | Used for | Replacement |
|---|---|---|
| tauri-plugin-dialog | JS only (file/folder pickers: localfiles add, theme/plugin import, downloads folder) | `rfd` |
| tauri-plugin-opener | `open_url` (browser_login.rs:143, spotify.rs:357, youtube.rs:1104), `open_path` (about.rs:63, downloads.rs:284, system.rs:926), `reveal_item_in_dir` (downloads.rs:281, localfiles.rs:542) | `opener` crate (has `open`, `open_browser`, `reveal`) |
| tauri-plugin-global-shortcut | media keys (MediaPlayPause/Next/Prev/Stop) and user combos; X11 only, skipped on Wayland (system.rs:146-252, 296) | `global-hotkey` crate, which is what the plugin wraps. Better: `souvlaki` for media keys (MPRIS/SMTC/MPNowPlaying), which also works on Wayland |
| tauri-plugin-single-instance | second launch focuses the main window, unless `multiInstance` or `RIFF_SELFTEST` (lib.rs:465-467) | `single-instance`/`interprocess` local socket |
| tauri-plugin-updater | updater.rs; minisign pubkey and endpoint `github.com/T4lk/noxx/releases/latest/download/latest.json` in tauri.conf.json | `self_update` or custom code with `minisign-verify`, same latest.json |
| tauri-plugin-window-state | size/pos/maximized of `main`; `mini` and `spotify-login` denylisted; explicit save on close plus 1 s debounce (system.rs:337-356) | store it ourselves in settings.json |
| tray-icon (tauri feature) | menu Show/Quit, left-click shows (system.rs:256-282) | `tray-icon` crate (needs a gtk event loop on Linux) |

### 3f. Custom protocols and local servers

- **Asset protocol** (`protocol-asset` feature, `assetProtocol.enable` with an empty static scope). Scope is added at runtime with `asset_protocol_scope().allow_directory/allow_file`:
  - audiocache.rs:132
  - downloads.rs:172, for each download folder
  - localfiles.rs:368-378, for roots and `local-covers`
  - localfiles.rs:560
  - themes.rs:46, for `media/`

  The UI plays these files with `convertFileSrc`. In GPUI this goes away entirely: just open file paths.
- **YouTube localhost proxy** (youtube/proxy.rs): a std-thread HTTP server on 127.0.0.1:<random port>, path `/yt/<random token>/<videoId>`.
  - It exists only because googlevideo lacks CORS for the webview origin.
  - It serves Range requests and fetches upstream in chunks: 1 MiB first, then 4 MiB, because unranged requests are throttled to about 2x realtime.
  - On a mid-stream 4xx it swaps the URL through `replace_dead` (yt-dlp with the same itag).
  - In GPUI the HTTP layer is unnecessary, but the **chunked-range plus dead-link-swap logic should become a `Read + Seek` media source** for symphonia (`Yt::fetch_range`, `probe_len`, `replace_dead` in youtube.rs:873-909).
- Loopback servers that stay: 127.0.0.1:47231 (SC browser login) and 127.0.0.1:43827 (Spotify PKCE).
- No `register_uri_scheme_protocol` anywhere.

### 3g. Platform-specific code

- **thumbbar.rs** (Windows): ITaskbarList3 ThumbBarAddButtons, `SetWindowSubclass` on the main HWND (taken from `get_webview_window("main").hwnd()`), WM_COMMAND/THBN_CLICKED emitting `media-key`, and re-adding buttons on `TaskbarButtonCreated`. Uses `app.run_on_main_thread`. Portable to GPUI if we can get the HWND (raw-window-handle) and run on the UI thread.
- **WebView2** (only meaningful with a webview; drop):
  - `set_low_memory` sets MemoryUsageTargetLevel (system.rs:116-126).
  - `clear_web_cache` uses ICoreWebView2Profile2::ClearBrowsingData (system.rs:404-446).
  - `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` with `--disable-gpu` for "Performance mode" (`noGpu`) (lib.rs:428-458).
  - `WEBVIEW2_USER_DATA_FOLDER` for portable mode (lib.rs:423-427).
- **Linux WebKit**: `WEBKIT_DISABLE_DMABUF_RENDERER=1` (lib.rs:418-421). Drop.
- `keep_awake` (Windows `SetThreadExecutionState` on a parked thread, system.rs:787-818; no-op elsewhere). Keep, or use the `keepawake` crate.
- `mem::usage`: process-tree private working set, per OS (Windows toolhelp at system.rs:485; Linux PSS at :604; other at :640). Keep, minus the "web" part.
- yt-dlp runs with `CREATE_NO_WINDOW` on Windows (ytdlp.rs:92-100).
- Mini player: a second webview window `mini` (`mini.html`, transparent, always on top) placed on the main window's monitor (system.rs:731-785). Becomes a GPUI window.

---

## 4. How audio is obtained

### SoundCloud (soundcloud.rs)

- **client_id**: scraped from soundcloud.com/discover. It collects `<script src>` on sndcdn.com, fetches the bundles from last to first, 4 in parallel, and matches the regex `client_id\s*[:=]\s*"([A-Za-z0-9]{20,})"` (soundcloud.rs:41, :230-264). Cached for 12 h in `soundcloud-client.json` (:34, :209-227). Refreshed once on 401/403 (:476-482).
- **Auth**: optional `Authorization: OAuth <token>`. A 401 with a fresh client_id marks the token rejected; requests then go anonymous and `on_expired` fires (:484-500).
- **Stream resolution**, `stream()` (soundcloud.rs:709-783):
  - GET `/tracks/{id}`. Rejects `policy` SNIP (Go+ preview) and BLOCK (region).
  - Ranks `media.transcodings` (:914-953). Score = quality (aac_256/aac_1_0 = 40, aac_160 = 30, aac_96 = 25, mp3 = 20, opus = 5, abr = 1), plus 100 if `protocol == "progressive"`. Drops `*encrypted*` protocols (ctr/cbc-encrypted-hls) and `snipped` entries.
  - For each candidate in order: GET `tc.url?client_id=…&track_authorization=…` (with the OAuth header if signed in). The JSON `{url}` it returns is the final CDN URL.
  - Returns `StreamInfo {url, protocol: "progressive"|"hls", preset}`. Cached in memory for 60 s per id (:36).
- **So progressive is preferred, but HLS is used** when a track has no progressive transcoding (common now). In the current UI, HLS plays through hls.js (ui/app.js:2120-2126, and :2905 for the crossfade preload).
- What reaches the player from SC:
  - progressive: **MP3** (`mp3_*` presets), and possibly progressive AAC
  - HLS **AAC in fMP4** (`aac_160k` etc.; EXT-X-MAP, handled by downloads/mp4.rs)
  - HLS **MP3 / AAC in MPEG-TS or packed audio** (downloads/media.rs TsDemux, sniff)
  - HLS **Opus** (`opus_0_0`, Ogg segments; the lowest rank, so rarely picked)

### YouTube / YouTube Music (youtube.rs, youtube/innertube.rs, youtube/ytdlp.rs)

- **Extractor**: its own InnerTube calls (`/youtubei/v1/player` on www.youtube.com) with visitorData from `visitor_id` (cached 6 h, youtube.rs:200-223). Player clients, in order (innertube.rs:69-72):
  1. **VISIONOS** (id 101, v1.02, Safari visionOS UA)
  2. **ANDROID_VR** (id 28, v1.62.27, Oculus Quest 3 UA)

  Both hand out **plain URLs: no signature cipher, no n-param deciphering, no JS interpreter, no PO token**.
- `pick_audio` (innertube.rs:329-350): `adaptiveFormats` with `audio/*` and a plain `url`, default audio track only. Ranked **itag 140 (AAC-LC in MP4) first, then 251 (Opus in WebM)**, then the highest bitrate.
- **Fallback**: an external **yt-dlp** binary (`yt-dlp --no-config --no-warnings --no-playlist -f "<itag>/bestaudio[ext=m4a]/bestaudio" -g -- <url>`, 25 s timeout, ytdlp.rs:152-165). It is found in `<data>/bin`, %APPDATA%, %LOCALAPPDATA% or PATH (ytdlp.rs:62-90). It can be installed from the latest GitHub release and checked against SHA2-256SUMS with the in-repo sha256 (ytdlp.rs:167-230). yt-dlp is also the "replace dead link" path (youtube.rs:873-889).
- Links are cached until googlevideo `expire=` minus 5 min (youtube.rs:112-119, :817-823). Per-video async locks dedupe concurrent lookups.
- `resolve` returns the localhost proxy URL (youtube.rs:1038-1045), always `protocol: "progressive"`. **YouTube never uses HLS.**
- Containers that reach the player: **MP4/M4A (AAC), itag 140**, normally. **WebM (Opus), itag 251**, when 140 is missing or yt-dlp picks it. googlevideo's MP4 is DASH-style fragmented MP4.

### Audio cache (features/audiocache.rs)

- Files go in `<data>/audio-cache/<safe_id>.<ext>`. The ext comes from the download pipeline: `mp3`, `m4a` (defragmented when it came from fMP4 HLS), `aac` (ADTS from TS), `ogg`, `opus`, `flac`, or `webm` (YouTube). Untagged.
- Index `audio-cache.json`: `{limit, items: [{track: Track, file, size, last}]}`.
- **Eviction**: least recently *played* (`last`, updated on `get`) first, until total ≤ limit. Default 3 GiB, minimum 250 MiB (:27-30, :91-107).
- Filled by `add`, which queues the track and fetches it sequentially through `downloads::fetch_plain` (:138-177). The **whole file is held in memory** (Vec<u8>) before writing.
- **The cache is not populated while streaming.** It is a second full download, triggered by the UI.

### Downloads (features/downloads.rs)

- SC:
  - `sc.stream()`, then the progressive GET or `fetch_hls` (master → first variant; refuses encrypted).
  - Segments come 6 in flight, in order (:601-663).
  - EXT-X-MAP becomes `mp4::defragment` → `.m4a` (a fragmented concat as fallback). TS goes through `TsDemux` → `.aac`/`.mp3`. Otherwise segments are concatenated minus ID3, and the ext is sniffed.
  - Two attempts; on 401/403/404/410 it forgets the stream and retries.
  - If SC refuses the track entirely, it falls back to `imports::youtube_alt` and downloads from YouTube (:492-530).
- YT: `Yt::download` does 8 MiB ranged chunks to a `.part` file (youtube.rs:911-956). ext = `m4a` if the mime has mp4, else `webm` (downloads.rs:488).
- Tags are written with **lofty** (title, artist, album, genre, comment = URL, cover art) on a `.riff-<id>.<ext>` temp file, then renamed (:714-774).
- Saved to `<Music>/noxx` or a custom folder; index in `downloads.json`.

### Local files (features/localfiles.rs)

- Extensions: `mp3, m4a, aac, flac, ogg, opus, wav` (localfiles.rs:32).
- Tags, duration and cover come from lofty. Covers are written to `local-covers/<hash>`. Played straight from disk.

### Codecs and containers the GPUI player must handle

- **MP3**: SC progressive, SC HLS/TS, local.
- **AAC-LC**:
  - MP4/M4A, incl. **fragmented MP4** (YT 140, SC HLS fMP4 when streamed live)
  - ADTS `.aac` (TS demux output, local)
- **Opus**:
  - in **WebM/Matroska** (YT 251)
  - in **Ogg** (SC opus HLS, local `.opus`)
- **FLAC**, **Ogg Vorbis**, **WAV/PCM**: local only.

**symphonia features**: `mp3`, `aac`, `isomp4`, `flac`, `ogg`, `vorbis`, `wav`, `pcm`, `mkv` (for WebM).
- symphonia has **no Opus decoder**. Either add libopus (`opus`/`audiopus` crate, or a `symphonia-adapter-libopus`-style codec registration), or avoid Opus: force itag 140 / `bestaudio[ext=m4a]` and drop opus transcodings. Local `.opus` files and any cached/downloaded `.webm`/`.opus` still need it.
- Verify that symphonia's isomp4 handles fragmented MP4 (moof/sidx) well enough for seeking. The alternative is to reuse `mp4::defragment` (downloads/mp4.rs) on complete files.
- **HLS live playback needs new code.** Reuse `media::parse_playlist`, `TsDemux` and `mp4` to feed segments into a streaming `MediaSource`. Or, since SC tracks are short, download all segments first: `fetch_hls` already does exactly that and returns one playable file.

---

## 5. Persistent data

All files live in `data_dir` (`%APPDATA%\dev.noxx.player` on Windows, `~/.local/share/dev.noxx.player` on Linux, or `<exe>/data` in portable mode). JSON is written atomically via `soundcloud::write_json` (tmp file + rename, soundcloud.rs:166-176) unless noted.

| Path | Format / schema | Owner |
|---|---|---|
| `library.json` | `{favorites: Track[], playlists: [{id,name,tracks}], syncedLikeIds: [id], likedAt: {id: ms}}` (camelCase) | library.rs:20-38,54 |
| `soundcloud-session.json` | `{oauth_token, user_id, username, avatar}` | soundcloud.rs:102-108,394 |
| `soundcloud-client.json` | `{client_id, at}` | soundcloud.rs:136-140,226 |
| `sc-login-reset` | marker file, contents "1" | lib.rs:63 |
| `sc-login-webview/` | webview profile (cookie jar, incl. the oauth refresh cookie) | lib.rs:106,193 |
| `settings.json` | `{trayOnClose, mediaKeys, multiInstance, noGpu}` (pretty JSON, not atomic) | system.rs:44-62,104-109 |
| `audio-cache.json`, `audio-cache/` | `{limit, items: [{track, file, size, last}]}` plus audio files | audiocache.rs |
| `downloads.json` | `{folder, items: [{track, path, size, at}]}`; files go to `<Music>/noxx` or the custom folder | downloads.rs:44-61 |
| `dl-tmp/` | temp `.part` files for YT downloads | downloads.rs:478 |
| `history.json` | `[ {...Track fields flattened, playedAt} ]`, newest first, max 1000 | history.rs:24-32 |
| `localfiles.json` | `{folders: [], files: []}` | localfiles.rs:38-44 |
| `localfiles-cache.json` | list of `{mtime, size, track: LocalTrack{id,title,artist,album,genre,duration,path,cover,added}}` | localfiles.rs:46-92,424 |
| `local-covers/` | cover images named by content hash | localfiles.rs:35,302 |
| `lyrics/<key>.json`, `lyrics/custom/<key>.lrc` | cached lrclib result (incl. not-found) / user LRC | lyrics.rs:232,291,312 |
| `mixes.json` | cache `{version: 6, builtAt, mixes: [Mix], ...}` | mixes.rs:47,162,310 |
| `mixes-sources.json` | `"both"\|"sc"\|"yt"` value | mixes.rs:48,139-152 |
| `youtube-years.json` | `{videos: {vid: year}, albums: {MPREb: year}, songs: {key: year}, twins: {scId: vid}}` | youtube.rs:62-78,437-465 |
| `bin/yt-dlp[.exe]` | installed yt-dlp | youtube.rs:985, ytdlp.rs |
| `discord.json` | `{enabled, config: {statusShows, line1, line2, largeImage, largeText, smallLogo, time, listenButton, customLabel, customUrl, showPaused}}` | discord.rs:47-70,153 |
| `spotify-auth.json` | `{clientId, refreshToken}` (plain fs::write) | spotify.rs:190-208 |
| `spotify-web.json` | `{sp_dc, name, avatar}` | spotify/web.rs:16-29 |
| `themes/index.json`, `themes/<id>.css` | `{themes: [{id,name,author,description,enabled}]}` | themes.rs:94-107 |
| `media/<kind>.<ext>` | banner/background image or video | themes.rs:55 |
| `plugins/*.js`, `plugins/plugins.json` | JS UI plugins, `{enabled: {file: true}}` | system.rs:655-674 |
| `logs/noxx.log` (+ `noxx.old.log`), `logs/startup.log` | text logs; rotate at 2 MB / 256 KB | about.rs, lib.rs:400-413 |
| tauri-plugin-window-state file | window geometry (plugin-managed) | lib.rs:475 |

**Settings storage is split.** The backend keeps only `settings.json` (4 OS-level flags), `discord.json`, `mixes-sources.json` and `downloads.json`'s folder.

**Everything else is in the webview's `localStorage`**, which the port must move into the core, e.g. a `ui-state.json`:
- the `prefs` object (`ui/app.js:49`)
- volume, shuffle, repeat
- the session/queue (`session`, `sessionAt`)
- searchHistory, platform, `likes.src`, `newLikes`
- the entire FX/EQ state: `fx.audio`, `fx.presets`, `fx.active`, `fx.hq*`, `fx.norm`, `fx.smooth`, `fx.persist`
- `crossfade*`, `barWave*`
- `lyricsOffsets`, `lyrics.*`
- `discover.recent`, `railRecents`, `settingsCat`, `riff_lib_sort`, `m3Cover`, `npNextFolded`
- `updates.auto`, `updates.skip`, `updates.lastCheck`
- `discord_rpc`, `nx_gpu_restart`

---

## 6. Background tasks

- **Likes loop** (lib.rs:515-523): at launch, then every **30 min** (`LIKES_SYNC_EVERY`, lib.rs:16). It runs `renew_session` (the webview token refresh when <2 h is left), then `sync_likes_inner` (≤5000 likes, guarded by `sync_lock`).
- `on_expired` callback (lib.rs:497-505): emits `sc-status` and spawns `renew_session`.
- `after_login` (lib.rs:237-245): spawns one likes sync.
- `toggle_favorite` (lib.rs:320-336): spawns SC like/unlike.
- `sc_login` polls every 1 s, up to 20 min. `renew_session` polls every 750 ms ×40. Spotify web login polls every 800 ms, up to 10 min. `browser_login::run` and Spotify PKCE `wait_for_code` are blocking loops (10 min).
- **Mixes loop** (mixes.rs:191-203): after 20 s, every 10 min, checks `needs_rebuild`. It rebuilds if the cache is older than 12 h, or there are ≥30 new plays, or likes changed by ≥10 (mixes.rs:73-78). Also `spawn_build` on demand (:96-140).
- **Audiocache pump** (audiocache.rs:138-177): sequential fetch queue.
- **Downloads**: `run_job` per track (downloads.rs:360) behind `Semaphore(2)`; index persisted on a blocking thread (:143-156).
- **History**: saves on a blocking thread (history.rs:128,144).
- **Localfiles**: startup load, emit, and background rescan (localfiles.rs:478-490). The scan uses scoped worker threads (:337).
- **Lyrics** `prefetch` spawn (lyrics.rs:169).
- **Discord**: a dedicated `discord-rpc` std thread with a channel; reconnects every 30 s (discord.rs:24,168).
- **YouTube**:
  - warm-up at setup (visitor_id for YT and YTM, youtube.rs:991-1000)
  - the proxy accept thread plus a thread per connection (proxy.rs:37-50)
  - `prefetch` spawn (:1048)
  - yt-dlp install spawn (:1068)
- **System**: 1 s debounced window-state save (system.rs:345-356); keep-awake holder thread (Windows).
- **Thumbbar**: adds the buttons again after 1.5 s (thumbbar.rs:171).
- **Imports** `run`: 6 concurrent matches; progress events.
- **Spotify PKCE** access tokens refresh lazily on use (spotify.rs:380-408). There is no Spotify timer.

---

## 7. Tests

There are 144 test functions across 27 files. The biggest suites:

| File | Tests |
|---|---:|
| mixes/engine.rs | 28 |
| discover.rs | 12 |
| soundcloud.rs | 11 |
| youtube.rs | 10 |
| discord.rs | 9 |
| lyrics.rs | 8 |

28 tests are `#[ignore]`d **live** tests that hit SoundCloud, YouTube, Spotify and lrclib. Some need env vars: `RIFF_LIVE_SESSION_DIR`, `RIFF_LIVE_TRACK`, `RIFF_DL_QUERY`, `RIFF_DL_KEEP`, `NOXX_DATA`.

How to run, from `src-tauri/`:
- offline: `cargo test --lib` (the CI command, `.github/workflows/build.yml:34`; README.md:76 says plain `cargo test` also runs offline)
- live: `cargo test -- --ignored --nocapture`

Today this compiles the whole tauri stack. In noxx-core most tests move unchanged; only thumbbar's `glyphs_have_ink` is Windows-only.

---

## 8. Recommended split: tauri-free `noxx-core`

Workspace: `crates/noxx-core` (lib), `crates/noxx-player` (audio engine, optional separate crate), `crates/noxx-gpui` (app/bin), optional `crates/noxx-login-helper` (wry).

### Core shape

```rust
pub struct Core {
    pub paths: Paths,                 // data_dir, audio_dir, portable flag (from system::early_data_dir + portable_dir)
    pub rt: tokio::runtime::Handle,   // core owns a multi-thread tokio runtime (reqwest needs it; GPUI's executor isn't tokio)
    pub events: EventBus,
    pub sc: Arc<SoundCloud>,
    pub lib: Mutex<Library>,
    pub yt: Yt, pub dl: Downloads, pub cache: AudioCache, pub history: History,
    pub local: LocalFiles, pub lyrics: Lyrics, pub mixes: Mixes, pub discover: Discover,
    pub imports: Imports, pub discord: Discord, pub settings: Settings,
}
```

- Replace every `app.state::<AppState>()` and every module `OnceLock` singleton initialized from `AppHandle` with fields on `Core`, passed as `&Arc<Core>`.
- `tauri::async_runtime::{spawn, spawn_blocking, block_on}` becomes `core.rt.spawn`, `spawn_blocking` and `Handle::block_on`. proxy.rs:127 and browser_login.rs:169 need the Handle.
- tokio features must add `rt-multi-thread`.
- Expose **typed async methods**, not `Value` JSON. The existing `handle(cmd, Value)` functions can stay temporarily as a shim, but GPUI should call e.g. `core.youtube().stream(vid)` directly.

### Module list (noxx-core)

- `soundcloud`: as-is.
- `library`: as-is.
- `auth/browser_login`: opener → `opener::open_browser`.
- `auth/sc_webview`: optional; through the helper subprocess.
- `youtube/{innertube, music, ytdlp, sha256}`: as-is. `youtube/stream_source.rs` replaces `proxy.rs` (a Read+Seek source with chunked ranges and dead-link swap).
- `hls/{playlist, ts, mp4}`: moved out of `downloads/{media, mp4}`, since live playback needs them too.
- `downloads` (lofty), `audiocache`, `history`, `localfiles` (drop asset scope), `lyrics`, `discover`, `mixes/{engine}`, `imports/{apple, matcher, spotify/{guest, web, pkce}}`, `discord`: largely as-is.
- `settings`: settings.json, plus window geometry, plus the former localStorage prefs (volume, EQ, queue/session, …).
- `logging`: about.rs `line()` and the boot log.
- `update`: minisign-verify against the same `latest.json` endpoint/pubkey.

Out of core, in the GPUI app crate:
- tray (`tray-icon`)
- media keys / OS now-playing (`souvlaki`: SMTC, MPRIS, macOS)
- global hotkeys (`global-hotkey`)
- single-instance (`single-instance`/`interprocess`)
- thumbbar (Win32, needs the GPUI HWND)
- mini window (second GPUI window)
- file dialogs (`rfd`)
- keep-awake (`keepawake`)

Delete:
- WebView2 memory and cache code
- `noGpu` / WebKit env vars
- plugins (JS)
- themes CSS import (unless you design a GPUI theme format)
- `log_js`

### Player (new; noxx-player)

- symphonia (`mp3, aac, isomp4, flac, ogg, vorbis, wav, pcm, mkv`), plus libopus for Opus, or ban Opus formats as described in §4.
- cpal output, or rodio. Re-implement the EQ, crossfade and normalization that currently live in `ui/features/fx.js`.
- Sources:
  - local/cached/downloaded file
  - SC progressive HTTP (Range-capable reader)
  - SC HLS (segment fetcher → fMP4/TS → symphonia, or fully prefetch via `fetch_hls`)
  - YT stream source (from the proxy logic)

### Replacing `emit()`

Use a typed event enum on a broadcast channel owned by the core:

```rust
#[derive(Clone, Debug)]
pub enum CoreEvent {
    ScStatus(Status), LibraryChanged(Option<SyncResult>), ScLikeError(String),
    AudioCacheChanged { count: usize, bytes: u64 },
    DownloadProgress(JobView), ImportProgress { job: String, done: usize, total: usize, matched: usize },
    LocalFilesChanged { count: usize }, MixesUpdated(Result<(u64, usize), String>),
    DiscordStatus(DiscordStatus), UpdateProgress { done: u64, total: Option<u64> },
    YoutubeTools(ToolsStatus), MediaKey(MediaKey), GlobalShortcut(String),
    // new for the player: Position, TrackEnded, PlaybackError, StateChanged…
}
pub struct EventBus(tokio::sync::broadcast::Sender<CoreEvent>);
impl EventBus { pub fn emit(&self, e: CoreEvent) { let _ = self.0.send(e); } pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> { self.0.subscribe() } }
```

- Each `app.emit("x", payload)` maps 1:1 to `core.events.emit(CoreEvent::X(..))`.
- On the GPUI side, one `cx.spawn` task loops on `rx.recv().await` and does `this.update(cx, |state, cx| { …; cx.notify() })`. tokio broadcast `recv` is executor-agnostic, so it works on GPUI's executor.
- A broadcast channel tolerates multiple windows (main + mini). Handle `Lagged` by resyncing (e.g. re-reading the library).
- For high-rate player position updates, use a `tokio::sync::watch` (latest value only) instead of the broadcast.
- Alternative: a `trait EventSink: Send + Sync { fn emit(&self, e: CoreEvent); }` injected into `Core::new`. It is simpler for tests (Vec collector) but couples delivery to one consumer.
