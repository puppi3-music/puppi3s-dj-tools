fn main() {
    if let Ok(dir) = std::env::var("LIBTENSORFLOW") {
        println!("cargo:rustc-link-search=native={dir}");
    }
    println!("cargo:rerun-if-env-changed=LIBTENSORFLOW");
}
