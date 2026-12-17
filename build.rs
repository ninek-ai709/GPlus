// Embeds the app icon and version info into GPlus.exe so Windows (taskbar,
// Alt-Tab, Explorer, Task Manager) always has a proper icon to show.
fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if let Err(e) = embed_resource::compile("app.rc", embed_resource::NONE).manifest_optional() {
        println!("cargo:warning=Could not embed the app icon ({e}). The app still works; install the Windows SDK to embed it.");
    }
}
