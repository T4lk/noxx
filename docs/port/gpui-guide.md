# GPUI porting guide (from noxx-switcher → noxx music player)

Source of truth: `/home/cero/Projects/noxx-switcher` (abbrev. `SW/`). All `file:line` refs are into it.
Registry: `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/` (abbrev. `REG/`).

---

## 1. What `gpui-kit` 0.12 is

A facade crate (`REG/gpui-kit-0.12.0/src/lib.rs`, 215 lines). It pulls a *pinned* GPUI family and re-exports it:

| Import path              | Crate (package)                              | Feature (default on?)      |
|--------------------------|----------------------------------------------|----------------------------|
| `gpui_kit::*`            | `gpui` = **`gpui-pre =0.3.15`** (Zed GPUI)   | always                     |
| `gpui_kit::prelude::*`   | gpui's prelude (via the glob)                | always                     |
| `gpui_kit::platform`     | `gpui-pre-platform =0.3.15` (font-kit, wayland, runtime_shaders) | always (desktop) |
| `gpui_kit::base`         | `gpui-base 0.12` (Root, `Transition`, `TransitionState`, `MotionStatus`, `TestSupportExt`) | always |
| `gpui_kit::component`    | `gpui-component 0.12` (Input, Textarea, Scrollbar, Theme, Button, list, popover, dialog, notification, tooltip, menu, …) | `component` (on) |
| `gpui_kit::assets`       | `gpui-kit-assets 0.12` (Lucide `IconName`, `Assets`, `AllAssets`, `icon_assets!`) | `assets` (on) |

- Defaults: `gpui-pre, component, assets, x11, web-threads`. Optional: `gpui-fast` (alternate engine `gpui-fast 0.1.20`, same imports), `inspector`, `profiler`, `test-support`, `decimal`, `syntect`, `tree-sitter-*`, `speech`. The switcher uses **defaults only**.
- `gpui_kit::actions!` is a re-implementation that works without a crate named `gpui` (lib.rs:51). `#[doc(hidden)] pub use crate as gpui;` exists so `extern crate gpui_kit as gpui;` works if a macro insists on `gpui::`.
- `gpui_kit::application()` = platform application. `gpui_kit::init(cx)` = `gpui_component::init` (also inits base). `gpui_kit::open_window(opts, cx, |window, cx| -> Entity<V>)` wraps your view in `base::Root` and returns `(AnyWindowHandle, Entity<V>)` (lib.rs:184).
- Never add `gpui`/`gpui-pre` directly; everything goes through `gpui-kit`.

### Exact build files used by the switcher

`Cargo.toml` (root, relevant lines):
```toml
[package]
name = "noxx-switcher"
version = "0.1.0"
edition = "2024"

[workspace]
members = ["crates/*"]
resolver = "3"

[dependencies]
gpui-kit = "0.12.0"
flume = "0.12.0"
image = { version = "0.25.10", default-features = false, features = ["png", "jpeg", "webp", "gif", "bmp"] }
smallvec = "1"                 # for RenderImage::new(SmallVec<[image::Frame;1]>)
raw-window-handle = "0.6"      # HWND from a gpui Window
log = "0.4.35"
env_logger = "0.11.12"
serde = { version = "1.0.229", features = ["derive"] }
serde_json = "1.0.154"
anyhow = "1.0.105"
app-shell = { path = "crates/app-shell" }
windows-sys = { version = "0.101.0", features = ["Win32_Foundation", "Win32_System_Threading", "Win32_System_Diagnostics_ToolHelp", "Win32_UI_Shell", "Win32_UI_WindowsAndMessaging", "Win32_UI_Controls", "Win32_UI_HiDpi", "Win32_Graphics_Dwm", "Win32_Graphics_Gdi", "Win32_System_RemoteDesktop", "Win32_Security", "Win32_System_Console", "Win32_System_LibraryLoader"] }
windows-registry = "0.101.0"

[build-dependencies]
winresource = "0.1"
```
NOTE: the switcher puts `windows-sys`/`windows-registry` in plain `[dependencies]` (not `cfg(windows)`) — that is why it does not compile on Linux (see §7). For the player, put them under `[target.'cfg(windows)'.dependencies]`.
No `[profile.*]` sections. No `.cargo/config.toml`.

`rust-toolchain.toml`:
```toml
[toolchain]
channel = "1.100.1"
```
(README: "gpui-pre needs it".)

`build.rs` (whole file, SW/build.rs):
```rust
//! Embeds the app icon (resource id 1, which GPUI also uses for the window).
fn main() {
    println!("cargo:rerun-if-changed=assets/brand/noxx-switcher.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/brand/noxx-switcher.ico");
    res.set("ProductName", "noxx-switcher");
    res.set("FileDescription", "noxx-switcher");
    if let Err(e) = res.compile() {
        println!("cargo:warning=app icon not embedded: {e}");
    }
}
```
Icon **must be resource id 1** — GPUI's Windows backend loads resource 1 as the window/taskbar icon; the tray reuses it (`system/winops.rs:38` `LoadImageW(inst, MAKEINTRESOURCE(1), IMAGE_ICON, …)`).

Windows subsystem attr (SW/src/main.rs:1):
```rust
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
```

---

## 2. App bootstrap

