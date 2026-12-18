fn main() {
    // Export the "use the dedicated GPU" hints (see main.rs) from Parrot.exe so
    // NVIDIA Optimus / AMD switchable-graphics drivers can see them.
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows") && target.contains("msvc") {
        println!("cargo:rustc-link-arg-bins=/EXPORT:NvOptimusEnablement");
        println!("cargo:rustc-link-arg-bins=/EXPORT:AmdPowerXpressRequestHighPerformance");
    }
    // Macs: whisper.cpp's Metal code checks the macOS version at runtime, which needs
    // clang's small runtime library linked in explicitly.
    if target.contains("apple-darwin") {
        if let Ok(out) = std::process::Command::new("clang").arg("--print-resource-dir").output() {
            let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
            println!("cargo:rustc-link-search=native={dir}/lib/darwin");
            println!("cargo:rustc-link-lib=static=clang_rt.osx");
        }
    }
    tauri_build::build()
}
