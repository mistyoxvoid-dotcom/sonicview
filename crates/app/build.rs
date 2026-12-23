//! On Windows, embeds the app icon and version info into sonicview.exe, so
//! Explorer, the taskbar, Start search and Settings → Apps show the SonicView
//! icon. Adapted from Magpie's.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/sonicview.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/sonicview.ico")
            .set("ProductName", "SonicView")
            .set("FileDescription", "SonicView")
            .set("CompanyName", "Reion Daniel")
            .set("LegalCopyright", "Copyright (c) 2026 Ahaan Shah. MIT License.")
            .set("OriginalFilename", "sonicview.exe")
            .set("InternalName", "sonicview");
        res.compile().expect("embed Windows resources");
    }
}
