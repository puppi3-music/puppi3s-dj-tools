//! macOS: room in the binary's header so scripts/dsp-rust-mac.sh can point FFmpeg's install names at PyAV's dylibs.
//! Windows: DirectML and Direct3D delay-loaded (below).
fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if os == "macos" {
        println!("cargo:rustc-link-arg-bins=-Wl,-headerpad_max_install_names");
    }
    // ONNX Runtime's Windows prebuilt (demucs, through ort) links DirectML and Direct3D for its DirectML provider,
    // which is never used (CPU only, docs/WINDOWS.md). Delay-loaded, as ONNX Runtime's own DirectML builds do, they
    // load only if called, so the binary starts without DirectML.dll beside it. ort's copy-dylibs used to copy it
    // there, and broke on Rust 1.100's target/ layout (docs/RUST.md stage 15-4c).
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "msvc");
    if os == "windows" && msvc && std::env::var_os("CARGO_FEATURE_FFMPEG").is_some() {
        for dll in ["DirectML.dll", "d3d12.dll", "dxgi.dll", "dxcore.dll"] {
            println!("cargo:rustc-link-arg=/DELAYLOAD:{dll}");
        }
        println!("cargo:rustc-link-arg=delayimp.lib");
    }
}
