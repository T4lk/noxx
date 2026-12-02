# noxx UI spec — for the native GPUI rewrite (Windows target)

Source: `/home/cero/Projects/noxx/ui` (Tauri 2, vanilla JS/CSS, `withGlobalTauri`). All `file:line` refs are relative to `ui/` unless they start with `src-tauri/`.
Lineage: the UI is a port of "riff" (E:\riff); many comments say "riff's X". Internal JS API object is `window.riff` (app.js:3326).

Section order in this file: 1, 2 (2.1-2.8), 3, 2.9 (runtime look overrides — read this!), 7, 8, 2.5b, 2.10, 4, 5, 6, 9.

Global facts
- Main window: 1280x820, min 900x600, `decorations:false`, `shadow:true`, bg `#070707` (src-tauri/tauri.conf.json). Custom title bar drawn in HTML.
- Whole UI is rendered with CSS `zoom: var(--app-zoom)` = 0.9 x (uiScale/100) (style.css:31,48; app.js:1670-1678). **Every px value below is pre-zoom CSS px; on screen multiply by 0.9 at default UI scale 100%.** Font sizes are additionally multiplied by `--fs` = 1.1875 (style.css:4), i.e. `calc(14px * var(--fs))` = 16.625 CSS px -> 14.96 screen px at default zoom.
- Font: "Google Sans" 400/500/600/700 from Google Fonts (index.html:8), fallback "Google Sans Text", "Segoe UI Variable Text", "Segoe UI", system-ui (style.css:40). Brand word uses `UnifrakturCook-Bold.woff2` ('noxx-word', 19px, weight 700, letter-spacing .02em) (style.css:599-601).
- Body text `calc(14px*--fs)`, `user-select:none`, antialiased, `color-scheme: dark`.
- Frame pacing: animation loops capped at 60 fps (active: hover/drag), 30 fps (ambient playback), 15 fps when window unfocused; perf mode caps all at 30; when minimized/hidden all CSS animations paused and rAF callbacks parked (app.js:146-198). GPUI equivalent: only request frames while something animates; throttle ambient animation to 30 fps.
- Track object shape: `{ id, title, artist, duration (s), artwork (t500x500 url), url, artist_id, artist_url, genre, style, source ('' = SoundCloud, 'youtube', 'local' …), path }` (features/README.md:42). Artwork size helpers swap SoundCloud `-t500x500.` for `-large.` (100px) / `-t300x300.`; YouTube `hq720.jpg`->`mqdefault`/`hqdefault`; YT Music `=wN-hN` -> `=w120-h120`/`=w300-h300` (app.js:73-106).

---------------------------------------------------------------------------------------------------
## 1. File inventory (ui/, 18,648 lines incl. HTML)
| file | lines | purpose |
|---|---|---|
| index.html | 138 | shell markup: titlebar (later folded into top bar), top nav/search, rail, #view, right panel, playbar, #menu/#modal/#toasts; script/CSS load order |
| mini.html | 252 | mini player window (own CSS/JS, events mini-state/mini-levels/mini-cmd) |
| app.js | 3391 | core: window.riff extension API, prefs, motion pacing, ripples, window controls, state, rail + Your Library + pins, nav history, virtual track list, menus/modals/toasts, blocklist, account/SoundCloud connect, router + core views (home, search, likes, playlists, sc, local, queue, settings), settings framework + core rows, shortcuts, player (queue, playTrack, HLS, recover, autoplay, session restore, crossfade, volume), progress bar + shaped cover canvases, banners/cover background, media session, init, selftests |
| style.css | 917 | base tokens and all core layout/components (§2) |
| shapes.js | 141 | 25 Material 3 shapes → polar profiles (K=360) for morphing covers |
| vendor/hls.light.min.js | 2 | hls.js (HLS playback) |
| features/README.md | – | extension API docs |
| features/fx.js / fx.css | 1147 / 303 | Web Audio graph: enhancer, EQ, effects, speed/pitch, normalizer, presets, sleep timer, Audio panel; shared `.nx-range` slider; `riff.getAnalyser` |
| features/playbar.js | 254 | playbar visualizer (60x24), progress-bar style toggles, crossfade setting, visualizer settings, track-swap anim |
| features/lyrics.js / .css | 1167 / 217 | synced lyrics panel, karaoke sweep, TV fullscreen, translation, offsets, editor |
| features/themes.js / .css | 1458 / 379 | palette generator, auto (album) colours, banners/background media, mesh, custom CSS themes, CSS editor |
| features/look-noxx.js / .css | 170 / 716 | default "noxx" look/layout (minimal/full), glass knobs, perf/noGpu |
| features/discover.js / .css | 1499 / 282 | Discover (My Wave, For you, artists), artist/album/mix pages, radio + My Wave queue refill, search extras, radio pill, blocked-songs settings, music sources |
| features/home.js / .css | 630 / 191 | home feed override (mixes, quick picks, trending), mix page, show-all, edit home |
| features/nowplaying.js / .css | 699 / 187 | right-panel now-playing layout, shaped/large cover, glow orbs, page tint, artist/credits/next cards |
| features/library.js / .css | 376 / 48 | History view, play recording, list search/sort tool, Jump back in |
| features/downloads.js / .css | 570 / 64 | offline downloads, jobs, auto-download likes, download pill, Downloads view, resolver |
| features/cache.js | 109 | automatic song cache (LRU, 3 GB), Cached songs view, resolver |
| features/offline.js | 65 | connectivity probe, offline skip rule, Offline chip |
| features/localfiles.js / .css | 310 / 51 | My files: folders, scan, drag-drop, resolver |
| features/youtube.js / .css | 262 / 15 | YouTube / YT Music search providers, resolver (yt-dlp + local proxy), album version, tools modal |
| features/discord.js / .css | 210 / 37 | Discord rich presence + customization UI |
| features/imports.js / .css | 627 / 96 | Spotify / Apple / YT / SC playlist imports |
| features/system.js / .css | 426 / 44 | advanced/storage/about settings, media-key events, SC→YT fallback resolver, memory, plugins runtime |
| features/devices.js | 144 | pause on output unplug, keep awake, Windows thumbbar buttons |
| features/mini.js | 167 | mini player window control + state/levels push |
| features/updates.js | 129 | update check/installer UI |
| features/android.js / mobile.css | 199 / 559 | Android-only (ignore for Windows) |

---------------------------------------------------------------------------------------------------
## 2. App layout and visual tokens

### 2.1 CSS variables (`:root`, style.css:3-33 and 642-652) — default "grey"/black-and-white look
| var | value | use |
|---|---|---|
| --fs | 1.1875 | font multiplier |
| --bg | #121212 | window bg |
| --surface | #1a1a1a | main panel / right panel |
| --container | #212121 | rail, playbar (floating), cards, search box |
| --container-high | #2b2b2b | hover, pills, thumbs |
| --container-highest | #3d3d3d | stronger hover, scrollbar thumb |
| --on-surface | #ffffff | text |
| --on-variant | #cfcfcf | secondary text / icons |
| --outline | #8f8f8f | tertiary text (indices, durations, kickers) |
| --primary | #ffffff | accent (play button, toasts, active chips, progress) |
| --on-primary | #121212 | text on accent |
| --error | #f2b8b5 | errors (close-button hover bg, error toast text) |
| --surface-bright | #38383a | switch thumb, search-history popup |
| --outline-variant | #3a3a3a | borders |
| --nav-active | #3d3d3d | selected nav pill |
| --on-nav-active | #ffffff | |
| --banner-blur | 3px | banner canvas blur |
| --banner-opacity | 1 | |
| --banner-fade-base | 38% | right-panel banner fade stop |
| --cover-bg-brightness | .3 | window cover background opacity |
| --r-m / --r-l / --r-xl | 12px / 16px / 28px | radii |
| --ease | cubic-bezier(0.2, 0, 0, 1) | standard easing |
| --row-h | 64px | track row height (ROW_H in JS = 68 incl. 4px gap, app.js:7) |
| --app-zoom | .9 | global zoom |
| --transition-hover | 40ms cubic-bezier(.1,.9,.2,1) | |
| --transition-fast | 60ms cubic-bezier(.2,0,0,1) | |
| --transition-normal | 90ms cubic-bezier(.2,0,0,1) | |
| --transition-emphasized | 120ms cubic-bezier(.2,0,0,1) | |
| --transition-jelly | 120ms cubic-bezier(.34,1.56,.64,1) | |
| --page-bg | var(--bg) | |
| --panel-bg | color-mix(in srgb, var(--bg) 96%, white 4%) ≈ #1b1b1b | docked rail + playbar |
| --pb-h | 96px | docked playbar height |
| --rail-w | 184px | sidebar width (set from JS) |
Theme-provided extras referenced in core CSS: `--th-surface-solid`, `--th-container-solid`, `--th-container-high-solid`, `--gh-glass`, `--gh-glass-strong`, `--gh-edge`, `--gh-edge-hi`, `--art-filter` (see §8, themes.js / look-noxx).
Root classes read by core: `th-light`, `th-glass`, `th-banners-off`, `th-track-banners-off`, `th-cover-bg-off`, `cover-bg-on`, `riff-asleep`. Body classes: `docked`, `perf`, `reduce-motion`, `no-hand-cursor` (default ON), `compact-engine-btns`, `hide-engine-btns`, `hide-local-tab`, `no-home-ambient`, `m3-cover-on`, `sidebar-expanded`, `sidebar-icons`, `rail-resizing`, `no-wavy`, `no-knob`, `no-progress-bg`.

Scrollbars: 8px wide, thumb `--container-highest` radius 8, transparent track (style.css:55-57); main view track margin 22px top/bottom (style.css:574).
Background decoration `.organic-bg`: two radial gradients `520px at 82% 78% #ffffff0b` and `420px at 12% 4% #ffffff08` (style.css:59-64).

### 2.2 Window shell / grid
- `body` is a grid: rows `40px 64px 1fr auto` originally (style.css:46), but at startup `buildTopPanel()` (app.js:289-299) folds the 40px `.titlebar` into the `.top-nav`, hides the titlebar and adds `.top-panel`; then `body:has(.top-panel)` rows = `auto 1fr auto` (style.css:606). **Effective layout: [top bar 64px] [app-layout] [playbar].**
- Default = **docked layout** (`pref dockedShell` default true, app.js:416-418, style.css:806-836):
  - Sidebar `.rail` is `position:fixed; left:0; top:0; bottom:var(--pb-h)=96px; width:var(--rail-w)`; padding 14px 10px 12px; bg `--panel-bg`; no radius; z-index 30. Concave 28px fillets at its top-right and bottom-right corners (radial-gradient trick, style.css:812-816).
  - Top bar: `margin-left: var(--rail-w)`, height 64px, padding `0 12px 0 20px`, transparent background.
  - App layout: `margin-left: var(--rail-w)`, columns `minmax(0,1fr) 340px`, gap 8px, padding `0 10px 0 0`. Below 1100px window width the right panel is hidden (style.css:175, 823).
  - Main content transparent, no radius; `.view` padding `28px 36px 24px` with padding-left 32px when docked (style.css:199, 825).
  - Right panel: bg `--surface`, radius 24px, margin-bottom 10px, padding 24px, column flex gap 24px.
  - Playbar: full width, height 96px, padding `4px 24px 8px 12px`, bg `--panel-bg`, no radius; concave 28px fillet at its top-right (style.css:827-835).
  - So the "page" (main+right panel) appears carved out of one continuous L-shaped panel (rail + playbar) with concave corners at top-left (rail top), bottom-left and bottom-right.
- Non-docked ("floating cards") variant: `.app-layout` grid `var(--rail-w) 1fr 340px`, gap 16px, padding `0 16px` (style.css:174, 656); rail is a card with radius 28px bg `--container`; top bar is a card `margin: 16px 16px 14px; height 64px; padding 0 12px 0 20px; radius 28px; bg --container` (style.css:607-610); main content bg `--surface` radius 28px; playbar `margin:16px; height:88px; radius 28px; bg --container; padding 0 24px 0 10px` (style.css:331-334).

