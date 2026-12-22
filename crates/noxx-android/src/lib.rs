//! The native library the noxx APK loads. `android-activity` calls [`android_main`] on its
//! own thread; it sets up the app's folders, the log and GPUI's Android platform, then runs
//! noxx as on the desktop. It returns when the activity is destroyed.

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    // noxx and noxx-core keep everything under NOXX_DATA_DIR; the default download folder
    // comes from HOME and temp files from TMPDIR. All inside the app's private storage.
    let data = app.internal_data_path();
    match &data {
        Some(data) => {
            let tmp = data.join("tmp");
            let _ = std::fs::create_dir_all(&tmp);
            // SAFETY: nothing else of ours runs yet, and no other thread reads the
            // environment this early.
            unsafe {
                std::env::set_var("NOXX_DATA_DIR", data);
                std::env::set_var("HOME", data);
                std::env::set_var("TMPDIR", &tmp);
            }
            forget_web_pages(data);
        }
        None => {}
    }
    // Only now: the log file is in the data folder.
    noxx::start_logging(Box::new(android_logger::AndroidLogger::new(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("noxx"),
    )));
    log::info!("android_main");
    if data.is_none() {
        log::error!("no internal data path: settings and the library won't be kept");
    }

    let _platform = gpui_mobile::android::jni::init_platform(&app);
    insets::watch(app.clone());
    // Links open in the browser through an Intent; sign-ins use an in-app WebView.
    noxx::platform::set_url_opener(Box::new(|url| gpui_mobile::android::jni::open_url(url)));
    noxx::platform::set_web_login(Box::new(weblogin::sign_in));
    // Lock screen / notification player and the playback service (dev.noxx.NoxxMedia).
    noxx::android_media::set_sink(Box::new(media::update));
    // Back on the first page: to the background, playing on (finishing would end the process).
    noxx::set_back_to_background(Box::new(to_background));
    // A light tick on long-press menus, likes and confirmed swipes.
    noxx::set_haptic(Box::new(haptic));
    noxx::set_share_text(Box::new(share_text));
    // "Keep awake" while playing: the window keeps the screen on. NativeActivity posts the
    // flag change to the UI thread, so this may run on any thread.
    let window = app.clone();
    noxx::set_keep_screen_on(Box::new(move |on| {
        use android_activity::WindowManagerFlags as F;
        let (add, remove) = if on { (F::KEEP_SCREEN_ON, F::empty()) } else { (F::empty(), F::KEEP_SCREEN_ON) };
        window.set_window_flags(add, remove);
    }));
    noxx::run();
    log::info!("android_main: noxx returned");

    // Android may keep the process and start the next activity's `android_main` on a new
    // thread. GPUI's platform (set once per process) still holds the old thread's looper, so
    // building the App again panics with "must construct App on main thread". End the process
    // so the next launch starts clean. `_exit`, not `exit`: running atexit handlers and
    // static destructors while the audio and network threads still run crashed the
    // process on its way out (a native fatal signal, a tombstone and a crash dialog).
    unsafe extern "C" {
        fn _exit(status: i32) -> !;
    }
    // SAFETY: ends the process at once; nothing after this runs.
    unsafe { _exit(0) }
}

/// The system bars' insets. From API 35 the app draws edge to edge, and gpui-mobile takes its
/// safe area from NativeActivity's content rect, which is now the whole window, so it reports
/// nothing. We ask the decor view for its `WindowInsets` over JNI instead and hand them to noxx.
#[cfg(target_os = "android")]
mod insets {
    use std::time::Duration;

    use android_activity::AndroidApp;
    use jni::objects::{JObject, JValue};
    use jni::{Env, JavaVM, jni_sig, jni_str};

