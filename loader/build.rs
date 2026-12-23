fn main() {
    println!("cargo:rerun-if-changed=../ld/loader/check.x");
    println!("cargo:rerun-if-changed=../ld/loader/memory.x");
    println!(
        "cargo:rustc-link-search={}/../ld/loader",
        env!("CARGO_MANIFEST_DIR"),
    );
    println!("cargo:rustc-link-arg=-Tcheck.x");
}
