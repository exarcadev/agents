fn main() {
    // Apple's SwiftUI web view exists from macOS 26 on. Linked weakly, the app
    // still starts on older versions (see vendor/wry/src/wkwebview/clear).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-weak_framework,_WebKit_SwiftUI");
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
    tauri_build::build()
}
