fn main() {
    let dir = std::env::var("LIBTENSORFLOW").unwrap_or_else(|_| "/opt/libtensorflow".into());
    println!("cargo:rustc-link-search=native={dir}/lib");
    // macOS (probe B, run-mac.sh): the lib dir holds links to the tensorflow-macos wheel's dylibs, which are
    // found at run time through @rpath.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}/lib");
    }
    println!("cargo:rerun-if-env-changed=LIBTENSORFLOW");
}
