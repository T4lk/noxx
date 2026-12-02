# noxx GPUI port: parity audit

Audited on `E:\noxx-gpui` branch `gpui` at `f5abfce` (2026-12-02). This audit only reads the code; nothing was built or run.
- Source of truth: the Tauri UI in the same repo (`ui/`, `src-tauri/`).
- GPUI port: `src/`, `crates/`.
- In progress elsewhere:
  - `E:\noxx-wt\anim` (`feat/anim`) adds UI transitions and a frame-rate setting (`FrameRate` pref, `motion.rs` rewrite).
  - `E:\noxx-wt\wavy` (`feat/wavy`, the wavy progress bar) is **already merged** into `gpui` (`f5abfce`), so it is audited as part of gpui.
- Status words:
  - `works`: I traced the pref from the settings row to the code that acts on it.
  - `stored-only`: the pref is saved and loaded, but nothing outside `settings.rs`/`model.rs`/`prefs_bridge.rs` (the load/save code) reads it.
  - `partial`: some of the behaviour is there.
  - `wrong`: the setting does something different from Tauri.
  - `missing`: there is no GPUI row and/or no pref.
  - "MISPLACED" in the notes means a different tab, group or order than Tauri.

## 1. Settings matrix

### 1.0 How Tauri builds its settings page (this decides the order)

- Tabs, in order (`ui/app.js:1863-1874`):
  1. Interface
  2. Theme
  3. Banners
  4. Tracks
  5. Integrations
  6. Storage
  7. Advanced
  8. About
  9. Custom themes
  10. Plugins
- The sound controls are **not** in Settings. They live in the floating Audio panel, opened from the player-bar sliders pill (`ui/features/fx.js:911-916`).
- Each tab is built from four sources, in this order (`renderSettingsPane`, `app.js:1988-2010`):
  1. The core `before` rows (`app.js:1879-1969`).
  2. The feature blocks, in the order they registered. Feature scripts register in `index.html` script order (`ui/index.html:117-136`). `themes.js` (loaded at `index.html:26`) and `nowplaying.js` register later, on `DOMContentLoaded` (`themes.js:1455-1457`, `nowplaying.js:601-602`), so their blocks land after every other feature block. The tie-break between those two (themes first, then nowplaying) is my reading of the code; I did not run it.
  3. The core `after` rows.
  4. Rows with `data-th-needs`/`needs:` are greyed out while their parent switch is off (`themes.js:1076-1086`, `lyrics.js:1014-1019`). **GPUI has no dependent-row disabling anywhere** (`settings.rs:101-115` has no disabled state).
- GPUI tabs (`src/ui/settings.rs:17-28`):
  1. Interface
  2. Theme
  3. Banners
  4. Tracks
  5. **Sound** (new)
  6. Integrations
  7. Storage
  8. Advanced
  9. About
  10. Custom themes
  - **Plugins** is missing.
- Settings search: neither app has one.
- Remembered tab: Tauri saves it in `settingsCat` (`app.js:1876`, `:1981`). GPUI keeps `settings_tab` in memory only (`settings.rs:193-210`), so it is lost on restart.

### 1.1 "The album thing": where the album controls are

There are six album-related controls. All six exist in GPUI, but they are spread over four tabs and there is no search. They were also regrouped: Tauri's own descriptions point to "Banners > Cover background", and in GPUI that row sits in a group renamed "Background". Two of the effects also look different (see section 2):

| Control | Tauri | GPUI |
|---|---|---|
| **Album glow** (how bright the cover colour is behind the app) | Theme › Background and glass › "Album glow", the 3rd slider (`look-noxx.js:113`, pref `noxxGlow`) | Theme › Background and glass › "Album glow" (`settings.rs:555-566`). Works (`glow.rs:306`), but the bake geometry is wrong (§2.12) |
| **Cover background** (turns the album glow on or off, plus its brightness) | Banners › the one group, rows 11-12: "Cover background" + "Cover background brightness" (`themes.js:1085-1086`) | Banners › **"Background"** group (renamed), rows 4-5 (`settings.rs:669-681`). The description now says "The album glow behind the app." Works (`glow.rs:305-306`) |
| **Glow behind the now playing cover** + intensity | Interface › visualizer group, last two rows (`nowplaying.js:565-566`, appended at `:568-570`) | Interface › **"Now playing"** group (`settings.rs:368-369`). MISPLACED. Partial: a static blurred cover instead of audio-reactive orbs, and nothing in the right rail (§2.5) |
| **Albums** in search | Advanced › last group, row 1 (`app.js:1944`) | Advanced › **first** group "Home and search", "Albums in search" (`settings.rs:932`). Works (`search.rs:53`) |
| **Album version of music videos** | Integrations › YouTube (`youtube.js:210`) | Integrations › YouTube (`integrations.rs:171-181`). Works (`crates/noxx-core/src/features/youtube.rs:1021`) |
| **Theme mode "Auto (album)"** | Theme › row 1 (`themes.js:1056`) | Theme › Colours › Theme mode (`settings.rs:455-463`). Works (`mod.rs:796-824`) |

Album **pages** (`Route::Album`, `src/ui/mod.rs:79`) exist; this audit did not check how you reach them.

### 1.2 Interface tab (Tauri order)

| # | Tauri tab › section › label | key | what it does (Tauri) | GPUI location | status | evidence / notes |
|---|---|---|---|---|---|---|
| 1 | Interface › core › UI scale | `uiScale` | zoom 80–130 % on a 0.9 base (`app.js:1883`, `:1666-1675`) | Interface › Layout | works | `mod.rs:807,830`. Whether GPUI keeps the 0.9 base factor is unverified |
| 2 | Interface › core › Position of searchbar | `searchPos` | left/middle/right (`app.js:1885`) | Interface › Layout (segmented) | works | `chrome.rs:100,383` |
| 3 | Interface › core › Search engine | ls `platform` | default search source (`app.js:1887`) | — | missing | Only a source chip in the search box (`chrome.rs:159`). It is not saved; it resets to SoundCloud every launch (`app_state.rs:262`) |
| 4 | Interface › core › Compact engine buttons | `compactEngine` | icon-only engine buttons (`app.js:1888`, `:1686`) | — | missing | no pref, no row |
| 5 | Interface › core › Hide engine buttons | `hideEngine` | hides the engine buttons (`app.js:1889`) | — | missing | no pref, no row |
| 6 | Interface › core › No-Hand cursor | `noHandCursor` | arrow cursor everywhere (`app.js:1890`) | Interface › Layout | works | `mod.rs:1009` |
| 7 | Interface › core › Autoplay | `autoplay` | continue with similar songs (`app.js:1891`, `:2156`) | Interface › **Playback** | works | `app_state.rs:993`. MISPLACED (group) |
| 8 | Interface › core › Recent searches | `searchHistory` | history under the search box; turning it off clears it (`app.js:1892`) | Interface › Playback | works | `chrome.rs:379`, `app_state.rs:431`. Clear-on-off is unverified. MISPLACED |
| 9 | Interface › core › Resume where you left off | `resumeSession` | restore the queue paused (`app.js:1893`) | Interface › Playback | works | `prefs_bridge.rs:921,1021,1059`. MISPLACED |
| 10 | Interface › core › Docked layout | `dockedShell` | rail and player bar flush with the window edges (`app.js:1894`) | — | missing | The field exists (`model.rs:704`) but there is no row and no reader (stored-only) |
| 11 | Interface › core › Side bar | `railWidth` | icons / normal / Your Library (`app.js:1895`) | Interface › Layout | works | `chrome.rs:471-554`, `mod.rs:904-908` |
| 12 | Interface › core › Shaped cover in the bottom bar | ls `m3Cover` | morphing shape + progress ring (`app.js:1897`, `:2493`) | Interface › Layout | works | `covers.rs:169`, `playbar.rs:293`. The visuals are wrong (§2.2) |
| 13 | Interface › (discover) › Music sources | `musicSources` | where radio, My Wave and mixes find songs; toast + My Wave refill (`discover.js:1272-1283`) | Interface › Playback | works | `core_backend.rs:430-497`. MISPLACED. Whether the toast and My Wave refill happen is unverified |
| 14 | Interface › Karaoke › Visualizer in full karaoke mode | `lyrics.tvkViz` | TV visualizer when a song has no lyrics (`lyrics.js:1028`) | Interface › Visualizer and karaoke | works | `covers.rs:590` |
| 15 | Interface › Karaoke › Visualizer with lyrics | `lyrics.tvkVizLyrics` | TV visualizer with lyrics too (`lyrics.js:1029`) | same | works | `covers.rs:590` |
| 16 | Interface › visualizer › Show wave visualizer in bottom bar | ls `barWave` | 12-bar player-bar viz (`playbar.js:149`) | Interface › Visualizer and karaoke | works | `covers.rs:544`. Section 2.6 has the paused behaviour |
| 17 | Interface › visualizer › Visualizer opacity | ls `vizOpacity` | TV karaoke viz opacity (`playbar.js:150`) | same | works | `covers.rs:593` |
| 18 | Interface › visualizer › Visualizer smoothness | ls `vizSmooth` | bar smoothing (`playbar.js:151`) | same | works | `covers.rs:105` |
| 19 | Interface › visualizer › Visualizer sensitivity | ls `vizSens` | bar height gain (`playbar.js:152`) | same | works | `covers.rs:105` |
| 20 | Interface › visualizer › Glow behind the now playing cover | `npGlow` | audio-reactive two-orb glow in the right panel and NP (`nowplaying.js:565`, `:454-536`) | Interface › **Now playing** | partial | `nowplaying.rs:39`: a static blurred cover, page only, no right rail. MISPLACED |
| 21 | Interface › visualizer › Glow intensity | `npGlowIntensity` | orb size and alpha, step 5, Reset (`nowplaying.js:566`) | Interface › Now playing | partial | `nowplaying.rs:55` only scales the opacity. MISPLACED |
| 22 | Interface › Mini player › Position | `miniPos` | top-left/center/right (`mini.js:131`) | Interface › Mini player | works | `mini.rs:165,261` |
| 23 | Interface › Mini player › Cover | `miniCover` | record / wavy shape (`mini.js:132`) | same | works | `mini.rs:349`. The visuals are wrong (§2.10) |
| 24 | Interface › Mini player › Visualizer | `miniViz` | bars/wave/dots/off (`mini.js:133`) | same | works | `mini.rs:350`. The wave is wrong (§2.0-B) |
| 25 | Interface › Mini player › Show when noxx is minimized | `miniOnMinimize` | auto open/close (`mini.js:134`) | same | works | `mini.rs:115` |
| 26 | Interface › Mini player › Open the mini player | — | button (`mini.js:135`) | — | missing | There is a player-bar button (`playbar.rs:415`) but no settings row |
| 27 | Interface › Appearance › Font scale | theme `fontScale` | text scale (`themes.js:1043`) | Interface › Text and shape | works | `mod.rs:808,831` |
| 28 | Interface › Appearance › Interface font | theme `font` | Google Sans / SF Pro / System (`themes.js:1044`) | — | missing | Always Inter (`main.rs:64`) |
| 29 | Interface › Appearance › Corner radius | theme `radius` | 0–32 (`themes.js:1045`) | Interface › Text and shape | works | `theme.rs:234`, `widgets.rs:100-102` |
| 30 | Interface › Appearance › Interface opacity | theme `uiAlpha` | panel alpha 20–100 + Reset (`themes.js:1046`) | Interface › Text and shape | **stored-only** | No reader outside load/save; `sync_look` does not use it (`mod.rs:796-840`) |
| 31 | Interface › Appearance › Text opacity | theme `textAlpha` | text alpha 1–100 + Reset (`themes.js:1047`) | same | **stored-only** | No reader |
| 32 | Interface › NP › Now playing cover | `npCover` | Large (title on the cover) / Shaped (`nowplaying.js:553`) | Interface › Now playing | works | `nowplaying.rs:32`, `right.rs:140`. The Large overlay is wrong (§2.3) |
| 33 | Interface › NP › Now playing alignment | `npAlign` | left/centre (`nowplaying.js:555`) | — | missing | no pref |
| 34 | Interface › NP › Tint pages with the cover colour | `npTint` | colour wash on playlist, mix and artist pages (`nowplaying.js:556`) | Interface › Now playing | **stored-only** | `np_tint` is only read in `prefs_bridge.rs:552` |
| 35 | Interface › NP › Now playing panel | `npPanel` | Full / Cover only (`nowplaying.js:557`) | — | missing | no pref |
| 36 | Interface › NP › Show up next in the panel | `npShowNext` | (`nowplaying.js:559`) | Interface › Now playing | works | `right.rs:224` |
| 37 | Interface › NP › Show About the artist | `npShowArtist` | (`nowplaying.js:560`) | same | works | `nowplaying.rs:388,563` |
| 38 | Interface › NP › Show credits | `npShowCredits` | (`nowplaying.js:561`) | same | works | `nowplaying.rs:448,565` |
| 39 | Interface › NP › Show next in queue | `npShowQueue` | your next queued song while lyrics are open (`nowplaying.js:562`) | — | missing | no pref |
| 40 | Interface › core after › Performance mode | `perfMode` | no visualizers, gradient or blur; **30 fps cap; GPU off + restart prompt** (`app.js:1902`, `look-noxx.js:126-150`) | Interface › Performance | partial | `covers.rs:167,544,590`, `glow.rs:306-315` only switch effects off. No fps cap, no GPU or restart path |

