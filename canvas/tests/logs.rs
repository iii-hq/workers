//! The worker's own process, when its log is on a disk that is full.
#![cfg(target_os = "linux")]

use std::fs::File;
use std::net::TcpListener;
use std::process::{Child, Command};
use std::sync::mpsc;
use std::time::Duration;

/// Ended with the test, whatever comes of it.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Every line fails here, the one that says that a line failed too.
fn full() -> File {
    File::options().write(true).open("/dev/full").unwrap()
}

/// It logs each try that fails: what could end with the first one is the
/// connection itself, and the worker would be there and answer nobody.
#[test]
fn a_log_that_cannot_be_written_stops_nothing() {
    let engine = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", engine.local_addr().unwrap());
    let (tried, tries) = mpsc::channel();
    std::thread::spawn(move || {
        for connection in engine.incoming() {
            drop(connection);
            if tried.send(()).is_err() {
                break;
            }
        }
    });
    let mut command = Command::new(env!("CARGO_BIN_EXE_canvas"));
    command.env("III_URL", &url).env("OTEL_ENABLED", "false");
    let _worker = Running(command.stdout(full()).stderr(full()).spawn().unwrap());
    for n in 1..=3 {
        let again = tries.recv_timeout(Duration::from_secs(20));
        assert!(again.is_ok(), "it didn't try a {n}th time");
    }
}