### main.rs skeleton (SW/src/main.rs:15-126, trimmed)
```rust
use gpui_kit::*;
use std::borrow::Cow;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    // single instance / CLI handled BEFORE gpui starts (app_shell::ipc), see §5

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            // 1. fonts (before init so the theme can name them)
            if let Err(e) = cx.text_system()
                .add_fonts(assets::INTER.iter().map(|b| Cow::Borrowed(*b)).collect())
            { log::warn!("could not load Inter: {e:#}"); }
            // 2. kit + component theme
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
            {   // components (Input etc.) use the theme font/colours: align them
                use crate::theme::{ACCENT, MUTE, TEXT, c};
                let t = gpui_kit::component::Theme::global_mut(cx);
                t.font_family = assets::INTER_FAMILY.into();
                t.foreground = c(TEXT);
                t.muted_foreground = c(MUTE);
                t.caret = c(ACCENT);
                t.selection = c(ACCENT).opacity(0.28);
            }
            // 3. bounds: restore if visible on a current display, else centred
            let monitors: Vec<(f32,f32,f32,f32)> = cx.displays().iter().map(|d| {
                let b = d.bounds();
                (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height))
            }).collect();
            let bounds = match saved.filter(|b| b.visible_on(&monitors)) {
                Some(b) => Bounds::new(point(px(b.x), px(b.y)), size(px(b.w), px(b.h))),
                None => Bounds::centered(None, size(px(1180.0), px(760.0)), cx),
            };
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("noxx-switcher".into()),
                    appears_transparent: true,          // custom title bar
                    traffic_light_position: None,
                }),
                window_min_size: Some(size(px(900.0), px(600.0))),
                show: !start_hidden,
                focus: !start_hidden,
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                if let Some(h) = winframe::hwnd_of(window) {
                    // Win32 frame tweak must run AFTER this update (see gotchas)
                    cx.spawn(async move |cx| {
                        cx.background_executor().timer(std::time::Duration::from_millis(1)).await;
                        winframe::install(h);
                    }).detach();
                }
                cx.new(|cx| { let mut s = ui::Switcher::new(window, cx); s.start(cx); s })
            }).expect("failed to open the window");
            if !start_hidden { cx.activate(true); }
        });
}
```
- No transparency/blur window background is used (`window_background` left default = opaque). Background "blur" is faked by CPU-blurred images (§6).
- Window size persistence: `SavedBounds {x,y,w,h}` stored as JSON in settings `extra["NoxxWindowBounds"]` (SW/src/system/winops.rs:61-95; sanity: w≥400,h≥300, finite; `visible_on` checks a 120×40 title corner is on some monitor). Saved from `window.window_bounds().get_bounds()` (SW/src/ui/sys.rs:453-469), called on close/hide.
- Close interception: `window.on_window_should_close(cx, move |window, cx| weak.update(cx, |this, cx| this.on_close_request(window, cx)).unwrap_or(true))` (SW/src/ui/sys.rs:131-136). Return `false` to keep the window (hide-to-tray).

### Custom title bar / window controls (SW/src/ui/chrome.rs:133-200, 385-392)
```rust
// whole top bar is a drag area
div().h(px(TOPBAR_H)).flex().items_center().window_control_area(WindowControlArea::Drag) ...
// each button
self.surface(key, c(GROUND).opacity(0.0),
             if close { c(CLOSE_HOVER) } else { c(HOVER) },
             if close { c(0xC50F1F) } else { c(HIGHEST) }, 8.0, cx)
    .w(px(34.0)).h(px(30.0)).flex().items_center().justify_center()
    .window_control_area(WindowControlArea::Min /*Max/Close*/)
    .occlude()                       // keep the Drag area behind out of the hit test
    .child(icon(glyph, gsize, fg));  // Minus / Square (Copy when maximized) / X
```
Interactive widgets inside the drag bar (search box etc.) also get `.occlude()`.
**`window_control_area` is implemented only on Windows (native NC hit-test).** On Linux (x11/wayland) `on_hit_test_window_control` is a no-op (`REG/gpui-pre-linux-0.3.15/src/linux/wayland/window.rs:2039`). For Linux add explicit handlers: drag → `.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())`, min → `window.minimize_window()`, max → `window.zoom_window()`, close → `window.remove_window()` / `cx.quit()`; `window.show_window_menu(pos)` for right-click. Wayland may need client-side resize (`window.start_window_resize(edge)`), see `window.window_decorations()`.

Windows edge-to-edge frame (SW/src/winframe.rs, 193 lines, copy verbatim): GPUI hides the caption but keeps transparent L/R/B resize borders. `install(hwnd)` subclasses the window (`SetWindowSubclass`), returns 0 from `WM_NCCALCSIZE` (inset by frame only when maximized), does its own `WM_NCHITTEST` edge bands, keeps DWM shadow with `DwmExtendFrameIntoClientArea(cyTopHeight:1)` and `DWMWCP_ROUND`. HWND from a gpui Window:
```rust
pub fn hwnd_of(window: &gpui_kit::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}
```

### Assets (SW/src/assets.rs, 142 lines)
```rust
use gpui_kit::assets::{Assets, IconName, icon_assets};
use gpui_kit::*;
use std::borrow::Cow;

icon_assets!(pub AppIcons, [ Check, ChevronDown, Search, Play, X /* …only what you use */ ]);

pub struct AppAssets;
impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == MARK { return Ok(Some(Cow::Borrowed(include_bytes!("../assets/brand/noxx-switcher-mark.svg")))); }
        if let Some(b) = AppIcons.load(path)? { return Ok(Some(b)); }
        Assets.load(path)        // component library's own default icons
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut p = Assets.list(path)?; p.extend(AppIcons.list(path)?); p.sort(); p.dedup(); Ok(p)
    }
}

/// Static weights: DirectWrite does not pick weights out of a variable font loaded from memory.
pub const INTER: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),  include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"), include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/Inter-ExtraBold.ttf"),
];
pub const INTER_FAMILY: &str = "Inter";

/// A Lucide icon tinted explicitly (GPUI svgs do NOT inherit text colour).
pub fn icon(name: IconName, size: f32, color: Hsla) -> Svg {
    svg().path(name.path()).flex_none().size(crate::theme::px(size)).text_color(color)
}
```
Fonts live in `SW/assets/fonts/` (Inter 4.1, OFL) — copy them. Multiple `icon_assets!` sets can be chained (switcher also has `GuardIcons`, SW/src/ui/guard/icons.rs). Using an icon not listed → empty svg (`Ok(None)`), no compile error: add every `IconName` you use to the list. Brand mark: one-path SVG with `currentColor`, rendered via `svg().path(MARK).text_color(..)`.

---

## 3. Core patterns (real code)