### 2.3 Top bar (`.top-nav.top-panel`, index.html:99-116, app.js:289-379, style.css:136-171, 605-625, 775-804)
Left→right:
1. Brand: noxx SVG logo 20x20 (`--on-surface`) + "noxx" word (blackletter font 19px), gap 8px. Is a drag region.
2. History buttons `.nav-history` (margin `0 auto 0 16px`, gap 6px): Back / Forward round buttons 34x34, bg `--container`, icon 18px stroke 2.4; disabled opacity .3; hover `--container-high`; active scale .92. Tooltips "Back (Alt+←)" / "Forward (Alt+→)". History list max 100 entries, each remembers scroll (app.js:325-355). Mouse buttons 4/5 also navigate (app.js:374-379).
3. Search box (absolutely centered, `translate(-50%,-50%)`), width `min(640px, max(260px, 100% - 2*(engine-w+36px)))`, height 42px (44 floating), padding 0 16px, gap 10px, radius 9999, bg `--container` (focus `--container-highest`); magnifier 18px; input placeholder "What do you want to play?"; clear × button 24px circle (14px icon). A round **Home** button 44x44 (`.top-home`, icon 22px) sits absolutely just left of the search pill (`right: calc(100% + 8px)`), active state when on home. Optional source chip `.src-chip` (height 32, radius pill, bg `--container-high`) inside the box when >1 search provider (YouTube feature adds providers) (app.js:1250-1269, style.css:559-566). Search position pref `searchPos` left/middle/right (style.css:494-497, 796-804).
   - Typing: debounce 380 ms, min 2 chars; Enter searches immediately (app.js:1325-1336). Infinite scroll loads next page when within 600px of bottom, page size 50 (app.js:1305-1323).
   - Recent searches popup under the empty focused box: max 12 entries (pref `searchHistory`, stored in localStorage `searchHistory`), header "Recent searches" + "Clear", each row clock icon 16px + text + × (22px); ArrowUp/Down to pick; bg `--surface-bright`, border 1px `--outline-variant`, radius 16, shadow `0 12px 32px rgba(0,0,0,.4)`, padding 6, item padding 8px 10px radius 12 (app.js:1339-1398, style.css:877-893).
