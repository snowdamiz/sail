fn main() {
    println!("cargo:rerun-if-env-changed=SAIL_GHOSTTY_VT_LIB_DIR");
    println!("cargo:rerun-if-changed=../libghostty-vt/VERSION");
    println!("cargo:rerun-if-changed=../libghostty-vt/include");
    println!("cargo:rerun-if-changed=src/ghostty_bridge.c");
    if std::env::var_os("CARGO_FEATURE_GHOSTTY_NATIVE").is_none()
        || std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32")
    {
        return;
    }
    let lib_dir = std::env::var_os("SAIL_GHOSTTY_VT_LIB_DIR")
        .expect("Run native/sail-client/build-ghostty.sh or set SAIL_GHOSTTY_VT_LIB_DIR");
    let lib_dir = std::path::PathBuf::from(lib_dir);
    assert!(
        lib_dir.join("libghostty-vt.a").is_file(),
        "Missing pinned libghostty-vt.a"
    );
    println!(
        "cargo:rerun-if-changed={}",
        lib_dir.join("libghostty-vt.a").display()
    );
    cc::Build::new()
        .include("../libghostty-vt/include")
        .file("src/ghostty_bridge.c")
        .warnings_into_errors(true)
        .compile("sail_ghostty_bridge");
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::copy(
        lib_dir.join("libghostty-vt.a"),
        out_dir.join("libghostty-vt.a"),
    )
    .expect("Copy pinned static Ghostty archive");
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=ghostty-vt");
}