Tauri's Interface tab is one long list in this order: core group → Music sources → Karaoke → visualizer + glow → Mini player → Appearance → NP group → Performance.

GPUI regroups it: Layout → Text and shape → Playback → Now playing → Visualizer and karaoke → Mini player → Performance (`settings.rs:409-417`). The regrouping is tidier (switcher-like), but rows 7-9, 13, 20 and 21 moved.

### 1.3 Theme tab

| # | Tauri tab › section › label | key | what it does | GPUI location | status | evidence / notes |
|---|---|---|---|---|---|---|
| 41 | Theme › Background and glass › Blur | `noxxBlur` | blur behind the cards (`look-noxx.js:113`) | Theme › Background and glass | works | `glow.rs:313,424` |
| 42 | Theme › Background and glass › Card opacity | `noxxGlass` | card alpha (`look-noxx.js:113`) | same | works | `mod.rs:810,835` |
| 43 | Theme › Background and glass › **Album glow** | `noxxGlow` | glow brightness (`look-noxx.js:113`) | same | works | `glow.rs:306`. The look is wrong (§2.12) |
| 44 | Theme › Background and glass › Darken background | `noxxDim` | dark layer (`look-noxx.js:113`) | same | works | `glow.rs:314` |
| 45 | Theme › Layout | `noxxLayout` | Minimal / Full (`look-noxx.js:156-167`) | Theme › (untitled group, **last**) | works | `chrome.rs:313,455`, `library.rs:63-79`. MISPLACED order: Tauri has it 2nd, before the colour group |
| 46 | Theme › Theme mode | theme `mode` | light/dark/auto (album) (`themes.js:1056`) | Theme › Colours | works | `mod.rs:796-824` |
| 47 | Theme › Palette style | theme `style` | 5 styles + colour dots preview (`themes.js:1057`) | Theme › Colours (dropdown) | works | `mod.rs:806,826`. The dots preview is missing |
| 48 | Theme › Accent color | theme `accent` | 7 swatches + **custom colour picker** (`themes.js:1058-1060`) | Theme › Colours | partial | Swatches only (`settings.rs:423-452`); no custom picker |
| 49 | Theme › Hue | (accent) | hue strip (`themes.js:1061`) | Theme › Colours | works | `settings.rs:483-513`. A plain slider, not the rainbow track |
| 50 | Theme › Intensity | theme `intensity` | (`themes.js:1062`), greyed out in auto mode | Theme › Colours | works | `mod.rs:804,812` |
| 51 | Theme › Brightness | theme `brightness` | (`themes.js:1063`) | Theme › Colours | works | `mod.rs:805,822` |
| 52 | Theme › Mesh gradient brightness | theme `meshBrightness` | mesh alpha, plus a **Configure** button (`themes.js:1064`) | — | missing | no pref |
| 53 | Theme › Mesh › Configure modal: points 1/2 (drag), Speed, Blur, Reset | theme `meshCfg` | (`themes.js:1104-1139`) | — | missing | no prefs (`model.rs:751-753`) |
| 54 | Theme › Highlight buttons | theme `highlight` | accent fill on each screen's main button (`themes.js:1065`) | Theme › Colours | **stored-only** | No reader (the `highlight` hits in `lyrics_view.rs:485` and `overlay.rs:266` are unrelated) |

### 1.4 Banners tab (Tauri: one group; GPUI splits it into "Banners" + "Background")

| # | label | key | what it does | GPUI | status | evidence / notes |
|---|---|---|---|---|---|---|
| 55 | Enable banners | theme `banners` | art banners in NP **and playlist heroes** (`themes.js:1075`, `style.css:82,251`) | Banners › Banners | partial | `nowplaying.rs:38`, `right.rs:191`. I found no playlist-hero banner (unverified) |
| 56 | Track banners | theme `trackBanners` | right-panel banner (`themes.js:1076`; greyed out when banners are off) | same | works | `right.rs:191` |
| 57 | Banner media (Choose file / Reset to track art) | theme `bannerMedia` | image **or video** (`themes.js:1077`, `:54`) | same | partial | Image only (`settings.rs:597-653`, `glow.rs:419`) |
| 58 | Banner fit | theme `bannerFit` | fit/zoom/stretch (`themes.js:1078`) | same (segmented) | partial | Right panel only (`right.rs:196`); the NP banner is hard-coded to Cover (`nowplaying.rs:41-46`) |
| 59 | Banner blur | theme `bannerBlur` | 0–12 (`themes.js:1079`) | same | works | `glow.rs:420,519` |
| 60 | Banner opacity | theme `bannerOpacity` | 20–100 step 5 (`themes.js:1080`) | same | partial | Right panel only (`right.rs:196`); NP uses a fixed 0.35 (`nowplaying.rs:44`) |
| 61 | Banner fade | theme `bannerFade` | 20–100 (`themes.js:1081`) | same | works | `right.rs:195`, `glow.rs:421`. The fade curve differs (§2.12) |
| 62 | Background media (Choose / Remove) | theme `bgMedia` | image **or video** behind the app (`themes.js:1082`) | Banners › Background | partial | Image only (`glow.rs:308,423`) |
| 63 | Opacity | theme `bgOpacity` | (`themes.js:1083`, needs bgMedia) | same | works | `glow.rs:307` |
| 64 | Blur | theme `bgBlur` | (`themes.js:1084`, needs bgMedia) | same | works | `glow.rs:423-424` |
| 65 | **Cover background** | theme `coverBg` | album glow on/off (`themes.js:1085`) | Banners › Background | works | `glow.rs:305` |
| 66 | **Cover background brightness** | theme `coverBgBrightness` | (`themes.js:1086`) | same | works | `glow.rs:306` |

### 1.5 Tracks tab

| # | Tauri section › label | key | what it does | GPUI | status | evidence / notes |
|---|---|---|---|---|---|---|
| 67 | core › Show artists in search (SoundCloud) | `searchArtists` | (`app.js:1909`) | Tracks › **Lists** | works | `search.rs:54` |
| 68 | core › Show My files tab | `showLocal` | (`app.js:1910`) | Tracks › Lists | works | `chrome.rs:455`, `library.rs:79` |
| 69 | playback group › Smooth preset transitions | ls `fx.smooth` | 400 ms preset blend (`fx.js:935`) | Tracks › Lists | works | `app_state.rs:833-853`. MISPLACED (in "Lists") |
| 70 | playback group › Save sound settings | ls `fx.persist` | restore the sound settings on start (`fx.js:936`) | Tracks › Lists | works | `prefs_bridge.rs:331-347`. MISPLACED |
| 71 | playback group › Wavy progress bar | ls `wavyProgress` | (`playbar.js:160`) | Tracks › Progress bar and crossfade (**first group**) | works | `playbar.rs:71`. Visual differences in §2.7. MISPLACED order |
| 72 | playback group › Progress bar knob | ls `progressKnob` | (`playbar.js:161`) | same | partial | `playbar.rs:69`. The knob still shows on hover when this is off (`playbar.rs:123`); Tauri never shows it |
| 73 | playback group › Progress bar background | ls `progressBg` | (`playbar.js:162`) | same | works | `playbar.rs:70` |
| 74 | playback group › Crossfade | ls `crossfade` | 0–12 s (`playbar.js:163`) | same + **duplicate in Sound** (`sound.rs:177`) | works | `prefs_bridge.rs:799-800` sets it on the engine |
| 75 | Songs you don't want to hear (list + Allow) | `blocked` | (`discover.js:1287-1308`) | Tracks › Songs you don't want to hear (last) | works | `app_state.rs:809-818,982`. MISPLACED order |
| 76 | Lyrics › Lyrics translation | `lyrics.tr` | (`lyrics.js:1013`) | Tracks › Lyrics | works | `app_state.rs:560`, `lyrics_view.rs:305` |
| 77 | Lyrics › Translation language | `lyrics.trLang` | **129** languages with search; greyed out when translation is off (`lyrics.js:54-183`, `:1014`) | same | partial | 10 languages, no search (`settings.rs:711-736`) |
| 78 | Lyrics › Auto-translate | `lyrics.trAuto` | (`lyrics.js:1015`) | same | works | `app_state.rs:560` |
| 79 | Lyrics › Lyrics animation | `lyrics.ease` | 7 easing curves for the line motion (`lyrics.js:33-41`, `:1016`) | same | **stored-only** | `lyrics_ease` has no reader (§2.9) |
| 80 | Lyrics › Lyrics animation speed | `lyrics.speed` | 0.5–2.5 (`lyrics.js:1017`) | same | works | `lyrics_view.rs:166` (the scroll approach, not a timed curve; §2.9) |
| 81 | Lyrics › Word mode style | `lyrics.wordStyle` | gradient/words (`lyrics.js:1018`) | same | works | `lyrics_view.rs:137`. The Words colours differ (§2.9) |
| 82 | Lyrics › Gradient tightness | `lyrics.tight` | 2–24 % soft edge, step 2 (`lyrics.js:1019`) | same | partial | `lyrics_view.rs:138`: the edge is tight/2 **characters**, not a % gradient; step 1 |
| 83 | Devices › Pause when headphones disconnect | `pauseOnUnplug` | (`devices.js:61`, `:11-40`) | Tracks › Devices | **stored-only** | No reader in `src/` or noxx-core (only `crates/noxx-core/src/prefs.rs:506,600` serde) |
| 84 | Devices › Keep the screen awake while playing | `keepAwake` | (`devices.js:62`) | same | works | `os.rs:232-235`, `system/mod.rs:252,285` |

Tauri Tracks order: core (67-68) → playback group (69-74) → blocked songs (75) → Lyrics (76-82) → Devices (83-84).

GPUI order: Progress bar and crossfade → Lists (67, 68, 69, 70) → Lyrics → Devices → Blocked (`settings.rs:819-825`).

### 1.6 Integrations tab

| # | Tauri section › label | key | what it does | GPUI | status | evidence / notes |
|---|---|---|---|---|---|---|
| 85 | SoundCloud card: Connect / Sync likes / Reconnect / Disconnect | session | (`app.js:1915-1931`) | Integrations › SoundCloud | works | `integrations.rs:57-85` |
| 86 | Discord › Discord Rich Presence (switch + status dot) | discord.json `enabled` | (`discord.js:76-96`) | Integrations › Discord (**4th**) | works | `prefs_bridge.rs:804-811`. MISPLACED order (Tauri has it 2nd) |
| 87 | Customize › Preview (profile mock-up) | — | (`discord.js:143-144`, `:164`) | — | missing | |
| 88 | Customize › Listening to… | discord `statusShows` | (`discord.js:165`) | Customize Discord status (segmented) | works | `integrations.rs:200-203` |
| 89 | Customize › Top line | `line1` | (`discord.js:166`) | same (Edit → modal) | works | `integrations.rs:263-286`. A modal instead of an inline input |
| 90 | Customize › Second line | `line2` | (`discord.js:167`) | same | works | same |
| 91 | Customize › Big image | `largeImage` | (`discord.js:168`) | same | works | `integrations.rs:206-209` |
| 92 | Customize › Image hover text | `largeText` | (`discord.js:169`) | same | works | |
| 93 | Customize › noxx logo on the cover | `smallLogo` | (`discord.js:170`) | same | works | `integrations.rs:211` |
| 94 | Customize › Time | `time` | (`discord.js:171`) | same | works | `integrations.rs:212-215` |
| 95 | Customize › Listen button | `listenButton` | (`discord.js:172`) | same | works | |
| 96 | Customize › Extra button text | `customLabel` | (`discord.js:173`) | same | works | |
| 97 | Customize › Extra button link | `customUrl` | (`discord.js:174`) | same | works | |
| 98 | Customize › Show while paused | `showPaused` | (`discord.js:175`) | same | works | |
| 99 | Customize › Reset | — | (`discord.js:176`) | same | works | `integrations.rs:234-241` |
| 100 | YouTube card (yt-dlp status, Download) | — | (`youtube.js:203-209`) | Integrations › YouTube (3rd) | works | `integrations.rs:150-170`. Also covers Tauri's Storage › Required tools (#113) |
| 101 | YouTube › Album version of music videos | `albumVersion` | (`youtube.js:210`) | same | works | `crates/noxx-core/src/features/youtube.rs:1021,1127` |
| 102 | Spotify account (Sign in / Sign out) | spotify web session | (`imports.js:549-568`) | Integrations › Spotify account (**2nd**) | works | `integrations.rs:95-142`. MISPLACED order |
| 103 | Import playlists: Spotify / YouTube / YouTube Music / SoundCloud / Apple Music | — | each opens its own flow: the Spotify and Apple modals, or the link modal with the platform preselected (`imports.js:570-584`) | Integrations › Import playlists | partial | All five call the same `Cmd::ImportPlaylist` modal (`integrations.rs:302-310`, `mod.rs:521`) |

Tauri order: SoundCloud → Discord → Customize → YouTube → Spotify account → Import.