### Architecture the switcher chose
One big root entity `Switcher` (SW/src/ui/mod.rs:123-226) with ~100 fields; views split across `impl Switcher` blocks in many files (`chrome.rs`, `list.rs`, `detail.rs`, `overlay.rs`, `settings_view.rs` …) returning `impl IntoElement`/`AnyElement`. Child entities are only: gpui-component `InputState`/`TextareaState`, tiny `Render` views for tooltips (`Tip`) and drag ghosts (`DragGhost`). Menus, modals, toasts, palette are **hand-rolled overlay layers** on the root, not gpui-component popovers/dialogs. gpui-component usage is only: `input::{Input, InputState, InputEvent, Textarea, TextareaState}`, `scroll::{Scrollbar, ScrollbarMode}`, `Theme`/`ThemeMode`.
For parallel agents on the player, prefer **several entities** (e.g. `PlayerBar`, `Library`, `Queue`, `Settings`) owned by a root view, each with its own `Render`, communicating via `EventEmitter`/`cx.subscribe` or a shared `Entity<PlayerState>` + `cx.observe` — this avoids merge conflicts on one giant struct. (The switcher itself has no `impl EventEmitter`; patterns below for those are standard gpui-pre 0.3 API.)

### Root view + Render (SW/src/ui/mod.rs:1671-1820)
```rust
impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root")
            .track_focus(&self.focus)
            .key_context("Switcher")
            .size_full().relative()
            .bg(c(GROUND)).font_family(INTER_FAMILY).text_color(c(TEXT))
            .flex().flex_col()
            .capture_key_down(cx.listener(Self::on_key))   // all keyboard goes here
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                // A release outside the window never reaches us: a move with the button up ends any drag.
                if ev.pressed_button != Some(MouseButton::Left) { this.end_pane_drag(cx); return; }
                ...
            }))
            .capture_any_mouse_up(cx.listener(|this, _: &MouseUpEvent, _, cx| { ... }))
            .children(ambient_layer).children(bg)
            .child(self.top_bar(window, cx))
            .child(body)
            .child(self.now_bar(cx))
            .children(self.toasts_layer())
            .children(self.menu_layer(window, cx))
            .children(self.modal_layer(window, cx))     // overlays last = on top
            .children(self.palette_layer(cx))
    }
}
```
Init in `new(window, cx)`: create child entities, subscriptions, `cx.focus_handle()`, scroll handles; then `window.focus(&me.focus, cx)` (mod.rs:436). Long-running work started in a separate `start(&mut self, cx)` called right after `cx.new` (spawning needs the entity, mod.rs:442).

### Child entities + subscriptions (SW/src/ui/mod.rs:233-330)
```rust
let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search accounts"));
let note   = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 10).placeholder("Add a note…"));
let pass   = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Vault password"));
let subs = vec![
    cx.subscribe_in(&search, window, |this: &mut Self, state, ev: &InputEvent, window, cx| match ev {
        InputEvent::Change => { this.query = state.read(cx).value().to_string(); this.refilter(); cx.notify(); }
        InputEvent::PressEnter { .. } => { /* act */ }
        _ => {}
    }),
    cx.subscribe_in(&note, window, |this: &mut Self, _s, ev: &InputEvent, _w, cx| {
        if let InputEvent::Blur = ev { this.save_note(cx); }
    }),
];
// store: _subs: Vec<Subscription>  (dropping a Subscription unsubscribes)
```
Set a value programmatically: `self.input.update(cx, |s, cx| s.set_value(text, window, cx));` / `s.set_placeholder("Tag name", window, cx)`.
Focus an input: `let h = self.input.read(cx).focus_handle(cx); window.focus(&h, cx);` — is-focused: `.focus_handle(cx).is_focused(window)`.
Render an input without the component chrome (noxx-styled wrapper div) (SW/src/ui/chrome.rs:227, overlay.rs:810-820):
```rust
div().h(px(38.0)).px(px(12.0)).rounded(rx(10.0)).bg(c(RAISED)).flex().items_center().text_size(tx(14.0))
    .child(Input::new(&self.modal_input).appearance(false))
// textarea: Textarea::new(&self.note_input).appearance(false)
```

Own events (standard gpui API, not used by the switcher):
```rust
pub enum LibraryEvent { Play(TrackId) }
impl EventEmitter<LibraryEvent> for Library {}
// in Library: cx.emit(LibraryEvent::Play(id));
// in parent:  cx.subscribe(&library, |this, _lib, ev: &LibraryEvent, cx| { ... }).detach() / store Subscription
// observe any change of a model entity: cx.observe(&player, |this, player, cx| cx.notify())
```

### cx.notify
Call `cx.notify()` after any state change that must re-render (every listener in the switcher ends with it). Inside `this.update(cx, |this, cx| ...)` from async code too.

### Keyboard: actions vs raw keys
The switcher does **not** use `actions!`/`bind_keys`; it handles keys in one `capture_key_down` handler (SW/src/ui/mod.rs:1445-1600):
```rust
fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
    let key = ev.keystroke.key.as_str();       // "escape", "enter", "up", "f5", "a"...
    let m = ev.keystroke.modifiers;             // m.control, m.alt, m.shift, m.platform
    if self.modal.is_some() && key == "escape" { self.close_modal(window, cx); cx.stop_propagation(); return; }
    ...
}
```
For the player, actions are cleaner (media keys, shortcuts). gpui_kit macro:
```rust
gpui_kit::actions!(noxx, [PlayPause, Next, Prev, Quit]);
// at startup:
cx.bind_keys([KeyBinding::new("space", PlayPause, Some("Player")), KeyBinding::new("ctrl-q", Quit, None)]);
// on the element that has .key_context("Player") and .track_focus(&focus):
.on_action(cx.listener(|this, _: &PlayPause, window, cx| { ... }))
```
(Input components consume keys when focused; bindings with a context only fire when focus is inside that context.)

### Focus handles
`focus: cx.focus_handle()` field; `.track_focus(&self.focus)` on root; `window.focus(&self.focus, cx)` to return focus after closing a modal (mod.rs:1366-1380). Note `window.focus` takes `cx` in this gpui version.

