fn main() {
    for file in ["src/haiku/shim.cpp", "src/haiku/direct.cpp", "src/haiku/direct.h", "src/haiku/pty.cpp"] {
        println!("cargo:rerun-if-changed={file}");
    }
    for file in [
        "src/macos/shim.m",
        "src/macos/viewer.m",
        "src/macos/opener.m",
        "src/macos/notify.m",
        "src/macos/wifi.m",
        "src/macos/shim.h",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let mut shim = cc::Build::new();
        shim.file("src/macos/shim.m")
            .file("src/macos/viewer.m")
            .file("src/macos/opener.m")
            .file("src/macos/notify.m")
            .file("src/macos/wifi.m")
            .flag("-fobjc-arc");
        // A debug build's shim logs what the window is doing (debug_log!).
        if std::env::var("PROFILE").as_deref() == Ok("debug") {
            shim.define("TEMINO_DEBUG", None);
        }
        shim.compile("temino_macos");
        for framework in [
            "AppKit",
            "Carbon",
            "Metal",
            "CoreText",
            "WebKit",
            "UniformTypeIdentifiers",
            "UserNotifications",
            "CoreLocation",
            "CoreWLAN",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        // Run outside the bundle, AppKit takes the name (and the camera and
        // microphone reasons) from this copy of Info.plist.
        println!("cargo:rerun-if-changed=macos/Info.plist");
        let plist = format!("{}/macos/Info.plist", std::env::var("CARGO_MANIFEST_DIR").unwrap());
        println!("cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{plist}");
        return;
    }
    // The shim needs the Be API headers, so only a Haiku build compiles it;
    // `cargo check` elsewhere still type-checks the Rust side.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("haiku") {
        return;
    }
    cc::Build::new()
        .cpp(true)
        .file("src/haiku/shim.cpp")
        .file("src/haiku/direct.cpp")
        .file("src/haiku/pty.cpp")
        .flag("-std=c++17")
        .flag_if_supported("-Wno-unused-parameter")
        .compile("temino_shim");
    println!("cargo:rustc-link-lib=be");
    // BDirectWindow lives in the Game Kit.
    println!("cargo:rustc-link-lib=game");
}