    /// Polls the insets on a background thread for the life of the process. The decor view
    /// has none until it is attached, so we start fast; afterwards a slower poll picks up
    /// rotation and window resizes (gpui-mobile owns the event loop, so there is no event to
    /// hook here).
    pub fn watch(app: AndroidApp) {
        let spawned = std::thread::Builder::new().name("noxx-insets".into()).spawn(move || {
            // SAFETY: android-activity hands us the process's JavaVM, valid for its lifetime.
            let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
            let mut last = None;
            let mut warned = false;
            let mut tick = 0u32;
            loop {
                match vm.attach_current_thread(|env| read(env, &app)) {
                    Ok(Some(insets)) => {
                        if last != Some(insets) {
                            log::info!(
                                "system insets: top {} bottom {} (logical px)",
                                insets.0,
                                insets.1
                            );
                            noxx::set_system_insets(insets.0, insets.1);
                            last = Some(insets);
                        }
                    }
                    // Not attached yet.
                    Ok(None) => {}
                    Err(e) => {
                        if !warned {
                            log::warn!("reading the system insets failed: {e}");
                            warned = true;
                        }
                    }
                }
                // Every 100 ms for the first 3 s (or until we have them), then every 500 ms.
                tick += 1;
                let fast = last.is_none() && tick <= 30;
                std::thread::sleep(Duration::from_millis(if fast { 100 } else { 500 }));
            }
        });
        if let Err(e) = spawned {
            log::warn!("can't start the insets thread: {e}");
        }
    }

    /// `(top, bottom)` in logical px, or `None` while the view has no insets yet.
    fn read(env: &mut Env, app: &AndroidApp) -> jni::errors::Result<Option<(f32, f32)>> {
        let result = read_inner(env, app);
        // A Java exception (e.g. NoSuchMethodError on an old API) must not stay pending.
        if env.exception_check() {
            env.exception_clear();
        }
        result
    }

    fn read_inner(env: &mut Env, app: &AndroidApp) -> jni::errors::Result<Option<(f32, f32)>> {
        // SAFETY: a global reference android-activity keeps for the activity's lifetime.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let window =
            call_obj(env, &activity, jni_str!("getWindow"), jni_sig!("()Landroid/view/Window;"))?;
        if window.is_null() {
            return Ok(None);
        }
        let decor =
            call_obj(env, &window, jni_str!("getDecorView"), jni_sig!("()Landroid/view/View;"))?;
        if decor.is_null() {
            return Ok(None);
        }
        // Null until the view is attached to the window.
        let insets = call_obj(
            env,
            &decor,
            jni_str!("getRootWindowInsets"),
            jni_sig!("()Landroid/view/WindowInsets;"),
        )?;
        if insets.is_null() {
            return Ok(None);
        }

        let (top, bottom) = match bars_api30(env, &insets) {
            Ok(v) => v,
            // Before API 30 (minSdk is 26): the deprecated system window insets.
            Err(_) => {
                env.exception_clear();
                let top = env
                    .call_method(
                        &insets,
                        jni_str!("getSystemWindowInsetTop"),
                        jni_sig!("()I"),
                        &[],
                    )?
                    .i()?;
                let bottom = env
                    .call_method(
                        &insets,
                        jni_str!("getSystemWindowInsetBottom"),
                        jni_sig!("()I"),
                        &[],
                    )?
                    .i()?;
                (top, bottom)
            }
        };

        let resources = call_obj(
            env,
            &activity,
            jni_str!("getResources"),
            jni_sig!("()Landroid/content/res/Resources;"),
        )?;
        let metrics = call_obj(
            env,
            &resources,
            jni_str!("getDisplayMetrics"),
            jni_sig!("()Landroid/util/DisplayMetrics;"),
        )?;
        let density = env.get_field(&metrics, jni_str!("density"), jni_sig!("F"))?.f()?;
        if density.is_nan() || density <= 0.0 {
            return Ok(None);
        }
        Ok(Some((top as f32 / density, bottom as f32 / density)))
    }

