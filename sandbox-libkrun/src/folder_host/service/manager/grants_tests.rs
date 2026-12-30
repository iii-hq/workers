// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Grants manager v2 frames: the start frame, the exact project packet, the reply and
//! the start request's derived bound.

use super::*;
use crate::wire::{SealMount, SealMountKind};
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::time::Duration;

fn parse(text: &str) -> serde_json::Result<Start> {
    serde_json::from_str(text)
}

#[test]
fn every_manager_mode_is_one_strict_object() {
    assert!(matches!(
        parse(r#"{"mode":"private-exact-manager-v1"}"#),
        Ok(Start::Exact {})
    ));
    assert!(matches!(
        parse(r#"{"mode":"private-grants-manager-v2","exact_root":null}"#),
        Ok(Start::Grants { exact_root: None })
    ));
    assert!(matches!(
        parse(r#"{"mode":"private-grants-manager-v2","exact_root":"/dev/shm/r7-x"}"#),
        Ok(Start::Grants { exact_root: Some(p) }) if p == std::path::Path::new("/dev/shm/r7-x")
    ));
    for bad in [
        r#"{"mode":"private-mounted-manager-v1"}"#,
        r#"{"mode":"private-grants-manager-v1","folders":1,"exact_root":null}"#,
        r#"{"mode":"private-grants-manager-v2","folders":1,"exact_root":null}"#,
        r#"{"mode":"private-grants-manager-v2","exact_root":null,"managed_folders":[]}"#,
        r#"{"mode":"private-exact-manager-v1","exact_root":null}"#,
        r#"{"exact_root":null}"#,
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}

fn reply(delivery: &UnixStream) -> serde_json::Value {
    frame::read(delivery, Instant::now() + HANDSHAKE).unwrap()
}

#[test]
fn the_grants_manager_holds_an_exact_root_only_when_named() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let exact = root.join("exact");
    std::fs::create_dir(&exact).unwrap();
    let vms = || WorkerVms::new(root.join("base"), None, vec![root.clone()]);

    let (admin, peer) = UnixStream::pair().unwrap();
    let (delivery, output) = UnixStream::pair().unwrap();
    let (placed, grants) = place(
        vms(),
        parse(r#"{"mode":"private-grants-manager-v2","exact_root":null}"#).unwrap(),
        &admin,
        &output,
    )
    .unwrap();
    assert!(grants && !placed.has_exact_project());
    assert_eq!(
        reply(&delivery),
        serde_json::json!({"exact_project": false})
    );
    drop(peer);

    let start = format!(
        r#"{{"mode":"private-grants-manager-v2","exact_root":{}}}"#,
        serde_json::to_string(&exact).unwrap()
    );
    let (admin, peer) = UnixStream::pair().unwrap();
    let project = File::open(&exact).unwrap();
    crate::sealed::handoff::packet::send(&peer, b"P", &[project.as_raw_fd()]).unwrap();
    let (placed, grants) = place(vms(), parse(&start).unwrap(), &admin, &output).unwrap();
    assert!(grants && placed.has_exact_project());
    assert_eq!(reply(&delivery), serde_json::json!({"exact_project": true}));

    // Another directory than the named root is refused, with no reply.
    let (admin, peer) = UnixStream::pair().unwrap();
    let other = File::open(&root).unwrap();
    crate::sealed::handoff::packet::send(&peer, b"P", &[other.as_raw_fd()]).unwrap();
    let refused = place(vms(), parse(&start).unwrap(), &admin, &output).err();
    assert_eq!(
        refused.map(|e| e.kind()),
        Some(io::ErrorKind::PermissionDenied)
    );
    delivery.set_nonblocking(true).unwrap();
    assert!(frame::read::<serde_json::Value>(&delivery, Instant::now() + HANDSHAKE).is_err());
}

fn request(mounts: usize, path_len: usize) -> WorkerStartSealedRequest {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/worker_seal.json")).unwrap();
    let mut req: WorkerStartSealedRequest =
        serde_json::from_value(fixture["start"].clone()).unwrap();
    req.seal.mounts = (0..mounts)
        .map(|i| SealMount {
            host_path: format!("/h/{i}/{}", "p".repeat(path_len)),
            guest_path: format!("/g/{i}/{}", "q".repeat(path_len)),
            kind: SealMountKind::Directory,
            read_only: i % 2 == 0,
        })
        .collect();
    req
}

fn sent(body: Vec<u8>) -> UnixStream {
    let (tx, rx) = UnixStream::pair().unwrap();
    std::thread::spawn(move || {
        let mut tx = &tx;
        tx.write_all(b"FHR1").unwrap();
        tx.write_all(&(body.len() as u32).to_be_bytes()).unwrap();
        tx.write_all(&body).unwrap();
    });
    rx
}

#[test]
fn the_start_request_bound_grows_with_its_mounts() {
    let end = || Instant::now() + Duration::from_secs(10);
    // 300 folders with long paths: well past 1 MiB, still within its bound.
    let big = serde_json::to_vec(&request(300, 2000)).unwrap();
    assert!(big.len() > 1 << 20);
    let got: WorkerStartSealedRequest =
        frame::read_derived(&sent(big), end(), request_ceiling(), request_bound).unwrap();
    assert_eq!(got.seal.mounts.len(), 300);
    // The same bytes padded past the bound of its mounts are refused.
    let mut padded = serde_json::to_vec(&request(1, 10)).unwrap();
    let bound = request_bound(&request(1, 10));
    padded.resize(bound + 1, b' ');
    let refused = frame::read_derived(&sent(padded), end(), request_ceiling(), request_bound);
    assert_eq!(
        refused.err().map(|e: io::Error| e.kind()),
        Some(io::ErrorKind::InvalidData)
    );
    assert_eq!(request_bound(&request(0, 0)), frame::LIMIT);
}
