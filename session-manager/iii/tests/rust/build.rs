//! `clock.c` as a library that a program is started with: its clock says what a scenario wants.
fn main() {
    let out = std::env::var("OUT_DIR").unwrap();
    let made = std::process::Command::new("cc")
        .args([
            "-shared",
            "-fPIC",
            "-O1",
            "-o",
            &format!("{out}/clock.so"),
            "src/clock.c",
            "-ldl",
        ])
        .status();
    assert!(
        made.is_ok_and(|s| s.success()),
        "src/clock.c was not compiled"
    );
    println!("cargo:rerun-if-changed=src/clock.c");
}
