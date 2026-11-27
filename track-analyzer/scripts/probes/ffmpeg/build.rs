fn main() {
    // room in the header for run-mac.sh's install_name_tool, which swaps the wheel's placeholder dylib paths
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-headerpad_max_install_names");
    }
}