4. Right group `.nav-right` (gap 14px): account pill (height 40, padding 4, radius pill, bg `--container`; 32px avatar circle; label "Connect"/"Reconnect" only when needed; `.warn` colour `--error`) (app.js:968-986, style.css:163-171); offline chip if offline feature active (style.css:895-903); then window buttons.
5. Window buttons `.win-btns` (gap 8px): minimize / maximize / close, each 28x28 circle, icon 16px, colour `--on-variant`; hover bg `--container-high`; close hover bg `--error` (#f2b8b5) with icon `#601410`. Double-click on drag region toggles maximize on Windows (app.js:230-234). Whole bar is `data-tauri-drag-region`.

### 2.4 Sidebar / nav rail (index.html:119-127, app.js:279-672, style.css:177-196, 544-597, 655-773)
- Items (groups separated by 1px dividers `--container-high`, margin 8px 12px): `[home, discover] | [likes, playlists, history, downloads, files] | [queue, settings]` (RAIL_GROUPS app.js:281). Views added by features with `nav:true` that are not listed go before Queue (app.js:311). Queue+Settings pushed to the bottom (`.rail-divider:last-of-type{margin-top:auto}`, style.css:589). Between group 2 and the bottom group sits the "Pinned"/"Your Library" section.
- Three width modes, chosen by dragging the right edge (10px hit area, 2px `--primary` line at opacity .6 on hover) or by Settings > Interface "Side bar": **icons** 80px (<120), **normal** 184px (default, 120–240), **wide / Your Library** 280–380px (>=240; default wide width 320) (RAIL_W app.js:385-413). Double-click edge toggles wide. Width transitions 160ms `--ease`.
- Labelled item: height 48, radius 16px, padding 0 4px, gap 4px; icon well 40x40; label `calc(13px*fs)` weight 500 `--on-variant` (active `--on-nav-active`); hover bg `--container-high` (style.css:548-557, 593-596). Icons-only: 48x48 circular icon well, icon 20px.
- Badges: `.nav-badge` 9px bold, pill, bg `--primary`, text `--on-primary`, top 4px right 2px. Likes badge = new likes since last visit (`newLikes` localStorage); queue badge = userQueue length (app.js:256-269, 2046).
- **Sliding selection pill** `.nav-active-ind` (bg `--nav-active` #3d3d3d): on navigation it first stretches to cover old+new item (90ms `cubic-bezier(.3,0,.8,.15)`, radius 24) then settles on the new one (110ms `--ease`) with "stacked" radii: group of >=2 items — first `24 24 10 10`, last `10 10 24 24`, middle `14px`, single `24px` (app.js:1105-1152). In labelled mode radius forced to 16px (style.css:594).
- Pinned section (normal/icon mode): header "PINNED" 10.5px bold uppercase letter-spacing .06em `--outline`; rows 44px tall radius 16 with 30x30 cover radius 8 + name 13px/500 (style.css:678-700). Pins stored in pref `railPins` (keys `likes`, `sc:<id>`, `local:<id>`, `mix:<id>`).
- **Your Library** (wide mode, app.js:500-612, style.css:702-766): header row "Your Library" (14px bold) + "Create" pill (32px, `+` icon) → new playlist; filter chips (30px pills: Playlists / By you / SoundCloud / Mixes; active chip = `--primary` bg); search field "Search in Your Library" (34px pill) + sort dropdown (Recents / Alphabetical / Creator, pref `railSort`, default recent; recents timestamps in localStorage `railRecents`); list rows min-height 54, radius 12, 40x40 cover radius 8, name 13.5px/500, sub 11.5px (`Playlist · N songs` etc.), pin button 28px appears on hover (pinned = `--primary`). Liked Songs always first, cover = gradient `135deg #4a22d8 0% → #8b7cf0 55% → #c6ecdc 100%` with white heart (style.css:693). List bottom fades out over 20px (mask). Rows slide in (noxx-slide-in, -12px x, 120ms, 20ms stagger capped at 4).
- Right-click on a library row / playlist card: menu Open / Pin-Unpin (app.js:555-561, 664-672).
- Below 860px window width: rail forced to 80px icons (style.css:547, 768-773).

### 2.5 Main views (app.js:1155-1171 router; feature views in §2.5b)
Router `go(view, arg)` (app.js:1086-1103): pushes history, highlights rail item (`sc`/`local` → playlists), renders, then `.view.enter` animation (fade-up 4px, 110ms ease-out). Each render increments a token; async renders bail if stale. Initial view: `likes` if logged in & has likes else `home` (app.js:3051). A feature can override a core view with `{override:true}` (home.js overrides home).

Core views:
- **home** (core fallback, app.js:1208-1228; normally overridden by features/home.js — see §2.5b): section "Home" with `.tiles` grid (`repeat(auto-fill,minmax(230px,1fr))`, gap 10; tile 64px tall radius 16, 64x64 art, title 13px/500, sub 11px): Liked songs tile (heart on `--container-highest`), up to 7 SoundCloud playlists, 4 local playlists; then "Trending now" track list (`invoke('trending')`).
- **search** (app.js:1271-1280): title `Results for “q”` (page-title 20px bold), sub = N tracks, virtual track list; spinner while loading; "Nothing found." empty.
- **likes** (app.js:1425-1457): head-row: title "Likes", sub `N tracks · H h M min · synced with SoundCloud [sync icon 22px]` or `· saved in noxx`; source tabs All / SoundCloud / noxx with counts (localStorage `likes.src`); actions Play (primary) / Shuffle; then list tools + track list (`hideFav`).
- **playlists** (app.js:1459-1481): title + "New playlist" primary button; "Your playlists" card grid; "From SoundCloud" card grid. `.cards` = `repeat(auto-fill,minmax(160px,1fr))` gap 18; card padding 8 / margin -8 radius 16 hover `--container`; square cover radius 16 bg `--container-high`; title 13px/500, sub 11px.
- **sc** (SoundCloud playlist, app.js:1491-1514) and **local** (own playlist, app.js:1516-1547): `.hero` — 160x160 cover radius 24 shadow `0 14px 40px #0008`, kicker 11px uppercase `--outline` letter-spacing .6px, h1 `calc(28px*fs)` 2-line clamp, sub, actions [Play][Shuffle] + (sc) "Save a copy" / (local) "Rename" "Delete" + a ⋯ pill (Pin / Rename / Delete / Save a copy) (app.js:644-662). Hero with cover gets a blurred banner background (`.hero.has-banner`, radius 28, padding 28 24 20). Local list rows have a remove (×) action.
- **queue** (app.js:1555-1578): "Queue" title; sections "Now playing" (1 row; click toggles play), "Next in queue" (user queue, Clear button, removable rows), "Next up" (rest of context in play order, up to 300).
- **settings** (app.js:1971-2010): title "Settings", left nav 200px wide sticky card (bg `--container`, radius 28, padding 8, gap 4) with tab buttons (height `44px*fs`, pill, icon 20*fs, label 14*fs; active bg `--nav-active`; hover 8% on-surface + radius 18) and a right pane. Tabs: Interface, Theme, Banners, Tracks, Integrations, Storage, Advanced, About, Custom themes, Plugins (app.js:1863-1874). Last tab remembered (localStorage `settingsCat`). Pane switch animation: translateY 6px fade 200ms ease. Under 760px the nav becomes a horizontal icon strip.
- Feature views (registered via `riff.registerView`) — see §2.5b.

Track list rows (virtualised; app.js:678-789, style.css:296-317): row 64px + 4px gap, absolute positioned, padding 10px 18px, gap 16, radius 12 (hover radius 8, bg `--container`; press scale .98); playing row bg `--container-high` + inset 1px ring `on-surface 22%`, title `--primary` bold. Columns: index (24px, 12px font `--outline`, tabular), 44x44 thumb radius 12, title (500) / artist (12px `--on-variant`, clickable → emits `artist`, underline on hover), hover-only actions (32px pill buttons: heart, add-to-queue or remove, ⋯), small filled heart (14px) if liked, duration (12px `--outline`). Render window = visible ± 6 rows. On first draw after navigation rows cascade (noxx-cascade 6px, 110ms, 20ms stagger, max 4 steps). Click = play list from row; right-click = track menu.

### 2.6 Right panel (index.html:131-142, app.js:2299-2349, 2693-2740, style.css:201-236)
- 340px column, padding 24, gap 24, radius 28 (24 docked), bg `--surface`, `isolation:isolate`.
- Background banner: current cover blurred (3px default), painted once into a canvas at half resolution, zoom 1.06, alpha 1, vertical fade mask stops `[0,1],[fade*0.55,1],[fade,0],[1,0]` with fade = 0.38; plus overlay gradient of `--th-surface-solid` (#1a1a1a) at 15% → 55% (45%) → 75% (100%). Swaps with a 150ms fade-out / repaint / fade-in (opacity transition 200ms `--ease`).
- Cover: `min(100%,220px)` square, radius 16, shadow `0 12px 36px #0007`; empty state music icon 36px `--outline`.
- Meta centered: title `16px*fs` 500 ellipsis; artist `12px*fs` `--on-variant`; info line `11px*fs` `--outline` = `genre · source` (SoundCloud / YouTube / My files) (app.js:2325-2329).
- "Up next" header `12px*fs` `--outline` 500; list of next 12 (userQueue first, then context order) as `.mini-row`: padding 6, radius 12, 36x36 thumb radius 10, title 12.5px/500, artist 11px; click plays it (app.js:2299-2314). Empty: "Nothing queued". Lyrics feature can take over the panel (ly-fallback class falls back to Up next when no lyrics; see §7).

### 2.7 Playbar (index.html:145-174, app.js:2292-2374, 2376-2622, 2850-2986, style.css:330-401, 859-875)
Grid `minmax(0,1fr) auto minmax(0,1fr)`, gap 16, align center.
- **Left**: cover slot 72x72 (drop-shadow `0 4px 12px #00000040`) with 65x65 art radius 14 (hover: translateY(-3px) scale(1.08) 200ms). Optional **shaped cover** (§9). Text block: title `14px*fs`/500 line-height 1.3, artist `12.5px*fs` `--on-variant` margin-top 2; overflowing text gets a 24px right-edge fade mask and marquees while hovered: keyframes 0-12% at 0, 70-82% at `-(overflow+12px)`, back to 0 at 100%, duration `4 + overflow/25` s, delay 400ms, linear infinite (app.js:2360-2372, style.css:354-369). Then heart pill (36x36, icon 18) and ⋯ pill. Other left pills (radio etc.) only show when `.on`, radio pill always (style.css:531).
- **Center** (width `clamp(340px,40vw,580px)`): controls row gap 16: shuffle, prev, play, next, repeat. Ctrl buttons 36x36 circle, icon 18px `--on-variant`; hover bg `--container-high` + radius 40%; `.on` = `--on-surface` with a 4px dot under it. Repeat-one shows a tiny "1" (9px bold) top-right. Play button 48x48, bg `--primary`, icon 22px `--on-primary`; radius 24 (circle) when paused, **16px (squircle) while playing** (200ms morph); press scale .94; loading = icon pulsing opacity to .3 every 1s.
  - Progress row: time labels (`11px*fs`, 40px wide, tabular) either side of a 28px-tall canvas progress bar (see §9 for drawing). Hover shows a time tooltip pill above the cursor (`10.5px*fs`, bg `--container-highest`). Pointer down/drag seeks (commit on pointerup).
- **Right** (gap 12): feature pills (Audio/fx pill with modified-dot, etc. inserted before queue pill), queue pill (→ queue view), mute pill, volume slider 110px wide: 4px track (6px on hover), filled part `--on-surface` (hover `--primary`), rest `rgba(255,255,255,.16)`; 12px round knob hidden (scale 0) until hover, scale 1.2 + 5px halo while dragging. Mouse wheel on slider = ±5. Optional 60x24 bar visualizer `.pb-viz` (off by default; playbar.js).

### 2.8 Menus, modals, toasts
- **Context menu** `#menu` (app.js:793-820, style.css:411-415, 576-583, 627-634): fixed, z 50, min-width 220, max-height viewport-24, bg `#141416`, radius 16, padding 5, shadow `0 0 0 1px rgba(255,255,255,.08), 0 18px 50px -10px rgba(0,0,0,.9)`; items padding 7px 12px radius 8 `12.5px*fs`, hover `rgba(255,255,255,.08)`; separators 1px `rgba(255,255,255,.07)` margin 4px 8px; optional check column (16px). Opens with scale .97 / -4px fade 140ms. Clamped 8px inside viewport. Closes on outside mousedown / Esc.
  - Track menu (app.js:888-902): Play next · Add to queue · Add to likes/Remove from likes · Add to playlist… (submenu of local playlists + "New playlist…") · [Remove from this list] · — feature items (downloads, radio, lyrics…) — · Don't play this song · Don't play <artist> · — · Copy link. Playbar ⋯ opens it 230px above the button.
  - Blocklist ("never play"): pref `blocked` list (max 2000) of `{kind:'song',id,key,title,artist,at}` / `{kind:'artist',key,name,at}`; matching by id, normalised `artist|title` (strips "Artist - " prefix and bracketed suffixes) and artist key (app.js:828-886).
- **Modal** `#modal` (app.js:929-958, style.css:416-424): backdrop `#000a` fade 150ms, z 60; card width `min(420px,92vw)`, bg `--container`, radius 28, padding 22px 24px, shadow `0 20px 60px #000c`, pop-in (translateY 12px scale .97, 200ms `--ease`). h3 `15px*fs`; p `12.5px*fs` `--on-variant` lh 1.45; input bg `--container-high` radius 12 padding 11px 14px; button row right-aligned gap 8. Helpers: `askText(title, placeholder, value)`, `confirmBox(title, text, okLabel)`. Click on backdrop closes.
  - Modals used: Connect SoundCloud (buttons Paste token / Use my browser / Cancel / Open sign-in; app.js:988-1040), disconnect confirm, playlist new/rename/delete, Keyboard shortcuts (560px wide, 84vh), Audio FX panel (§3.3), feature modals.
- **Toasts** `#toasts` (app.js:87-98, style.css:425-427): bottom-center stack (bottom 112px floating / `pb-h + 16px` docked), gap 8, z 70; pill bg `--primary` text `--on-primary` 500 `12.5px*fs` padding 10px 20px, max-width 560, shadow `0 8px 30px #000a`, pop-in 200ms. Error toast bg `#601410` text `--error`. Durations 3000 ms (5000 ms error); identical text restarts timer instead of stacking.
- **Switch** (style.css:84-106): 44x24 pill, off bg `#ffffff24` border `#ffffff1f`; thumb 24px circle `--surface-bright` with an X icon; on → track `--primary`, thumb translateX(20px) colour `--on-primary`, icon morphs X→check (path `d` transition 180ms); thumb uses spring `cubic-bezier(.34,1.56,.64,1)` 200ms.
- **Buttons** `.btn` (style.css:259-272): height 36, padding 0 18, radius 28 → 18 on hover (shape morph 200ms), 700 weight `12px*fs`, bg `--container-high` (hover `--container-highest`), press scale .97; `.primary` bg `--primary` (hover #e6e6e6) text `--on-primary`; `.outline` transparent + inset 1px `--container-highest`. `.pill-btn` 32x32 circle bg `--container` icon 16, hover radius 40%.
- **Ripple** on press for buttons/rows/cards (app.js:200-223, style.css:109-111): circle of currentColor, opacity .16→0, scale 0→1, 200ms `--ease`. Disabled in perf mode.
- Spinner: 36px, 4px border `--container-high` with `--primary` top, 0.9s linear spin (style.css:293).

---------------------------------------------------------------------------------------------------
## 3. Playback engine (JS today → native symphonia+cpal)

### 3.1 Elements and sources
- One main `HTMLAudioElement` (`new Audio()`, preload auto; app.js:2026-2028), `crossOrigin='anonymous'` set by fx.js so WebAudio can read it (fx.js:15). Second transient `<audio>` per crossfade ("tail", app.js:2901-2916).
- HLS via vendored `hls.js` light build (`vendor/hls.light.min.js`): `new Hls({enableWorker:true, startPosition, maxBufferLength:30, maxMaxBufferLength:60, maxBufferSize:12e6, backBufferLength:10})`; fatal error → `recover()` (app.js:2118-2132).
- **Resolving a stream** `playTrack(t, startAt=0, fresh=false)` (app.js:2079-2116):
  1. `skipReason(t)` from registered skips (offline mode) → error toast, no play.
  2. Feature stream resolvers in registration order (`riff.addStreamResolver(async (track, fresh) => {url, protocol} | null)`): load order is downloads.js, cache.js, localfiles.js, youtube.js (index.html script order) — see §4 for what each returns.
  3. Fallback `invoke('stream_url', {id, fresh})` → `StreamInfo {url, protocol: "progressive"|"hls", preset}` (src-tauri/src/soundcloud.rs:129-134). `fresh:true` makes Rust forget the cached URL (lib.rs:271-276).
  - 15 s overall timeout → error toast, `next(false)` after 900 ms unless 4 consecutive errors (`errorStreak`); logs slow (>4 s) resolution.
  - `protocol`: `'progressive'`/`'file'` → `audio.src = url` (seek to startAt on loadedmetadata); `'hls'` → hls.js. Local files use Tauri asset protocol URLs (`convertFileSrc(path)`).
- `recover()` (app.js:2135-2142): on fatal media/HLS error re-resolve with `fresh=true` at current time, max 2 retries per track, then toast "Couldn't keep playing …".
- **Prefetch**: when < 25 s remain, call `stream_url` for `peekNext()` if it's a SoundCloud track (other sources prefetch themselves) (app.js:2833-2837).
- Duration = element duration if finite else track.duration (app.js:2374).
- Native port: Rust already resolves `stream_url`; engine must decode progressive MP3/AAC/Opus over HTTP (range requests) and HLS (SoundCloud HLS = AAC/MP3/Opus segments; .m3u8 parsing needed), plus local files and cache/download files directly by path. Keep 15 s timeout, retry-with-fresh-URL x2, error streak 4.

### 3.2 Queue model (app.js:2030-2071, 2144-2222)
```
player = { context: Track[], order: int[] (indices into context), pos: int (index into order),
           userQueue: Track[] ("Play next"/"Add to queue"), current: Track|null,
           shuffle: bool (localStorage 'shuffle', default false), repeat: 'off'|'all'|'one' (localStorage 'repeat', default 'off'),
           loadToken, retries, errorStreak, prefetched, stream }
```
- `playList(tracks, i, shuffle?)`: context = copy; `buildOrder(i)`: shuffle → Fisher–Yates then move start index to front, pos 0; else identity order, pos=i.
- `addToQueue(t, next)`: next → `userQueue.unshift`, else push; toast "Playing next"/"Added to queue".
- `peekNext()`: userQueue[0] → context[order[pos+1]] → (repeat all) context[order[0]] → null.
- `next(auto)`: if auto && repeat one → seek 0 and play. Drop blocked/unplayable from head of userQueue; play userQueue.shift() if any. Else skip forward over blocked/unplayable context items; if end reached: repeat all → (reshuffle if shuffle) pos 0; else `continueQueue(true)` (autoplay), else pause (+toast "Nothing more to play right now" if manual).
- `prev()`: if currentTime > 3 s or pos <= 0 → seek 0; else pos-- and play.
- `togglePlay()`: with nothing loaded, plays Likes (if on likes view) or trending from index 0.
- `setShuffle(on)`: rebuild order from the current track's index (unless quiet). `setRepeat` cycles off → all → one → off (button).
- Shuffle/Play buttons on lists: Play = shuffle off + start 0; Shuffle = random start + shuffle on (app.js:1196-1204).
- Queue view and right panel "Up next" read `upcoming(n)` = userQueue then context order after pos.

### 3.3 Audio effects graph (features/fx.js) — "Audio" pill in playbar
Built lazily only when a non-default effect / normalizer / visualizer needs it; otherwise element → speakers directly (bypass). AudioContext `latencyHint:'playback'`; suspended 5 s after pause/end, resumed on play (fx.js:189-261).
Chain (fx.js:199-241, route fx.js:263-287):
```
src(MediaElementSource)
 → [Enhancer, if hqOn] hqIn → hqComp(DynamicsCompressor) → hqBass(lowshelf 80 Hz) → hqVocal(peaking 2500 Hz Q1.2) → hqAir(highshelf 9000 Hz) → hqSat(WaveShaper 4x oversample) → hqLimit(Compressor thr -1, knee 0, ratio 20, att .005, rel .05)
 → [EQ, if any band ≠ 0] eqLow(lowshelf 200 Hz) → eqMid(peaking 1000 Hz Q0.9) → eqHigh(highshelf 4000 Hz) → 10 x peaking Q1.1 at 32,64,125,250,500,1k,2k,4k,8k,16k Hz
    (level analyser fftSize 2048 tapped after eqHigh, or at EQ input when EQ flat)
 → bus ┬→ dry gain ─────────────────────────────┐
       ├→ dist (WaveShaper, no oversample) → distGain ─┤
       ├→ delay(0.3 s) ⟲ feedback gain 0.35 → delayGain ─┤→ master gain (volume)
       └→ convolver(reverb IR) → revGain ──────────────┘
 → norm gain → limiter(Compressor thr -2, knee 0, ratio 20, att .003, rel .1) → out gain → destination
viz Analyser (fftSize 128, smoothing 0.8) tapped from `out` (or from src in bypass) while any visualizer holds it.
```
Branches only connected when their amount > 0. Biquad gains in dB, clamped ±12.
Parameter mapping `params()` (fx.js:153-171):
- reverbGain = reverb/100; echoGain = echo/100; distGain = distortion>0 ? distortion/100*0.75 : 0; dry = distortion>0 ? 1 − distortion/100*0.4 : 1; master = volume (0..2).
- Distortion curve (256 pts): k = amount*2.5; `y = (3+k)·x·20°(rad) / (π + k|x|)` (x in [-1,1)) (fx.js:138-145).
- Reverb IR: 0.6 s stereo white noise × exp(−t/0.15 s), regenerated each build/flush (fx.js:127-137).
- Enhancer engines: `hqmusic-3` (sat .5, ratio 1.5), `glyphs-7B` (sat .2, air +2.5 dB), `fyro1.1` (sat .2, bass +3 dB, ratio 2). Glue comp thr -12 knee 10 attack .01 release .1. Sliders vocal/air/bass −50..50 → ×0.08 dB added, total clamped ±4 dB. Harmonic curve `y = x − (sat·0.02)·x³` (fx.js:146-150, 153-171). Presets field `preset:'studio'` unused.
- Param updates: set instantly, except 10-band gains and HQ-off which glide with `setTargetAtTime(τ=20 ms)` (fx.js:290-312).
- **Flush on pause**: user pause (not track change / natural end) replaces delay line and reverb IR so tails are cut (fx.js:338-355).
- **Tempo & pitch** (no graph; fx.js:104-119): if speedPitch ≠ 1 or pitch ≠ 0 → "tape" mode: `preservesPitch=false`, rate = speedPitch × 2^(pitch/12) (Speed ignored); else rate = speed with pitch preserved (browser time-stretch). Ranges: speed 0.5–2 step .05; speedPitch 0.5–2 step .05; pitch −12..12 st step 1. Setting Speed resets speedPitch to 1 and vice versa. Native: needs a time-stretcher (e.g. rubberband/signalsmith-stretch/WSOLA) for pitch-preserving speed, plain resampling for tape mode.
- **Normalizer** ("Normalize volume", fx.js:357-382): every 100 ms while playing, RMS over 2048-sample window; ignore if ≤ −50 dBFS; EMA `avg += (db−avg)*0.05` (first sample seeds); target gain = clamp(−17 − avg, −9, +9) dB applied with setTargetAtTime τ=0.8 s; reset to 0 dB on track change.
- **Presets** (fx.js:29-36): default; "speed up (orig pitch)" speed 1.35; "speed up (tape pitch)" speedPitch 1.30; "slowed + reverb" speedPitch .82 reverb 65 echo 15; "nightcore" speedPitch 1.25 reverb 20; "distortion hard" distortion 75 volume 1.25. Custom presets `custom_<base36>`, name ≤ 28 chars, saved in localStorage `fx.presets`. Applying a preset tweens all values over 400 ms smoothstep when "Smooth preset transitions" on (fx.js:390-415).
- Persistence (fx.js:67-91): `fx.persist` ("Save sound settings", default false) — only then `fx.audio`, `fx.hq`, `fx.hqOn`, `fx.active` are restored at startup (saved debounced 300 ms). Always persisted: `fx.norm` (default false), `fx.presets`, `fx.smooth` (default true).
- Audio panel UI (fx.js:653-937, fx.css): modal 720x560 (`min(720px,94vw)`/`min(560px,88vh)`), radius 28, padding 6 14 12; when room allows it is "docked": anchored to the top edge of the playbar, centred on the Audio pill (clamped 50px inside bar ends), height `min(560, vh − bar − 16)` (min 380), radius `24 24 0 0`, 22px concave fillets into the bar, grows from the pill (scale .94 + 12px → 1, 180ms `cubic-bezier(.2,0,0,1)`), transparent backdrop. Top tab bar 48px of icon tabs (opacity .45 → 1 active, underline scaleX anim 180ms): Enhancer, Speed & Pitch (opens by default), Audio FX, Equalizer, Sleep, Presets; close × 34px. Header title + subtitle. Cards bg on-surface 5%, radius 18; separators on-surface 8%. EQ tab: 3 tone sliders + 10 vertical faders (28px wide) over a dB grid (+12/+6/0/−6/−12) with an SVG smooth response curve (cubic segments between band points, filled to the 0 line). Footer: state text ("Default sound" or "High Quality · Normalize · Speed / pitch · Effects · EQ") + "Reset audio settings". Double-click EQ sliders resets. Audio pill shows a 7px `--primary` dot when settings ≠ default.
- Shared slider `.nx-range` (fx.js:550-620, fx.css:14-86): track 4px (6px hover) `on-surface 14%`, fill `on-surface 82%` (accent `--primary` on hover/drag), 14px thumb hidden (scale 0) until hover, glow ring `0 0 0 6px accent16%, 0 0 18px accent45%` while dragging, value tooltip above (fade/scale 120–140ms), bipolar sliders fill from centre with a detent mark; double-click resets to `data-reset`.

### 3.4 Volume curve, mute
- Slider 0–100 (localStorage `volume`, default 80). Gain = (v/100)³ ("riff's curve") × crossfade gain (app.js:2852-2862). Mute button toggles to 0 and back to last non-zero (default 80). Ctrl+↑/↓ ±5. Wheel ±5.

### 3.5 Crossfade (app.js:2864-2974; setting in Tracks tab via playbar.js, localStorage `crossfade` seconds 0–12, **default 4** — playbar.js:14-18 forces 4 once)
- Trigger when playing, repeat≠one, duration > X+1, `peekNext()` exists and `currentTime ≥ d − X − 3` (XFADE_LEAD=3).
- Real overlap: a second `<audio>` ("tail") preloads the *same* stream from `at = max(cur+0.5, d−X)` paused. Poll every 15 ms; when main reaches `at−0.02` (or d−0.12): if tail is ready (readyState ≥3 and within 0.5 s of main position) start tail at current volume and fade it out over the remaining time with curve `v0·(1−k)²` (50 ms steps); main element jumps to next track with gain 0 and fades in linearly over X s (1 s if tail failed) using a 30 ms `setInterval` ramp (must run while minimized).
- Fallback (no tail possible, e.g. local `s.local`): ramp gain to 0 over X/2, then next track, fade in over X/2.
- Pause or seek back before the fade point cancels it.
- Native port: two decoder voices mixed in the engine; equal-ish crossfade (out (1−k)², in linear k) over X seconds; true gapless is not implemented in JS (consecutive tracks without crossfade have the load gap) — native engine should add gapless (pre-decode next).

### 3.6 Autoplay / radio / My Wave refill (app.js:2151-2184; providers in discover.js — see §2.5b)
- `continueQueue(play)`: requires pref `autoplay` (default true). Seeds = last ≤ 6 tracks of the context at/before pos (newest first). Avoid = all context ids. Runs `ext.continuations` in registration order (`riff.addContinuation(fn, label)`), first that returns ≥1 fresh (not in context, not blocked) tracks wins; final fallback `invoke('trending')` first 20. Appends to context+order, saves session; if `play`, advances.
- Pre-fetch: on every `trackchange`, if no next item and repeat off → `continueQueue(false)` so the queue is extended while the last song is still playing.

### 3.7 Session restore (app.js:2224-2270; pref `resumeSession` default true)
- `localStorage.session = {v:1, tracks (play order, 20 before pos .. 500 after), pos, current, userQueue (≤200)}` saved on queue/track change. `localStorage.sessionAt = {id, at}` saved every 5 s of timeupdate, on pause and on `pagehide`.
- On start (after features registered) the player shows the saved track paused at `at` (reset to 0 if within 5 s of the end); nothing loads until the first play (patched `audio.play`, app.js:2262-2266) which calls `playTrack(current, at)`.
- Shuffle state/repeat restored from their own keys; the saved order is already the play order so shuffle is not reapplied.

### 3.8 Sleep timer (fx.js:450-524; Sleep tab of Audio panel)
- Options 15 / 30 / 45 / 60 min, "End of track", Turn off. Not persisted.
- Minutes: 1 s ticker; at expiry `fadeOutAndPause`: element volume `v0·(1−k)³` over 4 s (rAF), pause, restore volume.
- End of track: on `ended`, mutes and swallows the auto-advanced next track (pauses it as soon as it plays; volume restored; failsafe 30 s).
- Pill tooltip shows remaining `m:ss`.

### 3.9 Media session / media keys / title
- `navigator.mediaSession` metadata (title, artist, 500x500 artwork), playbackState, handlers play/pause/nexttrack/previoustrack/seekto (app.js:2343-2355, 2988-2995). On Windows WebView2 this drives SMTC. Additional Rust-side media key handling: `listen('media-key')` in system.js and thumbbar buttons (system.thumbbar) — §4.
- `document.title` = "Title · Artist" (or "Music").
- Native: implement SMTC via `windows` crate (SystemMediaTransportControls) or `souvlaki`.

### 3.10 Events emitted on the internal bus (consumed by features)
`ready`, `library`, `status`, `trackchange` (track), `play`, `pause`, `ended`, `seeked` (time), `render` ({view,arg}), `artist`, `theme`, `pref` ({key,value}), `visibility` ({asleep}), `blocked`, `platform`, `settings-tab` (app.js; README:28).

---------------------------------------------------------------------------------------------------
## 2.9 IMPORTANT — what is actually on screen by default (runtime overrides of §2.1–2.7)
The style.css values above are the base layer. At runtime two features restyle almost everything:
1. **themes.js `apply()`** always writes the colour tokens on `<html>`. Default config (`look` forced to 'riff', mode dark, intensity 0) yields the built-in **"noxx" black-and-white palette** (themes.js:150-157, :420):
   bg #0C0C0D · surface #121213 · container #19191B · container-high #222224 · container-highest #2E2E31 · surface-bright #3A3A3D · primary #E2E2E8 · on-primary #0C0C0D · primary-container (= --nav-active) #222224 · on-primary-container #ECECF0 · secondary #D6D6DC · tertiary #B4B4BA · on-surface #ECECF0 · on-variant #8B8B91 · outline #6A6A70 · outline-variant #29292B · error #F07A7A · button bg/fg/hover #E2E2E8/#0C0C0D/#F2F2F6 · --th-glow #ffffff0b.
   Font when font='google': `Inter, "Google Sans", system-ui, sans-serif` (Inter 400–800 from Google Fonts) (themes.js:483, 532). Radii from `radius` (default 16): `--r-l`=16, `--r-m`=12, `--r-xl`=28.
2. **look-noxx.css** (html.th-noxx is always on, themes.js:506) restyles layout. Default layout pref `noxxLayout` = **'minimal'** (look-noxx.js:15). Key numbers (look-noxx.css): `--pb-h: 100px`; docked sidebar floats as a card: top 64px, left 12px, bottom `pb-h+10px`, padding 10, gap 2, radius 16, nav item radius 10, active item bg container-high with accent-coloured icon, label 13.5px*fs; app layout margin-left `rail-w + 22px`, gap 10, padding-right 12; main and right panels bg = surface, radius 16, no shadow/border; scrollbar 6px thumb container-highest radius 3; playbar is a card: margin `0 12px 12px`, height 88px, padding `0 16px 0 12px`, bg surface, cover 52x52 radius 9, play button 40x40 round (icon 18), controls gap 14, ctrl/pill radius 9; search box 40px tall radius 11 (minimal: 38px tall, width min(460px,42vw)); window buttons 34x30 radius 8, close hover #E81123; account pill/avatar 34px; wordmark Inter 800 16px (17 minimal) letter-spacing -0.03em (-0.04 minimal); page title 24px*fs 800 -0.035em; section titles 700 -0.025em; right-panel title 18px*fs 800, artist 13px; `.btn` radius 10 bg container; chips radius 7 (active = accent); home quick tiles 56px (54 minimal), grid minmax(200px,1fr) (3 cols / 6 tiles in minimal); home card rows show exactly 4 cards `calc((100%-48px)/4)` gap 16 with scroll-snap (minimal hides >4 and arrows); track rows radius 10; mini/queue rows radius 9; switch 38x22, 16px thumb; settings groups radius 12 bg container with `inset 0 -1px 0 on-surface 11%` separators; segmented controls radius 10 (buttons 7); menus radius 12 padding 5, shadow `inset ring 1px on-surface 8% + 0 18px 48px rgba(0,0,0,.6)`; modal radius 16 shadow `... 0 24px 70px rgba(0,0,0,.7)`, backdrop rgba(0,0,0,.6); toast radius 12. `.organic-bg` hidden. Minimal layout adds a "Library" nav button after Discover, a `.nx-tabs` bar (Songs / Playlists / History / My files) on those views, a time-of-day greeting h1 (night <5h, morning <12, afternoon <18, evening) on home, and moves `.np-cards` into the right panel's Up next.
   - "Glass" knobs (Settings > Theme > Background and glass; prefs): `noxxBlur` 24 (0–40) → `--nx-blur`, panels `backdrop-filter: blur(N) saturate(120%)`; `noxxGlass` 84 (40–100) → panel opacity %; `noxxGlow` 60 (0–100) → **album glow** = opacity of the blurred cover window background `#cover-bg`; `noxxDim` 0 (0–90) → black dim layer opacity. Blur off in perf mode / blur 0 / `noGpu`.
   **=> For the GPUI port: implement the noxx palette + look-noxx "minimal" layout as the default target; style.css numbers describe the older "full/floating" variant.**

---------------------------------------------------------------------------------------------------
## 7. Lyrics (features/lyrics.js 1167 lines, lyrics.css 217; backend src-tauri/src/features/lyrics.rs, LRCLIB)
Surfaces: (1) right panel with a 2-tab pill Lyrics / Up next; (2) fullscreen "TV karaoke" overlay `.tvk`; (3) custom lyrics editor modal. No Tauri listen(); bus events only. No romanization.

### 7.1 Data / commands
- `lyrics.get {title, artist, duration, online}` → `{found, synced, lines:[{t:sec,text}], plain:[string] ('' = blank), instrumental, custom, source ('lrclib'), matched:{artist,title}, error}` (lyrics.js:269). Front cache Map 300 entries FIFO, errors not cached; Rust also caches on disk.
- `lyrics.prefetch {title,artist,duration}` for next 2 upcoming tracks, 2500 ms after trackchange, if online (lyrics.js:614-623).
- `lyrics.save {title,artist,duration,text}` (empty text removes custom) (lyrics.js:669). `lyrics.translate {lines, to}` → `{translations}` (Google Translate via Rust) (:547). `lyrics.stats` → `{files, bytes, memory}`; `lyrics.clear_cache` → `{removed}`; `lyrics.clean {title,artist}` → `{candidates}` and `lyrics.parse {text}` → `{synced,lines,plain}` (selftest only).
- **Format**: line-synced only. LRC `[mm:ss.xx]` lines; enhanced `<mm:ss.xx>` word tags are stripped by the backend parser; LRC metadata tags dropped. Empty text line = instrumental gap, rendered "• • •". Word "karaoke" progress is *interpolated client-side* from line start/end.
- Editor (modal "Custom lyrics editor", from track menu "Edit lyrics" on current track): serialises `[mm:ss.xx]` (2-digit minutes, seconds toFixed(2) padded to 5) or plain text; buttons Remove custom / Cancel / Save lyrics (lyrics.js:653-685).

### 7.2 Timing & rendering (LyricsView, lyrics.js:276-406)
- Active line `i = indexAt(time + offset + 0.05)` (binary search last `t <= time`). Line progress `tau = clamp((t − start) / max(0.5, end − start))`, end = next line t or start+4 s.
- Each line gets `--dist = min(|n−i|,6)`; opacity `max(.22, 1 − dist·.22)` → 1/.78/.56/.34/.22; active `scale(1.04)` (origin left center); hover opacity 1 + bg on-surface 5%. **No blur** (deliberately). Transitions opacity/transform over `--lyric-duration` = 0.45 s / speed with `--lyric-ease`.
- Three render modes: **Line** (solid), **Gradient** (default when `sweep` && `karaoke` && wordStyle 'gradient'), **Words**.
  - Gradient: `.lyric-fill` background-clip:text with `linear-gradient(90deg, on-surface calc(k*(100%+fw) − fw), on-surface@38% calc(k*(100%+fw)))`, fw = `tight`% (default 2%), box-decoration-break slice (spans wrapped lines). k = `sweepK(weights, tau)`: per-character weights (space/punct .4; CJK/Hangul/combining 3; Latin vowels aeiouy/æøœı & Cyrillic vowels 3; else 1), last 20% of chars ×1.6; cumulative-weight inverse mapping (lyrics.js:199-228). RTL lines (first letter Hebrew/Arabic) sweep 270deg, right aligned.
  - Words: words split on whitespace, evenly timed: `w = floor(min(tau,.999)·count)`; past words on-surface, active word `--primary` weight 600, colour transition .15 s.
- Autoscroll centres the active line: target `offsetTop − h/2 + lineH/2`; instant if `snap` or |Δ| > 2·h; else rAF animation with chosen easing, duration `max(120, min(750, max(420, |Δ|·1.2)) / speed)` ms. User wheel/touch/pointerdown holds autoscroll 2500 ms; seek clears hold. Container top/bottom padding = 42% of height (synced), mask fade `transparent 0 → #000 14% … 86% → transparent`.
- Click a line → seek to `t − offset`, play if paused.
- Update loop ~30 fps (rAF, >30 ms) only while playing & visible.
- Easing options (`lyrics.ease`, default 'inout'): inout cubic-bezier(.65,0,.35,1); quad (.45,0,.55,1); sine (.37,0,.63,1); out quart (.22,1,.36,1); outsine (.39,.575,.565,1); expo (.16,1,.3,1); linear.
- CSS (lyrics.css:50-102): line 18px*fs weight 600 lh 1.45 padding 8px 12px radius 12 gap 6; gap line 14px*fs letter-spacing 2px `--outline`; plain lines 15px*fs 500 `--on-variant` padding 2px 12px (not clickable, no highlight), blank = 14px break; translation `.85em` 500 opacity .7 margin-top 4px.

### 7.3 Offset nudging (lyrics.js:232-247, 488-518)
- Effective offset = global pref `lyricsOffset` + per-song `localStorage.lyricsOffsets[source:id:title]` (≤500 entries, zeros deleted). Step ±0.25 s, clamp ±30 s, round .01; "+" (= Earlier) shows lines sooner.
- Popover `.ly-timing` from the timer button: rows "This song" / "All songs" each `− value +  reset`, values like `+0.25 s`; hint "+ shows lines sooner, − later"; 250px min, padding 12, bg surface-bright, border outline-variant, shadow `0 12px 32px rgba(0,0,0,.4)`, buttons 28px pills. Timer button `.active` when offset ≠ 0.

### 7.4 Right-panel UI
- `.ly-bar` pill prepended to the panel: tabs [mic=Lyrics][queue=Up next] + actions: mode text button "Word"/"Line" (26px tall pill 11px*fs), timing, translate, (edit hidden), fullscreen. Buttons 36x36 circles bg rgba(255,255,255,.12), active/hover = primary; bar bg rgba(0,0,0,.2), radius pill, padding 4px 12px.
- States: `.ly-on` (lyrics replace Up next; section flex:1; enter anim 200ms translateY 8px), `.ly-none` (Loading lyrics… pulsing / Instrumental / No lyrics for this song, cover vertically centred), `.ly-fallback` (no lyrics → show Up next). Status pill: Custom synced / Custom / Synced / Plain [+ " · LRCLIB"] (10px*fs, bg container).
- Playbar pill (music icon) toggles Lyrics tab (or TV view when the right panel is hidden). Keys: **L** toggle lyrics, **F** toggle TV karaoke, **Esc** close TV (ignored in inputs / with Ctrl/Alt/Meta / modal open) (lyrics.js:642-649).

### 7.5 Translation
- Pref `lyrics.tr` (false) enables; `lyrics.trLang` 'en' (132 Google language codes with flag labels, searchable dropdown); `lyrics.trAuto` false. Translations shown under each line; cache 50 entries keyed `key|lang`; busy = pulsing icon.

### 7.6 Fullscreen TV karaoke (lyrics.js:687-875, lyrics.css:129-195)
- Overlay z 80 black, fades in 200ms. Background = cover `blur(40px) brightness(.55) saturate(1.1)` scale 1.2 + gradient `#0000008c → #000000bf`. Close button top/right 28px, 44px, #ffffff26 + 1px #ffffff33 border, backdrop blur 12.
- Layout row: side column (cover `clamp(200px,28vw,420px)` square radius 28 shadow `0 20px 60px #00000080`; title clamp(20px,2.4vw,30px) 700; artist clamp(14px,1.6vw,18px) #ffffffbf; controls prev / play (60px white circle, #111 icon 26px) / next (44px)) + lyrics list (lines clamp(1.8rem,3.2vw,2.8rem) 700 lh 1.5 centred max-width 900, white). <900px: column layout, cover 120px.
- Calls Tauri `setFullscreen(true)` (fallback DOM fullscreen). Idle after 3000 ms without mouse → hide cursor/controls, meta opacity .6.
- Bottom visualizer (when no lyrics & `lyrics.tvkViz` true, or with lyrics & `lyrics.tvkVizLyrics` false-by-default): 28 white rounded bars, width clamp(360, 0.64·W, 760), height clamp(52, 0.085·H, 84), gap clamp(3, W/115, 6), min height 4; from fx analyser (fftSize 128 → 64 bins): bar i averages bins `i·2·step` and `+step` (step = floor(bins/64)), smoothing `prev·s + min(255, v·sens)·(1−s)`, height `4 + norm^1.3·0.78·usable`; decays ×0.15 toward 4 when paused; 30 fps; opacity `--tvk-vis-opacity` (vizOpacity 85%, ×.9 idle).

### 7.7 Lyrics settings
- Tracks tab "Lyrics": Lyrics translation; Translation language; Auto-translate; Lyrics animation (easing); Lyrics animation speed (0.5–2.5x, `lyrics.speed` 1); Word mode style (Gradient/Words, `lyrics.wordStyle`); Gradient tightness (2–24 %, `lyrics.tight` 2).
- Interface tab "Karaoke": Visualizer in full karaoke mode (`lyrics.tvkViz` true); Visualizer with lyrics (`lyrics.tvkVizLyrics` false).
- Advanced tab "Lyrics": online LRCLIB (`lyrics.online` true); karaoke sweep (`lyrics.karaoke` true); auto-scroll (`lyrics.autoscroll` true); cache card "N tracks cached · X KB" + Clear cache. Also `lyrics.tab` ('lyrics'), `lyrics.sweep` (true; Word/Line header toggle).

---------------------------------------------------------------------------------------------------
## 8. Themes, custom CSS, plugins (themes.js 1458, themes.css 379, look-noxx.js 170, look-noxx.css 716, system.js plugins)
Corrections vs. naming: there is **no HCT/tonal-palette** — "Material You" is HSL arithmetic on the seed hue; there is no separate "Colour look" (look forced to 'riff'): "noxx" B&W = intensity 0 + dark; colour = intensity > 0. "Glasshouse" (`th-glass`, aurora, grain) is dead code (`const glass = false`, themes.js:418).

### 8.1 Config (localStorage `riff_theme`, JSON, debounced 150 ms; themes.js:14-136)
look 'riff'; mode 'dark' (light/dark/auto); style 'classic'; accent '#6750A4'; intensity 0 (0–100); brightness 50; mesh false; meshBrightness 100; meshFollow true; meshCover false; meshCfg {p1:{x:20,y:0},p2:{x:85,y:5},speed:0,blur:0}; highlight true; fontScale 100 (80–130); font 'google' (google/sf/system); radius 16 (0–32); uiAlpha 100 (20–100); textAlpha 100 (1–100); banners true; trackBanners true; bannerBlur 3 (0–12); bannerOpacity 100 (20–100); bannerFade 38 (20–100); coverBg true; coverBgBrightness 30 (5–100); grain false; bannerFit 'zoom'; bannerMedia ''; bgMedia ''; bgOpacity 100; bgBlur 0 (0–40); uiAlphaAuto true; clipFx true. Also `riff_theme_auto` (last cover analysis), `riff_theme_covers` (300-entry cover cache), `riff_custom_css`, `riff_custom_css_backup`.
Accent swatches: Purple #B69DF8, Blue #7AA7FF, Teal #56C5C5, Green #6DD58C, Amber #F5B83D, Red #F28B82, Pink #F48FB1, + custom picker; Hue slider sets accent = hsl(v,55%,50%).
Styles (sec hue offset, tert offset, pri/surf/cont sat scale): classic 0/0/1/1/1; tonal-spot 0/60/1/.8/.9; expressive 60/120/1.25/1.5/1.3; vibrant 0/60/1.4/1.2/1.4; neutral 0/0/.35/.2/.25.

### 8.2 Palette algorithm `palette(accent, mode, intensity, brightness, style)` (themes.js:208-269)
h = HSL hue of accent; k = intensity/100; br = brightness/100; mono = k < .08; `sat(base,scale) = min(100, round(base·k·scale))`; surfaces `hsl(mono?0:h, mono?0:round(s·k·style.surf), L)`.
- DARK: lightness `B(v)=round(v·br·2)`; surfaces (s,l): bg (5,7) surface (5,10) container (6,13) high (5,17) highest (5,24) surfaceBright (5,22) → at br .5 mono: #121212 #1a1a1a #212121 #2b2b2b #3d3d3d #383838.
  mono: primary #FFFFFF, onPrimary #121212, primaryContainer hsl(0,0,B(24)), onPrimaryContainer #FFF, secondary/tertiary #D0D0D0, onSurface #FFF, onVariant #CFCFCF, outline #8F8F8F, outlineVariant #3A3A3A.
  colour: primary hsl(h, sat(60,pri), 75); onPrimary hsl(h, sat(50,pri), 20); primaryContainer hsl(h, sat(60,cont), B(24)); onPrimaryContainer = primary; secondary hsl(hSec, sat(30,cont), 75); secondaryContainer hsl(hSec, sat(15,cont), 22); onSecondaryContainer hsl(hSec, sat(30,cont), 85); tertiary hsl(hTert, sat(30,cont), 75); onSurface #E2E2E9; onVariant #C4C6D0; outline #8E9099; outlineVariant #282A33; error #F2B8B5.
- LIGHT: `L(v)=round(v+(br−.5)·24)`; surfaces bg (5,99) surface (5,96) container (6,94) high (5,92) highest (5,88) bright (5,99); mono primary #111 etc.; colour primary hsl(h, sat(48,pri), 40), onPrimary #FEFBFF, primaryContainer hsl(h, sat(80,cont), L(90)), onPrimaryContainer hsl(h, sat(55,pri), 18), secondary hsl(hSec,sat(30,cont),45), secondaryContainer hsl(hSec,sat(30,cont),L(86)), onSurface #1C1B1F, onVariant #49454F, outline #79747E, outlineVariant #CAC4D0, error #B3261E.
- Special case: dark + intensity 0 + not auto → fixed "noxx" palette (§2.9).
- Button colours (themes.js:272-286): mono dark bg #FFF fg #121212 hover #E6E6E6 (light #111/#FFF/#333); colour: lightness clamped [52,74] dark / [32,46] light, lowered while WCAG luminance > .42 (l>26), then if luminance in (.18,.23) lowered while > .18 (l>22); fg white or #1B1B1F by contrast; hover l±5.
- **Auto (album) mode** (themes.js:289-403): cover drawn at 48x48; 24 hue bins of 15°, skip s<.15, bin only .1≤l≤.9, weight by saturation; accent = mean RGB of heaviest bin; accent2 = heaviest bin ≥60° away (else accent +40°); mode light if mean luma > .58; intensity = clamp(round(sat·90), 20, 85); dark brightness clamp(round(40 + min(.58,lum)/.58·20), 40, 60); light brightness 55–75. Runs on trackchange when mode auto or meshCover.
- Variables written: core tokens (surfaces alpha-mixed by uiAlpha, text by textAlpha), `--th-*-solid` opaque copies, `--nav-active`=primaryContainer, banner vars, `--th-btn-*`, `--th-glow` (mono dark #ffffff0b, colour primary 9%), `--md-sys-color-*` mirror, `--fs` = fontScale/100·1.1875, radii (`--r-l`=radius, `--r-m`=radius−4, `--r-xl`=radius+12), mesh vars. Root classes th-light/th-dark, th-mono, th-highlight, th-banners-off, th-track-banners-off, th-cover-bg-off, th-noxx (always), th-mesh-on, th-custom, th-custom-bg-on. Emits bus `theme {mode, primary}`.
- Mesh background (themes.js:587-634, themes.css:20-28): two crossfading layers; `radial(ellipse at p1, c1 α .55·scale) transparent 70%` + `radial(at p2, c2 α .45·scale) 65%` + bottom fade to bg (light α .22/.18); colours = cover colours / accent+accent2 / greys #9E9E9E,#757575 when mono, mixed toward grey by (1−intensity) if meshFollow; float animation `thMeshFloat` (scale 1→1.06→1.03, small translate) duration `120/(speed·.2+1)` s (static at speed 0); hidden when cover bg/bg media on.

### 8.3 Settings rows (themes.js)
- Interface: Font scale 80–130 step 5; Interface font (Google Sans / SF Pro / System); Corner radius 0–32 step 4; Interface opacity 20–100; Text opacity 1–100.
- Theme: Theme mode (Light/Dark/Auto (album)); Palette style dropdown + 5 preview dots; Accent color swatches; Hue 0–360; Intensity (Black & white / Soft / Vivid); Brightness; Mesh gradient brightness + "Configure" modal (speed 0–100, blur 0–60, draggable p1/p2); Highlight buttons. look-noxx adds "Background and glass" (4 sliders §2.9) and "Layout" (Minimal/Full).
- Banners: Enable banners; Track banners; Banner media (image/video file); Banner fit (Fit/Zoom/Stretch); Banner blur 0–12; Banner opacity 20–100; Banner fade 20–100; Background media + Opacity 5–100 + Blur 0–40; Cover background; Cover background brightness 5–100.
- Advanced "Effects": Background mesh gradient; Mesh follows theme intensity; Mesh color from current cover; Lower interface opacity for backgrounds (uiAlpha→50 when a background is added); Clip effects to panels; CSS editor.
- Background media `#custom-bg`: image/video copied via `themes.importMedia {path, kind:'banner'|'bg'}` to `<appdata>/media/<kind>.<ext>` (png/jpg/gif/webp/avif/bmp/mp4/webm ≤1 GB), shown with convertFileSrc; videos muted/looped, paused while hidden; blurred bg drawn at 25% size scaled ×4.24.

### 8.4 Custom themes (themes.js:1154-1255, src-tauri/src/features/themes.rs)
- A custom theme is a **plain .css file** (metadata `@name @author @description` in first comment), stored `<appdata>/themes/<id>.css` + `index.json`, ≤2 MB; `themes.import {paths}`, `themes.importRiff` (from %LOCALAPPDATA%\Riff\themes), `themes.riffAvailable`, `themes.list`, `themes.setEnabled {id,enabled}`, `themes.remove {id}`. Enabled themes injected as `<style>`; CSS editor text (`riff_custom_css`) appended last; `html.th-custom` re-points core tokens to `--md-sys-color-*` with !important (themes.css:290-312). **Ctrl+Shift+R** = safe mode: disables all themes, backs up + clears editor CSS, disables all plugins.
- **Not portable natively**: arbitrary CSS against DOM classes. Best effort: parse `:root{--md-sys-color-*: #hex}` / core token declarations into palette overrides; drop the rest.

### 8.5 Plugins (system.js:234-394, system.rs:650-700)
- `<appdata>/plugins/*.js` (≤1 MB, `plugins.json {enabled:{file:bool}}`, seeded `example-hello.js`). Executed with `new Function('Riff','plugin', code)` on `ready` — **arbitrary JS with full DOM + `window.riff` access**. API: `on(event)` (trackchange, play, pause, ended, seeked, ready, library, status, theme, render, platform), `toast`, `addStyle(css)`, `storage.get/set` (localStorage `riff_plugin_<file>_<key>`), `getTrack`, `isPlaying`, `audio()`, `query(sel)`, `riff`. Optional `{stop()}` return for hot unload. Commands: `system.plugins_list` / `_import {paths}` / `_open_folder` / `_set {file,on}` / `_remove {file}` / `_disable_all`.
- **Not portable**: needs a JS engine + DOM. Native port: drop, or embed a JS engine (e.g. boa/quickjs) with a new event-only API (no DOM/query/addStyle/audio element).

---------------------------------------------------------------------------------------------------
## 2.5b Feature views (registered via riff.registerView)
| view | file | nav | notes |
|---|---|---|---|
| home (override) | home.js:562 | yes (core) | feed below |
| home-all | home.js:563 | – | "Show all" grid `minmax(170px,1fr)` gap 22/16 |
| mix | home.js:564 | – | hero + toolList; sub `subtitle · N tracks · time · updated Mon D` |
| discover | discover.js:923 | yes (radio icon) | My Wave, For you, Your artists, Song radio |
| artist / dc-artist-cat / dc-release / dc-mix | discover.js:924-927 | – | artist page, category pages, album (`youtube.album` or `discover.set`), SC system playlist |
| history | library.js:270 | yes (clock) | Recently played / Most played |
| downloads | downloads.js:428 | yes | jobs + downloaded list, badge = active count |
| files ("My files") | localfiles.js:202 | yes (hidden if pref showLocal false) | local library, search, folders modal, drag-drop overlay |
| cached ("Cached songs") | cache.js:47 | – | opened from Settings > Storage |
Rail order becomes: Home, Discover | Likes, Playlists, History, Downloads, My files | (pins) | Queue, Settings.

**Home feed** (home.js; home.css): top row of filter chips All / SoundCloud / YouTube / My files (32px pills, pref `home.filter`) + Remake mixes + Edit home (modal reorder/hide; prefs `home.order`, `home.hidden`). Sections (default order): Quick picks (4-col grid of 64px tiles: Liked Songs (gradient #4a32a8→#8f86d8), My files, first repeat mix, first daily mix, ≤3 SC playlists, 2 local playlists, Recently played, other mixes; ≤8), Made for you (daily), On Repeat (repeat/rewind), Your genre mixes, Your era mixes, Artist mixes, From SoundCloud (for_you), Your artists (152px round pics, 168px cols), Trending now / "Trending in your genres" (per-genre rows). Rows: horizontal grid auto-columns 180px gap 16, max 12 cards, wheel → horizontal scroll ×1.6, arrow buttons scroll 0.8×width. Cards: square cover radius 14, shadow `0 6px 18px #0004`, hover lift −2px; 2x2 collage if ≥4 covers; Daily badge "Daily Mix NN" (22px 800), genre/era/artist band `hsl(hash 55% 38% / .92)`, repeat/rewind band hue 330/200; hover play button 44px `--primary` slides up 6px in 150ms. Sections stagger in (`hmIn` 130ms, 8ms/step). First-run card "Making your mixes…"/"Make mixes now". Library.js appends "Jump back in" (12 recent tracks, 150px cards) when pref `jumpBack`.
Data: `mixes.list`, `mixes.get {id}`, `mixes.refresh {wait:false}`, `discover.for_you`, `discover.trending_for {genres,limit:18}` + `youtube.trending_for {genres,limit:12}` (30 min cache), `trending`, `history.list {limit:60}`; event `mixes:updated`.

**Discover** (discover.js; discover.css):
- **My Wave** card (radius 28, bg container, `--card: clamp(170px,26vh,290px)`): ambient layer = focused cover `blur(60px) saturate(1.3) brightness(.6)` opacity .35 scale 1.2 inset −40px; header "My Wave" (18px 700) + basis line + refresh + "Play wave"; **coverflow carousel**: cards `--card` square radius 28, shadow `0 16px 40px #0007`; focused full size; distance 1–2 `scale(.72) blur(4px) opacity .6`; farther `scale(.5) opacity 0`; 200ms transitions; row padding `calc(50% − card/2)` so cards centre; focus = card nearest centre on scroll; wheel steps ±1 (throttle 160ms); click focused = play from there; meta under (16px 700 / 12.5px). Skeleton shimmer 1.4s.
- For you (SC system playlists: featured tiles, "Your mixes", "Stations" rows of 150px cards; connect card when logged out), Your artists (top 14 by likes×1 + recent×2), Song radio card.
- **Artist page**: full-bleed hero `clamp(220px,30vh,320px)` with banner carousel (≤6, auto-advance 7000ms, dots), name `clamp(40px,5.8vw,84px)` weight 900, verified "cookie" badge (8 lobes, r=10.6+1.25cos8t), followers line; action bar: 56px play, shuffle, Follow pill (`discover.follow_state`/`discover.follow`), radio, about, more; sections Popular (5/10 rows with plays column), Discography (chips Popular releases / Albums / Singles and EPs, 172px cards), Playlists, All tracks (`discover.artist_tracks {id,next}` paging), Fans also like (144px avatars), About card (bio modal).
- Search extras: Artists row (92px avatars) and Albums row above search results (`discover.search_extras`, `youtube.albums`).
- Playbar **radio pill** (left side) toggles radio from current song; queue view note "Radio is on…".

**Radio / My Wave refill** (discover.js:971-1235): `startAuto(mode, list, i, seed)` sets context and `D.auto={mode,seed,ctx}` (persisted `dc.auto`, restored on ready if resumeSession). **topUp** whenever fewer than **BUFFER=10** tracks remain after pos (on start, every trackchange, resume); up to 3 recursive attempts; avoid = last 300 context ids. Radio: `radioRecs(seed, {played: last 2 SC ids played, avoid, limit:10})` → `discover.radio {seed, played, avoid, limit}` (SC) + `youtube.related {id, limit: min(50, limit+15)}` (YT side via cross-platform "twin" match `search`/`youtube.search ytmusic`, |Δdur|≤8 s), filters remixes/covers/sped-up etc. (VERSION_RE) unless seed is one, genre-family filter via `discover.style {text}`, dedupe by id and `artist|title`, interleave SC/YT. Wave: `discover.wave {seeds (weighted likes/recent), heard, avoid, refresh:true, limit:15}` + `waveYouTube(8)`, interleaved. Fallback `looseRecs`. Skips (<20 s listened) recorded and excluded from seeds. Continuations registered: 'radio' (limit 20), 'my wave' (`loadWave(true)`), then core trending. Pref `musicSources` both/sc/yt (Interface tab) gates SC vs YT sources.

**Now-playing right panel** (nowplaying.js; prefs `npCover` large|shaped, `npAlign` left, `npGlow` true (false on Linux), `npGlowIntensity` 60, `npTint` true, `npShowNext`, `npPanel` full|cover, `npShowArtist`, `npShowCredits`, `npShowQueue`): restyles #right-panel into a scroller: cover full-width (Large: title 22px*fs 700 white over a bottom shade gradient; Shaped: 264px morphing M3 shape via clip-path, hold 4200ms morph 1200ms) + marquee titles (speed `clamp(6+dist/22, 8, 22)` s) + lyrics/up-next + cards (About the artist: banner 16/10, name, followers, Follow, 3-line bio; Credits: name/role, SOURCE badge, genre · year; Next in queue (only when lyrics on)). **Glow** canvas behind cover: two additive radial orbs coloured from the cover (bass bins 0–3 drive orb 1 radius `base·(0.62+0.3·E·(0.5+k))`, mids bins 5–23 drive orb 2 orbiting below), 30 fps, opacity .85. **Page tint**: 340px gradient of the cover colour (62%→36%→14%→0) at top of content pages.

**History** (library.js): a play is recorded on the first `play` after trackchange (no threshold) via `history.add {track}`; tabs Recently played / Most played; Clear history. List tool on likes/sc/local lists: search (90ms debounce, diacritic-folded) + sort (manual, added↓/↑, title, artist, duration, plays) persisted in `riff_lib_sort`.

## 2.10 Mini player window (features/mini.js, ui/mini.html)
- Opened by `system.mini {show, position: pref miniPos 'top-right'|'top-left'|'top-center'}` (playbar pill, key action `miniPlayer` (unbound), or auto on minimize when `miniOnMinimize`). Separate Tauri window, transparent background; design base **430x144**, content zoomed to fit (0.5–2).
- Layout: 124x124 disc box + side column (gap 14, padding 8px 10px). Disc: progress ring r=58 (dotted `rgba(255,255,255,.22)` dash 0 7 width 2.4, accent arc width 3); **record** mode = 92px light disc #f1f1f3 spinning 360°/9 s while playing with 62px round cover and 14px hole; **wavy** mode = 96px cover clipped to a 12-wave "cookie" (r 45 ± 3.2) rotating phase 0.12 rad/s, ring also wavy. Click = play/pause, hover shows 34px play/pause hint.
- Side: info card (bg rgba(22,22,25,.94), 1px rgba(255,255,255,.07) border, radius 11, title 14.5px 700, artist 11.5px #9a9aa2; like (liked #ff5c7a)/prev/next, hover-only Open noxx/close; drag region; dblclick focuses main); visualizer row 34px (time | 18px canvas | duration); 3px progress bar (5px hover) click-to-seek.
- Main→mini events: `mini-state {track{title,artist,artwork}, playing, time, duration, liked, theme{--bg,--fg,--dim,--accent,--on-accent}, cover, viz}` (on play/pause/seek/track/library + every ≥1 s), `mini-levels` = 48 bytes (bins 0..47 of the 128-FFT analyser) at ~30 Hz from a Worker timer. Mini→main `mini-cmd {action: hello|playPause|next|prev|like|seek{frac}|focusMain|close}`. Viz styles (pref `miniViz`): bars (48 bars, width 64%), wave, dots, off; lit left of progress; rise easing .55 / fall .18, idle level .06. Keys: Space, Esc.
- Native: a second GPUI window (borderless, always-on-top, transparent) sharing state directly — no IPC needed.

---------------------------------------------------------------------------------------------------
## 4. IPC: every invoke() / riff.call() / listen()
`riff.call(name, args)` = `invoke('feature', {name, args})` dispatched to `src-tauri/src/features/<module>.rs handle()` (app.js:3329). Core commands (src-tauri/src/lib.rs:528-551):
| command | args | used where | purpose |
|---|---|---|---|
| sc_status | – | app.js:1045,3047 | `{loggedIn, expired, username, avatar}` |
| sc_login | {force} | app.js:1010 | open SoundCloud sign-in window |
| sc_login_browser | – | app.js:1021 | bookmarklet flow in the user's browser |
| sc_use_token | {token} | app.js:1009,1033 | paste oauth_token |
| sc_logout | – | app.js:1044 | |
| search | {query, offset} | app.js:1233; discover.js:997,1011,1418 | SoundCloud search (50/page; URLs resolve) |
| trending | – | app.js:1223,2171; home.js:130 | trending tracks |
| sc_playlists | – | app.js:1075 | `[{id,title,trackCount,artwork}]` |
| sc_playlist_tracks | {id} | app.js:1498; home.js:272 | tracks |
| stream_url | {id, fresh?} | app.js:2101,2836; system.js:48; fx.js:991 | `{url, protocol, preset}` |
| sync_likes | – | app.js:1067 | `{added, removed, changed}`; also every 30 min in Rust |
| get_library | – | app.js:675; imports.js:605 | `{favorites, playlists:[{id,name,tracks}], syncedLikeIds}` |
| toggle_favorite | {track} | app.js:2016 | returns new liked bool (likes on SC too when signed in) |
| is_favorite | – | unused in UI | |
| playlist_create / _delete / _rename / _add / _remove | {name} / {id} / {id,name} / {id,track} / {id,trackId} | app.js:908-1542; imports.js:608 | local playlists (`playlist_add` returns false if already present) |
| log_js | {level, message} | app.js:8 | JS log → Rust log file |
| selftest_mode | – | app.js:3052; discord.js:15; updates.js:97 | `RIFF_SELFTEST=1` |
| plugin:opener\|open_url | {url} | nowplaying, imports, updates | open external URL |
Feature commands (riff.call):
- about.*: `info` (→{name,version,os,arch}), `log_tail {lines}`, `open_logs`.
- system.*: `settings`, `set {key,value}` (trayOnClose, mediaKeys, multiInstance, noGpu), `restart`, `global_keys {map}` (→{failed}), `keep_awake {on}`, `thumbbar {playing}`, `cache_size`, `clear_cache {audio,web}`, `memory`, `mini {show,position}`, `show_main`, `plugins_list/_import {paths}/_open_folder/_set {file,on}/_remove {file}/_disable_all`.
- audiocache.*: `list`, `get {id}`, `add {track}`, `remove {id}`, `set_limit {bytes}`, `clear`.
- downloads.*: `list`, `start {tracks, album}`, `cancel {id}`, `reveal {id}`, `remove {id}`, `get {id}`, `folder {path}`, `probe {id}`.
- localfiles.*: `list`, `add {folders?, files?}`, `rescan`, `remove {path}`, `reveal {path}`, `selftest`.
- youtube.*: `search {source:'youtube'|'ytmusic', query, offset}`, `prefetch {id}`, `resolve {id, fresh}` (→{url (local proxy http://127.0.0.1:<port>/yt/…), method, itag, ms}), `album_version {id,title,artist,duration}`, `album {id}`, `albums {query,limit}`, `related {id,limit}`, `trending_for {genres,limit}`, `tools`, `install`, `open {url}`.
- discover.*: `wave {seeds, heard, avoid?, refresh, limit}`, `radio {seed, played, avoid, limit}`, `style {text}` (→{families, edit}), `for_you {refresh}`, `system_playlist {urn}`, `artist {id,url,trackId,name,refresh?}`, `artist_tracks {id,next}`, `follow_state {id}`, `follow {id,on}`, `set {id}`, `search_extras {q,artists,albums}`, `trending_for {genres,limit}`.
- mixes.*: `list`, `get {id}`, `refresh {wait}`, `sources {value?}`.
- history.*: `list {limit?}`, `add {track}`, `remove {id}`, `clear`, `counts`, `top {limit}`.
- lyrics.*: `get`, `prefetch`, `save`, `translate`, `stats`, `clear_cache`, `clean`, `parse` (§7).
- themes.*: `list`, `setEnabled`, `remove`, `import {paths}`, `importRiff`, `riffAvailable`, `importMedia {path,kind}`, `clearMedia {kind}`.
- imports.*: `fetch {url}`, `run {job,name,items,target,prefer}`, `cancel {job}`, `alt {title,artist,duration}`, `spotify_status`, `spotify_login {clientId}`, `spotify_logout`, `spotify_web_status {check?}`, `spotify_web_login`, `spotify_web_logout`, `spotify_web_likes`, `spotify_library {likes,playlists}`.
- discord.*: `update {track:{title,artist,artwork,url,source,duration,position,paused}}`, `clear`, `status`, `setEnabled {enabled}`, `config`, `setConfig {config}`, `preview {track,config}`.
- updater.*: `check` (→{manual}), `install`. (updates.js also fetches GitHub `T4lk/noxx` releases/latest directly.)
Events (listen):
| event | payload | handler |
|---|---|---|
| sc-status | status obj | app.js:3030 |
| library-changed | {added, removed, changed} | app.js:3031 (toast "Likes synced · N new, M removed", badge) |
| global-shortcut | action id string | app.js:3010 |
| media-key | 'playpause'/'next'/'prev'/'stop'/'pause'/'play' (350 ms dedupe) | system.js:81 |
| sc-like-error | string | system.js:80 |
| youtube-tools | {status,percent,error,ytdlp} | system.js:166, youtube.js:175 |
| download-progress | job {id,track,state,done,total,error,path} | downloads.js:49,131 |
| audiocache-changed | – | cache.js:23 |
| localfiles-changed | – | localfiles.js:217 |
| tauri://drag-enter / drag-leave / drag-drop | {paths, position} | localfiles.js:245-247 |
| import-progress | {job,done,total,matched} | imports.js:26 |
| update-progress | {done,total} | updates.js:85 |
| discord-status | {enabled,connected,user,error,showing} | discord.js:50 |
| mixes:updated | – | home.js:140 |
| mini-cmd (mini→main), mini-state / mini-levels (main→mini) | §2.10 | mini.js / mini.html:217-218 |
**Stream resolver order** (index.html script order): downloads.js (`protocol:'file'`, convertFileSrc(path), preset 'downloaded') → cache.js ('file', 'cached', only if pref songCache) → localfiles.js ('file', 'local file') → youtube.js (`youtube.resolve` → 'progressive' via local proxy; YTDLP_MISSING opens tools modal) → system.js SoundCloud→YouTube fallback (calls stream_url itself; on errors matching /no playable stream|go+|subscription|preview|snippet|not available|geo|blocked|403|404/ uses `imports.alt` + `youtube.resolve`, toast "Not playable on SoundCloud, playing it from YouTube instead") → core `stream_url`.
**Audio cache**: pref `songCache` true, limit default 3 GB (0.5/1/3/5/10/20), a track is added via `audiocache.add` once played ≥ min(30 s, duration/2) while online; LRU eviction in Rust. **Offline mode** (offline.js): probe `https://www.gstatic.com/generate_204` (5 s timeout, every 20 s while offline); while offline, tracks not local/downloaded/cached are skipped ("you're offline and this song isn't downloaded"), top-bar "Offline" chip, toasts. **Downloads**: auto-download likes pref `autoLikes` false / `autoLikesMax` 250; per-track menu Download / Show in folder / Remove; playbar download pill with conic progress ring.

---------------------------------------------------------------------------------------------------
## 5. All settings by tab
Storage: `localStorage.prefs` JSON via `riff.pref/setPref` ("pref") or individual localStorage keys via `riff.load/store` ("ls"), or Rust-side ("rust").
**Interface**: UI scale 80–130 step 5 (pref uiScale 100) · Position of searchbar left/middle/right (pref searchPos 'middle') · [Search engine / compact / hide engine buttons — only if >1 provider; prefs compactEngine false, hideEngine false; ls `platform` 'soundcloud'] · No-Hand cursor (pref noHandCursor true) · Autoplay (pref autoplay true) · Recent searches (pref searchHistory true; ls searchHistory) · Resume where you left off (pref resumeSession true) · Docked layout (pref dockedShell true) · Side bar icons/normal/wide (pref railWidth 184, railWideWidth 320, railPins [], railSort 'recent'; ls railRecents) · Shaped cover in the bottom bar (ls m3Cover false) · Font scale 80–130 (theme) · Interface font · Corner radius 0–32 · Interface opacity · Text opacity · Music sources both/sc/yt (pref musicSources) · Now playing: cover Large/Shaped, alignment, tint pages, panel Full/Cover only, show up next / about artist / credits / next in queue, glow + intensity (np* prefs §2.5b) · Visualizer: show wave visualizer in bottom bar (ls barWave false), opacity 10–100 (ls vizOpacity 85), smoothness 0–95 (ls vizSmooth 70), sensitivity 30–300 (ls vizSens 100) · Karaoke: tvkViz true, tvkVizLyrics false · Mini player: Position (pref miniPos top-right), Cover record/wavy (miniCover), Visualizer bars/wave/dots/off (miniViz), Show when minimized (miniOnMinimize false), Open button · Performance mode (pref perfMode; default true on Linux WebKitGTK; look-noxx maps it to Rust `noGpu` + restart).
**Theme**: Theme mode Light/Dark/Auto(album) · Palette style · Accent color · Hue · Intensity · Brightness · Mesh gradient brightness + Configure · Highlight buttons · (look-noxx) Background and glass: Blur (pref noxxBlur 24), Card opacity (noxxGlass 84), Album glow (noxxGlow 60), Darken background (noxxDim 0) · Layout Minimal/Full (pref noxxLayout 'minimal'). Theme config in ls `riff_theme` (§8.1).
**Banners**: Enable banners · Track banners · Banner media · Banner fit · Banner blur · Banner opacity · Banner fade · Background media + Opacity + Blur · Cover background · Cover background brightness.
**Tracks**: Smooth preset transitions (ls fx.smooth true) · Save sound settings (ls fx.persist false) · Wavy progress bar (ls wavyProgress false) · Progress bar knob (ls progressKnob true) · Progress bar background (ls progressBg true) · Crossfade 0–12 s (ls crossfade 4) · Show artists in search (pref searchArtists true) · Show My files tab (pref showLocal true) · Lyrics: translation, language, auto-translate, animation easing, speed, word style, tightness (§7.7) · Devices: Pause when headphones disconnect (pref pauseOnUnplug true), Keep the screen awake while playing (pref keepAwake false, Windows) · Songs you don't want to hear (pref blocked list, Allow buttons).
**Integrations**: SoundCloud card (Sync likes / Reconnect / Disconnect; "Likes sync on launch and every 30 minutes") · YouTube: yt-dlp status + download, Album version of music videos (pref albumVersion true) · Discord (ls discord_rpc true; Rust config: statusShows song, line1 '{title}', line2 '{artist}', largeImage cover, largeText '{title}', smallLogo true, time progress, listenButton true, customLabel/Url '', showPaused false) · Spotify account · Import playlists (Spotify, YouTube, YouTube Music, SoundCloud, Apple Music).
**Storage**: Library summary card · Song cache (pref songCache true, cache size, Show/Clear) · Liked songs offline (pref autoLikes false, autoLikesMax 250) · Clear cache modal (Audio & Art / Web & App Data) · Required tools (yt-dlp) · Offline library · Music folder · Download folder.
**Advanced**: Albums in search (pref albums true) · Ambient light behind My Wave (pref homeAmbient true) · My Wave recommendations (pref myWave true) · Jump back in (pref jumpBack true) · Reduce motion (pref reduceMotion false) · Minimize to tray on close (rust trayOnClose true) · Capture media keys (rust mediaKeys true) · Allow multiple instances (rust multiInstance false) · Lyrics: online LRCLIB, karaoke, autoscroll, cache · Effects: mesh gradient, mesh follows intensity, mesh from cover, lower UI opacity for backgrounds, clip effects to panels, CSS editor.
**About**: app version row · Keyboard shortcuts · Copy diagnostics · Open logs folder · Memory (`system.memory` every 2 s) · Updates: Check now, auto-check (ls updates.auto true; 8 s after start, ≤ once/24 h).
**Custom themes** / **Plugins**: §8.4 / §8.5.
Not in Settings UI but persisted: ls `volume` 80, `shuffle` false, `repeat` 'off', `session`, `sessionAt`, `settingsCat`, `likes.src`, `newLikes`, `fx.*`, `lyrics.*`, `lyricsOffsets`, pref `lyricsOffset`, `discover.recent`, `dc.auto`, `np.colors`, `npNextFolded`, `riff_lib_sort`, pref `keys`, `globalKeys`, `home.*`.

---------------------------------------------------------------------------------------------------
## 6. Keyboard shortcuts (app.js:1714-1826, 2997-3010)
Rebindable (pref `keys` {actionId: [combo]}; system-wide pref `globalKeys` {actionId: combo} registered in Rust via `system.global_keys`, fire `global-shortcut` event). Combo format "Ctrl+Shift+M"; letters/digits by physical key code; Super shown as "Win". Not active while typing in inputs except actions marked typing.
| id | name | default |
|---|---|---|
| playPause | Play / Pause | Space |
| next | Next track | Ctrl+→ |
| prev | Previous track | Ctrl+← |
| seekFwd / seekBack | Seek ±5 s | → / ← |
| volUp / volDown | Volume ±5 | Ctrl+↑ / Ctrl+↓ |
| mute | Mute / Unmute | M |
| like | Like current song | L (note: lyrics.js also binds L to toggle lyrics) |
| shuffle | Shuffle | H |
| repeat | Repeat | R |
| search | Search | / or Ctrl+F |
| back / forward | Go back / forward | Alt+← / Alt+→ (work while typing) |
| showWindow | Show noxx | (global only, none) |
| miniPlayer | Mini player | none (mini.js) |
Other fixed keys: Esc closes menu/modal (and TV karaoke); F toggles TV karaoke (lyrics.js); mouse buttons 4/5 = back/forward; Ctrl+Shift+R = safe mode (disable custom themes/CSS/plugins). Shortcuts dialog: grid columns `1fr 150px 150px` (action | In noxx | System-wide), click a cell then press keys (Backspace clears, Esc cancels); system-wide requires a modifier or F-key/media key; conflicting binding moves from the other action; failures shown red (#e5484d border). Media keys: WebView mediaSession + Rust `media-key` events (pref mediaKeys) + Windows taskbar thumbbar prev/play/next (`system.thumbbar`).

---------------------------------------------------------------------------------------------------
## 9. Animations and special visuals
Motion tokens: `--ease` cubic-bezier(.2,0,0,1); look-noxx `--nx-ease` cubic-bezier(.2,.8,.2,1), `--nx-fast` 120ms, `--nx-med` 160ms. Spring for switches cubic-bezier(.34,1.56,.64,1). Everything ≤200ms except listed loops. All disabled/simplified under perf mode / reduce motion (reduce-motion = 180ms plain fades).
- View enter: opacity 0 + translateY 4px → 110ms ease-out; rows/cards cascade 6px, 110ms, 20ms stagger (max 4–5 steps) (style.css:838-857). Rail library rows slide in from −12px x, 120ms.
- Nav pill stretch-and-settle 90ms + 110ms (§2.4). Settings pane 200ms rise 6px. Menu 140ms scale .97. Modal pop 200ms (look-noxx 160ms), backdrop fade 150ms (120). Toast pop 200ms. Ripple 200ms. Button radius morph 200ms (pill 28→18 on hover; play button circle→16px radius while playing). Hover marquee on long playbar titles. Track-swap animation on track change: cover + text fade from translateX(10px) (cover scale .94), 200ms cubic-bezier(.2,.8,.2,1) (system.css:34-38).
- **Progress bar** (app.js:2392-2465): canvas 28px tall, pad 5.5px; remaining = dotted line (dash [0.1,6], width 3, alpha .4); played = solid line width 4 (+1 on hover) with shadowBlur 6 glow, alpha .95; optional **wavy** played part (pref wavyProgress, default off): sine wavelength 42px, amplitude ≤5px eased in over first 42px and pinched to 0 at both ends (env min(1,(x−pad)/10,(x_knob−x)/12)), phase += 3.5 rad/s while playing; knob circle radius 5.5 (+2.5 on hover/drag); displayed fraction eases toward target with rate 45/s (32 while dragging), knob growth 20/s. Runs in one shared loop with the cover at 30 fps (60 while hovering/dragging), stops when paused & settled.
- **Shaped cover** in playbar (opt-in ls m3Cover, app.js:2468-2592; shapes.js): 70px cover clipped to one of 25 Material 3 shapes (circle, squircle, soft square, rounded polygons 3–8, stars/sunny/burst, cookies 6/9/12, clovers, flower, trefoil, heart, soft 4-point star + 4 SVG scallops), each sampled to K=360 polar radii normalised to 160; hold 2000 ms then morph 1250 ms (easeInOutCubic) to a random shape not among the last 8; slow rotation 2π/36 s⁻¹ while playing; hover grows 16% and lifts 4px; drop shadow `#00000048` blur 10(+8); around it a progress ring gap 5px width 2.4: dotted remaining (alpha .4, dash 0.1/5.5) and solid played arc starting at 12 o'clock, 240 steps, drawn on a 120px canvas.
- **Album glow / cover background**: current cover pre-blurred into a 64px-wide canvas (blur 3.5, `saturate(1.2) brightness(.8)`), stretched to 130% of the window behind everything, opacity `--cover-bg-brightness` (.3) or under look-noxx `--nx-glow` (.6); two layers crossfade 200ms on track change (app.js:2702-2720).
- **Banners**: right panel and playlist hero use pre-blurred canvases (blur 3px, half-res, zoom 1.06, fade masks) (§2.6; hero fade [0,1],[.55,.45],[1,0]).
- **Blur glass cards** (look-noxx): panels `color-mix(surface 84%)` + `backdrop-filter: blur(24–28px) saturate(120%)` over the album glow; menus/modals opaque.
- **My Wave coverflow** + ambient blurred-cover glow (§2.5b). **Now-playing glow orbs** reacting to bass/mids, **page tint**. **Mesh gradient** background (§8.2).
- **Spinning record / wavy cover**: only in the mini player (record 9 s/rev; 12-wave cookie). TV karaoke: blurred cover backdrop + 28-bar visualizer.
- **Visualizers**: all read one AnalyserNode fftSize 128 (64 bins) smoothing 0.8 tapped at the graph output; playbar 60x24 12-bar viz (bins 0,2,…,22; 3px bars gap 2, radius 2, bottom aligned, 30 fps, extra smoothing `prev·s + min(255,v·sens)·(1−s)`, opacity vizOpacity); TV 28-bar; mini 48 levels; now-playing glow. Native: compute a 128-point FFT (or equivalent band energies) from the output PCM in the engine and publish ~30 Hz.
- Spinner 0.9 s; loading pulse 1 s; skeleton shimmer 1.4 s; lyrics loading pulse 1.2 s.
