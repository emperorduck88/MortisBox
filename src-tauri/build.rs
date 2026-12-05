fn main() {
    #[cfg(target_os = "macos")]
    compile_macos_swift_bridge();

    tauri_build::build();
}

#[cfg(target_os = "macos")]
fn compile_macos_swift_bridge() {
    use std::env;
    use std::path::PathBuf;
    use std::process::Command;

    println!("cargo:rerun-if-changed=swift-bridge/MortisBoxMacBridge.swift");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let swift_src = PathBuf::from("swift-bridge/MortisBoxMacBridge.swift");
    let lib_out = out_dir.join("libmortisbox_mac_bridge.a");

    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "arm64".into());
    let swift_target = if target_arch == "aarch64" {
        "arm64-apple-macos12.3"
    } else {
        "x86_64-apple-macos12.3"
    };

    let status = Command::new("swiftc")
        .args([
            "-emit-library",
            "-static",
            "-O",
            "-target",
            swift_target,
            "-parse-as-library",
            "-o",
            lib_out.to_str().unwrap(),
            swift_src.to_str().unwrap(),
        ])
        .status()
        .expect("Failed to invoke swiftc. Ensure Xcode Command Line Tools are installed on macOS.");

    assert!(status.success(), "swiftc failed to compile MortisBoxMacBridge.swift");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=mortisbox_mac_bridge");

    // Link macOS native system frameworks
    for fw in [
        "Foundation",
        "AppKit",
        "CoreGraphics",
        "CoreImage",
        "CoreMedia",
        "CoreVideo",
        "CoreAudio",
        "ImageIO",
        "AVFoundation",
        "VideoToolbox",
        "Vision",
        "ScreenCaptureKit",
        "ApplicationServices",
    ] {
        println!("cargo:rustc-link-lib=framework={fw}");
    }

    // Link Swift standard runtime libraries
    if let Ok(output) = Command::new("xcrun").args(["--show-sdk-path"]).output() {
        let sdk = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !sdk.is_empty() {
            println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
        }
    }
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
}
