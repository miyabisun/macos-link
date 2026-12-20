fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let source = "src/platform/macos_overlay.m";
    println!("cargo:rerun-if-changed={source}");
    cc::Build::new()
        .file(source)
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .flag("-Wall")
        .flag("-Wextra")
        .compile("macos_overlay");
    println!("cargo:rustc-link-lib=objc");
    for framework in [
        "AppKit",
        "CoreGraphics",
        "CoreAudio",
        "Foundation",
        "Network",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
