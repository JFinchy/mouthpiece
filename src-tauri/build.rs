use std::path::PathBuf;
use std::process::Command;

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        build_apple_speech();
        build_macos_clipboard();
        build_vision_ocr();
        check_transcribe_ggml_renamed();
    }
    tauri_build::build()
}

/// transcribe.cpp (Cohere Nano) and whisper.cpp each bundle their own ggml.
/// Linked together, the linker only *warns* about the duplicate symbols and
/// keeps one copy of each, so one engine would run the other's ggml. The
/// `-C transcribe-ggml/init.cmake` hook (`.cargo/config.toml`) renames
/// transcribe.cpp's under `tcpp_`; this fails the build if any ggml symbol
/// it defines escaped that, e.g. after a transcribe-cpp upgrade.
fn check_transcribe_ggml_renamed() {
    println!("cargo:rerun-if-env-changed=DEP_TRANSCRIBE_CPP_LIB_DIR");
    let Some(dir) = std::env::var_os("DEP_TRANSCRIBE_CPP_LIB_DIR") else {
        panic!("transcribe-cpp didn't report its lib dir (DEP_TRANSCRIBE_CPP_LIB_DIR)");
    };
    let archives: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", PathBuf::from(&dir).display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "a"))
        .collect();
    assert!(
        !archives.is_empty(),
        "no static libraries in transcribe-cpp's lib dir"
    );
    let out = Command::new("nm")
        .args(["-gU", "-j"])
        .args(&archives)
        .output()
        .expect("couldn't run nm");
    let listing = String::from_utf8_lossy(&out.stdout);
    let escaped: Vec<&str> = listing
        .lines()
        .map(str::trim)
        // Skip nm's "member.o:" headings and blank lines.
        .filter(|sym| !sym.is_empty() && !sym.ends_with(':'))
        .filter(|sym| {
            let name = sym.strip_prefix('_').unwrap_or(sym);
            let c_ggml = ["ggml", "gguf", "quantize_", "dequantize_", "llamafile_"]
                .iter()
                .any(|p| name.starts_with(p));
            // Assembly-defined shader bounds, per kernel; whisper.cpp's
            // are the plain pair below.
            let shader_bound = name.starts_with("ggml_metallib_")
                && !matches!(name, "ggml_metallib_start" | "ggml_metallib_end");
            // C++ definitions that belong to ggml (its namespace, classes and
            // free functions: `__ZN4ggml…`, `__ZN21ggml_backend_registry…`).
            // Others only mention a ggml type and can't clash.
            let cpp_ggml = sym
                .strip_prefix("__ZN")
                .map(|rest| rest.strip_prefix('K').unwrap_or(rest))
                .or_else(|| sym.strip_prefix("__Z"))
                .map(|rest| rest.trim_start_matches(|c: char| c.is_ascii_digit()))
                .is_some_and(|name| name.starts_with("ggml") || name.starts_with("gguf"));
            (c_ggml && !shader_bound) || cpp_ggml
        })
        .collect();
    assert!(
        escaped.is_empty(),
        "transcribe.cpp's ggml symbols aren't all renamed (would clash with whisper.cpp's): \
         {:?}… Regenerate with ./scripts/gen-transcribe-rename.sh {}, then \
         `cargo clean -p transcribe-cpp-sys`.",
        &escaped[..escaped.len().min(5)],
        PathBuf::from(&dir).display()
    );
}

/// Compiles native pasteboard snapshots/writes used by clipboard history and
/// OCR. AppKit calls are dispatched to the main thread by `pasteboard.rs`.
fn build_macos_clipboard() {
    build_swift_library(
        "swift/MacosClipboard.swift",
        "MacosClipboard",
        "macos_clipboard",
        &["AppKit", "Foundation", "ImageIO"],
    );
}

/// Compiles `swift/VisionOCR.swift` into its own static library. Keeping it
/// separate leaves Apple Speech untouched and lets OCR keep Vision's
/// serial/cancellable worker lifetime independent.
fn build_vision_ocr() {
    build_swift_library(
        "swift/VisionOCR.swift",
        "VisionOCR",
        "vision_ocr",
        &["Vision", "ImageIO", "CoreGraphics", "Foundation"],
    );
}

fn build_swift_library(source: &str, module_name: &str, library_name: &str, frameworks: &[&str]) {
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        other => other,
    }
    .to_string();
    let min = std::env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "12.0".into());
    let target = format!("{arch}-apple-macosx{min}");
    let status = Command::new("xcrun")
        .args(["swiftc", "-emit-library", "-static", "-parse-as-library"])
        .args(["-module-name", module_name, "-swift-version", "5", "-O"])
        .args(["-target", &target, source, "-o"])
        .arg(out.join(format!("lib{library_name}.a")))
        .status()
        .expect("couldn't run swiftc (install Xcode or its command line tools)");
    assert!(status.success(), "swiftc failed to compile {source}");

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static={library_name}");
    for framework in frameworks {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    for dir in swift_library_dirs(&target) {
        println!("cargo:rustc-link-search=native={dir}");
    }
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