    /// `insets.getInsets(Type.systemBars() | Type.displayCutout())`, top and bottom in
    /// physical px. API 30+.
    fn bars_api30(env: &mut Env, insets: &JObject) -> jni::errors::Result<(i32, i32)> {
        let types = jni_str!("android/view/WindowInsets$Type");
        let bars =
            env.call_static_method(types, jni_str!("systemBars"), jni_sig!("()I"), &[])?.i()?;
        let cutout =
            env.call_static_method(types, jni_str!("displayCutout"), jni_sig!("()I"), &[])?.i()?;
        let rect = env
            .call_method(
                insets,
                jni_str!("getInsets"),
                jni_sig!("(I)Landroid/graphics/Insets;"),
                &[JValue::Int(bars | cutout)],
            )?
            .l()?;
        if rect.is_null() {
            return Ok((0, 0));
        }
        let top = env.get_field(&rect, jni_str!("top"), jni_sig!("I"))?.i()?;
        let bottom = env.get_field(&rect, jni_str!("bottom"), jni_sig!("I"))?.i()?;
        Ok((top, bottom))
    }

    fn call_obj<'local>(
        env: &mut Env<'local>,
        obj: &JObject,
        name: &jni::strings::JNIStr,
        sig: jni::signature::MethodSignature,
    ) -> jni::errors::Result<JObject<'local>> {
        env.call_method(obj, name, sig, &[])?.l()
    }
}

/// noxx's in-app sign-in page: `dev.noxx.NoxxWebLogin` (android/app/src/main/java) shows a
/// full-screen WebView over the app and watches its cookie jar; this side starts it and polls
/// until the wanted cookie is set, the page goes to a hand-off host, the user backs out, or it
/// times out.
#[cfg(target_os = "android")]
mod weblogin {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use gpui_mobile::android::jni::{activity, find_app_class, get_string, with_env};
    use jni::objects::JValue;
    use jni::{jni_sig, jni_str};
    use noxx::platform::{WebLogin, WebLoginEnd, WebLoginRequest};

    const CLASS: &str = "dev.noxx.NoxxWebLogin";
    const POLL: Duration = Duration::from_millis(400);
    const LIFETIME: Duration = Duration::from_secs(600);

    static BUSY: AtomicBool = AtomicBool::new(false);

    /// Blocks until signed in (the page's cookies for `req.cookie_urls`), handed off, closed,
    /// or timed out.
    pub fn sign_in(req: &WebLoginRequest) -> Result<WebLogin, WebLoginEnd> {
        if BUSY.swap(true, Ordering::SeqCst) {
            return Err(WebLoginEnd::Failed("Another sign-in is already open. Finish or close it first.".into()));
        }
        let r = run(req);
        BUSY.store(false, Ordering::SeqCst);
        r
    }

