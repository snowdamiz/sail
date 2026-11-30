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
    generate_terminal_keys(&out_dir);
    std::fs::copy(
        lib_dir.join("libghostty-vt.a"),
        out_dir.join("libghostty-vt.a"),
    )
    .expect("Copy pinned static Ghostty archive");
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=ghostty-vt");
}

fn generate_terminal_keys(out_dir: &std::path::Path) {
    use std::fmt::Write as _;
    let header = std::fs::read_to_string("../libghostty-vt/include/ghostty/vt/key/event.h")
        .expect("Read pinned Ghostty key ABI");
    let names: Vec<_> = header
        .lines()
        .map(str::trim)
        .skip_while(|line| !line.starts_with("GHOSTTY_KEY_UNIDENTIFIED = 0"))
        .take_while(|line| !line.starts_with("GHOSTTY_KEY_MAX_VALUE"))
        .filter_map(|line| line.strip_prefix("GHOSTTY_KEY_"))
        .map(|line| {
            let name = line.split([',', '=']).next().unwrap().trim();
            name.split('_')
                .map(|part| {
                    let mut chars = part.chars();
                    let first = chars.next().expect("nonempty key name");
                    format!(
                        "{}{}",
                        first.to_ascii_uppercase(),
                        chars.as_str().to_ascii_lowercase()
                    )
                })
                .collect::<String>()
        })
        .collect();
    assert_eq!(names.first().map(String::as_str), Some("Unidentified"));
    assert_eq!(names.last().map(String::as_str), Some("Paste"));
    let mut output = String::from(
        "#[derive(Clone, Copy, Debug, Eq, PartialEq)]\n#[repr(u32)]\npub enum TerminalKey {\n",
    );
    for (i, name) in names.iter().enumerate() {
        writeln!(output, "    {name} = {i},").unwrap();
    }
    output.push_str("}\nimpl TerminalKey {\n    pub const fn from_raw(raw: u32) -> Option<Self> {\n        match raw {\n");
    for (i, name) in names.iter().enumerate() {
        writeln!(output, "            {i} => Some(Self::{name}),").unwrap();
    }
    output.push_str("            _ => None,\n        }\n    }\n    pub fn from_w3c_code(code: &str) -> Option<Self> {\n        match code {\n");
    for name in &names {
        let w3c = if name.len() == 1 && name.as_bytes()[0].is_ascii_uppercase() {
            format!("Key{name}")
        } else if matches!(
            name.as_str(),
            "NumpadUp" | "NumpadDown" | "NumpadLeft" | "NumpadRight"
        ) {
            format!("NumpadArrow{}", &name[6..])
        } else {
            name.clone()
        };
        writeln!(output, "            {w3c:?} => Some(Self::{name}),").unwrap();
    }
    output.push_str("            _ => None,\n        }\n    }\n}\n");
    std::fs::write(out_dir.join("terminal_keys.rs"), output)
        .expect("Generate typed Ghostty key ABI");
}
