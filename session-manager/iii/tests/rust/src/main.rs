//! The program in iii under the name that the tests of the Rust worker start.
use std::os::unix::process::CommandExt;

fn main() {
    assert!(
        std::env::args().all(|a| a != "--manifest"),
        "the program in iii has no --manifest"
    );
    let program = concat!(env!("CARGO_MANIFEST_DIR"), "/../../build/session-manager");
    panic!(
        "{}",
        std::process::Command::new(program)
            .args(std::env::args_os().skip(1))
            .exec()
    );
}
