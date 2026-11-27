fn main() {
    let dir = std::env::var("LIBTENSORFLOW").unwrap_or_else(|_| "/opt/libtensorflow".into());
    println!("cargo:rustc-link-search=native={dir}/lib");
    println!("cargo:rerun-if-env-changed=LIBTENSORFLOW");
}
