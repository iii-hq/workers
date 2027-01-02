//! Where the tests start the Rust program, this starts the one in iii.
use std::os::unix::process::CommandExt;

fn main() {
    let program = concat!(env!("CARGO_MANIFEST_DIR"), "/../ade");
    let error = std::process::Command::new(program).args(std::env::args_os().skip(1)).exec();
    panic!("{program}: {error}");
}
