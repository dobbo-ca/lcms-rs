//! Where the CI image keeps the C library of the `differential` target.
fn main() {
    println!("cargo:rerun-if-env-changed=LCMS2SHIM_DIR");
    if let Ok(dir) = std::env::var("LCMS2SHIM_DIR") {
        println!("cargo:rustc-link-search=native={dir}");
    }
}
