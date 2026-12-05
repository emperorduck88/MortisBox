fn main() {
    #[cfg(target_os = "macos")]
    compile_macos_swift_bridge();

    tauri_build::build();
}

#[cfg(target_os = "macos")]
fn compile_macos_swift_bridge() {
    use std::env;
    use std::path::{Path, PathBuf};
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

    let sdk = Command::new("xcrun")
        .args(["--sdk", "macosx", "--show-sdk-path"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    let mut swiftc = Command::new("swiftc");
    swiftc.args([
        "-emit-library",
        "-static",
        "-O",
        "-target",
        swift_target,
        "-parse-as-library",
    ]);
    if let Some(ref sdk_path) = sdk {
        swiftc.args(["-sdk", sdk_path]);
    }
    let status = swiftc
        .args([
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

    // Link Swift standard & compatibility runtime libraries (Xcode toolchain + SDK + system)
    if let Ok(output) = Command::new("swiftc")
        .args(["-target", swift_target, "-print-target-info"])
        .output()
    {
        if output.status.success() {
            let info = String::from_utf8_lossy(&output.stdout);
            if let Some(pos) = info.find("\"runtimeLibraryPaths\"") {
                if let Some(open) = info[pos..].find('[') {
                    let rest = &info[pos + open + 1..];
                    if let Some(close) = rest.find(']') {
                        for item in rest[..close].split(',') {
                            let path = item.trim().trim_matches('"');
                            if !path.is_empty() && Path::new(path).exists() {
                                println!("cargo:rustc-link-search=native={path}");
                            }
                        }
                    }
                }
            }
        }
    }
    if let Ok(output) = Command::new("xcode-select").args(["-p"]).output() {
        let dev_dir = String::from_utf8_lossy(&output.stdout).trim().to_string();
        for suffix in [
            "Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx",
            "usr/lib/swift/macosx",
        ] {
            let candidate = PathBuf::from(&dev_dir).join(suffix);
            if candidate.exists() {
                println!("cargo:rustc-link-search=native={}", candidate.display());
            }
        }
    }
    if let Some(ref sdk_path) = sdk {
        println!("cargo:rustc-link-search=native={sdk_path}/usr/lib/swift");
    }
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