### Scrollable lists
Virtualized uniform-height list (SW/src/ui/list.rs:330-356):
```rust
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
// field: list_scroll: UniformListScrollHandle  (UniformListScrollHandle::new())
div().flex_1().min_h_0().relative()
    .child(
        uniform_list("account-list", count,
            cx.processor(move |this, range: std::ops::Range<usize>, _w, cx| {
                range.map(|p| { let row = this.rows[this.shown[p]].clone(); this.account_row(&row, p, cx) })
                     .collect::<Vec<_>>()
            }))
        .track_scroll(&self.list_scroll)
        .size_full().pt(px(2.0)).pb(px(10.0)),
    )
    .child(Scrollbar::vertical(&self.list_scroll).mode(ScrollbarMode::Hover).styles(|s| {
        s.track(|t| t.bg(c(PANEL).opacity(0.0)).width(px(10.0)))
         .thumb(|t| t.bg(c(HIGHEST)).width(px(6.0)).radius(px(3.0)))
         .thumb_hover(|t| t.bg(c(BRIGHT)).width(px(6.0)).radius(px(3.0)))
         .thumb_active(|t| t.bg(c(BRIGHTER)).width(px(6.0)).radius(px(3.0)))
    }))
```
Rows must all have the same height (`.h(px(row_h()))`). Scroll to row: `self.list_scroll.scroll_to_item(ix, ScrollStrategy::Center)` (gpui API).
Plain scroll area (SW/src/ui/detail.rs:205-212): field `detail_scroll: ScrollHandle`, element `div().id("detail").min_h_0().overflow_y_scroll().track_scroll(&self.detail_scroll)`; reset with `handle.set_offset(point(px(0.0), px(0.0)))` (mod.rs:261). Anything with `overflow_*_scroll` needs an `.id(..)`.
For variable-height long lists (albums grid, lyrics) gpui has `list(ListState)` and gpui-component has `virtual_list` — not used in the switcher.

### Images
- From a file path (avatars, cached art): `img(path_buf.clone()).size(px(44.0)).rounded(rx(12.0)).object_fit(ObjectFit::Cover)` (SW/src/ui/widgets.rs:163-168). GPUI caches decoded images per path.
- Generated pixels (SW/src/ui/ambient.rs:267-282): build BGRA bytes (note **BGRA order**: `out[i]=b, out[i+1]=g, out[i+2]=r`), then
  ```rust
  let buf = image::RgbaImage::from_raw(w, h, bgra).expect("sized");
  let frames: SmallVec<[image::Frame; 1]> = SmallVec::from_elem(image::Frame::new(buf), 1);
  let img_arc = Arc::new(RenderImage::new(frames));
  // draw: img(img_arc.clone()).size_full().object_fit(ObjectFit::Cover)
  // free GPU atlas when replaced: let _ = window.drop_image(old_arc);   (mod.rs:602-604)
  ```
  Do the CPU work off-thread (`cx.background_executor().spawn`), keep `Vec<Arc<RenderImage>>` in the view.
