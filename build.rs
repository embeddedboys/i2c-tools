fn main() {
    let layout = if cfg!(feature = "usb-app") {
        "app"
    } else {
        "standalone"
    };
    println!("cargo:rerun-if-changed=ld/{layout}/memory.x");
    println!(
        "cargo:rustc-link-search={}/ld/{layout}",
        env!("CARGO_MANIFEST_DIR"),
    );
}
