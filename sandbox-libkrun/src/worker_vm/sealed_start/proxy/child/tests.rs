// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.
//! The kqueue exit watch of the folder proxy (macOS).
use super::*;
use std::time::Duration;

/// A plain child, adopted the way `spawn` gives one.
fn spawn_plain(cmd: &str, arg: &str) -> CleanChild {
    let c = std::process::Command::new(cmd).arg(arg).spawn().unwrap();
    let pid = c.id();
    std::mem::forget(c);
    CleanChild::from_pid(pid).unwrap()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .unwrap()
}

#[test]
fn the_watch_fires_at_exit_and_peeks_without_a_reap() {
    runtime().block_on(async {
        let mut c = spawn_plain("/bin/sleep", "0.5");
        let w = Watch::of(&c).unwrap();
        let e = Exited::watching(&w).unwrap();
        assert!(e.live());
        assert_eq!(peek_exit(&w), None);
        tokio::time::timeout(Duration::from_secs(5), e.lost())
            .await
            .unwrap();
        assert!(!e.live());
        assert_eq!(peek_exit(&w), Some((libc::CLD_EXITED, 0)));
        // A second peek does not reap either.
        assert_eq!(peek_exit(&w), Some((libc::CLD_EXITED, 0)));
        w.reaping();
        assert_eq!(peek_exit(&w), None);
        assert!(c.try_wait().unwrap().unwrap().success());
    });
}

#[test]
fn a_child_that_exited_before_the_watch_reads_as_exited() {
    runtime().block_on(async {
        let mut c = spawn_plain("/usr/bin/true", "");
        std::thread::sleep(Duration::from_millis(500)); // a zombie now
        let w = Watch::of(&c).unwrap();
        let e = Exited::watching(&w).unwrap();
        tokio::time::timeout(Duration::from_secs(5), e.lost())
            .await
            .unwrap();
        assert!(!e.live());
        assert!(peek_exit(&w).is_some());
        w.reaping();
        c.try_wait().unwrap().unwrap();
    });
}

#[test]
fn a_killed_child_is_no_orderly_end() {
    let mut c = spawn_plain("/bin/sleep", "30");
    let w = Watch::of(&c).unwrap();
    c.kill().unwrap();
    for _ in 0..100 {
        if peek_exit(&w).is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(peek_exit(&w), Some((libc::CLD_KILLED, libc::SIGKILL)));
    w.reaping();
    c.wait().unwrap();
}
