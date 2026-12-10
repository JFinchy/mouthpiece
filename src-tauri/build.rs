use std::path::PathBuf;
use std::process::Command;

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        build_apple_speech();
    }
    tauri_build::build()
}

/// Compiles `swift/AppleSpeech.swift` (macOS's on-device speech
/// recognition, see `src/apple_speech.rs`) into a static library and links
/// it with the Swift runtime and the frameworks it uses.
fn build_apple_speech() {
    let source = "swift/AppleSpeech.swift";
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        other => other,
    }
    .to_string();
    // Matches tauri.conf.json's minimumSystemVersion; the Swift code checks
    // for macOS 26 itself before touching the new APIs.
    let min = std::env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "12.0".into());
    let target = format!("{arch}-apple-macosx{min}");

    let status = Command::new("xcrun")
        .args(["swiftc", "-emit-library", "-static", "-parse-as-library"])
        .args(["-module-name", "AppleSpeech", "-swift-version", "5", "-O"])
        .args(["-target", &target, source, "-o"])
        .arg(out.join("libapple_speech.a"))
        .status()
        .expect("couldn't run swiftc (install Xcode or its command line tools)");
    assert!(status.success(), "swiftc failed to compile {source}");

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=apple_speech");
    for framework in ["Speech", "AVFoundation", "CoreMedia", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    // The Swift runtime the library's autolink entries name: the OS's
    // copies, plus the toolchain's back-deployment shims.
    for dir in swift_library_dirs(&target) {
        println!("cargo:rustc-link-search=native={dir}");
    }
}

fn swift_library_dirs(target: &str) -> Vec<String> {
    let mut dirs = Vec::new();
    if let Ok(out) = Command::new("xcrun").args(["--show-sdk-path"]).output() {
        let sdk = String::from_utf8_lossy(&out.stdout).trim().to_string();
        dirs.push(format!("{sdk}/usr/lib/swift"));
    }
    let info = Command::new("xcrun")
        .args(["swiftc", "-print-target-info", "-target", target])
        .output()
        .expect("couldn't run swiftc -print-target-info");
    let info: serde_json::Value =
        serde_json::from_slice(&info.stdout).expect("swiftc -print-target-info isn't JSON");
    for key in ["runtimeLibraryPaths", "runtimeLibraryImportPaths"] {
        for dir in info["paths"][key].as_array().into_iter().flatten() {
            if let Some(dir) = dir.as_str() {
                dirs.push(dir.to_string());
            }
        }
    }
    dirs
}