    fn run(req: &WebLoginRequest) -> Result<WebLogin, WebLoginEnd> {
        let failed = |e: String| WebLoginEnd::Failed(e);
        let user_agent = with_env(|env| {
            let act = activity(env)?;
            let cls = find_app_class(env, CLASS)?;
            let ua = env
                .call_static_method(
                    &cls,
                    jni_str!("userAgent"),
                    jni_sig!("(Landroid/app/Activity;Z)Ljava/lang/String;"),
                    &[JValue::Object(&act), JValue::Bool(req.desktop)],
                )
                .and_then(|v| v.l())
                .map_err(|e| clear(env, e))?;
            let ua_s = get_string(env, &ua);
            let url = env.new_string(req.url).map_err(|e| e.to_string())?;
            let cookie_urls = env.new_string(req.cookie_urls.join(",")).map_err(|e| e.to_string())?;
            let cookie = env.new_string(req.cookie).map_err(|e| e.to_string())?;
            let hand_off = env.new_string(req.hand_off.join(",")).map_err(|e| e.to_string())?;
            env.call_static_method(
                &cls,
                jni_str!("start"),
                jni_sig!(
                    "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"
                ),
                &[
                    JValue::Object(&act),
                    JValue::Object(&url),
                    JValue::Object(&cookie_urls),
                    JValue::Object(&cookie),
                    JValue::Object(&ua),
                    JValue::Object(&hand_off),
                ],
            )
            .map_err(|e| clear(env, e))?;
            Ok(ua_s)
        })
        .map_err(|e| {
            log::warn!("in-app sign-in: can't open the page: {e}");
            failed(format!("Couldn't open the sign-in page: {e}"))
        })?;

        let end = Instant::now() + LIFETIME;
        loop {
            std::thread::sleep(POLL);
            // `isOpen` before the outcomes: the page sets its outcome before it closes, so a
            // closed page with neither means the user backed out.
            let (open, cookies, handed_off) = with_env(|env| {
                let cls = find_app_class(env, CLASS)?;
                let open = env
                    .call_static_method(&cls, jni_str!("isOpen"), jni_sig!("()Z"), &[])
                    .and_then(|v| v.z())
                    .map_err(|e| clear(env, e))?;
                let res = env
                    .call_static_method(&cls, jni_str!("result"), jni_sig!("()Ljava/lang/String;"), &[])
                    .and_then(|v| v.l())
                    .map_err(|e| clear(env, e))?;
                let res = get_string(env, &res);
                let off = env
                    .call_static_method(&cls, jni_str!("handedOff"), jni_sig!("()Ljava/lang/String;"), &[])
                    .and_then(|v| v.l())
                    .map_err(|e| clear(env, e))?;
                Ok((open, res, get_string(env, &off)))
            })
            .map_err(failed)?;
            if !cookies.is_empty() {
                log::info!("in-app sign-in: signed in");
                return Ok(WebLogin { cookies, user_agent });
            }
            if !handed_off.is_empty() {
                log::info!("in-app sign-in: {handed_off} continues in the browser");
                return Err(WebLoginEnd::HandOff(handed_off));
            }
            if !open {
                return Err(failed("Sign-in cancelled.".into()));
            }
            if Instant::now() >= end {
                let _ = with_env(|env| {
                    let act = activity(env)?;
                    let cls = find_app_class(env, CLASS)?;
                    env.call_static_method(
                        &cls,
                        jni_str!("cancel"),
                        jni_sig!("(Landroid/app/Activity;)V"),
                        &[JValue::Object(&act)],
                    )
                    .map(drop)
                    .map_err(|e| clear(env, e))
                });
                return Err(failed("Sign-in timed out. Start it again from noxx.".into()));
            }
        }
    }

    /// A failed call may leave a Java exception pending; it must not stay.
    fn clear(env: &mut jni::Env, e: jni::errors::Error) -> String {
        if env.exception_check() {
            env.exception_clear();
        }
        e.to_string()
    }
}