GPUI order: SoundCloud → Spotify → YouTube → Discord → Customize → Import (`integrations.rs:323-330`).

### 1.7 Storage tab

| # | Tauri section › label | key | what it does | GPUI | status | evidence / notes |
|---|---|---|---|---|---|---|
| 104 | Library card (liked · playlists) | — | (`app.js:1935-1937`) | Storage › Library | works | `settings.rs:830-856` |
| 105 | Liked songs offline › Keep liked songs downloaded | `autoLikes` | background download of new likes (`downloads.js:149`) | Storage › Cache and offline ("Liked songs offline") | **stored-only** | No reader (only the serde in `crates/noxx-core/src/prefs.rs:511,603`) |
| 106 | Liked songs offline › How many | `autoLikesMax` | select: Newest 100/250/500/All (`downloads.js:102`, `:150`) | same | **stored-only** + wrong control | A slider 50–2000 (`settings.rs:871-882`) with no "All"; no reader |
| 107 | Liked songs offline › Status | — | (`downloads.js:152`) | — | missing | |
| 108 | Song cache › Keep songs you play | `songCache` | (`cache.js:80`) | Storage › Cache and offline | works | `core_player.rs:561,579` |
| 109 | Song cache › Cache size | core limit | 500 MB…20 GB (`cache.js:81`) | same (segmented) | works | `prefs_bridge.rs:812-819` |
| 110 | Song cache › Cached songs: **Show** / **Clear** (with a confirm) | — | Show opens the cached-songs view; Clear deletes the song cache only (`cache.js:83-91`) | "Clear cache" row | **wrong** | `prefs_bridge.rs:1149-1157` clears the song cache **and** the web/app cache with no confirm. "Show" and the cached view are missing |
| 111 | Storage › Clear cache (modal: Audio & Art / Web & App Data checkboxes, sizes) | — | (`system.js:139-166`, `:181`) | merged into #110 | wrong | see #110 |
| 112 | Storage › Required tools (yt-dlp) | — | (`system.js:182`) | Integrations › YouTube | works | MISPLACED (`integrations.rs:150-170`) |
| 113 | Storage › Offline library (count, Clear) | — | (`system.js:183`) | — | missing | The summary line shows the downloaded count but there is no Clear |
| 114 | Storage › Music folder (Manage / Add) | localfiles | (`system.js:184`) | Storage › Folders (per-folder ×, Add, Rescan) | works | `settings.rs:884-909` |
| 115 | Storage › Download folder (Reset / Open / Change) | downloads folder | (`system.js:185-186`) | Storage › Folders | partial | No "Open" (`settings.rs:910-922`) |

### 1.8 Advanced tab

