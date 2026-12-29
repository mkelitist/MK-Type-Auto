//! Embeds the application icon and manifest into the Windows executable.
//! Fails soft: if the resource toolchain isn't available the build continues
//! (the app works fine without an embedded icon — the tray icon is runtime
//! generated anyway).

fn main() {
    println!("cargo:rerun-if-changed=assets/icon-on.ico");
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon-on.ico");
    if let Ok(manifest) = std::fs::read_to_string("app.manifest") {
        res.set_manifest(&manifest);
    }
    if let Err(e) = res.compile() {
        println!("cargo:warning=resource embedding skipped: {e}");
    }
}
