//! `iii-jail`: see `iii_init::jail`.

#[cfg(target_os = "linux")]
fn main() {
    std::process::exit(iii_init::jail::main(std::env::args().collect()));
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("iii-jail: a jail needs Linux");
    std::process::exit(1);
}
