//! The native library the noxx APK loads. `android-activity` calls [`android_main`] on its
//! own thread; it sets up logcat, the app's folders and GPUI's Android platform, then runs
//! noxx as on the desktop. It returns when the activity is destroyed.

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("noxx"),
    );
    log::info!("android_main");

    // noxx and noxx-core keep everything under NOXX_DATA_DIR; the default download folder
    // comes from HOME and temp files from TMPDIR. All inside the app's private storage.
    match app.internal_data_path() {
        Some(data) => {
            let tmp = data.join("tmp");
            let _ = std::fs::create_dir_all(&tmp);
            // SAFETY: nothing else of ours runs yet, and no other thread reads the
            // environment this early.
            unsafe {
                std::env::set_var("NOXX_DATA_DIR", &data);
                std::env::set_var("HOME", &data);
                std::env::set_var("TMPDIR", &tmp);
            }
        }
        None => log::error!("no internal data path: settings and the library won't be kept"),
    }

    let _platform = gpui_mobile::android::jni::init_platform(&app);
    insets::watch(app.clone());
    // Links open in the browser through an Intent; sign-ins use an in-app WebView.
    noxx::platform::set_url_opener(Box::new(|url| gpui_mobile::android::jni::open_url(url)));
    noxx::platform::set_web_login(Box::new(weblogin::sign_in));
    noxx::run();
    log::info!("android_main: noxx returned");

    // Android may keep the process and start the next activity's `android_main` on a new
    // thread. GPUI's platform (set once per process) still holds the old thread's looper, so
    // building the App again panics with "must construct App on main thread". End the process
    // so the next launch starts clean.
    std::process::exit(0);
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
/// until the wanted cookie is set, the user backs out, or it times out.
#[cfg(target_os = "android")]
mod weblogin {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use gpui_mobile::android::jni::{activity, find_app_class, get_string, with_env};
    use jni::objects::JValue;
    use jni::{jni_sig, jni_str};
    use noxx::platform::{WebLogin, WebLoginRequest};

    const CLASS: &str = "dev.noxx.NoxxWebLogin";
    const POLL: Duration = Duration::from_millis(400);
    const LIFETIME: Duration = Duration::from_secs(600);

    static BUSY: AtomicBool = AtomicBool::new(false);

    /// Blocks until signed in (the page's cookies for `req.cookie_url`), closed, or timed out.
    pub fn sign_in(req: &WebLoginRequest) -> Result<WebLogin, String> {
        if BUSY.swap(true, Ordering::SeqCst) {
            return Err("Another sign-in is already open. Finish or close it first.".into());
        }
        let r = run(req);
        BUSY.store(false, Ordering::SeqCst);
        r
    }

    fn run(req: &WebLoginRequest) -> Result<WebLogin, String> {
        let user_agent = with_env(|env| {
            let act = activity(env)?;
            let cls = find_app_class(env, CLASS)?;
            let ua = env
                .call_static_method(
                    &cls,
                    jni_str!("userAgent"),
                    jni_sig!("(Landroid/app/Activity;)Ljava/lang/String;"),
                    &[JValue::Object(&act)],
                )
                .and_then(|v| v.l())
                .map_err(|e| clear(env, e))?;
            let ua = get_string(env, &ua);
            let url = env.new_string(req.url).map_err(|e| e.to_string())?;
            let cookie_url = env.new_string(req.cookie_url).map_err(|e| e.to_string())?;
            let cookie = env.new_string(req.cookie).map_err(|e| e.to_string())?;
            env.call_static_method(
                &cls,
                jni_str!("start"),
                jni_sig!("(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"),
                &[JValue::Object(&act), JValue::Object(&url), JValue::Object(&cookie_url), JValue::Object(&cookie)],
            )
            .map_err(|e| clear(env, e))?;
            Ok(ua)
        })
        .map_err(|e| {
            log::warn!("in-app sign-in: can't open the page: {e}");
            format!("Couldn't open the sign-in page: {e}")
        })?;

        let end = Instant::now() + LIFETIME;
        loop {
            std::thread::sleep(POLL);
            // `isOpen` before `result`: the page sets the result before it closes, so a closed
            // page with no result means the user backed out.
            let (cookies, open) = with_env(|env| {
                let cls = find_app_class(env, CLASS)?;
                let open = env
                    .call_static_method(&cls, jni_str!("isOpen"), jni_sig!("()Z"), &[])
                    .and_then(|v| v.z())
                    .map_err(|e| clear(env, e))?;
                let res = env
                    .call_static_method(&cls, jni_str!("result"), jni_sig!("()Ljava/lang/String;"), &[])
                    .and_then(|v| v.l())
                    .map_err(|e| clear(env, e))?;
                Ok((get_string(env, &res), open))
            })?;
            if !cookies.is_empty() {
                log::info!("in-app sign-in: signed in");
                return Ok(WebLogin { cookies, user_agent });
            }
            if !open {
                return Err("Sign-in cancelled.".into());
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
                return Err("Sign-in timed out. Start it again from noxx.".into());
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
