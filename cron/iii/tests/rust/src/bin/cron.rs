//! `cron --url ..` as the tests start the Rust worker: it becomes the program built from iii.
use std::os::unix::process::CommandExt;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let url = args
        .iter()
        .position(|a| a == "--url")
        .and_then(|i| args.get(i + 1))
        .expect("--url");
    panic!(
        "{}",
        std::process::Command::new(iii_cron::boot::bin())
            .env("III_URL", url)
            .exec()
    );
}
