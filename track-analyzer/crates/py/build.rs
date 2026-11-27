fn main() {
    // macOS with the decoder or the nets: room in the header for scripts/dsp-rust-mac.sh's install_name_tool, which
    // points the FFmpeg dylib paths at the PyAV wheel's copies and adds an rpath to the tensorflow wheel's folder
    if (std::env::var_os("CARGO_FEATURE_FFMPEG").is_some() || std::env::var_os("CARGO_FEATURE_TF").is_some())
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
    {
        println!("cargo:rustc-link-arg-cdylib=-Wl,-headerpad_max_install_names");
    }
}
