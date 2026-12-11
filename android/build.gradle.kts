// noxx's Android app: packages the Rust library (crates/noxx-android) built by cargo-ndk
// into an APK. Build the library first, then the APK; see android/README.md.
buildscript {
    repositories {
        google()
        mavenCentral()
    }
    dependencies {
        classpath("com.android.tools.build:gradle:9.1.0")
    }
}

tasks.register("clean", Delete::class) {
    delete(rootProject.layout.buildDirectory)
}
