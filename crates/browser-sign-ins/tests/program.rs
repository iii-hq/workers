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
    for argument in ["--yes", "chrome", "--help"] {
        let output = program(home.path()).arg(argument).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{argument}");
        assert!(output.stdout.is_empty(), "{argument}");
    }
}

#[test]
fn it_carries_the_third_party_notices() {
    let home = tempfile::tempdir().unwrap();
    let output = program(home.path()).arg("--notices").output().unwrap();
    let notices = String::from_utf8(output.stdout).unwrap();
    assert!(notices.contains("Copyright (c) 2026 T3 Tools Inc."));
    assert!(notices.contains("Permission is hereby granted, free of charge"));
}
