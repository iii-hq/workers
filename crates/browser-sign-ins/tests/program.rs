//! The program itself, started the way another program would.

use std::process::{Command, Stdio};

fn program(home: &std::path::Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_copy-sign-ins"));
    // Even if it did run on, it would find an empty computer.
    command
        .env_clear()
        .env("HOME", home)
        .env("TMPDIR", home)
        .stdin(Stdio::piped());
    command
}

#[test]
fn it_refuses_to_run_without_a_terminal() {
    let home = tempfile::tempdir().unwrap();
    let output = program(home.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("in a terminal"), "{error}");
}

#[test]
fn no_argument_leads_around_the_questions() {
    let home = tempfile::tempdir().unwrap();
    for arguments in [
        &["--yes"][..],
        &["chrome"],
        &["--help"],
        &["--version", "chrome"],
    ] {
        let output = program(home.path()).args(arguments).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(output.stdout.is_empty(), "{arguments:?}");
    }
}

/// Without a home folder it knows of no browser to look for.
#[test]
fn it_says_its_version_and_looks_at_nothing() {
    let home = tempfile::tempdir().unwrap();
    let output = program(home.path())
        .env_remove("HOME")
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    let version = concat!("copy-sign-ins ", env!("CARGO_PKG_VERSION"), "\n");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), version);
    assert!(output.stderr.is_empty());
}

#[test]
fn it_carries_the_third_party_notices() {
    let home = tempfile::tempdir().unwrap();
    let output = program(home.path()).arg("--notices").output().unwrap();
    let notices = String::from_utf8(output.stdout).unwrap();
    assert!(notices.contains("Copyright (c) 2026 T3 Tools Inc."));
    assert!(notices.contains("Permission is hereby granted, free of charge"));
}