- URLs: the switcher never loads remote URLs into `img()` — it downloads with blocking `reqwest` on a worker, writes to the data-root cache, then `img(path)`. Do the same for cover art (deterministic, offline-friendly). `img("https://…")` also works in gpui-pre (uses gpui's http client) but is not exercised here. For in-memory bytes use `img(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))` (gpui API, untested in the switcher).
- No blur at draw time in GPUI: background images are blurred on the CPU once and cached (`prefs::blurred_copy`, SW/src/ui/prefs.rs:84-118: `image::open → thumbnail(960,960) → fast_blur(r) → save png` under `Cache/backgrounds/bg-<sha>.png`).

### Hover / pressed / active
Two approaches in use:
1. Plain gpui: `.hover(|s| s.bg(c(HOVER)))`, `.active(|s| s.bg(c(HIGHEST)))`, `.cursor_pointer()` (needs `.id()` for active).
2. The switcher's animated fills — `surface()` (SW/src/ui/mod.rs:1617-1660): tracks `self.hover`/`self.pressed: Option<SharedString>` via `.on_hover(cx.listener(...))` + `.on_mouse_down`, and paints a `Fades::layer` (absolute fill that cross-fades over `COLOR_MS`=120 ms, SW/src/ui/motion.rs:211-266). Pressed is cleared in the root `capture_any_mouse_up`. Use this when you want noxx's 120 ms colour transitions; reuse `motion.rs` verbatim.

Buttons: `Switcher::button(key, Option<IconName>, Option<label>, Kind, h, cx)` (SW/src/ui/widgets.rs:262-318), Kinds Raised/Accent/Danger/Quiet/OnRaised; segmented control (321-373); toggle switch 38×22 with sliding thumb (376-402).

### Tooltips (SW/src/ui/widgets.rs:222-244)
```rust
pub struct Tip(pub SharedString);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().font_family(INTER_FAMILY).px(px(9.0)).py(px(5.0)).rounded(rx(8.0))
            .bg(c(HIGHEST)).shadow(pop_shadow()).text_size(tx(12.0))
            .font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(self.0.clone())
    }
}
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}
// usage: some_stateful_div.tooltip(tip("Refresh (F5)"))     (element needs .id())
```
Tooltip views must set the font family themselves (they render outside the root).

### Context menus / popovers (SW/src/ui/overlay.rs:639-703, mod.rs:1341-1360)
Right-click → store `Menu { pos, items, epoch }` in the root and render a full-window absolute layer:
```rust
.on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, w, cx| {
    this.open_row_menu(&id, ev.position, cx);          // sets self.menu = Some(..); cx.notify()
}))
// menu_layer: full-size absolute div; click anywhere (L or R) closes it
div().id("menu-layer").absolute().top_0().left_0().size_full()
    .on_mouse_down(MouseButton::Left,  cx.listener(|this, _, _, cx| { this.menu = None; cx.notify(); }))
    .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| { this.menu = None; cx.notify(); }))
    .child(panel)
// panel: clamped to viewport (x.min(vw - w - 8).max(8)), bg POP, radius 12, pop_shadow(),
//        .occlude(), .on_mouse_down(Left|Right, |_, _, cx| cx.stop_propagation()),
//        .with_animation(epoch, anim(MENU_MS), |d, t| d.opacity(t).mt(px(4.0 * (1.0 - t))))
```
Anchoring a dropdown to a button: record button bounds with a `canvas` probe (SW/src/ui/widgets.rs:53-61):
```rust
pub fn probe(cell: &Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    let cell = cell.clone();
    canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
} // put inside the (relative) button; open the menu at cell.get().bottom_left()
```
Submenus supported (`Item::Sub`). Alternative: gpui `deferred(anchored().position(p).child(..))` — not used.

### Modals (SW/src/ui/overlay.rs:705-862, 870-915 `modal_frame`)
State `modal: Option<Modal{kind, epoch}>`. Layer = scrim `div().id("modal-scrim").absolute().size_full().occlude().bg(ca(SCRIM)).flex().items_center().justify_center()` with click-outside → close, containing panel `w(px(420)) bg(PANEL) rounded(16) px(24) py(22)`, shadow ring + `0 24 70 #000000B3`, `.occlude()` + stop_propagation on mouse_down, animated `opacity(t).mt(px(8.0*(1-t)))` over `MODAL_MS`=160. Escape/Enter are handled in `on_key` when `self.modal.is_some()`. On open with input: set value, focus input handle; on close: `window.focus(&self.focus, cx)`.

### Toasts (SW/src/ui/mod.rs:865-898, overlay.rs:863-930)
```rust
fn toast(&mut self, text: impl Into<SharedString>, kind: ToastKind, cx: &mut Context<Self>) {
    self.toast_seq += 1; let id = self.toast_seq;
    self.toasts.push(Toast { id, text: text.into(), kind, leaving: false });
    if self.toasts.len() > 3 { self.toasts.remove(0); }
    let life = if kind == ToastKind::Error { 5200 } else { 2600 };
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(Duration::from_millis(life)).await;
        let _ = this.update(cx, |this, cx| { if let Some(t) = this.toasts.iter_mut().find(|t| t.id == id) { t.leaving = true; cx.notify(); } });
        cx.background_executor().timer(Duration::from_millis(motion::FADE_MS + 20)).await;
        let _ = this.update(cx, |this, cx| { this.toasts.retain(|t| t.id != id); cx.notify(); });
    }).detach();
    cx.notify();
}
```
Rendered bottom-centred above the now-bar (`bottom(px(NOW_H + 30.0))`), bg HOVER (error: `0x3A2023` + DANGER icon), radius 12, in: `opacity(t).mt(10*(1-t))`, out: `opacity(1-t).mt(6*t)`; animation ids `("toast-in", id)` / `("toast-out", id)`.

### Animations (SW/src/ui/motion.rs, copy verbatim)
- noxx curve `cubic-bezier(.2,.8,.2,1)` = `motion::ease`; durations: `COLOR_MS 120`, `FADE_MS 160`, `MENU_MS 140`, `MODAL_MS 160`, `PAGE_MS 110`, `RAIL_MS 160`, cascade 20 ms step / 120 ms row; **nothing over 200 ms**. Styles Off/Subtle/Smooth/Snappy via `motion::set_style`.
- One-shot: `el.with_animation(id, motion::anim(motion::FADE_MS), |d, t| d.opacity(t))`. **The id is what restarts it**: include an epoch counter in the id (`("page", self.view_gen)`, `("modal-pop", epoch)`) and bump it to replay. Same id = animation plays once and then sticks at end state.
- Loop: `Animation::new(Duration::from_millis(900)).repeat()` + `with_transformation(Transformation::rotate(percentage(t)))` for spinners on an `Svg` (widgets.rs:64-72); indeterminate bar with `.repeat().with_easing(ease_in_out)` (widgets.rs:75-100).
- Retargetable values (width, progress): `base::TransitionState<f32>` field, `state.sample(target, motion::transition(ms), window, cx).value` each render; it requests frames only while running (SW/src/ui/chrome.rs:17-31, 70-125). Good fit for seek bar/volume smoothing.
- Reduce motion: `cx.set_reduce_motion(!animations_enabled)` (mod.rs:432) → `with_animation` draws the end state.

### Background work, timers, threads → UI
- Async on the UI thread with entity handle (WeakEntity): 
  ```rust
  cx.spawn(async move |this, cx| {
      let v = cx.background_executor().spawn(async move { blocking_io() }).await;  // thread pool
      let _ = this.update(cx, |this, cx| { this.v = v; cx.notify(); });              // Err if view dropped
  }).detach();
  ```
  (SW/src/ui/mod.rs:445-475). Always `.detach()` or store the `Task`; dropping a Task cancels it.
- Need `window` in the callback: `cx.spawn_in(window, async move |this, cx| { this.update_in(cx, |this, window, cx| …) })` (SW/src/ui/sys.rs:118-128, 704-710).
- Timer / polling loop (mod.rs:476-496, 513-527): `loop { …; cx.background_executor().timer(Duration::from_millis(2500)).await; }` and `break` when `this.update(..)` returns `Err` (view gone).
- Threads → UI via **flume** (no tokio anywhere in the switcher; HTTP is blocking `reqwest` on worker threads) (SW/src/ui/mod.rs:1298-1333):
  ```rust
  let (tx, rx) = flume::unbounded::<Msg>();
  std::thread::spawn(move || { let _ = tx.send(Msg::Status("..".into())); let _ = tx.send(Msg::Finished(Ok(()))); });
  cx.spawn(async move |this, cx| {
      while let Ok(msg) = rx.recv_async().await {
          let done = matches!(msg, Msg::Finished(_));
          let alive = this.update(cx, |this, cx| { /* apply */ cx.notify(); });
          if done || alive.is_err() { break; }
      }
  }).detach();
  ```
  The same pattern is the system event bus: one `flume::Sender<SysEvent>` stored in the view and cloned into tray/IPC/controller callbacks (`Arc<dyn Fn(..) + Send + Sync>`), drained by one `spawn_in` loop (SW/src/ui/sys.rs:117-128).
- **tokio bridging for the player** (noxx uses tokio+reqwest async): run a dedicated multi-thread tokio `Runtime` (e.g. `static RT: LazyLock<tokio::runtime::Runtime>`), `RT.spawn(fut)` and send results back over flume (or a `futures::channel::oneshot`) and `.await` that receiver inside `cx.spawn`. Do NOT `.await` tokio-specific futures directly on GPUI executors (no tokio reactor there). Audio thread → UI position updates: flume + a ~4–10 Hz throttle, or `Arc<AtomicU64>` read in a `timer` loop that only notifies on change (switcher's `tick()` hashes visible state and notifies only on change, mod.rs:532-558).

### Other APIs seen
- Clipboard: `cx.write_to_clipboard(ClipboardItem::new_string(text))` (mod.rs:926).
- Open URL: `cx.open_url(&url)` (mod.rs:929).
- File picker (SW/src/ui/settings_view.rs:865-880):
  ```rust
  let rx_ = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Use as background".into()) });
  cx.spawn(async move |this, cx| { let Ok(Ok(Some(paths))) = rx_.await else { return }; ... }).detach();
  ```
- Drag & drop between rows (SW/src/ui/list.rs:693-704): `.on_drag(DragRows{..}, |d, at, _w, cx| cx.new(|_| DragGhost{..}))`, `.drag_over::<DragRows>(|s,_,_,_| s.border_color(c(ACCENT)))`, `.on_drop(cx.listener(|this, d: &DragRows, _, cx| ...))`. Drag payload must be `Clone + 'static`; ghost is a `Render` view that offsets itself by `at`.
- Click count / modifiers: `.on_click(cx.listener(|this, ev: &ClickEvent, w, cx| { ev.click_count() >= 2; ev.modifiers().shift }))`.
- Window state: `window.is_maximized()`, `window.is_window_active()`, `window.viewport_size()`, `cx.quit()`, `cx.activate(true)`.

---

## 4. Theme module — the "noxx look" (SW/src/theme.rs, 308 lines; copy verbatim)

Colours are `u32` hex constants named by their noxx-dark value; draw with `c(HEX) -> Hsla` or `ca(0xRRGGBBAA)`. A thread-local `LOOK` remaps them at runtime for theme/accent presets, so a theme switch restyles everything without threading a palette.

| Token | Hex | noxx CSS equivalent (`ui/features/look-noxx.css`) |
|---|---|---|
| GROUND | `0x0C0C0D` | `--nx-ground` (window bg) |
| PANEL | `0x121213` | `--nx-panel` (cards) |
| RAISED | `0x19191B` | `--nx-raised` (buttons) |
| FIELD | `0x151517` | `--nx-field` (inputs) |
| HOVER | `0x222224` | `--nx-hover` |
| HIGHEST | `0x2E2E31` | `--nx-hi` (pressed, tooltips, scroll thumb) |
| BRIGHT | `0x3A3A3D` | scroll thumb hover |
| BRIGHTER | `0x46464A` | scroll thumb active |
| TEXT | `0xECECF0` | on-surface |
| DIM | `0x8B8B91` | `--nx-dim` |
| MUTE | `0x6A6A70` | `--nx-mute` |
| ACCENT / _HOVER / _PRESS | `0xE2E2E8` / `0xF2F2F6` / `0xCFCFD6` | `--nx-acc` (near-white) |
| ON_ACCENT | `0x0C0C0E` | `--nx-on-acc` |
| DANGER | `0xF07A7A` | |
| WARN | `0xE8C580` | |
| OK | `0x7FCB9A` | |
| CLOSE_HOVER | `0xE81123` (pressed `0xC50F1F`) | Windows close button |
| POP | `0x222225` | `--nx-pop` (menus) |
| RING | `0xECECF014` (on-surface 8%, inset 1px) | `--nx-ring` |
| SEP | `0xECECF01C` (on-surface 11%) | `--nx-sep` |
| SCRIM | `0x00000099` | modal scrim |

Themes (`apply`): `noxx` (above), `oled` (GROUND 000000, PANEL 0A0A0B, RAISED 141416, FIELD 0F0F10, HOVER/POP 1C1C1F, HIGHEST 28282C, BRIGHT 343439, BRIGHTER 404046, MUTE 66666C), `graphite` (GROUND 1A1B1E, PANEL 222327, RAISED 2A2B30, FIELD 25262A, HOVER 33343A, POP 2E2F35, HIGHEST 3E3F46, BRIGHT 4A4B53, BRIGHTER 56575F, DIM 9C9DA6, MUTE 7A7B84, TEXT E8E9EE). Accent presets: noxx E2E2E8, blue 8AB4F8, violet B39DFF, mint 7FCB9A, amber E8C580, rose F28FAD, coral F49B7A, cyan 6FD3E0; ACCENT_HOVER = mix 30% white, ACCENT_PRESS = mix 10% black, ON_ACCENT by WCAG contrast (`on_accent`). "See-through" (bg image) makes PANEL 0.80, FIELD 0.86, RAISED 0.88 alpha.

Metrics: `TOPBAR_H 64`, `CARD_R 16` (card radius = noxx `--nx-r`), `NOW_H 76` (bottom bar — mirrors noxx's now-playing bar!), `GAP 10`, rail 184 (64…280, icons-only <120), detail 340 (min 300), list min 440. Row heights by density: 46/58/68, avatars 34/44/52 with radius 9/12/14.

Scaling helpers — **always use these instead of `gpui_kit::px`** in views:
- `px(v)` = v × UI scale (0.9–1.25); `tx(v)` = text size × scale × font scale (0.85–1.2); `rx(v)` = radius × scale × corner style.
- Views do `use crate::theme::*; #[allow(unused_imports)] use crate::theme::{px, rx, tx};` after `use gpui_kit::*;` so the theme `px` shadows gpui's.

Typography (from usage): Inter; body 13–14 px; small 12; tiny section label `tiny()` = 10.5 px BOLD MUTE UPPERCASE (widgets.rs:16); titles 16 BOLD; weights MEDIUM/SEMIBOLD/BOLD; line-height e.g. `line_height(tx(20.0))` for 13.5 body.
Radii: buttons 8 (h<36) / 10; inputs 10–11; menus/toasts 12; cards & modals 16; tooltips 8; pills `h/2`.
Shadows: `pop_shadow()` = inset 1px RING + `0 18 48 #00000099`; modal = inset RING + `0 24 70 #000000B3`; `ring()` = inset 1px RING (widgets.rs:24-51).

---

## 5. `crates/app-shell` (all tests are logic-level with fakes; Windows impls in `src/win/*`, `#[cfg(windows)]`)

| Module | What | Reusable for player? |
|---|---|---|
| `paths` | data root `%APPDATA%\noxx-switcher`, `NOXX_SWITCHER_DATA_DIR` override, `userDataPath` relocation, folder layout mirroring the TcNo fork | Pattern yes; constants are switcher/fork-specific → copy & rename |
| `ipc` (+`win/singleton.rs`) | single instance: named mutex `noxx-switcher-singleton`, later instances forward argv as JSON line over a named pipe; traits `InstanceLock`/`ArgForwarder`/`ArgListener`, `acquire_or_forward`, in-process `LocalBus` fake | **Yes** (replaces tauri-plugin-single-instance); copy, rename mutex/pipe |
| `tray` (+`win/tray.rs`) | `Tray_Users.json` MRU (Steam-specific) + platform-neutral `TrayMenu` model + `TrayIcon` trait; `WindowsTray::spawn(menu, hicon, Arc<dyn Fn(TrayAction)>)` runs its own Win32 message thread | Win32 icon/menu part yes (Windows only, class `noxx-switcher-tray`); menu actions are Steam-specific → copy and replace `TrayAction` |
| `settings` | `AppSettings` JSON (fork-compatible subset, `extra` map for unknown keys) | Pattern only; player keeps its own settings schema |
| `discord` | Discord RPC over `\\.\pipe\discord-ipc-N` (frame codec, handshake, `Manager<C: DiscordConnector>`); off without app id | **Yes**, but noxx already uses `discord-rich-presence` crate (cross-platform) — keep that unless you want zero deps |
| `crash` | panic hook → `CrashDump.json` (redacted), pending/discard; local only | **Yes**, generic (needs `redact`) |
| `redact` | secret redaction for logs/dumps | Yes |
| `i18n` | fork JSON catalogs embedded from `resources/`, `{var}` substitution, rebrand TcNo→noxx-switcher | Engine generic-ish; catalogs/rebrand switcher-specific → copy engine only |
| `foreground` | `AnimationGate`: pause animations when a fullscreen app is foreground or Steam game running (WinEvent hooks) | Useful (pause visualizer/ambient); copy, drop the Steam registry signal |
| `screen_privacy`, `secure_clipboard`, `streamer`, `controller` (XInput nav), `winreg` (Run key, URL scheme), `stats`, `stability`, `importer`, `cli`, `fsutil` | switcher/fork features | `controller`, `winreg` (start with Windows), `fsutil` (atomic write, BOM read) are handy; the rest not |

Verdict: **copy, don't depend.** It's `publish = false`, hard-codes `APP_NAME = "noxx-switcher"` (lib.rs) used in mutex/pipe/tray class/data root/i18n rebrand, and is full of TcNo-fork/Steam specifics. Its non-Windows build compiles but the system objects (`NamedMutexLock`, `PipeForwarder`, `PipeListener`, `WindowsTray`, `CurrentUserRegistry`, `WindowsForegroundSignals`, `SecureClipboard::system`, `StreamerMode::system`, `ControllerService::xinput`) exist **only under `cfg(windows)`**, so a Linux build must gate their use. On Linux `cargo test -p app-shell` = 106 passed / 6 failed (paths/importer assume `%APPDATA%`/Windows paths; crash hook test). Recommended: create `crates/player-shell` by copying `ipc.rs`, `win/singleton.rs`, `crash.rs`, `redact.rs`, `fsutil.rs`, `tray.rs`+`win/tray.rs` (genericised), `foreground.rs`+`win/hooks.rs`, with `APP_NAME = "noxx"`.

---

## 6. Gotchas found in the switcher

1. **Re-entrancy**: Win32 calls that change the frame/visibility (`SetWindowPos(SWP_FRAMECHANGED)`, `ShowWindow` hide/show) synchronously re-enter GPUI's window handlers, which need the `App` unborrowed → panic/borrow error if done inside an update. Always defer: `cx.spawn(async move |_, cx| { cx.background_executor().timer(Duration::from_millis(1)).await; win32_call(h); }).detach();` (main.rs:104-114, ui/sys.rs:388-424).
2. **Frameless window on Windows** keeps see-through L/R/B resize borders → use `winframe.rs` subclass (above).
3. **Fonts**: DirectWrite won't select weights from a variable font loaded from memory → embed static weight TTFs. Call `add_fonts` before `gpui_kit::init`, and set `Theme::global_mut(cx).font_family` so components match. Tooltip/drag-ghost views render outside the root: set `.font_family(INTER_FAMILY)` on them.
4. **SVG icons don't inherit text colour** → always `.text_color(color)` on the `svg()` (widgets.rs:261). Icons not listed in `icon_assets!` silently render nothing.
5. **No backdrop blur / no CSS blur** → bake blurred images on the CPU (prefs.rs:84, ambient.rs:3). Ambient animated backgrounds = pre-rendered `RenderImage` frames swapped at ~4 fps; paused when window inactive/minimised/fullscreen game; release old frames with `window.drop_image`.
6. **Mouse-up outside the window is never delivered**: end drags on a `mouse_move` with no button pressed (mod.rs:1784-1792) plus `capture_any_mouse_up` on the root.
7. **`window_control_area` is Windows-only** (no-op on Linux x11/wayland) — add explicit `start_window_move`/`minimize_window`/`zoom_window` handlers for Linux. Use `.occlude()` on controls inside a Drag area.
8. Animation ids must change to replay an animation (epoch counters); a fixed id plays once. Cap durations at 200 ms (noxx rule). `cx.set_reduce_motion` honours the user setting.
9. Repaint economy: background tick loops hash visible state and `cx.notify()` only on change (mod.rs:532-558); `TransitionState` only requests frames while running. Do the same for playback position (don't notify at audio rate).
10. Overlays (menus, modals, palettes) need `.occlude()` and `stop_propagation` on their own mouse_down, or clicks fall through to the layer that closes them.
11. Real-system side effects (tray, mutex/pipe, registry, hooks) are created **only** when `NOXX_SWITCHER_DATA_DIR` is unset (`system::is_real()`, SW/src/system/mod.rs:24). Keep that rule: `NOXX_DATA_DIR=/tmp/x` → isolated dev run with no tray/single-instance.
12. The window HWND is `None` on non-Windows; every Win32 helper is behind `Option<isize>`.

### How the switcher tests UI
- **No GPUI UI tests** (`#[gpui_kit::test]`, `TestAppContext`, `test-support` are unused). 77 `#[test]`s in `src/` test pure logic (theme contrast, motion curve, saved bounds, ambient frame render, filters…); crates have their own unit tests with fakes (`LocalBus`, fake registry, fake foreground signals).
- Dev/fake knobs (debug builds): `NOXX_SWITCHER_DATA_DIR=<dir>` (isolated data root, disables tray/pipe/registry/hooks), `NOXX_SWITCHER_DEMO=palette|stability|crash|palette:<q>` (opens a surface at start for screenshots, ui/sys.rs:251-275), `NOXX_SWITCHER_OFFLINE_FAKE=1` (scripted fake Steam backend, ui/guard/fake.rs), `NOXX_SWITCHER_FAKE_CONF=empty|ratelimit|error`, `NOXX_SWITCHER_FORK_APPDATA` (import source override). Manual real-system tests are `#[ignore]` (e.g. `real_tray_icon_comes_and_goes`, winops.rs).
- gpui-kit offers a real headless UI harness if wanted: `[dev-dependencies] gpui-kit = { version = "0.12.0", features = ["test-support"] }`, `#[gpui_kit::test]`, `gpui_kit::test::{TestWindowExt, TestAppContextExt, TestSupportExt, ElementSnapshot}` (find by id, click, press keys, scroll, assert focus/state; `REG/gpui-kit-0.12.0/TESTING.md`). Import test types explicitly so the glob doesn't shadow `#[test]`.

---

## 7. Build results (this machine, Linux, rustc 1.100.1)

- `rustup target list --installed`: `x86_64-pc-windows-gnu`, `x86_64-unknown-linux-gnu`. **No `x86_64-pc-windows-msvc`.** `x86_64-w64-mingw32-gcc` is installed (`/usr/bin`).
- `cargo check` (Linux host) of a copy of the switcher, fresh target dir: **fails after 42 s wall** (5 min CPU) with 24 errors, all in the `noxx-switcher` bin; every dependency including all of gpui-kit/gpui-pre and all workspace crates (app-shell, cs2-*, sg-vault, steam-*, sweeps) check fine. Errors = Windows-only code used unconditionally:
  - `std::os::windows` / `CommandExt::creation_flags` (src/steam/process.rs:4,62; src/system/launch.rs:159,166,200,213; src/system/runafter.rs:6,59)
  - `windows_registry::CURRENT_USER/LOCAL_MACHINE` (src/steam/mod.rs:21,27,232) — `windows-registry` crate is empty on Linux
  - app-shell `cfg(windows)` items: `ipc::{NamedMutexLock, PipeForwarder, PipeListener}`, `tray::WindowsTray`, `winreg::CurrentUserRegistry`, `foreground::WindowsForegroundSignals`, `importer::SystemProcessProbe`, `StreamerMode::system`, `SecureClipboard::system`, `ControllerService::xinput` (src/main.rs:35-36, src/ui/sys.rs:48,153,167,177,188, src/ui/mod.rs:392,567, src/ui/prefs.rs:527, src/store.rs:80, src/ui/settings_view.rs:2100,2138)
  - (`windows-sys` itself compiles on Linux; `src/winframe.rs`/`winops.rs` didn't error at check level but would fail at link.)
- `cargo check --target x86_64-pc-windows-gnu` of the switcher: **passes, 53 s**, no errors (1 dead-code warning in sg-vault).
- A minimal gpui-kit 0.12 hello-world (`gpui_kit::application().with_assets(gpui_kit::assets::Assets)…open_window`) **builds and links on Linux** with `cargo build` in 1 m 02 s (518 crates, switcher's Cargo.lock reused, `--offline` OK — registry already has everything). Debug binary is **~800 MB** → add to the player:
  ```toml
  [profile.dev]
  debug = "line-tables-only"
  [profile.dev.package."*"]
  opt-level = 2        # noxx already uses this; also makes GPUI usable in debug
  ```
- The same hello-world **cross-builds and links for `x86_64-pc-windows-gnu`** (`cargo build --target x86_64-pc-windows-gnu`, 1 m 07 s, 690 MB debug .exe, no warnings; `runtime_shaders` means no fxc.exe needed). Not run-tested (no Windows here). MSVC target is not installed, so release builds for distribution should still be done on Windows (MSVC) or accept a mingw build.
- Scratch copies used: `<scratchpad>/switcher-copy` (logs `check.log`, `check-win.log`) and `<scratchpad>/hello` (logs `hello-build.log`, `hello-win.log`).

Recommendations for the player workspace so agents can verify on Linux:
- Put all Win32 code behind `#[cfg(windows)]` modules with no-op/alt impls for Linux (title-bar buttons via gpui window methods, no subclass, no tray or use a cross-platform tray later).
- Windows-only deps under `[target.'cfg(windows)'.dependencies]`.
- Agents verify with `cargo check` (Linux) **and** `cargo check --target x86_64-pc-windows-gnu`. Use a shared `CARGO_TARGET_DIR` per agent worktree to avoid lock contention.
- Copy `Cargo.lock` from the switcher as a starting point to get identical gpui-pre/gpui-kit resolutions offline.
