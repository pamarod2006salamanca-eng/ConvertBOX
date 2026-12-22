use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    // ONNX Runtime con CoreML usa `@available`, cuyo soporte está en clang_rt.
    let dir = Command::new("clang").arg("--print-resource-dir").output().expect("falta clang (Xcode)");
    let dir = String::from_utf8_lossy(&dir.stdout);
    println!("cargo:rustc-link-search=native={}/lib/darwin", dir.trim());
    println!("cargo:rustc-link-lib=static=clang_rt.osx");
}