| # | Tauri section › label | key | what it does | GPUI | status | evidence / notes |
|---|---|---|---|---|---|---|
| 116 | Lyrics › Online lyrics lookup | `lyrics.online` | LRCLIB (`lyrics.js:1038`) | Advanced › Lyrics (3rd) | works | `core_backend.rs:478` |
| 117 | Lyrics › Karaoke word highlighting | `lyrics.karaoke` | (`lyrics.js:1039`) | same ("Karaoke sweep") | works | `lyrics_view.rs:136` |
| 118 | Lyrics › Auto-scroll synced lyrics | `lyrics.autoscroll` | (`lyrics.js:1040`) | same | works | `lyrics_view.rs:139` |
| 119 | Lyrics › Lyrics cache (count, KB, Clear cache) | — | (`lyrics.js:1042-1057`) | — | missing | |
| 120 | Advanced › Minimize to tray on close | settings `trayOnClose` | (`system.js:96`) | Advanced › System | works | `main.rs:134` |
| 121 | Advanced › Capture media keys (Windows) | settings `mediaKeys` | (`system.js:97`) | same | works | `os.rs:266` |
| 122 | Advanced › Allow multiple instances | settings `multiInstance` | applies after restart + toast (`system.js:98`, `:109`) | same | works | `system/paths.rs:116,148`. The toast is unverified |
| 123 | Effects › Background mesh gradient | theme `mesh` | (`themes.js:1096`) | Advanced › Effects | works | `glow.rs:308,566-604`. No float animation (§2.12) |
| 124 | Effects › Mesh follows theme intensity | theme `meshFollow` | (`themes.js:1097`) | same | works | `glow.rs:575` |
| 125 | Effects › Mesh color from current cover | theme `meshCover` | (`themes.js:1098`) | same | works | `glow.rs:575` |
| 126 | Effects › Lower interface opacity for backgrounds | theme `uiAlphaAuto` | sets UI opacity to 50 % when a background is added (`themes.js:1099`) | same | **stored-only** | No reader (and `uiAlpha` itself is stored-only, #30) |
| 127 | Effects › Clip effects to panels | theme `clipFx` | (`themes.js:1100`) | same | **stored-only** | No reader |
| 128 | Effects › CSS editor | ls user CSS | (`themes.js:1101`) | — | missing | By design: native UI (`settings.rs:1016-1027`) |
| 129 | core after › Albums | `albums` | albums in search (`app.js:1944`) | Advanced › Home and search (**1st**) | works | `search.rs:53`. MISPLACED order |
| 130 | core after › Ambient light behind My Wave | `homeAmbient` | (`app.js:1945`) | same | works | `discover.rs:270` |
| 131 | core after › My Wave recommendations | `myWave` | (`app.js:1946`) | same | works | `discover.rs:40` |
| 132 | core after › Jump back in | `jumpBack` | (`app.js:1947`) | same | works | `home.rs:297,446` |
| 133 | core after › Reduce motion | `reduceMotion` | (`app.js:1948`) | same | works | `mod.rs:815,838`, `covers.rs:167`. It also freezes the bar cover, which Tauri does not (§2.1) |

Tauri Advanced order: Lyrics → Advanced (tray / keys / instances) → Effects → core group (albums … reduce motion).

GPUI order: Home and search → System → Lyrics → Effects (`settings.rs:955-960`).

### 1.9 About, Custom themes, Plugins

| # | label | what it does | GPUI | status | evidence / notes |
|---|---|---|---|---|---|
| 134 | About › app + version | (`app.js:1954-1957`) | About › About | works | `settings.rs:972` |
| 135 | About › Keyboard shortcuts (modal: in-app + system-wide, record, Reset all) | prefs `keys`, `globalKeys` (`app.js:1758-1820`) | About › About | works | `Cmd::ShowShortcuts`, `overlay.rs:651`, `os.rs:322-324` |
| 136 | About › Copy diagnostics | version, WebView, status, library, prefs, **40-line log tail** (`app.js:1823-1850`) | About › About | partial | One line: version, OS, sound summary (`settings.rs:965-984`) |
| 137 | About › Open logs folder | (`app.js:1960`) | — | missing | |
| 138 | About › Memory (total + parts, live) | (`system.js:218-232`) | — | missing | |
| 139 | About › Updates switch (check on start) | ls `updates.auto` (`updates.js:110-115`) | About › Updates | **stored-only** | `updates_auto` has no reader; nothing checks at startup (`check_update` is only called from `settings.rs:1008`) |
| 140 | About › Check now | (`updates.js:116-126`) | About › Updates | works | `prefs_bridge.rs:1306` |
| 141 | Custom themes › Add / Import existing / list / enable / remove | (`themes.js:1229-1240`) | Custom themes (placeholder) | missing | `settings.rs:1016-1027` |
| 142 | Plugins tab (folder, reload, add, per-plugin switch, delete) | (`system.js:343-378`) | — | missing | Intentional (`docs/port/ui.md:355`) |

### 1.10 Sound controls (Tauri: floating Audio panel from the player-bar pill; GPUI: Settings › Sound)

The whole panel is MISPLACED:
- Tauri opens a floating card anchored to the pill, with 6 icon tabs: Enhancer, Speed & Pitch, Audio FX, Equalizer, Sleep, Presets (`fx.js:543-547`, `:651-718`, `:888-910`).
- GPUI's pill navigates to a Settings tab instead (`playbar.rs:396-402`).

| # | Tauri tab › label | state key (ls `fx.*`) | GPUI (Settings › Sound) | status | evidence / notes |
|---|---|---|---|---|---|
| 143 | Sleep › 15/30/45/60 min, End of track, Turn off (4 s fade) | runtime | Sleep group | works | `sound.rs:196-218` |
| 144 | Enhancer › High Quality (BETA) | `fx.hqOn` | Enhancer | works | `sound.rs:151`, `app_state.rs:838` |
| 145 | Enhancer › Enhancement engine (dropdown) | `fx.hq.engine` | Enhancer (segmented) | works | `sound.rs:152` |
| 146-148 | Enhancer › Vocal Clarity / High-End Air / Bass Depth (−50..50) | `fx.hq.*` | Enhancer › Vocal / Air / Bass | works | `sound.rs:153-155` |
| 149 | Enhancer › Normalize volume | `fx.norm` | Speed and pitch group | works | `sound.rs:135`. MISPLACED group (Tauri: Enhancer tab) |
| 150-152 | Speed & Pitch › Speed / Speed (pitch) / Pitch | `fx.audio` | Speed and pitch | works | `sound.rs:89,105,120` |
| 153 | Speed & Pitch › **Volume gain** 0–200 % | `fx.audio.volume` | — | missing | No field in `SoundPrefs` (`model.rs:439-464`) |
| 154-156 | Audio FX › Reverb / Distortion / Echo | `fx.audio` | Audio effects | works | `sound.rs:161-163` |
| 157-159 | Equalizer › Low / Mid / High (step 1) | `fx.audio.eq` | Tone (step 0.5) | works | `sound.rs:168-170` |
| 160 | Equalizer › 10-band EQ + curve + Reset + double-click reset | `fx.audio.eqBands` | Equalizer | works | `sound.rs:254-300`. Double-click reset is unverified |
| 161 | Presets › built-in chips | `fx.active` | Presets | works | `sound.rs:60-80` |
| 162 | Presets › **Save current** (custom presets, delete) | `fx.presets` | — | missing | No custom presets anywhere |
| 163 | Footer › Reset audio settings | — | Now › Reset | works | `sound.rs:78` |
| 164 | (GPUI only) Output device | — | Output | n/a | `sound.rs:239`. Not in Tauri |

### 1.11 Hidden and in-view preferences (no settings row in Tauri)

| # | pref | Tauri | GPUI | status |
|---|---|---|---|---|
| 165 | `lyricsOffset` / `lyricsOffsets` | lyrics header nudge (`lyrics.js:233-245`) | `lyrics_view.rs:131,307`, `mod.rs:582` | works |
| 166 | `lyrics.sweep` (Word/Line button) | (`lyrics.js:16`) | `lyrics_view.rs:136,304` | works |
| 167 | `lyrics.tab` (Lyrics / Up next) | (`lyrics.js:13`) | `nowplaying.rs:167-188` | works |
| 168 | `npNextFolded` | (`nowplaying.js:589-597`) | `right.rs:224,241` | works |
| 169 | `railWideWidth` (drag) | (`app.js:384-412`) | `chrome.rs:551,750` | works |
| 170 | `railPins`, `railSort` | pin and sort in Your Library (`app.js:384`) | — | missing |
| 171 | `home.filter`, `home.order`, `home.hidden` | Home filter chips + customise sections (`home.js:55-62`, `:396`, `:504`) | — | missing |
| 172 | `keys`, `globalKeys` | shortcuts modal | `os.rs:322`, `system/hotkeys.rs:192` | works |
| 173 | `settingsCat` | remembered settings tab (`app.js:1876`) | in memory only | missing |
| 174 | ls `platform` | remembered search engine | `app_state.rs:262` | missing |

### 1.12 Counts

Rows 1-174. Ranges such as 146-148 count as one row each.

| status | count |
|---|---|
| works | 119 |
| partial | 15 |
| stored-only | 11 (plus `dockedShell`, counted as missing because it has no row) |
| wrong | 2 |
| missing | 26 |
| n/a (GPUI extra) | 1 |

- The 12 prefs that are saved but never read:
  - `uiAlpha`, `textAlpha`, `npTint`, `highlight`
  - `lyrics.ease`
  - `pauseOnUnplug`, `autoLikes`, `autoLikesMax`
  - `uiAlphaAuto`, `clipFx`
  - `updates.auto`
  - `dockedShell` (also has no row)
- Rows that are MISPLACED (tab, group or order differs from Tauri): 7-9, 13, 20, 21, 45, 69-71, 75, 86, 100/112, 102, 129, and the whole Sound panel.

## 2. Visual fidelity list

Audited on `gpui` at `f5abfce` (wavy progress bar from `feat/wavy` is already merged, so it is covered below). The `E:\noxx-wt\anim` worktree (`feat/anim`) is still in progress: it touches `src/motion.rs` (+418 lines), `src/model.rs`/`src/prefs_bridge.rs` (adds a `FrameRate` GPUI-only pref, Fps30/60/120/Display), plus `glow.rs`/`right.rs`. Anything about frame pacing below overlaps with it.

The Tauri reference is `ui/*` in the same repo. "k" means GPUI's UI-scale multiplier (`theme::scale()`).

### 2.0 Root causes of the two named complaints

**A. "The shaped cover looks bad and the fps is slow"**

These causes are verified in code, listed by weight:

1. **The whole window re-renders for every animation frame.**
   - `schedule_fx` (`src/ui/covers.rs:632-650`) does `cx.notify()` on `NoxxApp`, the root view.
   - `NoxxApp::render` (`src/ui/mod.rs:951-1065`) then rebuilds the page, rail, right panel, playbar, backdrop and so on, and lays them all out again, about 30 times a second.
   - Tauri only redraws a 120 px canvas (`ui/app.js:2513-2591`) from a paced loop (`app.js:2600-2622`).
   - So on a heavy page (library list, settings), the cost per frame grows with the page, and the cover stutters.
2. **The timer is not tied to vsync, and it adds to the frame time.**
   - The next frame is requested with a `timer(33 ms)` *after* the current render (`covers.rs:640`, 16 ms only while a hover is easing).
   - Real period = 33 ms + render/layout/paint time, so below 30 fps and uneven. `dt` is measured, so the rotation and morph steps jitter.
   - Tauri's `nextFrame` (`app.js:153-163`) lands on the first vsync of each 33.3 ms slot. That gives an even 30 fps, and 60 fps (`FPS_ACTIVE`) while hovering the cover or dragging the seek bar (`app.js:2618-2619`).
   - The lyrics view has its own 33 ms notify timer (`src/ui/lyrics_view.rs:~178-188`). The two timers beat against each other.
   - `feat/anim` is adding a frame-rate setting; it should replace both timers with one vsync-paced loop.
3. **The image is clipped with 1-device-pixel row strips instead of an anti-aliased clip.**
   - `paint_clipped` (`covers.rs:377-393`) makes one `paint_image` call per device row, per span: about 65 to 130 calls for the bar cover, and about 400 for a 264 px now-playing (NP) cover at 1.5x.
   - The strip ends are hard-edged, so the outline is a stair-stepped polygon that shimmers as the shape turns (`BAR_SPIN`).
   - To hide this, GPUI strokes a 1 px black outline at 18 % alpha (`covers.rs:422`). Tauri has no such outline.
   - Tauri uses `Path2D` + `clip()` + `drawImage` (`app.js:2537-2563`), which has anti-aliased edges.
4. **The fake drop shadow.**
   - Tauri: a real blurred shadow, `#00000048`, blur 10 (18 on hover), y-offset 4 (8 on hover) (`app.js:2546-2552`).
   - GPUI paints two *unblurred* copies of the shape offset downwards (`covers.rs:406-409`): 8 % at +1.2·sh with a grown radius, and 19 % at +sh.
   - Result: a hard dark duplicate silhouette under the cover.
5. **Wrong size.**
   - Tauri: shape `COVER_PX = 70` in a 72 px slot, 120 px canvas (`app.js:2471`, `style.css:338-349`).
   - GPUI: shape 54 in a 62 px slot, 78 px box (`covers.rs:525-526`), so 23 % smaller.
   - With hover growth (×1.16) plus the audio push (+4), the ring radius reaches about 42.6 px, past the 78 px box. Whether it clips depends on parent masks (unverified).
6. **An audio wobble that Tauri does not have.**
   - GPUI pushes the progress ring and its dots outwards by the spectrum: `wv = amp·level·(0.65+0.35·sin(10φ−phase))`, amp 4·k (`covers.rs:431`, `:502`).
   - Tauri's ring is explicitly smooth. It computes `cover.phase` but draws with `ringPoint(phi, 0)` ("smooth played arc (no wave)", `app.js:2568-2590`).
   - In GPUI the dots jiggle and the arc wobbles.
7. **Wrong colours.**
   - Fill behind the art: GPUI `HOVER` 0x222224 (`covers.rs:505`) vs Tauri `--container-high` (`app.js:2784-2787`).
   - Rest dots: GPUI `TEXT`@0.4 (`covers.rs:507`) vs Tauri `--primary`@0.4 (`app.js:2577-2579`).
8. **Low-resolution art.**
   - GPUI requests `sized(src, shape·1.06)`, which is ×1.5 fixed, so about 86 px → SoundCloud "large" 100 px (`covers.rs:~509`, `images.rs:126-135`). It is then painted up to about 66·dpr device px.
   - Tauri picks the art size with `devicePixelRatio` (`app.js:101-106`), so it gets t300 at 1.5x.

What is *not* the cause: the shape maths. `shapes.rs` is a faithful port (see 2.1).

**B. "The mini visualizer wave looks like a zigzag"**

1. **Tauri's "Wave" is also a zigzag by design.**
   - 48 points with alternating sign `a = L[i]·(H/2−1)·(i%2?−1:1)`, joined by straight `lineTo`, 1.6 px wide with round joins (`ui/mini.html:186-196`).
   - GPUI reproduces that formula (`src/ui/mini.rs:776-798`). So "looks like a zigzag" is partly faithful.
   - Tauri's version still reads as a calm wave, and GPUI's does not, for the reasons in items 2 to 5.
2. **No level easing.**
   - Tauri eases every band each frame toward its target: up 0.55, down 0.18, and toward an idle value of 0.06 when paused or stale for more than 400 ms (`mini.html:175-180`).
   - GPUI draws the raw `backend.spectrum()[..48]` every frame (`mini.rs:623-630`). It snaps to 0.06 when paused, with no ease.
   - So the GPUI zigzag jumps from frame to frame.
3. **Frame rate.**
   - Tauri's mini window draws on `requestAnimationFrame` (display rate, `mini.html:167-168, 215`), interpolating between 30 Hz level updates.
   - GPUI repaints on a 33 ms timer (`mini.rs:46`, `:274-285`) without interpolation, so the motion is visibly steppy.
4. **Bug: x-clamping instead of clipping.**
   - Tauri draws the whole line twice and clips each copy with a rectangle: played part in the accent colour, rest dim (`mini.html:188-189`).
   - GPUI clamps every point's x into `[from, to]` (`mini.rs:787`). Every point outside a segment collapses onto the split x, keeping its own y.
   - That draws a vertical up-down zigzag column at the progress position, in both colours.
5. Not causes: point count (48 in both) and bins. Tauri sends `freq[floor(i/48·use)]` with `use = 0.75·64 = 48`, which is the same bins 0..47 as GPUI. The analyser smoothing (0.8, dB −100..−30) matches too (`crates/noxx-audio/src/dsp/analyser.rs:3-13`).

---

### 2.1 Shape library (all 25 shapes, morph timing)

**Tauri** (`ui/shapes.js`):
- 4 SVG scallops (`:6-9`) and 21 generated polar shapes (`:37-59`). Generators: `poly`, `star`, `superellipse`, `cookie`, `petals`, `oval` (unused), `heart`. Each is resampled at N=720 with a cyclic box-blur "soften" of w=6 (`:14-29`).
- Profiles are built from `getPointAtLength` at 1440 samples → K=360 radii, normalised to a maximum of 160 (`:61-120`).
- `HOLD_MS 2000`, `MORPH_MS 1250`, easeInOutCubic (`:124-126`). `next()` avoids the last `min(8, max(2, n−2))` shapes (`:131-139`).

**GPUI** (`src/ui/shapes.rs`):
- The same 4 paths (`:21-26`), the same 21 generators with identical parameters and soften passes (`:199-256`), the same K=360 resample normalised to 1 (`:122-197`), the same easing (`:264-267`), and the same picker (`:306-339`). Tests assert 25 shapes (`:383`).

**Differences:**
- Cubic Béziers are flattened to 24 segments each (`:86-91`) and the length is measured on the polyline. Tauri uses the true arc length. The effect is negligible.
- In the profile loop, GPUI resets `j` before the `while` and Tauri after it (`shapes.js:105-106` vs `shapes.rs:184-189`). Negligible, and arguably more correct in GPUI.
- **Player-bar timeline order:**
  - Tauri: on each 2000 ms tick it picks a new shape, then **morphs first** (0–1250 ms) and holds the rest (750 ms) (`app.js:2517-2520`).
  - GPUI: **holds 750 ms first, then morphs 1250** (`shapes.rs:10-13`, `:360-372`). The period is the same, the phase is different.
- **Reduce motion / Performance mode:**
  - GPUI freezes both the morph and the spin (`covers.rs:167-176`).
  - Tauri's bar cover keeps morphing and turning. `drawCover` does not check reduce-motion; perf mode only caps it at 30 fps (`app.js:148`, `:2516`). Only the NP morph stops under `motionOff()` (`nowplaying.js:243`).
- **Verdict:** the data is a correct 1:1 port. What is wrong is the rendering (2.2, 2.3).

### 2.2 Player-bar shaped cover and progress ring

**Tauri** (`app.js:2466-2622`, `style.css:337-352`):
- Shape 70 px, canvas 120, centred in a 72 px slot. On hover: size ×(1+0.16·hover) and lift −4·hover. Hover eases exponentially at `dt·12`.
- Rotation 2π/36 rad/s while playing. Outline uses 361 points.
- Shadow `#00000048`, blur 10→18, y 4→8. Fill `--container-high`.
- Art: a centre-cropped square drawn at `size·1.06`, clipped and anti-aliased.
- Ring:
  - gap 5, width 2.4, 240 steps, starts at the top.
  - Rest: dash `[0.1, 5.5]`, round caps, alpha 0.4, `--primary`.
  - Played: solid `--primary`, at least 2 steps, **no wave**.
  - The ring follows `radiusAt(φ−rot)`.
- Frames: 30 fps while playing, 60 while hovering or easing, sleeps while paused.

**GPUI** (`covers.rs:396-463`, `:516-539`, `playbar.rs:293-299`):

| Aspect | Tauri | GPUI | Diff |
|---|---|---|---|
| Size / slot / canvas | 70 / 72 / 120 | 54 / 62 / 78 (`covers.rs:526`) | smaller, ring may overflow |
| Clip | AA canvas clip | row strips + 1 px dark outline (`:377-393`, `:422`) | jaggy edge, extra outline |
| Shadow | blurred #00000048 | 2 hard offset fills 0x14/0x30 (`:406-409`) | hard ghost shape |
| Fill | `--container-high` | `HOVER` 0x222224 (`:505`) | colour |
| Outline points | 361 | 240 (≤160 px) (`:402`) | minor |
| Hover ease | exp `dt·12` | linear 160 ms + `motion::ease` (`:186-193`) | curve |
| Ring rest colour | primary@0.4 | TEXT@0.4 (`:507`) | colour |
| Ring shape | smooth | audio-pushed `amp 4·k` (`:431`, `:502`) | extra wobble, dots move |
| Dot spacing | 0.1+5.5 dash | dot every ≥5.5·k of arc length (`:436-451`) | ≈ same |
| fps | vsync slots 30/60 | 33/16 ms timer after full render (`:640`) | slower, uneven |
| Art resolution | dpr-aware | fixed ×1.5 (`images.rs:127`) | soft at ≥1.5x |

### 2.3 Now-playing and right-rail shaped cover ("np-shaped")

**Tauri** (`nowplaying.js:152-155`, `:225-271`, `nowplaying.css:37-43`):
- An SVG `clipPath` in objectBoundingBox units built from K/3 = 120 points. The browser rasterises it with AA.
- Cover `width: min(100%, 264px)`. **No rotation, no ring, no shadow** (`box-shadow: none`).
- Hold 4200 ms on a plain timer (no frames), then morph 1200 ms at ≤ 30 fps. Only runs while playing, visible and awake, with motion on.
- Text sits below: gap 14, title 18 px/600, artist 13 px, **left-aligned** unless `npAlign=center`.
- The "Large" mode is different: the cover fills the panel width (`--r-l` radius), and the title (22/700, white) and artist sit *over* a bottom shade 48 % tall (`nowplaying.css:21-32`).

**GPUI:**
- `right.rs:150-160` and `nowplaying.rs:102` call `shaped_cover(Which::Np, …, inner_w·0.84, inner_w, Some(Ring::Wave))`.

**Differences:**
- GPUI adds a full audio-wave ring around the cover: amp `clamp(shape·0.05, 5, 18)·k`, 2.4·k accent stroke (`covers.rs:457-460`, `:502`). **Tauri has no ring here.**
- GPUI adds the hard ghost shadow (2.2).
- Strip clipping (2.2) at up to about 400 rows per frame.
- Size: `0.84·inner_w`, unbounded, vs Tauri `min(100 %, 264)`.
- Frames: while playing, GPUI asks for a frame every tick even during the 4.2 s hold, because `use_shape` → `want` (`covers.rs:~228-238`) and the ring needs audio. Tauri does no work during the hold.
- Text: GPUI title 19/800 centred (`right.rs:163-176`) vs 18/600 left. The `npAlign` pref does not exist in GPUI (`grep np_align` finds nothing).
- Large mode: GPUI draws a plain rounded cover with the text *below* it (`right.rs:157-159`). Tauri overlays the text on a shade.
- Right-rail glow visualizer: missing (see 2.5).

### 2.4 "Cover visualizer" (audio ring)

- Tauri has **no** audio ring around any cover. The only audio-reactive cover effect is the NP glow (2.5).
- GPUI's `Ring::Wave` and the audio push on `Ring::Progress` are GPUI inventions: `ring_level` maps bass to the bottom and highs to the top, mirrored (`covers.rs:117-126`), with sin(10φ) ripple at 7.5 rad/s (`covers.rs:178`).
- To be 1:1: remove them, or put them behind a GPUI-only toggle.

### 2.5 Now-playing glow visualizer (`np-glow`)

**Tauri** (`nowplaying.js:454-536`, `nowplaying.css:73-79`):
- A 48 px-wide canvas, H = 24..160 by aspect, stretched over the whole right panel. The browser upscale is the blur.
- Opacity .85 (.6 glass, .7 light).
- Two additive (`lighter`) radial-gradient orbs:
  - **Orb 1:** in cover colour A (`shade(c.a, .2)`), centred on the cover. `r1 = base·(0.62 + 0.3·energy·(0.5+k))`, alpha `(0.3+0.7·energy)·(0.3+0.85k)`.
  - **Orb 2:** in colour B (`shade(c.b, .14)`), drifting below the cover at `t·0.33` rad. `r2 = base·(0.5 + 0.3·mid·(0.5+k))`, alpha `(0.2+0.8·mid)·(0.3+0.75k)`.
- Energy is bass bins 0–3 (ease .35); mid is bins 5–23 (ease .25).
- ≤ 30 fps. Stops when paused, hidden or in perf mode.

**GPUI:**
- Only in the full now-playing page (`nowplaying.rs:39`, `:53-64`): a *static* blurred-cover image in a circle 1.3× the art, opacity `0.85·intensity`.
- Not audio-reactive, no second orb, no cover-colour orbs, nothing in the right rail. The "Glow intensity" slider only scales the opacity.
- **Verdict:** wrong (non-reactive) in the page, missing in the right rail.

### 2.6 Player-bar wave bars (`pb-viz`)

**Tauri** (`playbar.js:51-114`, `style.css:438-441`):
- 60×24 canvas, 12 bars 3 px wide with 2 px gaps, centred. Bar i = bin 2i with `prev = prev·s + min(255, v·sens)·(1−s)`.
- Height `max(2, prev/255·(H−4))`, radius 2. Colour `--on-surface`.
- 30 fps. **Clears immediately when paused** (`playbar.js:75`). Hidden in perf mode and below 600 px width.

**GPUI** (`covers.rs:~128-131` `bar_heights`, `:542-575` `bar_viz`): the same geometry and formula, with dt-normalised smoothing (`smooth_step`, `covers.rs:~108-113`).

**Differences:**
- When paused, GPUI keeps drawing while the shared levels decay (`covers.rs:202`, `:~549`), instead of clearing at once.
- It shares levels with the karaoke visualizer. Tauri keeps separate `prev` arrays, but the formulas are the same.
- No `<600 px` hide (unverified whether GPUI has a narrow-layout rule).
- **Verdict:** essentially works. Minor: the pause behaviour.

### 2.7 Seek bar / wavy progress bar (merged from `feat/wavy`)

**Tauri** `drawWave` (`app.js:2392-2465`, `style.css:392`, `playbar.js:40-46`):
- Box 28 px tall, `PAD 5.5` at both ends.
- `shownFrac` eases toward the target (`dt·45`, or `·32` while dragging). `knobAnim` eases at `dt·20` on hover or drag.
- Rest: dots 3 px wide, dash `[0.1, 6]`, `--primary`@0.4, from x+8 to W−PAD, unless `no-progress-bg`.
- Played: stroke `4+knobAnim`, `--primary`@0.95, **shadowBlur 6 glow**.
- Wave: λ 42 px, amp `min(5, mid−6)` = 5, eased in over the first λ, `env = min(1, d/10, (x−px)/12)`, 2 px steps, phase 3.5 rad/s. Only moves while playing, not dragging, not in reduce-motion or perf.
- Knob: r `5.5+2.5·knobAnim` (eased). `no-knob` hides it **always**, including on hover.

**GPUI** (`playbar.rs:21-41` `wave_points`, `:64-135` `seek_bar`, `covers.rs:29`, `:181-184`, `:241-247`):
- Wave formula, λ, envelope, 2 px step and 3.5 rad/s are correct.

**Differences:**
- Box 20 px tall, so amp = min(5, 10−6) = **4, not 5**.
- No `PAD` (starts at x0).
- No glow (shadowBlur 6).
- No `shownFrac` easing; position jumps.
- Stroke 4/5 switches instantly; Tauri eases `4+knobAnim`.
- Knob 5.5→7 switches instantly, max 7 vs 8.
- Knob shown on hover even when "Progress bar knob" is off (`playbar.rs:123`); Tauri never shows it.
- Rest dots: `TEXT`@0.4 vs `--primary`@0.4 (`playbar.rs:85`), and they start at `xk+6` vs `x+8`.
- The wavy phase does not check `reduce_motion`/`perf_mode` (`covers.rs:167` `motion` *is* used at `:181`, verified). OK.

### 2.8 Karaoke visualizer (TV mode, 28 bars)

**Tauri** (`lyrics.js:710-790`, `lyrics.css:180-186`):
- Canvas width `clamp(0.64·vw, 360, 760)`, height `clamp(0.085·vh, 52, 84)`.
- `gap = clamp(round(w/115), 3, 6)`, where **w is the canvas width**. `bw = max(4, floor((w−27gap)/28))`, centred with `x0`.
- `minH 4`, `usable = max(10, h−6)`. Height `4 + norm^1.3·0.78·usable`, norm = average of the smoothed bins 2i and 2i+1.
- Fill #fff, `roundRect` radius **min(bw/2, 3)**. Opacity `--tvk-vis-opacity` (×0.9 when idle).
- When paused, heights move **15 % per frame toward minH**. ≤ 30 fps.

**GPUI** (`covers.rs:136-145`, `:580-629`). Differences:
- `gap = clamp(vw/115, 3, 6)` uses the *window* width and is not rounded (`:597`), so the gaps are about 1.56× too wide on mid-size windows.
- `bw` is not floored or minimum 4, and there is no centring offset.
- `usable = h−4` instead of `h−6`.
- Corner radius `min(bw/2, bh/2)`, so the bars are **pills**, not 3 px rounded rectangles (`:619`).
- When paused, *levels* are multiplied by 0.15 per frame (`covers.rs:202`), about 6× faster collapse than Tauri's 15 % approach on heights.
- No ×0.9 idle opacity.

### 2.9 Lyrics karaoke (panel, page, TV)

**Tauri** (`lyrics.js:32-51`, `:350-405`, `lyrics.css:60-95`, `:165-171`):
- Line 18 px/600, line-height 1.45, padding 8/12.
- Distance opacity `max(.22, 1−0.22·dist)`. Active line `transform: scale(1.04)`. Both are **transitioned** over `--lyric-duration = 0.45/speed s` with the chosen easing curve (7 presets).
- Autoscroll: time-based, duration `max(120, clamp(|Δ|·1.2, 420, 750)/speed)`, using the chosen easing.
- Sweep: a CSS gradient across the line box with a soft edge `--lyric-fw = tight %`, dim at `on-surface`@38 %. Character weighting with the last 20 % weighted 1.6 (`lineWeights`).
- Words style: past and unsung words at **full** `on-surface`; the active word `--primary`, weight 600, colour transition .15 s.
- TV: lines `clamp(1.8rem, 3.2vw, 2.8rem)`/700, centred. Background is the cover with `blur(40px) brightness(.55) saturate(1.1) scale(1.2)` (`lyrics.css:133-134`).

**GPUI** (`lyrics_view.rs`, `src/lyrics.rs:50-103`):
- Opacity formula and `sweep_k` weighting are correct (`lyrics.rs:50-103`).

**Differences:**
- The active line changes `text_size` to ×1.04 (`lyrics_view.rs:~255`), which reflows the layout, instead of a scale transform. No transition on scale or opacity; both switch instantly.
- **`lyrics_ease` is stored-only:** only `settings.rs:746-754` reads it.
- The scroll is an exponential approach `k = dt·9·speed` (`lyrics_view.rs:~160-170`), not the timed eased curve.
- The sweep edge is per character (`sweep_runs`, `edge = tight/2` chars, `:43-70`), not a sub-glyph gradient, so it is steppy at large TV sizes.
- Words style dims unsung words to 0.38 and makes the active word BOLD 700 (`:~260-282`). Tauri keeps unsung words at full colour, uses weight 600 and a .15 s colour fade.
- TV font is fixed 38 px instead of the clamp.
- TV background is `glow.banner` (a 160 px thumbnail with the *banner* blur) at 0.55 under a dark gradient (`lyrics_view.rs:394-401`), not blur 40 / brightness .55. Likely much sharper (unverified visually).
- TV idle mode (controls fade, `cursor: none`, meta at .6): not found in `tv_layer` (unverified).

### 2.10 Mini player (`ui/mini.html` + `features/mini.js` vs `src/ui/mini.rs`)

Overall layout matches: 430×144 window; cards (#161619F0, edge #FFFFFF12, radius 11); 124 px disc box; the ring circle r58 with dots `0 7` at 2.4 and arc 3 px accent; title 14.5/700; artist 11.5; 28 px control buttons; viz card 34 px; 3→5 px seek bar.

**Record:**
- Tauri: a 92 px #f1f1f3 disc with a 62 px circular art label and a 14 px hole (inset 4 #141416). The *whole disc, art included,* turns every 9 s via a CSS rotate (`mini.html:33-37`, `:41`).
- GPUI cannot rotate the image, so the art stays still. It adds **invented grooves and two dark sheens** that turn instead (`mini.rs:397-425`, `:714-744`). Tauri has no grooves.

**Wavy cover:**
- Tauri: a 96 px box with the art clipped to `cookie(48, r45, amp 3.2, 12 waves, phase)`, the clip turning at 0.12 rad/s, with a shape-following drop-shadow `0 6 14 .45` (`mini.html:38`, `:117-136`).
- GPUI: a plain **round** 96 px cover with a box-shadow (`mini.rs:426-429`, "TODO(shaped cover)").

**Wavy ring:**
- Path cookie(62, 56.5, 3.6) and phase are the same (`mini.rs:366`, `:640-649`).
- Dot spacing: Tauri dasharray `0 17` per pathLength 1000, about 59 dots; GPUI one dot per 7 px, about 51 (`mini.rs:673`). Minor.

**Visualizer:**
- Bars and Dots use the same geometry (`mini.rs:764-775`, `:800-820`). Wave has the problems in 2.0-B.
- No level easing (0.55/0.18), no eased idle, 33 ms timer instead of rAF (`mini.rs:46`).

**Smaller differences:**
- The play/pause hint fades in over 150 ms but vanishes instantly on leave (`mini.rs:461-464`); Tauri fades both ways.
- Font: Inter instead of Google Sans (`mini.rs:600`).

### 2.11 My Wave (Discover coverflow)

**Tauri** (`discover.css:50-88`, `discover.js:784-840`):
- `--card = clamp(170px, 26vh, 290px)`. Cards sit in a horizontally scrolling flex row with gap 24 and padding that centres the focused card, so the centres are `card+24` apart and **cards never overlap**.
- Focus: scale 1. Near (d ≤ 2): scale .72, **blur 4 px**, opacity .6. Far: scale .5, opacity 0. All transitions 200 ms.
- Radius 28, shadow `0 16px 40px #0007`. Native smooth scroll. The wheel steps one card with a 160 ms throttle.
- Play button: 42 px, scale .85→1 and opacity 0→1 over 200 ms.
- Ambient: the mid-size focused cover at `blur(60) saturate(1.3) brightness(.6) scale(1.2)`, opacity .35. Pane background `--container`, radius `--r-xl`.

**GPUI** (`discover.rs:128-300`, `covers.rs:149-160` `flow_at`, `:~244-271` `wave_step`, `:653-715` ambient):
- `card = clamp(0.32·body_h, 150, 250)` (`discover.rs:131`).
- Offsets of **0.78 card at d=1 and 1.36 at d=2**, so the cards overlap like a classic coverflow instead of Tauri's evenly spaced row (`card+24` ≈ 1.1 card, 2.2 card).
- Radius 16, not 28 (`:196`). `soft_shadow` (0 8 24 #0006), not 0 16 40 #0007.
- No blur on near cards; a `RAISED` veil instead of opacity (`:199-210`).
- Slide eases exponentially (`dt·25`).
- Play button: opacity plus *icon* size; the button itself does not scale (`:212-229`).
- Ambient is a 48 px thumbnail with blur 5 (`covers.rs:~698-713`). Visually close (unverified).
- Pane `RAISED`, radius 16 (`:288`).

### 2.12 Album glow (`#cover-bg`), mesh, banners

**Album glow:**
- **Tauri** (`app.js:2702-2719`, `style.css:66-75`, `look-noxx.css:606`):
  - A 64 px-wide canvas at the *window aspect* (cover-fit), blurred 3.5 px, filter `saturate(1.2) brightness(.8)`, stretched to 130 % (inset −15 %).
  - Opacity `--cover-bg-brightness` (default .3) × `--nx-glow` (.6). Double-buffered with a 200 ms crossfade. Hidden in perf mode.
- **GPUI** (`glow.rs:192-205`, `:303-317`, `:617-650`):
  - Same 130 % stretch, same opacity product, 200 ms crossfade.
  - The bake is a 96×96 *square-aspect* thumbnail with `fast_blur(6)` (a box approximation) and the same filter, stretched to the window aspect with `ObjectFit::Fill` (`glow.rs:197`, `:~628`). Tauri crops to the window aspect first.
  - Result: GPUI squashes or stretches the cover's colours across the window, where Tauri crops. Slightly different softness.
- **Verdict:** partial (geometry).

**Mesh:**
- **Tauri** (`themes.css:18-29`, `themes.js:491-495`, `:588-594`):
  - Two radial gradients whose centres are **draggable points** (`--mesh-p1x/y`, `--mesh-p2x/y`), alpha ×`scale`.
  - `--mesh-blur` (a CSS blur), and a **floating animation** `thMeshFloat` (scale 1→1.06→1.03 with a translate) over `120/(speed·0.2+1)` s.
- **GPUI** (`glow.rs:362-393`, `:564-585`):
  - Fixed centres (20 %,0 %) and (85 %,5 %), no alpha scale, no blur, **no float animation**.
  - The `Prefs` struct only has `mesh`, `mesh_follow`, `mesh_cover` (`model.rs:751-753`), so the mesh point, speed and blur controls do not exist.

**Banners:**
- Tauri paints them with blur `--banner-blur`, `zoom 1.06`, and fade stops `[[0,1],[fade·.55,1],[fade,0],[1,0]]` (`app.js:2683-2700`).
- GPUI bakes a 160 px thumbnail with the blur and a linear bottom fade (`glow.rs:198-202`, `:121-136`). The fade shape is different: linear from `from` vs Tauri's plateau at 55 % then a fade (unverified in detail).

### 2.13 Global motion and frame pacing

- **Tauri** (`app.js:141-200`): 60 fps during interaction, 30 while playing, 15 when unfocused, 30 cap in perf mode. Everything is parked while minimised or hidden. CSS transitions run at display rate.
- **GPUI:**
  - Fixed 33/16 ms timers in `schedule_fx` (`covers.rs:640`), the lyrics view (`lyrics_view.rs:~178`) and the mini window (`mini.rs:46`).
  - No unfocused 15 fps tier, and no vsync alignment.
  - Each tick re-renders the root view.
- **In progress** on `feat/anim` (`FrameRate` pref, `motion.rs` rewrite).

---

### 2.14 Files a visual-fidelity workstream would touch

- `src/ui/covers.rs`:
  - Anti-aliased clipping instead of row strips: a mask texture or a pre-baked masked image per frame. Alternatively a GPUI path-clip or sprite-with-alpha-mask approach, which needs gpui_kit support (unverified that one exists).
  - A real blurred shadow, the correct sizes and colours, and removal of the audio ring.
  - Its own vsync-paced loop that notifies only small sub-entities.
- `src/ui/shapes.rs`: swap the bar morph and hold order. Otherwise only consumers change.
- `src/ui/playbar.rs`: cover slot 72 / shape 70; seek-bar box 28, PAD, glow, eased `shownFrac`/knob, `no-knob` semantics, primary-coloured dots.
- `src/ui/right.rs`, `src/ui/nowplaying.rs`: np-shaped without a ring, `min(100 %, 264)`, the text layout, the Large overlay with the shade, the audio-reactive two-orb glow (also in the right rail), and `npAlign`.
- `src/ui/mini.rs`: level easing, a display-rate frame loop, a rect-clip wave split, the cookie-clipped wavy cover, a rotating record (pre-rotated art texture or similar), and a two-way hint fade.
- `src/ui/lyrics_view.rs`, `src/lyrics.rs`: scale and opacity transitions with the chosen easing, timed eased autoscroll, Words-style colours, TV font clamp, TV background blur.
- `src/ui/discover.rs`: My Wave spacing (`card+24`), radius 28, shadow, card size clamp, near-card blur or approximation, play-button scale.
- `src/ui/glow.rs`: window-aspect album-glow bake; mesh points, alpha scale, blur and float animation.
- `src/model.rs`, `src/prefs_bridge.rs`: mesh point, speed and blur prefs; `np_align`.
- `src/motion.rs`, `src/ui/mod.rs` (`render` / `schedule_fx` split, sub-view entities for animated widgets so a tick does not rebuild the whole window). These overlap with `feat/anim`, so coordinate.
- `src/ui/images.rs`: dpr-aware `sized()`.

---

## 3. Other UI parity gaps (brief)

- **Settings page:**
  - No dependent-row disabling (Tauri `data-th-needs` and `needs:`).
  - No search.
  - The tab is not remembered across restarts.
  - Selects are drawn as segmented controls (fine), but the 129-language list needs a searchable dropdown.
- **Audio panel:** Tauri's floating card with 6 icon tabs, anchored to the player-bar pill (`fx.js:651-718`, `:888-910`), became a Settings tab. The pill dot (shows when effects are on) exists (`playbar.rs:398`).
- **Views:**
  - Missing: the cached-songs view (`cache.js` `registerView('cached')`, reached by Storage › Cached songs › Show) and Home "See all" (`home-all`).
  - Possibly missing: the Discover release and artist-category pages (`dc-release`, `dc-artist-cat`). GPUI has `Route::Album`, but I did not check whether it covers them (unverified).
  - The queue is only a right-panel mode in GPUI (`RightMode::Queue`, `mod.rs:93`); Tauri also has a queue page (`app.js:1162`). Low priority.
- **Home:** filter chips, section reorder and hide (`home.js:55-62`, `:396`, `:504`) are missing.
- **Your Library side bar:** pins and sort (`railPins`, `railSort`) are missing.
- **Top bar:** engine buttons (compact or hidden) are missing. The source chip in the search box is not saved between launches.
- **Now playing:**
  - Missing: `npAlign`, `npPanel = cover`, the next-in-queue card.
  - The Large mode text should sit over the cover, on a shade.
  - There is a ring around the shaped cover that Tauri doesn't have.
- **About:** Open logs folder and Memory are missing. Diagnostics has no log tail.
- **Storage:** Missing: the Offline library clear, the cached-songs Show, the auto-likes status line, and the split cache clear (Audio & Art vs Web & App Data) with a confirm.
- **Advanced:** the lyrics cache card (count and clear) is missing.
- **Custom themes and Plugins:** placeholder and absent. Plugins is intentional (`docs/port/ui.md:355`). Custom themes could ship as colour-token themes, as the placeholder text says (`settings.rs:1022`).
- **Mini player:** "Open the mini player" is missing from settings. The record art doesn't turn and the wavy cover isn't clipped to its shape (§2.10).

---

## 4. Fix plan

Rules for every workstream:
- **Behaviour follows Tauri:** what a setting does, its range, default and dependencies.
- **Presentation follows noxx-switcher:** layout, grouping, search, widgets, motion (§5).
- Every workstream ends with: `cargo test -p noxx` passes (the prefs round-trip tests in `prefs_bridge.rs:1490-1540`), one local commit, no push.

The workstreams are ordered by user impact. File overlap is kept small, and the remaining overlaps are named.

### W1: Settings shell, findability, Tauri tab order (highest impact: "weirdly thrown out, hard to find")

**Files:** `src/ui/settings.rs` (split it into `settings/` with one file per tab if it helps), `src/ui/widgets.rs` (row disabled state, inline text field), `src/ui/integrations.rs` (only to reorder its groups), `src/ui/sound.rs` (only to move rows), and the `SettingsTab` remember field in `src/model.rs`/`src/prefs_bridge.rs` (`GpuiOnly`).

**Work:**
- Port the switcher's settings page model:
  - `SRow { title, desc, control, below }` plus `Group`.
  - A search box with multi-word `matches()` and `highlighted()`.
  - Cross-tab results whose headings and rows jump to the tab and flash the row.
  - Nav hit dots; tabs with no hits dim to 0.4.
  - The "No settings match" empty state.
  - Sources: switcher `settings_view.rs:43-100`, `:2278-2510`, `:2546-2598`, `:2661-2685`.
- Tabs and their contents follow §1 exactly: Tauri's tabs, with the groups in the order of §1.2-§1.9.
  - Inside a tab, name the groups after Tauri's sections ("Appearance", "Karaoke", "Mini player", "Background and glass", "Lyrics", "Devices", "Song cache", "Liked songs offline" …).
  - Fix every row flagged MISPLACED in §1.
  - Group names may follow the switcher's tidier titles, but a row never changes tab.
- Dependent rows get a disabled state (opacity 0.4, no input), as Tauri's `data-th-needs` does:
  - banners → 56-61
  - bgMedia → 63-64
  - coverBg → 66
  - lyrics `tr` → 77-78
  - `karaoke` → 81-82
  - mesh → 124-125, 52
- Remember the last tab (Tauri `settingsCat`).
- Use the switcher dropdown, which opens a menu with a checked item (`settings_view.rs:139-193`), for Tauri selects that have more than 4 options, and a **searchable** dropdown for the translation language.
- Discord text rows become inline inputs (switcher `text_field`, `settings_view.rs:360-393`) instead of a modal.

**Done when:**
- Every row 1-142 in §1 is in its Tauri tab, in Tauri's order.
- Typing "album" in settings search lists rows 43, 65, 66, 20, 129, 101 and 46, and clicking one opens its tab with the row flashing.
- The tab survives a restart.

**Status (W1, `feat/w1-settings`): done, with one deliberate change of plan.**
- The user found Tauri's grouping "thrown out kinda randomly", so rows are grouped by what you are trying to do, not by Tauri's sections; tabs and tab order stay Tauri's (Sound last as the Audio panel stand-in, no Plugins). Rows did move tab where that made a task whole (all background, glow and glass on Theme; layout, search, player bar, motion on Interface; playback, recommendations and lyrics on Tracks; Advanced keeps only system rows).
- Theme › Background is one source choice, as in the switcher's Appearance › Background: None / Album glow / Mesh / Picture, mapped onto Tauri's `cover_bg`, `mesh`, `bg_media` (`catalog::set_bg_source`; leaving Picture keeps it in `bg_media_last`). Under it only the chosen source's sliders, then Blur (`bg_blur`) and Darken (`noxx_dim`) for any source. **W5:** the Blur slider is meant to blur whichever source is active, album glow and mesh included; `glow.rs` still applies `bg_blur` to the picture only.
- Interface › Motion holds Animation frame rate and Reduce motion; Performance mode is its own group and says what it turns off (glow, blur, visualizers, cover shape motion, small hover transitions) and that it does not change the frame rate (`motion::frame_interval` never read `perf_mode`).
- Every row has a short plain description of what it visibly does; none names another tab (tested).
- Rows that need a parent are hidden on their tab until the parent is on and fade in (`motion::anim(FADE_MS)`); in search results they show greyed (0.4, no input) with a hint tooltip.
- Ported from the switcher: `matches`/`highlighted`, cross-tab results with clickable headings, nav hit dots + 0.4 dim, "No settings match", open-and-flash a row (scrolled into view), `sw` switches, dropdown menu with a checked item, `text_field` (Discord text rows are inline now), sliders that apply on release.
- Last tab is remembered through core `settings_cat` (Sound is not remembered).

**Final structure (tab › group: rows; [x] = shown only while x is on).** Source of truth: `src/ui/settings/catalog.rs` `DEFS`.
- Interface › Size and text: UI scale, Text size, Corner roundness, Panel opacity, Text opacity
- Interface › Layout: Layout, Side bar, Docked layout, Show My files, Search bar position, Arrow cursor everywhere
- Interface › Search: Search engine, Recent searches, Artists in results, Albums in results
- Interface › Player bar: Shaped cover, Morph shaped covers, Shape to keep [morph off], Wave visualizer, Wavy progress bar, Progress bar knob, Progress bar track
- Interface › Now playing panel: Cover style, Tint pages with the cover colour, Up next, About the artist, Credits
- Interface › Full-screen karaoke: Visualizer without lyrics, Visualizer under lyrics, Visualizer opacity, smoothness, sensitivity
- Interface › Mini player: Mini player, Where it opens, Cover, Visualizer, Open when noxx is minimized
- Interface › Motion: Animation frame rate, Reduce motion
- Interface › Performance: Performance mode
- Theme › Colours: Theme mode, Palette style, Accent colour, Hue, Colour intensity [not Auto], Brightness [not Auto], Highlight buttons
- Theme › Background: Background (None / Album glow / Mesh / Picture), Glow brightness [glow], Cover strength [glow], Mesh follows colour intensity [mesh], Mesh colour from the cover [mesh], Picture [picture], Picture opacity [picture], Blur [any], Darken [any]
- Theme › Glass: Card opacity, Glass blur, See-through panels with a picture, Keep effects inside panels
- Theme › Now playing glow: Glow behind the cover, Glow strength [glow on]
- Banners › Banners: Show banners; In the right panel, Banner picture, Fit, Blur, Opacity, Fade [banners]
- Tracks › Playback: Autoplay, Resume where you left off, Crossfade, Smooth preset changes, Keep sound settings
- Tracks › Recommendations: Music sources, Songs you don't want to hear
- Tracks › Home and Discover: My Wave, Glow behind My Wave, Jump back in
- Tracks › Lyrics: Find lyrics online, Follow the song, Line animation, Animation speed, Highlight words as they are sung; Highlight style, Gradient softness [karaoke]; Translate lyrics; Translate to, Translate automatically [translate]
- Tracks › Devices: Pause when headphones disconnect, Keep the PC awake while playing
- Integrations › SoundCloud; Discord (Discord Rich Presence; Listening to, Top line, Second line, Big image, Image hover text, noxx logo, Time, Listen button, Extra button text/link, Show while paused, Reset status [discord]); YouTube (YouTube & YouTube Music, Album version of music videos); Spotify account; Import playlists (Spotify, YouTube, YouTube Music, SoundCloud, Apple Music)
- Storage › Library; Liked songs offline (Keep liked songs downloaded, How many [on]); Song cache (Keep songs you play, Cache size [on], Cached songs); Folders (Music folders, Download folder, Offline library); Tools (yt-dlp)
- Advanced › System: Minimize to tray on close, Capture media keys, Allow multiple instances
- About › About (noxx, Keyboard shortcuts, Diagnostics); Updates
- Custom themes › Colour themes
- Sound › Enhancer (High Quality; Engine, Vocal clarity, High-end air, Bass depth [HQ]; Normalize volume); Speed and pitch; Audio effects; Equalizer; Sleep; Presets (Presets, Reset audio settings); Output

**Rows that show but only store (W2 wires them):** Docked layout, Panel opacity, Text opacity, Tint pages, Highlight buttons, Pause when headphones disconnect, Keep liked songs downloaded (+ How many), See-through panels with a picture, Keep effects inside panels, automatic update check.

**Rows still missing (no pref yet, W2):** Interface font; Compact / Hide engine buttons; search engine persistence; Now playing alignment, Now playing panel, Show next in queue; Mesh gradient brightness + Configure; Liked songs Status; Cached songs Show; Clear web cache; Offline library Clear; Download folder Open; Lyrics cache; Open logs folder; Memory; custom accent picker; volume gain; custom presets (Save current); Discord live preview; Plugins tab (left out on purpose); keyboard tab order / focus ring (switcher `KbFocus` not ported).

### W2: Make every stored-only and missing setting do what Tauri does (behaviour)

**Files:**
- `src/model.rs`, `src/prefs_bridge.rs` (new fields: `np_align`, `np_panel`, `np_show_queue`, `font`, `compact_engine`, `hide_engine`, `search_platform`, `mesh_brightness`, `mesh_cfg`, `volume_gain`, custom presets).
- `src/ui/mod.rs` `sync_look`: `ui_alpha`, `text_alpha`, `ui_alpha_auto`, `highlight`, `font`.
- `src/theme.rs`, `src/ui/chrome.rs` (engine buttons, docked shell).
- `src/app_state.rs`: auto-likes downloader, `updates_auto` startup check (Tauri `updates.js:96-104`: 8 s after ready, once a day).
- `src/os.rs`/`src/system/` (pause on unplug, `devices.js:11-40`), `src/ui/sound.rs` (gain, Save current), and the core calls in `src/core_backend.rs`.
- Overlaps:
  - `nowplaying.rs`/`right.rs` (np align/panel/queue) overlap with W3. Do W3's cover changes first, or keep these edits to the text and card blocks only.
  - Rows added to `settings.rs` overlap with W1. Land W1 first, then W2 appends rows into its groups.

**Done when** each of these matches the cited Tauri line:
- #30, 31, 54, 126, 127: `themes.js:1046-1047`, `:1065`, `:1099-1100`, and the CSS variables they set.
- #34: `nowplaying.js:556`.
- #33, 35, 39: `nowplaying.js:555`, `:557`, `:562`.
- #79 is done by W5.
- #83: `devices.js:24-40`.
- #105-107: `downloads.js:102-152`.
- #139: `updates.js:96-126`.
- #3-5, #10, #28: `app.js:1686-1694`, `:1887-1894`, `themes.js:1044`.
- #40 (fps cap at 30 and the GPU note): `app.js:148`, `look-noxx.js:126-150`. Coordinate with `feat/anim`'s `FrameRate`.
- #52-53: `themes.js:1064`, `:1104-1139`.
- #153, #162: `fx.js:629`, `:709`.
- #110-111, #113, #119, #137-138, #115 (Open): `cache.js:83-91`, `system.js:139-186`, `:218-232`, `lyrics.js:1042-1057`, `app.js:1960`.
- After all of the above, a grep for each pref field outside `settings.rs`/`model.rs`/`prefs_bridge.rs` finds at least one real reader.

### W3: Shaped covers, progress ring and seek bar: rendering and frame pacing (the user's "looks bad and slow fps")

**Status (`feat/w3-covers`): done, with the compromises noted.**
- Clip: done. Each frame of the Tauri canvas is drawn on the CPU with tiny-skia (`src/ui/cover_sprite.rs`): anti-aliased shape fill, the art as a bicubic image pattern (centre-cropped square, Lanczos-prescaled off the main thread), shown as one image. No row strips, no dark outline. A frame is only redrawn when its inputs change (nothing during a hold or while paused).
- Shadow: done. A real Gaussian (3 box passes), `#00000048`, blur 10→18, y 4→8 in device px as a canvas does.
- Size: done. Shape 70 in a 72 slot, 120 canvas. Hover grows 16 % and lifts 4 px over 160 ms (Tauri eases exponentially at `dt·12`; kept under the 200 ms rule).
- Ring: done. No audio push; gap 5, width 2.4, 240 steps, played arc solid `--primary` (at least 2 steps), rest dash `[0.1, 5.5]` at 0.4. Deliberate change asked by the user: the rest dots are phased from the top, so they stay in place instead of creeping with the played point.
- `Ring::Wave` and the audio ring on the now-playing cover: removed (Tauri has none).
- Colours: the fill is `HOVER` (= `--container-high` #222224 in the noxx theme, `ui.md:269`); the ring and rest dots are `ACCENT` (`--primary`).
- Timelines: the bar morphs first, then holds (2000 / 1250 ms, starts on shape 0, one shared shape history). It keeps turning and morphing under reduce motion and performance mode, as in Tauri.
- Now-playing cover: `min(100 %, 264)` in the right panel (the GPUI-only now-playing page fills its box). 120-point clip, no ring, turn or shadow. Holds 4.2 s on a timer with no frames, then morphs over 1.2 s. It stops when paused, hidden, or with motion off.
- New setting "Morph shaped cover" (default on), with "Shape to keep" when it is off (GPUI-only, in `gpui-prefs.json`; Tauri has no such setting). The row sits under "Shaped cover in the bottom bar".
- Frame pacing: done. Frames land on vsync at even slots, like Tauri's `nextFrame` (`motion::next_slot` / `at_frame`, which `request_tick` now uses too). Rates: 30 fps playing, 60 while a hover or drag eases, never above the "Animation frame rate" setting, 30 in performance mode, 15 unfocused. Nothing runs while paused and still, or minimised.
- **Compromise: the root view still re-renders on every tick.** In gpui-pre, notifying any view marks all its ancestors dirty, and the window root is always drawn uncached (`window.rs` `mark_view_dirty`, `draw_roots`). A cover sub-entity therefore cannot skip `NoxxApp::render`. The real fix is to wrap the heavy subtrees (page, right panel) in `.cached()` views. That is a follow-up across workstreams.
- Not done here: the lyrics view's own 33 ms timer (`lyrics_view.rs`, W5) should move to `request_tick`.
- Seek bar: done. Box 28, `PAD` 5.5. `shownFrac` eases at `dt·45` (`·32` dragging). The knob eases at `dt·20` and snaps the last 2 % (≤ 200 ms): line `4+knob`, radius `5.5+2.5·knob`, and never shown with the knob setting off. Rest dots are 3 px with period 6.1, from x+8, `--primary`@0.4. The played line is at 0.95 with its `shadowBlur 6` glow drawn as three stacked strokes fitted to the Gaussian. Deliberate change asked by the user: the rest dots sit on a fixed grid snapped to device pixels, where Tauri's dash starts at the knob and slides.
- Art resolution: `images::sized` is now dpr-aware (UI scale × display scale).
- One source of truth per frame: the shadow, fill, clip and ring of a cover all come from the same outline (same shapes, `e` and turn), drawn into one image, so they cannot drift apart. The now-playing fill shows only while there is no art, so no coloured fringe appears at the edge.
- The heart is removed from the shape set at the user's request (24 shapes, so morphs never pick it). Tauri has 25.

**Files:**
- `src/ui/covers.rs`, `src/ui/shapes.rs` (morph-then-hold order), `src/ui/playbar.rs` (slot 72 / shape 70, seek box 28, PAD 5.5, glow, eased `shownFrac` and knob, `no-knob` semantics), `src/ui/images.rs` (dpr-aware `sized()`).
- The cover part of `src/ui/right.rs` and `src/ui/nowplaying.rs`.
- Frame loop: `src/ui/mod.rs` and `src/motion.rs`. **Coordinate with `feat/anim`**: rebase on it, or have it land first.

**Work:**
- An anti-aliased clip: a pre-masked RGBA sprite of the art per shape frame, or a path clip if gpui_kit has one (unverified). No row strips.
- A real blurred shadow.
- No audio ring (Tauri has none).
- Correct colours (`--container-high`, primary@0.4).
- A sub-entity per animated widget, so a tick re-renders only the widget, not `NoxxApp`.
- vsync-paced frames: 30 fps while playing, 60 on hover or drag, 0 while paused.
- NP shaped cover: `min(100%, 264)`, no ring, no shadow, 4.2 s hold and 1.2 s morph, no frames during the hold.

**Done when** the result matches:
- `app.js:2466-2622` (bar cover and ring)
- `app.js:2392-2465` (seek bar)
- `nowplaying.js:225-271` and `nowplaying.css:37-43` (NP shape)
- An fps trace of the bar cover shows even 33.3 ms frames (±2 ms) while playing, with no root-view re-render per tick.

### W4: Mini player fidelity (`src/ui/mini.rs` only)

**Work:**
- Level easing: up 0.55, down 0.18, idle 0.06 after 400 ms (`mini.html:175-180`).
- Draw at the display rate (`mini.html:167-168`).
- Wave split with a rectangle clip, not x-clamping (`mini.html:188-189`; this fixes the zigzag column, `mini.rs:787`).
- A wavy cover clipped to its cookie shape and turning at 0.12 rad/s, with a shape shadow (`mini.html:117-136`). Reuse W3's mask sprite.
- The record turns with its art every 9 s, with no invented grooves (`mini.html:33-41`). Use pre-rendered rotated frames, the switcher ambient technique (§5).
- The hint fades both ways.

**Done when** it matches `ui/mini.html:1-252` and `ui/features/mini.js` for all 2 covers × 4 visualizer styles.

### W5: Backdrop, glow, karaoke and lyrics motion

**Files:**
- `src/ui/glow.rs` (window-aspect album-glow bake; mesh points, alpha scale, blur, float animation; banner fade stops).
- The glow block of `src/ui/nowplaying.rs`.
- The right-rail glow canvas in `src/ui/right.rs` (shared with W3: separate blocks, merge carefully).
- `src/ui/discover.rs` (My Wave: `card+24` spacing, radius 28, shadow, blur on near cards, play-button scale).
- `src/ui/lyrics_view.rs`, `src/lyrics.rs`: wire `lyrics_ease`; scale and opacity transitions over `0.45/speed` s; timed eased autoscroll; Words colours; TV font clamp and background blur.
- `covers.rs` `tvk` bar geometry is shared with W3 (a separate function).

**Done when** it matches:
- `nowplaying.js:454-536` (two-orb glow, in the page and the right rail)
- `app.js:2702-2719` (album glow)
- `themes.css:18-29`, `themes.js:491-595` (mesh)
- `discover.css:50-88` (My Wave)
- `lyrics.js:32-51`, `:350-405`, `:710-790`, `lyrics.css:60-186` (lyrics and karaoke)

**Status (branch `feat/w5-backdrop`):** done, with the compromises listed.
- **Glow orbs:** done (`ui/ambient.rs`). They run in the now-playing page and in the right panel (Now playing and Lyrics views). The 48×H canvas follows the host aspect, and the orbs use the cover's two colours (`analyzePixels` port, `glow::cover_pair`) through `shade()`. The bass/mid easing is normalised to 30 fps. The orbs add like `lighter` and stretch over the host. The opacity is .85 (.7 on light themes), with a 200 ms fade on and off. They redraw at 30 fps or less, only while playing, with the pref on and not in Performance mode.
- **Album glow:** done. It uses a 64×max(8, 64·H/W) cover-fit crop with `paint_art` padding, blur 3.5, `saturate(1.2) brightness(.8)`, the 130 % stretch, and a 200 ms crossfade only when the cover changes. It is re-baked when the window shape changes.
- **Banners:** done. They are baked at the right panel's shape, with zoom 1.06, the banner blur, and the `rpFade` stops (alpha only). The panel banner covers the whole panel at the banner opacity, under the `::after` wash. *Compromise:* the banner is always cover-fit, so Banner fit no longer changes the panel banner.
- **Mesh:** done.
  - Brightness 0–100 (0 is off), the two points, Speed and Blur (prefs `meshBrightness`, `meshCfg`).
  - `thMeshFloat` keyframes with per-segment ease-in-out, alternating. It runs at roughly half a pixel per frame and parks while the window is inactive or reduce motion is on. A colour change crossfades over 200 ms.
  - *Compromise:* Configure is inline in Settings › Effects (`glow::mesh_rows`): a live preview with draggable dots, Speed, Blur and Reset. Tauri uses a modal.
- **Background › Blur (`bg_blur`):** now also blurs the album glow (stacked on its 3.5 px) and the mesh (stacked on the mesh blur), as well as the image.
- **Card frost:** now covers the album glow and the mesh as well as the image.
  - Glow and image: pre-cut, rounded pieces per card, baked on a worker.
  - Mesh: a frosted copy that floats with the mesh inside a rectangular clip at each card.
  - Accessors for W1's single Background control: `glow::BgSource`, `bg_source(&Prefs)` and `set_bg_source(&mut Prefs, BgSource)`. Pref names are unchanged.
- **Lyrics:**
  - The "Lyrics animation" curve drives the line opacity, the scale and the autoscroll (`lyrics::lyric_ease`).
  - The active line scales to 1.04 with no reflow: an invisible layout copy plus a scaled overlay, origin left (TV: centre).
  - Autoscroll is timed and eased. It snaps on a new song or on a jump of more than two view heights.
  - The sweep is the `fw = tight/100` gradient, sampled per letter.
  - Words style: every word in full colour; the active word in the accent at weight 600 with a .15 s colour fade.
  - TV: font `clamp(28.8, 3.2vw, 44.8)` at 700, line-height 1.5, white. The backdrop is a dedicated blur-40 / brightness .55 / saturate 1.1 bake at the window shape, scaled 1.2.
  - *Compromise:* all lyric durations are scaled by 200/750 so the longest (the autoscroll ceiling) fits the 200 ms UI cap. For example, a line takes 120 ms at speed 1 (Tauri: 450 ms).
  - *Not ported:* TV idle mode (controls fade, `cursor: none`).
- **Karaoke visualizer:** done (`ambient::karaoke_viz`, `tvk_geom`). It uses Tauri's canvas-width gap, floored bw ≥ 4, centring, usable = h−6, radius min(bw/2, 3), and a 15 % per-frame settle toward 4 px when paused, at 30 fps or less. The old `covers.rs` `tv_viz`/`tv_heights` are now unused (W3 owns that file and can delete them).
- **My Wave:** done.
  - Card `clamp(26vh, 170, 290)`, centres `card+24` apart (no overlap), near cards .72 / .6, far .5 / 0.
  - Radius 28, shadow 0 16 40 #0007. Play button 42 px, scale .85→1 plus opacity, shadow 0 4 12 #0006. Ambient .35.
  - *Compromise:* the near-card `blur(4px)` is a cross-fade to a pre-blurred copy baked once per cover.
- **Frames:** all W5 motion uses `motion::request_tick_in`, one pending tick per view, at the frame-rate setting or slower. Paused and idle, nothing is scheduled.
  - *Structural (not W5):* each tick still re-renders the root view, because in GPUI a child's notify marks its ancestors dirty.

### W6: Integrations, Storage and Sound panel presentation

**Files:**
- `src/ui/integrations.rs`: the Discord preview card; per-platform import flows (Spotify modal with 4 modes, Apple, link modal with the platform preselected).
- `src/ui/sound.rs` → a floating Audio card anchored to the player-bar pill, with Tauri's 6 icon tabs. It can still be linked from Settings.
- `src/ui/overlay.rs` (the card host).
- New views: cached songs, Home "See all", Home customise, rail pins and sort (`src/ui/home.rs`, `src/ui/chrome.rs`).

**Done when** it matches `discord.js:136-180`, `imports.js:547-584`, `fx.js:651-718`, `:888-916`, `cache.js:83-91`, `home.js:380-510`.

**Status (feat/w6-sound-import):**
- Sound panel: done. `src/ui/sound.rs` is a popover anchored above the player-bar button (fade + 10 px rise in 140 ms, out in 120 ms; outside click / Esc close). It has fx.js's 6 tabs, custom presets (save, rename, delete; stored in core `fx.presets`), volume gain (`fx.audio.volume`), the summary footer and Reset. Settings › Sound shows the same sections.
- Imports: done. `src/ui/import_dialog.rs` replaces the link modal: source chips, multi-link paste, detection, Import into, progress from core `ImportReading`/`ImportProgress` events (throttled to 80 ms), per-song status, Stop, and a summary with Open playlist. Integrations rows open it with the platform preselected; Liked songs use it too.
- Spotify playlists stopped at 100: the playlist path never used the `sp_dc` session and fell back to the 100-song embed page; the guest pager also assumed 100 per page and stopped quietly on the first failed page. Fixed, with fixture tests.
- Matcher: it now requires the artist, an exact title after removing noise, and a duration within 5 s. It refuses cover/remix/live/sped-up uploads unless the source title has the same word.
- Not done: the Discord preview card, the Spotify export-file and PKCE tabs, cached songs, and the Home "See all"/customise views and rail pins.

**Suggested order:**
1. W1, then W2. Together they fix the main complaint.
2. W3, after or with `feat/anim`.
3. W4 and W5 in parallel.
4. W6.

---

## 5. UX patterns to reuse from noxx-switcher (`E:\noxx-switcher` @ `87da923`, read-only)

**Shared already:**
- noxx's `src/motion.rs` is the switcher's `src/ui/motion.rs` with one extra `#![allow(dead_code)]` line, so the motion constants, `ease`, `anim` and `Fades` are already the same.
- noxx's `toggle`/`segmented`/`slider`/`dropdown` in `src/ui/widgets.rs:343-430`, `:659` come from the same lineage.

So the gap is the **settings organisation** and the **frame-pacing discipline**, not the widget look.

### 5.1 Settings layout and findability

- **Page:**
  - A 220 px left column: a "noxx switcher" tiny label, a 24/800 "Settings" title, a search field, then the section nav (`settings_view.rs:2600-2659`).
  - The right side scrolls, content capped at `max_w 820`. The tab swap fades in (`FADE_MS`, +4 px, `:2652-2656`).
  - noxx today puts the title above the nav and the pane (`settings.rs:274-289`) and has no search.
- **Search:**
  - Every row goes through `matches(q, section, title, desc)`: multi-word AND, also matched against the translated strings (`settings_view.rs:57-65`).
  - Matched words are highlighted at accent 0.28 (`highlighted`, `:67-100`).
  - While searching, all sections render; each section heading becomes a link to its tab (`:2356-2385`). Nav items without hits dim to 0.4 and items with hits get a 6 px accent dot (`:2546-2598`).
  - Clicking a result row opens its tab and **flashes** the row (accent 0.16 fading over 200 ms, `:2452-2474`, `open_settings_tab` `:2661-2685`).
  - "No settings match" empty state (`:2489-2510`).
- **Rows:**
  - `SRow { title, desc, control, below }` (`:43-50`): `below` puts wide controls (sliders, lists, theme editors) under the text instead of on the right.
  - Groups are 12 px radius `RAISED` cards with `SEP` hairlines and a `tiny()` group title (`:2399-2487`). noxx's `group()`/`row()` (`settings.rs:46-99`) already match this look; adopt `SRow` and `below` instead of the ad-hoc `slider_row` layout.
- **Sections:** 8 sections, each with a Lucide icon (`settings_view.rs:26-35`), a plain list and the tab remembered via `set_ui(… settings_tab)` (`:2678`).
  - noxx should keep **Tauri's 10 tab names** (behaviour and findability for existing noxx users) and use this presentation.
  - Add an "Audio" or "Sound" entry only as a link to the floating panel (W6).
- **Info card** for About and plugin-like blocks (`info_card`, `settings_view.rs:2246-2276`).

### 5.2 Widgets

| widget | switcher source | use in noxx for |
|---|---|---|
| switch 38×22, thumb slides in 160 ms, fill cross-fade via `Fades` | `widgets.rs:609-637` (`sw` wrapper with a 4 px hit pad, `role(Switch)`, `aria_toggled`, keyboard: `settings_view.rs:105-124`) | every toggle row (noxx's `toggle` has no role, aria or keyboard stop: `widgets.rs:399`) |
| segmented (3 px padded pill, 26 px items, accent selection) | `widgets.rs:555-607` | ≤4-option selects (search pos, theme mode, mini cover…) |
| dropdown → popup menu with a checked item | `settings_view.rs:139-193` + `overlay.rs:41-70` (`Item::act(...).checked()`) | Tauri selects with more options (palette style, sources, cache size, How many, Lyrics animation, language with a search field) |
| slider 180 px, 4 px track, 14 px knob, value label 52 px; **commits on release** for expensive settings (`pending_scale`) | `settings_view.rs:195-345` | UI scale and font scale (apply on release, as the switcher does), radius |
| inline text field (34 px, accent ring on focus, danger ring when invalid) | `settings_view.rs:360-393` | Discord line1/line2/largeText/custom button, which today open a modal |
| keyboard focus ring, tab order, modal focus traps | `keyboard.rs:1-20`, `KbFocus::kb` `:163-180` | every settings control (noxx has no tab navigation in settings) |
| menus, modals, toasts (140/160 ms pop-in) | `overlay.rs:679` `menu_layer`, `:745` `modal_layer`, `:937` `toasts_layer`, `:1068` `modal_frame` | the floating Audio card (W6), confirm boxes for cache clears (#110-113) |
| command palette (Ctrl+K: search accounts and commands) | `palette.rs:1-3` | optional: jump to any setting or view (a later idea) |
| spinner / indeterminate sweep (looping `with_animation(...).repeat()`) | `widgets.rs:63-100` | yt-dlp download, sync likes, update check |

### 5.3 Motion and frame pacing

- **One curve, nothing over 200 ms:**
  - `anim(ms)` clamps to 200 ms and honours the style (Off / Subtle / Smooth / Snappy) and reduce-motion (`motion.rs:120-129`).
  - Constants: `COLOR_MS 120`, `FADE_MS 160`, `MENU_MS 140`, `MODAL_MS 160`, `PAGE_MS 110`, cascade 20/120 (`motion.rs:13-27`).
  - noxx already has the same file, so keep using it. Every new transition in W1 to W6 must go through it (this also satisfies the user's under-200 ms rule).
- **Fill cross-fades** use the `Fades` tracker, not snaps (`motion.rs:208-262`).
- **Continuous animations without root re-renders:**
  - The switcher never runs a `cx.notify()` timer loop on its root.
  - Looping UI motion is a `with_animation(id, Animation::new(..).repeat(), …)` on the moving element (`widgets.rs:63-100`). GPUI drives those at the display rate and repaints only what is animating.
  - Heavy animated backdrops are a **short loop of pre-rendered CPU frames shown at about 4 fps**, with nothing scheduled while the window is inactive, minimised or motion is off (`ambient.rs:1-7`, `:242-300`).
- **Port for noxx:**
  - **W3:** move the shaped-cover morph, spin and ring into an element-local animation, or a small child `Entity` notified by its own vsync-paced loop, instead of `schedule_fx`'s root `cx.notify()` every 33 ms (`covers.rs:632-650`).
  - **W4:** replace the mini 33 ms `TICK` (`mini.rs:46`) the same way. The record rotation can be a `repeat()` animation over pre-rotated frames (ambient technique).
  - **W5:** the mesh float (`thMeshFloat`) and the album glow drift: pre-rendered frame loop (ambient technique). Lyrics line transitions: `with_animation` keyed by the active-line index, curve = the chosen lyrics easing (Tauri behaviour) over `0.45/speed` s.
  - Coordinate with `feat/anim` (`FrameRate` pref): its tier choice (30/60/120/display) should drive the vsync loop used above.

### 5.4 Per-workstream port list

| workstream | port from the switcher instead of reinventing |
|---|---|
| W1 Settings shell | `settings_card` layout, `matches`, `highlighted`, `SRow`/`Group` with `below`, nav hit dots, `open_settings_tab` + flash, the dropdown-as-menu, `text_field`, `sw` (role, aria, kb), `KbFocus`, remembered tab (`settings_view.rs:26-100`, `:105-393`, `:2246-2685`; `keyboard.rs`) |
| W2 Behaviour wiring | `slider_commit`/`pending_scale` for scale and font; confirm modals (`overlay.rs:745`, `:1068`); toasts with an action (`feedback.rs:1-12`) for "Applies after restart" and cache-clear results |
| W3 Covers / ring / seek | the frame-pacing rules of §5.3 (element-local `repeat()` animation, no root notify); `Fades` for hover fills; `anim()` for hover grow and lift (≤200 ms) |
| W4 Mini player | the `repeat()` animation and the ambient pre-rendered-frame loop for record rotation and wave idle; parking while inactive (`ambient.rs:5-7`) |
| W5 Backdrop / lyrics | `ambient.rs` CPU-rendered glow/mesh/aurora frame loop (`:1-7`, `:242-300`) for the mesh float and the album glow; `with_animation` + Tauri easing for lyric lines |
| W6 Panels / integrations | `menu_layer`/`modal_layer`/`modal_frame` (`overlay.rs:679-1124`) for the floating Audio card and the import modals; `spinner`/`sweep` for long operations; optionally `palette.rs` for jump-to-setting |
