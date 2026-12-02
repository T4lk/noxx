//! Embeds the app icon (resource id 1, which GPUI also uses for the window and the tray reuses).
fn main() {
    println!("cargo:rerun-if-changed=assets/brand/noxx.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/brand/noxx.ico");
    res.set("ProductName", "noxx");
    res.set("FileDescription", "noxx");
    if let Err(e) = res.compile() {
        println!("cargo:warning=app icon not embedded: {e}");
    }
}
