//! `iii-door`: see the `iii_door` library.

#[cfg(target_os = "linux")]
fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    std::process::exit(iii_door::cli::main_with(&args));
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("iii-door: the door needs Linux");
    std::process::exit(iii_door::error::EXIT_ENTRY);
}