/// The system media player: `dev.noxx.NoxxMedia` (android/app/src/main/java) runs the
/// MediaSession, its notification, audio focus and the mediaPlayback foreground service. noxx
/// sends it the track and playback state through [`update`] (on noxx's "noxx-media" thread);
/// its buttons come back through `nativeAction` as the same media actions the desktop's
/// media keys produce.
#[cfg(target_os = "android")]
mod media {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use gpui_mobile::android::jni::{activity, find_app_class, with_env};
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str};
    use noxx::android_media::{MediaAction, PlaybackState, Update};

    const CLASS: &str = "dev.noxx.NoxxMedia";
    static INIT: AtomicBool = AtomicBool::new(false);

    struct Error(String);
    impl From<jni::errors::Error> for Error {
        fn from(e: jni::errors::Error) -> Self {
            Error(e.to_string())
        }
    }
    impl From<String> for Error {
        fn from(e: String) -> Self {
            Error(e)
        }
    }

    pub fn update(u: Update) {
        let what = match &u {
            Update::NowPlaying(_) => "metadata",
            Update::Playback(_) => "playback",
            Update::Flags { .. } => "flags",
            Update::Loading(_) => "loading",
            Update::Enabled(_) => "enabled",
            Update::Shutdown => "release",
        };
        let res = with_env(|env| {
            let r = env.with_local_frame(16, |env| -> Result<(), Error> { call(env, &u) });
            if env.exception_check() {
                env.exception_clear();
            }
            r.map_err(|e| e.0)
        });
        if let Err(e) = res {
            log::warn!("media session ({what}): {e}");
        }
    }

    fn call(env: &mut jni::Env, u: &Update) -> Result<(), Error> {
        let cls = find_app_class(env, CLASS)?;
        if !INIT.swap(true, Ordering::SeqCst) {
            let act = activity(env)?;
            env.call_static_method(
                &cls,
                jni_str!("init"),
                jni_sig!("(Landroid/app/Activity;)V"),
                &[JValue::Object(&act)],
            )?;
        }
        match u {
            Update::NowPlaying(np) => {
                let title = env.new_string(&np.title)?;
                let artist = env.new_string(&np.artist)?;
                let album = env.new_string(np.album.as_deref().unwrap_or(""))?;
                let cover: JObject = match np.cover.as_deref() {
                    Some(c) => env.new_string(c)?.into(),
                    None => JObject::null(),
                };
                let dur = np.duration.map_or(-1, |d| d.as_millis() as i64);
                env.call_static_method(
                    &cls,
                    jni_str!("setMetadata"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;J)V"),
                    &[
                        JValue::Object(&title),
                        JValue::Object(&artist),
                        JValue::Object(&album),
                        JValue::Object(&cover),
                        JValue::Long(dur),
                    ],
                )?;
            }
            Update::Playback(p) => {
                let (state, pos) = match *p {
                    PlaybackState::Stopped => (0, None),
                    PlaybackState::Paused { position } => (1, position),
                    PlaybackState::Playing { position } => (2, position),
                };
                let pos = pos.map_or(-1, |d| d.as_millis() as i64);
                env.call_static_method(
                    &cls,
                    jni_str!("setPlayback"),
                    jni_sig!("(IJ)V"),
                    &[JValue::Int(state), JValue::Long(pos)],
                )?;
            }
            Update::Flags { liked, shuffle } => {
                env.call_static_method(
                    &cls,
                    jni_str!("setFlags"),
                    jni_sig!("(ZZ)V"),
                    &[JValue::Bool(*liked), JValue::Bool(*shuffle)],
                )?;
            }
            Update::Loading(on) => {
                env.call_static_method(
                    &cls,
                    jni_str!("setLoading"),
                    jni_sig!("(Z)V"),
                    &[JValue::Bool(*on)],
                )?;
            }
            Update::Enabled(on) => {
                env.call_static_method(
                    &cls,
                    jni_str!("setEnabled"),
                    jni_sig!("(Z)V"),
                    &[JValue::Bool(*on)],
                )?;
            }
            Update::Shutdown => {
                env.call_static_method(&cls, jni_str!("release"), jni_sig!("()V"), &[])?;
            }
        }
        Ok(())
    }

    /// `NoxxMedia.nativeAction(int, long)`: a session / notification button, audio focus or
    /// headphones unplugged. Codes as in NoxxMedia.ACT_*.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_noxx_NoxxMedia_nativeAction(
        _env: *mut std::ffi::c_void,
        _class: *mut std::ffi::c_void,
        code: jni::sys::jint,
        arg: jni::sys::jlong,
    ) {
        let action = match code {
            0 => MediaAction::Play,
            1 => MediaAction::Pause,
            2 => MediaAction::Toggle,
            3 => MediaAction::Next,
            4 => MediaAction::Previous,
            5 => MediaAction::Stop,
            6 => MediaAction::SetPosition(Duration::from_millis(arg.max(0) as u64)),
            7 => MediaAction::Seek { forward: true },
            8 => MediaAction::Seek { forward: false },
            9 => MediaAction::ShowNowPlaying,
            10 => MediaAction::ToggleLike,
            11 => MediaAction::ToggleShuffle,
            _ => {
                log::warn!("media session: unknown action {code}");
                return;
            }
        };
        log::info!("media session: {action:?}");
        noxx::android_media::action(action);
    }
}

