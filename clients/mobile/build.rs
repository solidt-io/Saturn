fn main() {
    println!("cargo:rerun-if-changed=ios/Capture.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("ios") {
        return;
    }
    cc::Build::new()
        .file("ios/Capture.m")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("saturn_media");
    for name in [
        "Foundation",
        "UIKit",
        "AVFoundation",
        "Speech",
        "CoreMedia",
        "CoreVideo",
        "AudioToolbox",
    ] {
        println!("cargo:rustc-link-lib=framework={name}");
    }
}
