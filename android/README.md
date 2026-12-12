# noxx for Android

Work in progress: noxx runs on GPUI's Android platform from
[gpui-pre-mobile](https://github.com/T4lk/gpui-mobile) (T4lk fork, branch `noxx/gpui-pre-0.3.16`).

## Set up a PC (Windows)

1. Rust target and cargo-ndk:
   ```powershell
   rustup target add aarch64-linux-android
   cargo install cargo-ndk --locked
   ```
2. A JDK (17 or newer).
3. The Android NDK (r30 was used) and SDK command-line tools from
   https://developer.android.com/studio#command-tools, then, with the SDK at `E:\Android\sdk`:
   ```powershell
   E:\Android\sdk\cmdline-tools\latest\bin\sdkmanager.bat --sdk_root=E:\Android\sdk platforms/android-35 build-tools/36.0.0 platform-tools
   ```
4. `scripts/package-android.ps1` looks for `E:\Android\sdk`, `E:\Android\android-ndk-r30` and the newest
   JDK under `%LOCALAPPDATA%\Programs\Java`; set `ANDROID_HOME`, `ANDROID_NDK_HOME` or `JAVA_HOME` if
   yours are elsewhere. Gradle keeps its downloads in `GRADLE_USER_HOME` (default `E:\Android\gradle-home`).

## Build

```powershell
powershell -ExecutionPolicy Bypass -File scripts/package-android.ps1
```

gives `dist/noxx_<version>_arm64-debug.apk` (debug-signed, arm64, Android 8.0+).
Install with `adb install -r <apk>`; logs: `adb logcat -s noxx`.

## Build on Linux

The NDK, SDK and Rust target as above (e.g. NDK in `~/Android/android-ndk-r30`, SDK in
`~/Android/sdk`, `sdk.dir` in `android/local.properties`), then:

```sh
ANDROID_NDK_HOME=~/Android/android-ndk-r30 cargo ndk -t arm64-v8a -P 26 -o android/app/src/main/jniLibs build -p noxx-android --release
rm -f android/app/src/main/jniLibs/arm64-v8a/libgpui_mobile.so
(cd android && ./gradlew --no-daemon assembleDebug)
```

The APK is `android/app/build/outputs/apk/debug/app-debug.apk`. Each PC signs debug builds with
its own key, so switching PCs means uninstalling the app first.

## gpui-mobile fix not in the fork yet

`patches/gpui-mobile.patch` (the start-up deadlock fix, long press as right click, touch hover reset) has to be in the gpui-mobile fork (branch
`noxx/gpui-pre-0.3.16`): without it the app hangs on a black screen at start (the window opens
from a main-thread task while `AndroidPlatform::flush_main_thread_tasks` holds its state lock,
and `primary_display` takes the same lock). Until it is pushed, apply it to a local checkout and
point Cargo at it:

```toml
[patch."https://github.com/T4lk/gpui-mobile"]
gpui-pre-mobile = { path = "../gpui-mobile" }
```

## Layout

- `crates/noxx-android`: the native library the APK loads (`android_main`).
- `android/`: the Gradle project (gpui-mobile's NativeActivity host and Java helpers).
- Desktop-only services (`src/system`) have Android stand-ins: no global shortcuts, media
  controls, keep-awake or file pickers yet. Links open through an Intent, and SoundCloud and
  Spotify sign in through an in-app WebView (`NoxxWebLogin.java`).