/// Deletes what a sign-in page left on the phone when noxx was killed during it, or by a noxx
/// before it cleaned up itself (`NoxxWebLogin.forget`). Before any WebView exists: Android
/// makes the folder (next to `files`) anew for the next one.
#[cfg(target_os = "android")]
fn forget_web_pages(files: &std::path::Path) {
    if let Some(root) = files.parent() {
        let _ = std::fs::remove_dir_all(root.join("app_webview"));
    }
}

/// Android's share sheet with `text` (`dev.noxx.NoxxShare`).
#[cfg(target_os = "android")]
fn share_text(text: &str) -> Result<(), String> {
    use gpui_mobile::android::jni::{activity, find_app_class, with_env};
    use jni::objects::JValue;
    with_env(|env| {
        let act = activity(env)?;
        let cls = find_app_class(env, "dev.noxx.NoxxShare")?;
        let r = env.new_string(text).and_then(|t| {
            env.call_static_method(
                &cls,
                jni::jni_str!("text"),
                jni::jni_sig!("(Landroid/app/Activity;Ljava/lang/String;)V"),
                &[JValue::Object(&act), JValue::Object(&t)],
            )
            .map(drop)
        });
        if env.exception_check() {
            env.exception_clear();
        }
        r.map_err(|e| e.to_string())
    })
}

/// `activity.moveTaskToBack(true)`: Home's Back sends noxx to the background like the Home
/// button, so playback and the media session carry on.
#[cfg(target_os = "android")]
fn to_background() {
    use gpui_mobile::android::jni::{activity, with_env};
    let res = with_env(|env| {
        let act = activity(env)?;
        let r = env
            .call_method(&act, jni::jni_str!("moveTaskToBack"), jni::jni_sig!("(Z)Z"), &[jni::objects::JValue::Bool(true)])
            .map(|_| ())
            .map_err(|e| e.to_string());
        if env.exception_check() {
            env.exception_clear();
        }
        r
    });
    if let Err(e) = res {
        log::warn!("back to background: {e}");
    }
}

/// `getWindow().getDecorView().performHapticFeedback(..)`: the system's own feedback, so it
/// follows the user's touch-feedback setting and needs no VIBRATE permission.
#[cfg(target_os = "android")]
fn haptic(kind: noxx::HapticKind) {
    use gpui_mobile::android::jni::{activity, with_env};
    use jni::objects::JValue;
    use jni::{jni_sig, jni_str};
    use noxx::HapticKind as K;
    // HapticFeedbackConstants: CONTEXT_CLICK 6, CLOCK_TICK 4, CONFIRM 16 (API 30), and
    // VIRTUAL_KEY 1 where CONFIRM is unknown (it then returns false).
    let (first, fallback) = match kind {
        K::LongPress => (6, None),
        K::Toggle => (4, None),
        K::Confirm => (16, Some(1)),
    };
    let res = with_env(|env| {
        let act = activity(env)?;
        let r = (|| -> jni::errors::Result<()> {
            let window = env.call_method(&act, jni_str!("getWindow"), jni_sig!("()Landroid/view/Window;"), &[])?.l()?;
            if window.is_null() {
                return Ok(());
            }
            let decor = env.call_method(&window, jni_str!("getDecorView"), jni_sig!("()Landroid/view/View;"), &[])?.l()?;
            if decor.is_null() {
                return Ok(());
            }
            for c in std::iter::once(first).chain(fallback) {
                let done = env
                    .call_method(&decor, jni_str!("performHapticFeedback"), jni_sig!("(I)Z"), &[JValue::Int(c)])?
                    .z()?;
                if done {
                    break;
                }
            }
            Ok(())
        })()
        .map_err(|e| e.to_string());
        if env.exception_check() {
            env.exception_clear();
        }
        r
    });
    if let Err(e) = res {
        log::warn!("haptic: {e}");
    }
}
