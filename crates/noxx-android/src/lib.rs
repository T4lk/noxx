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
    noxx::run();
    log::info!("android_main: noxx returned");
}
