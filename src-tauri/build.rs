fn main() {
    // Export the "use the dedicated GPU" hints (see main.rs) from Parrot.exe so
    // NVIDIA Optimus / AMD switchable-graphics drivers can see them.
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows") && target.contains("msvc") {
        println!("cargo:rustc-link-arg-bins=/EXPORT:NvOptimusEnablement");
        println!("cargo:rustc-link-arg-bins=/EXPORT:AmdPowerXpressRequestHighPerformance");
    }
    tauri_build::build()
}
