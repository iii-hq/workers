// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Unit tests for `fs_handler` ops and streaming handlers.
//!
//! Each test creates an isolated tmpdir via `tempfile::tempdir()`,
//! exercises a handler, and asserts the returned `FsResult` or
//! `FsError`. No shared state between tests.
//!
//! All tests are `#[test]` (synchronous). No tokio.

use super::ops;
use super::streaming;
use crate::shell_dispatcher::Window;
use iii_shell_proto::{FsResult, ShellMessage};
use std::io::Write;

fn tmpdir() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn write_file(dir: &std::path::Path, rel: &str, body: &str) {
    let p = dir.join(rel);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(p, body).unwrap();
}

// ──────────────────────────────────────────────────────────────────────────────
// ls
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn ls_returns_entries_for_dir() {
    let dir = tmpdir();
    std::fs::write(dir.path().join("a.txt"), b"hello").unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();

    let res = ops::ls(dir.path().to_string_lossy().into()).unwrap();
    let FsResult::Ls { mut entries } = res else {
        panic!("expected Ls result");
    };
    entries.sort_by(|x, y| x.name.cmp(&y.name));
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "a.txt");
    assert!(!entries[0].is_dir);
    assert_eq!(entries[0].size, 5);
    assert_eq!(entries[1].name, "sub");
    assert!(entries[1].is_dir);
}

#[test]
fn ls_on_missing_returns_s211() {
    let err = ops::ls("/nonexistent/path/xyz".into()).unwrap_err();
    assert_eq!(err.code, "S211");
}

#[test]
fn ls_on_file_returns_s212() {
    let dir = tmpdir();
    let f = dir.path().join("a.txt");
    std::fs::write(&f, b"hi").unwrap();
    let err = ops::ls(f.to_string_lossy().into()).unwrap_err();
    assert_eq!(err.code, "S212");
}

// ──────────────────────────────────────────────────────────────────────────────
// stat
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn stat_returns_file_metadata() {
    let dir = tmpdir();
    let f = dir.path().join("a.txt");
    let mut fh = std::fs::File::create(&f).unwrap();
    fh.write_all(b"hello").unwrap();
    drop(fh);

    let res = ops::stat(f.to_string_lossy().into()).unwrap();
    let FsResult::Stat(entry) = res else {
        panic!("expected Stat result");
    };
    assert_eq!(entry.name, "a.txt");
    assert_eq!(entry.size, 5);
    assert!(!entry.is_dir);
    assert!(!entry.is_symlink);
}

#[test]
fn stat_on_symlink_reports_is_symlink() {
    let dir = tmpdir();
    let target = dir.path().join("target");
    let link = dir.path().join("link");
    std::fs::write(&target, b"x").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let res = ops::stat(link.to_string_lossy().into()).unwrap();
    let FsResult::Stat(entry) = res else {
        panic!("expected Stat result");
    };
    assert!(entry.is_symlink, "symlink flag not set");
}

#[test]
fn stat_missing_returns_s211() {
    let err = ops::stat("/no/such/path".into()).unwrap_err();
    assert_eq!(err.code, "S211");
}

// ──────────────────────────────────────────────────────────────────────────────
// mkdir
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn mkdir_creates_with_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmpdir();
    let p = dir.path().join("new");
    ops::mkdir(p.to_string_lossy().into(), "0750".into(), false).unwrap();
    let md = std::fs::metadata(&p).unwrap();
    assert!(md.is_dir());
    assert_eq!(md.permissions().mode() & 0o777, 0o750);
}

#[test]
fn mkdir_parents_true_creates_ancestors() {
    let dir = tmpdir();
    let p = dir.path().join("a/b/c");
    ops::mkdir(p.to_string_lossy().into(), "0755".into(), true).unwrap();
    assert!(p.is_dir());
}

#[test]
fn mkdir_existing_without_parents_returns_s213() {
    let dir = tmpdir();
    let err = ops::mkdir(dir.path().to_string_lossy().into(), "0755".into(), false).unwrap_err();
    assert_eq!(err.code, "S213");
}

#[test]
fn mkdir_existing_with_parents_is_ok() {
    let dir = tmpdir();
    ops::mkdir(dir.path().to_string_lossy().into(), "0755".into(), true).unwrap();
}

#[test]
fn mkdir_bad_mode_returns_s210() {
    let dir = tmpdir();
    let err = ops::mkdir(
        dir.path().join("new").to_string_lossy().into(),
        "not-octal".into(),
        false,
    )
    .unwrap_err();
    assert_eq!(err.code, "S210");
}

// ──────────────────────────────────────────────────────────────────────────────
// rm
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn rm_file() {
    let dir = tmpdir();
    let f = dir.path().join("x");
    std::fs::write(&f, b"y").unwrap();
    ops::rm(f.to_string_lossy().into(), false).unwrap();
    assert!(!f.exists());
}

#[test]
fn rm_empty_dir_without_recursive() {
    let dir = tmpdir();
    let sub = dir.path().join("empty");
    std::fs::create_dir(&sub).unwrap();
    ops::rm(sub.to_string_lossy().into(), false).unwrap();
    assert!(!sub.exists());
}

#[test]
fn rm_non_empty_dir_without_recursive_returns_s214() {
    let dir = tmpdir();
    let sub = dir.path().join("full");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("x"), b"y").unwrap();
    let err = ops::rm(sub.to_string_lossy().into(), false).unwrap_err();
    assert_eq!(err.code, "S214");
    assert!(sub.exists(), "path should survive failed rm");
}

#[test]
fn rm_recursive_removes_tree() {
    let dir = tmpdir();
    let sub = dir.path().join("full");
    std::fs::create_dir_all(sub.join("a/b")).unwrap();
    std::fs::write(sub.join("a/b/c"), b"x").unwrap();
    ops::rm(sub.to_string_lossy().into(), true).unwrap();
    assert!(!sub.exists());
}

// ──────────────────────────────────────────────────────────────────────────────
// chmod
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn chmod_updates_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmpdir();
    let f = dir.path().join("x");
    std::fs::write(&f, b"y").unwrap();
    let res = ops::chmod(f.to_string_lossy().into(), "0600".into(), None, None, false).unwrap();
    let FsResult::Chmod { updated } = res else {
        panic!("expected Chmod result");
    };
    assert_eq!(updated, 1);
    let md = std::fs::metadata(&f).unwrap();
    assert_eq!(md.permissions().mode() & 0o777, 0o600);
}

#[test]
fn chmod_recursive_counts_every_entry() {
    let dir = tmpdir();
    // root + a/ + a/b/ + a/c = 4 entries
    std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
    std::fs::write(dir.path().join("a/c"), b"x").unwrap();
    let res = ops::chmod(
        dir.path().to_string_lossy().into(),
        "0755".into(),
        None,
        None,
        true,
    )
    .unwrap();
    let FsResult::Chmod { updated } = res else {
        panic!("expected Chmod result");
    };
    // root dir + a + a/b + a/c = 4
    assert_eq!(updated, 4);
}

/// Like `chmod -R`, a recursive chmod leaves symlinks inside the tree and
/// their targets alone.
#[test]
fn chmod_recursive_skips_symlinks() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmpdir();
    let outside = dir.path().join("outside");
    std::fs::write(&outside, b"x").unwrap();
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o644)).unwrap();
    let tree = dir.path().join("tree");
    std::fs::create_dir(&tree).unwrap();
    std::fs::write(tree.join("f"), b"y").unwrap();
    std::os::unix::fs::symlink(&outside, tree.join("link")).unwrap();
    let res = ops::chmod(
        tree.to_string_lossy().into(),
        "0700".into(),
        None,
        None,
        true,
    )
    .unwrap();
    let FsResult::Chmod { updated } = res else {
        panic!("expected Chmod result");
    };
    assert_eq!(updated, 2, "tree + f, not the link");
    let mode = std::fs::metadata(&outside).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o644, "the link's target changed");
}

#[test]
fn chmod_missing_returns_s211() {
    let err = ops::chmod("/nonexistent/xyz".into(), "0755".into(), None, None, false).unwrap_err();
    assert_eq!(err.code, "S211");
}

// ──────────────────────────────────────────────────────────────────────────────
// mv
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn mv_same_fs_rename() {
    let dir = tmpdir();
    let src = dir.path().join("a");
    let dst = dir.path().join("b");
    std::fs::write(&src, b"hello").unwrap();
    ops::mv(
        src.to_string_lossy().into(),
        dst.to_string_lossy().into(),
        false,
    )
    .unwrap();
    assert!(!src.exists());
    assert_eq!(std::fs::read(&dst).unwrap(), b"hello");
}

#[test]
fn mv_overwrite_false_on_existing_dst_returns_s213() {
    let dir = tmpdir();
    let src = dir.path().join("a");
    let dst = dir.path().join("b");
    std::fs::write(&src, b"A").unwrap();
    std::fs::write(&dst, b"B").unwrap();
    let err = ops::mv(
        src.to_string_lossy().into(),
        dst.to_string_lossy().into(),
        false,
    )
    .unwrap_err();
    assert_eq!(err.code, "S213");
    assert!(src.exists(), "source should survive failed mv");
    assert_eq!(std::fs::read(&dst).unwrap(), b"B", "dst unchanged");
}

#[test]
fn mv_overwrite_true_replaces_dst() {
    let dir = tmpdir();
    let src = dir.path().join("a");
    let dst = dir.path().join("b");
    std::fs::write(&src, b"A").unwrap();
    std::fs::write(&dst, b"B").unwrap();
    ops::mv(
        src.to_string_lossy().into(),
        dst.to_string_lossy().into(),
        true,
    )
    .unwrap();
    assert!(!src.exists());
    assert_eq!(std::fs::read(&dst).unwrap(), b"A");
}

/// A cross-filesystem move keeps a symlink a symlink instead of copying
/// its target's bytes. Needs /dev/shm on another filesystem than TMPDIR.
#[test]
fn mv_across_filesystems_keeps_a_symlink() {
    use std::os::unix::fs::MetadataExt;
    let src_dir = tmpdir();
    let Ok(dst_dir) = tempfile::tempdir_in("/dev/shm") else {
        eprintln!("[skip] mv_across_filesystems_keeps_a_symlink: no /dev/shm");
        return;
    };
    let dev = |p: &std::path::Path| std::fs::metadata(p).unwrap().dev();
    if dev(src_dir.path()) == dev(dst_dir.path()) {
        eprintln!("[skip] mv_across_filesystems_keeps_a_symlink: same filesystem");
        return;
    }
    let target = src_dir.path().join("target");
    std::fs::write(&target, b"T").unwrap();
    let src = src_dir.path().join("link");
    std::os::unix::fs::symlink(&target, &src).unwrap();
    let dst = dst_dir.path().join("link");
    ops::mv(
        src.to_string_lossy().into(),
        dst.to_string_lossy().into(),
        false,
    )
    .unwrap();
    assert!(std::fs::symlink_metadata(&src).is_err(), "source link left");
    assert_eq!(std::fs::read_link(&dst).unwrap(), target);
}

/// `overwrite=false` is enforced by the rename itself, not a prior check:
/// a dst that `exists()` misses (a dangling symlink) is not replaced either.
#[test]
fn mv_overwrite_false_never_replaces_dst() {
    let dir = tmpdir();
    let src = dir.path().join("a");
    let dst = dir.path().join("b");
    std::fs::write(&src, b"A").unwrap();
    std::os::unix::fs::symlink(dir.path().join("missing"), &dst).unwrap();
    let err = ops::mv(
        src.to_string_lossy().into(),
        dst.to_string_lossy().into(),
        false,
    )
    .unwrap_err();
    assert_eq!(err.code, "S213");
    assert!(src.exists(), "source should survive failed mv");
    assert!(std::fs::symlink_metadata(&dst).unwrap().is_symlink());
}

// ──────────────────────────────────────────────────────────────────────────────
// write streaming
// ──────────────────────────────────────────────────────────────────────────────

fn b64_encode(data: &[u8]) -> String {
    streaming::b64_encode(data)
}

#[test]
fn write_stream_happy_path_atomic() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmpdir();
    let target = dir.path().join("out.bin");
    let (tx, rx) = std::sync::mpsc::sync_channel::<ShellMessage>(8);
    let payload: Vec<u8> = (0u8..=200).collect();

    // Producer: push two chunks then FsEnd.
    let payload_clone = payload.clone();
    std::thread::spawn(move || {
        tx.send(ShellMessage::FsChunk {
            data_b64: b64_encode(&payload_clone[..100]),
        })
        .unwrap();
        tx.send(ShellMessage::FsChunk {
            data_b64: b64_encode(&payload_clone[100..]),
        })
        .unwrap();
        tx.send(ShellMessage::FsEnd).unwrap();
    });

    let res = streaming::handle_write_start(
        target.to_string_lossy().into(),
        "0600".into(),
        false,
        rx,
        &|| {},
    )
    .unwrap();
    let FsResult::Write {
        bytes_written,
        path,
    } = res
    else {
        panic!("expected Write result");
    };
    assert_eq!(bytes_written, payload.len() as u64);
    assert_eq!(path, target.to_string_lossy());
    assert_eq!(std::fs::read(&target).unwrap(), payload);
    let md = std::fs::metadata(&target).unwrap();
    assert_eq!(md.permissions().mode() & 0o777, 0o600);
}

/// The upload's temp file is private until it is complete; the requested
/// mode applies only to the finished file.
#[test]
fn write_stream_temp_file_is_private_until_renamed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmpdir();
    let target = dir.path().join("secret.env");
    let (tx, rx) = std::sync::mpsc::sync_channel::<ShellMessage>(8);
    let path = target.to_string_lossy().into_owned();
    let writer = std::thread::spawn(move || {
        streaming::handle_write_start(path, "0644".into(), false, rx, &|| {})
    });
    tx.send(ShellMessage::FsChunk {
        data_b64: b64_encode(b"TOKEN=1"),
    })
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let temp_mode = loop {
        let temp = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().contains(".iii-tmp-"));
        if let Some(temp) = temp {
            break temp.metadata().unwrap().permissions().mode() & 0o777;
        }
        assert!(std::time::Instant::now() < deadline, "no temp file");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    tx.send(ShellMessage::FsEnd).unwrap();
    writer.join().unwrap().unwrap();
    assert_eq!(temp_mode, 0o600);
    let md = std::fs::metadata(&target).unwrap();
    assert_eq!(md.permissions().mode() & 0o777, 0o644);
}

#[test]
fn write_stream_early_channel_close_unlinks_temp() {
    let dir = tmpdir();
    let target = dir.path().join("out.bin");
    let (tx, rx) = std::sync::mpsc::sync_channel::<ShellMessage>(4);

    std::thread::spawn(move || {
        tx.send(ShellMessage::FsChunk {
            data_b64: b64_encode(b"partial"),
        })
        .unwrap();
        // Drop tx without sending FsEnd — simulates caller abort.
    });

    let err = streaming::handle_write_start(
        target.to_string_lossy().into(),
        "0644".into(),
        false,
        rx,
        &|| {},
    )
    .unwrap_err();
    assert_eq!(err.code, "S218");
    assert!(!target.exists(), "target must not exist");

    // No temp leaks.
    let leaks: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".iii-tmp-"))
        .collect();
    assert!(leaks.is_empty(), "temp file leaked: {leaks:?}");
}

/// REGRESSION: when the host function handler stalls (e.g. the
/// caller-side data channel was hard-terminated and the worker's
/// `ChannelReader::next_binary()` hangs), no `FsChunk` or `FsEnd`
/// ever arrives. The dispatcher's per-corr_id sender stays alive
/// in `fs_writes` for the session lifetime, so a blocking `recv()`
/// would wait forever — the temp file would leak and the host's
/// SDK call eventually times out with no S-code.
///
/// fs-example.mjs's adversarial section repro:
///   abortCh.writer.stream.write(Buffer.from('partial bytes'))
///   abortCh.writer.stream.destroy(new Error('simulated caller abort'))
///   await iii.call('sandbox::fs::write', { content: ref, ... })
///     => Invocation timeout after 30000ms + temp file left behind
///
/// Fix: `handle_write_start` now uses `recv_timeout(idle_timeout)`.
/// On `Timeout` it unlinks the temp and returns S218. The test
/// drives `handle_write_start_with_timeout` with a 100 ms idle
/// timeout and a sender that's held open but silent — so the recv
/// side blocks purely on the timeout (NOT the Disconnected branch
/// that the previous test covers).
#[test]
fn write_stream_idle_timeout_unlinks_temp_and_returns_s218() {
    use std::time::Duration;

    let dir = tmpdir();
    let target = dir.path().join("out.bin");
    let (tx, rx) = std::sync::mpsc::sync_channel::<ShellMessage>(4);

    let started = std::time::Instant::now();
    let err = streaming::handle_write_start_with_timeout(
        target.to_string_lossy().into(),
        "0644".into(),
        false,
        rx,
        &|| {},
        Duration::from_millis(100),
    )
    .unwrap_err();
    let elapsed = started.elapsed();

    // Hold tx alive past the recv path so the failure is *Timeout*,
    // not *Disconnected* — that's the new code path under test.
    drop(tx);

    assert_eq!(err.code, "S218", "expected S218, got {err:?}");
    assert!(
        err.message.contains("stalled") || err.message.contains("aborted"),
        "expected timeout-shaped message naming the stall, got {:?}",
        err.message,
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "handler blocked {elapsed:?} — should have timed out near 100ms",
    );
    assert!(!target.exists(), "target must not exist");

    let leaks: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".iii-tmp-"))
        .collect();
    assert!(leaks.is_empty(), "temp leaked on idle timeout: {leaks:?}");
}

#[test]
fn write_stream_parents_true_creates_ancestors() {
    let dir = tmpdir();
    let target = dir.path().join("a/b/c.bin");
    let (tx, rx) = std::sync::mpsc::sync_channel::<ShellMessage>(4);
    std::thread::spawn(move || {
        tx.send(ShellMessage::FsChunk {
            data_b64: b64_encode(b"hi"),
        })
        .unwrap();
        tx.send(ShellMessage::FsEnd).unwrap();
    });
    streaming::handle_write_start(
        target.to_string_lossy().into(),
        "0644".into(),
        true,
        rx,
        &|| {},
    )
    .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"hi");
}

#[test]
fn write_stream_parents_false_missing_parent_returns_s211() {
    let dir = tmpdir();
    let target = dir.path().join("missing/x.bin");
    let (_tx, rx) = std::sync::mpsc::sync_channel::<ShellMessage>(4);
    let err = streaming::handle_write_start(
        target.to_string_lossy().into(),
        "0644".into(),
        false,
        rx,
        &|| {},
    )
    .unwrap_err();
    assert_eq!(err.code, "S211");
}

// ──────────────────────────────────────────────────────────────────────────────
// read streaming
// ──────────────────────────────────────────────────────────────────────────────

/// Create a mock Writer that collects encoded frames into a channel.
/// Returns (writer_tx, frame_rx) where the caller can receive Vec<u8>
/// frames and decode them.
fn mock_writer() -> (
    crate::shell_dispatcher::Writer,
    std::sync::mpsc::Receiver<Vec<u8>>,
) {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(256);
    (tx, rx)
}

/// Decode the ShellMessages from a mock writer receiver.
fn collect_messages(rx: std::sync::mpsc::Receiver<Vec<u8>>) -> Vec<ShellMessage> {
    let mut msgs = Vec::new();
    while let Ok(frame_bytes) = rx.try_recv() {
        // frame_bytes is a complete wire frame (4-byte len + corr_id + flags + JSON).
        // Decode it.
        if frame_bytes.len() < 9 {
            continue;
        }
        let body = &frame_bytes[4..]; // skip frame_len u32
        if let Ok((_, _, msg)) = iii_shell_proto::decode_frame_body(body) {
            msgs.push(msg);
        }
    }
    msgs
}

/// A read stream waits for room in a full writer channel instead of dropping
/// frames: a dropped chunk was a short file, and a dropped FsEnd a read that
/// never ended.
#[test]
fn read_stream_waits_for_a_full_writer_instead_of_dropping_frames() {
    let dir = tmpdir();
    let f = dir.path().join("big.bin");
    let payload: Vec<u8> = (0u8..=255).cycle().take(20 * 64 * 1024).collect();
    std::fs::write(&f, &payload).unwrap();
    let (writer, frame_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(1);
    let path = f.to_string_lossy().into_owned();
    let stream = std::thread::spawn(move || {
        streaming::handle_read_start(path, &writer, 7, &Window::new(u32::MAX))
    });

    // A slow host: it starts draining only once the channel is long full.
    std::thread::sleep(std::time::Duration::from_millis(100));
    let frames: Vec<Vec<u8>> = frame_rx.iter().collect();
    stream.join().unwrap().unwrap();

    let mut collected = Vec::new();
    let mut ended = false;
    for frame in &frames {
        match iii_shell_proto::decode_frame_body(&frame[4..]).unwrap().2 {
            ShellMessage::FsChunk { data_b64 } => {
                use base64::Engine;
                let chunk = base64::engine::general_purpose::STANDARD.decode(data_b64);
                collected.extend_from_slice(&chunk.unwrap());
            }
            ShellMessage::FsEnd => ended = true,
            _ => {}
        }
    }
    assert!(ended, "FsEnd never sent");
    assert_eq!(collected.len(), payload.len());
    assert_eq!(collected, payload);
}

#[test]
fn read_stream_delivers_meta_then_chunks_then_end() {
    let dir = tmpdir();
    let f = dir.path().join("x.bin");
    let payload: Vec<u8> = (0u8..=255).cycle().take(150_000).collect();
    std::fs::write(&f, &payload).unwrap();

    let (writer, frame_rx) = mock_writer();

    // Run read handler in this thread (it's sync).
    streaming::handle_read_start(
        f.to_string_lossy().into(),
        &writer,
        42,
        &Window::new(u32::MAX),
    )
    .unwrap();
    // Drop writer so frame_rx drains.
    drop(writer);

    let msgs = collect_messages(frame_rx);

    // First message must be FsMeta.
    let first = msgs.first().expect("no messages received");
    let ShellMessage::FsMeta(meta) = first else {
        panic!("expected FsMeta first, got {first:?}");
    };
    assert_eq!(meta.size, payload.len() as u64);

    // Collect all chunk data and find FsEnd.
    let mut collected: Vec<u8> = Vec::new();
    let mut saw_end = false;
    for msg in &msgs[1..] {
        match msg {
            ShellMessage::FsChunk { data_b64 } => {
                use base64::Engine;
                let b = base64::engine::general_purpose::STANDARD
                    .decode(data_b64)
                    .unwrap();
                collected.extend_from_slice(&b);
            }
            ShellMessage::FsEnd => {
                saw_end = true;
                break;
            }
            other => panic!("unexpected frame: {other:?}"),
        }
    }
    assert!(saw_end, "FsEnd never received");
    assert_eq!(collected, payload);
}

/// A read runs at most a window of chunks ahead of the host's credit, so it
/// never fills the shared writer ahead of other sessions' frames. Credit lets
/// it go on, and a cancel stops it with a terminal S218.
#[test]
fn read_stream_waits_for_credit_and_stops_when_cancelled() {
    let dir = tmpdir();
    let f = dir.path().join("big.bin");
    let window_len = iii_shell_proto::SEND_WINDOW as usize;
    std::fs::write(&f, vec![7u8; 4 * window_len * 64 * 1024]).unwrap();
    let (writer, frame_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(1024);
    let window = Window::new(iii_shell_proto::SEND_WINDOW);
    let path = f.to_string_lossy().into_owned();
    let stream = {
        let window = window.clone();
        std::thread::spawn(move || streaming::handle_read_start(path, &writer, 7, &window))
    };
    let next_frames = || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let frames: Vec<_> = frame_rx.try_iter().collect();
        frames
            .iter()
            .map(|f| iii_shell_proto::decode_frame_body(&f[4..]).unwrap())
            .collect::<Vec<_>>()
    };
    let is_chunk = |m: &(u32, u8, ShellMessage)| matches!(m.2, ShellMessage::FsChunk { .. });

    let first = next_frames();
    assert!(matches!(first[0].2, ShellMessage::FsMeta(_)));
    assert_eq!(first.iter().filter(|m| is_chunk(m)).count(), window_len);
    window.grant(2);
    assert_eq!(next_frames().iter().filter(|m| is_chunk(m)).count(), 2);
    window.cancel();
    stream.join().unwrap().unwrap();
    let last = next_frames();
    assert_eq!(last.len(), 1, "a cancelled read sent more chunks: {last:?}");
    assert!(last[0].1 & iii_shell_proto::flags::FLAG_TERMINAL != 0);
    assert!(matches!(&last[0].2, ShellMessage::FsError { code, .. } if code == "S218"));
}

#[test]
fn read_stream_missing_file_returns_s211() {
    let (writer, _rx) = mock_writer();
    let err = streaming::handle_read_start("/no/such/file".into(), &writer, 1, &Window::new(1))
        .unwrap_err();
    assert_eq!(err.code, "S211");
}

#[test]
fn read_stream_on_directory_returns_s212() {
    let dir = tmpdir();
    let (writer, _rx) = mock_writer();
    let err = streaming::handle_read_start(
        dir.path().to_string_lossy().into(),
        &writer,
        2,
        &Window::new(1),
    )
    .unwrap_err();
    assert_eq!(err.code, "S212");
}

// ──────────────────────────────────────────────────────────────────────────────
// grep
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn grep_finds_literal_matches() {
    let dir = tmpdir();
    write_file(dir.path(), "a.rs", "fn foo() {}\n// TODO(a): fix\n");
    write_file(dir.path(), "b.rs", "// TODO(b): write\n");

    let res = ops::grep(
        dir.path().to_string_lossy().into(),
        r"TODO\(.+\)".into(),
        true,
        false,
        vec![],
        vec![],
        1000,
        4096,
    )
    .unwrap();
    let FsResult::Grep { matches, truncated } = res else {
        panic!("expected Grep result");
    };
    assert!(!truncated);
    assert_eq!(matches.len(), 2);
    for m in &matches {
        assert!(m.content.contains("TODO("));
        assert!(m.line >= 1);
    }
}

#[test]
fn grep_respects_include_glob() {
    let dir = tmpdir();
    write_file(dir.path(), "a.rs", "hit\n");
    write_file(dir.path(), "a.txt", "hit\n");
    let res = ops::grep(
        dir.path().to_string_lossy().into(),
        "hit".into(),
        true,
        false,
        vec!["*.rs".into()],
        vec![],
        1000,
        4096,
    )
    .unwrap();
    let FsResult::Grep { matches, .. } = res else {
        panic!();
    };
    assert_eq!(matches.len(), 1);
    assert!(matches[0].path.ends_with(".rs"));
}

#[test]
fn grep_truncates_at_max_matches() {
    let dir = tmpdir();
    let body = "x\n".repeat(50);
    write_file(dir.path(), "a.txt", &body);
    let res = ops::grep(
        dir.path().to_string_lossy().into(),
        "x".into(),
        true,
        false,
        vec![],
        vec![],
        10,
        4096,
    )
    .unwrap();
    let FsResult::Grep { matches, truncated } = res else {
        panic!();
    };
    assert_eq!(matches.len(), 10);
    assert!(truncated);
}

#[test]
fn grep_ignore_case_flag_matches() {
    let dir = tmpdir();
    write_file(dir.path(), "a.txt", "HELLO world\n");
    let res = ops::grep(
        dir.path().to_string_lossy().into(),
        "hello".into(),
        true,
        true,
        vec![],
        vec![],
        1000,
        4096,
    )
    .unwrap();
    let FsResult::Grep { matches, .. } = res else {
        panic!();
    };
    assert_eq!(matches.len(), 1);
}

#[test]
fn grep_bad_regex_returns_s217() {
    let dir = tmpdir();
    let err = ops::grep(
        dir.path().to_string_lossy().into(),
        "(".into(), // unbalanced
        true,
        false,
        vec![],
        vec![],
        1000,
        4096,
    )
    .unwrap_err();
    assert_eq!(err.code, "S217");
}

#[test]
fn grep_skips_binary_files() {
    let dir = tmpdir();
    // NUL in first 8 KiB marks the file as binary; it must be skipped.
    let mut bin = vec![0u8; 16];
    bin.extend_from_slice(b"needle");
    std::fs::write(dir.path().join("b.bin"), &bin).unwrap();
    write_file(dir.path(), "t.txt", "needle\n");
    let res = ops::grep(
        dir.path().to_string_lossy().into(),
        "needle".into(),
        true,
        false,
        vec![],
        vec![],
        1000,
        4096,
    )
    .unwrap();
    let FsResult::Grep { matches, .. } = res else {
        panic!();
    };
    assert_eq!(matches.len(), 1);
    assert!(matches[0].path.ends_with(".txt"));
}

// ──────────────────────────────────────────────────────────────────────────────
// grep — gitignore-style glob semantics (Task 1.3)
//
// `*.py` (no `/`) must match against the basename, so `src/main.py` and
// `data/foo.py` both qualify. `src/*.py` (has `/`) must match against
// the full relative path, so it picks `src/main.py` only. `**/*.py`
// keeps its prior any-depth behavior.
// ──────────────────────────────────────────────────────────────────────────────

/// Helper: run grep with the given include/exclude globs, return the
/// list of matched file basenames (sorted) so assertions are stable
/// across walkdir traversal order.
fn grep_basenames(
    root: &std::path::Path,
    pattern: &str,
    include_glob: Vec<String>,
    exclude_glob: Vec<String>,
) -> Vec<String> {
    let res = ops::grep(
        root.to_string_lossy().into(),
        pattern.into(),
        true,
        false,
        include_glob,
        exclude_glob,
        1000,
        4096,
    )
    .unwrap();
    let FsResult::Grep { matches, .. } = res else {
        panic!("expected Grep result");
    };
    let mut names: Vec<String> = matches
        .into_iter()
        .map(|m| {
            std::path::Path::new(&m.path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or(m.path)
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

fn setup_py_tree() -> tempfile::TempDir {
    let dir = tmpdir();
    write_file(dir.path(), "src/main.py", "hit\n");
    write_file(dir.path(), "src/main.rs", "hit\n");
    write_file(dir.path(), "data/foo.py", "hit\n");
    write_file(dir.path(), "top.py", "hit\n");
    dir
}

#[test]
fn grep_include_glob_basename_matches_at_any_depth() {
    // `*.py` has no slash → match basename → all .py files at any depth.
    let dir = setup_py_tree();
    let names = grep_basenames(dir.path(), "hit", vec!["*.py".into()], vec![]);
    assert_eq!(names, vec!["foo.py", "main.py", "top.py"]);
}

#[test]
fn grep_include_glob_basename_excludes_non_matching_extensions() {
    // `*.py` must not match `main.rs`.
    let dir = setup_py_tree();
    let names = grep_basenames(dir.path(), "hit", vec!["*.py".into()], vec![]);
    assert!(!names.iter().any(|n| n == "main.rs"));
}

#[test]
fn grep_include_glob_with_slash_anchors_to_relative_path() {
    // `src/*.py` has a slash → match against relpath → only `src/main.py`.
    let dir = setup_py_tree();
    let names = grep_basenames(dir.path(), "hit", vec!["src/*.py".into()], vec![]);
    assert_eq!(names, vec!["main.py"]);
}

#[test]
fn grep_include_glob_double_star_matches_at_any_depth_regression() {
    // `**/*.py` already worked before this fix. Lock that in.
    let dir = setup_py_tree();
    let names = grep_basenames(dir.path(), "hit", vec!["**/*.py".into()], vec![]);
    assert_eq!(names, vec!["foo.py", "main.py", "top.py"]);
}

#[test]
fn grep_exclude_glob_basename_excludes_at_any_depth() {
    // `exclude_glob: ['*.py']` excludes every .py file regardless of depth.
    let dir = setup_py_tree();
    let names = grep_basenames(dir.path(), "hit", vec![], vec!["*.py".into()]);
    assert_eq!(names, vec!["main.rs"]);
}

#[test]
fn grep_exclude_glob_with_slash_anchors_to_relative_path() {
    // `exclude_glob: ['src/*.py']` excludes only `src/main.py`, not
    // `data/foo.py` or `top.py`.
    let dir = setup_py_tree();
    let names = grep_basenames(dir.path(), "hit", vec![], vec!["src/*.py".into()]);
    assert_eq!(names, vec!["foo.py", "main.rs", "top.py"]);
}

#[test]
fn grep_glob_matches_path_helper_semantics() {
    // Direct unit-test of the discriminator. Catches regressions in the
    // basename-vs-relpath decision without standing up a tmpdir.
    use super::ops::glob_matches_path;
    // No-slash patterns → basename match.
    assert!(glob_matches_path("*.py", "src/main.py"));
    assert!(glob_matches_path("*.py", "data/foo.py"));
    assert!(glob_matches_path("*.py", "main.py"));
    assert!(!glob_matches_path("*.py", "src/main.rs"));
    // Slash-bearing patterns → relpath match.
    assert!(glob_matches_path("src/*.py", "src/main.py"));
    assert!(!glob_matches_path("src/*.py", "data/foo.py"));
    assert!(!glob_matches_path("src/*.py", "src/sub/deep.py"));
    // `**/` prefix → any-depth match.
    assert!(glob_matches_path("**/*.py", "src/main.py"));
    assert!(glob_matches_path("**/*.py", "main.py"));
}

// ──────────────────────────────────────────────────────────────────────────────
// sed
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn sed_global_literal_replaces_all_occurrences() {
    let dir = tmpdir();
    let f = dir.path().join("x.txt");
    std::fs::write(&f, "foo foo bar foo\nfoo end\n").unwrap();
    let res = ops::sed(
        vec![f.to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        "foo".into(),
        "BAR".into(),
        false, // regex=false (literal)
        false, // first_only
        false,
    )
    .unwrap();
    let FsResult::Sed {
        results,
        total_replacements,
    } = res
    else {
        panic!();
    };
    assert_eq!(total_replacements, 4);
    assert_eq!(results[0].replacements, 4);
    assert!(results[0].success);
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "BAR BAR bar BAR\nBAR end\n"
    );
}

#[test]
fn sed_first_only_replaces_one_per_line() {
    let dir = tmpdir();
    let f = dir.path().join("x.txt");
    std::fs::write(&f, "a a a\nb b\n").unwrap();
    ops::sed(
        vec![f.to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        "a".into(),
        "Z".into(),
        false,
        true,
        false,
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "Z a a\nb b\n");
}

#[test]
fn sed_regex_mode_supports_captures() {
    let dir = tmpdir();
    let f = dir.path().join("x.txt");
    std::fs::write(&f, "name: alice, name: bob\n").unwrap();
    ops::sed(
        vec![f.to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        r"name: (\w+)".into(),
        "user=$1".into(),
        true,
        false,
        false,
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "user=alice, user=bob\n"
    );
}

/// sed matches a line without its terminator, as grep does: `$` anchors
/// before `\n` or `\r\n`, and `\s` never eats the newline.
#[test]
fn sed_regex_matches_lines_without_their_terminator() {
    let dir = tmpdir();
    let f = dir.path().join("x.txt");
    std::fs::write(&f, "foo  \nbar\nfoo\r\nfoo").unwrap();
    let res = ops::sed(
        vec![f.to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        r"^foo\s*$".into(),
        "X".into(),
        true,
        false,
        false,
    )
    .unwrap();
    let FsResult::Sed {
        total_replacements, ..
    } = res
    else {
        panic!();
    };
    assert_eq!(total_replacements, 3);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "X\nbar\nX\r\nX");
}

/// Only a CRLF's CR is part of the terminator, as in `lines()`: a lone CR
/// at the end of the file is still matched.
#[test]
fn sed_matches_a_lone_cr_but_not_a_crlf_terminator() {
    let dir = tmpdir();
    let f = dir.path().join("x.txt");
    std::fs::write(&f, "a\r\nb\r").unwrap();
    let res = ops::sed(
        vec![f.to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        "\r".into(),
        "".into(),
        false,
        false,
        false,
    )
    .unwrap();
    let FsResult::Sed {
        total_replacements, ..
    } = res
    else {
        panic!();
    };
    assert_eq!(total_replacements, 1);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "a\r\nb");
}

/// A file without a match is left alone, not rewritten.
#[test]
fn sed_without_matches_leaves_the_file_untouched() {
    use std::os::unix::fs::MetadataExt;
    let dir = tmpdir();
    let f = dir.path().join("x.txt");
    std::fs::write(&f, "keep\n").unwrap();
    let ino = std::fs::metadata(&f).unwrap().ino();
    let res = ops::sed(
        vec![f.to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        "absent".into(),
        "X".into(),
        false,
        false,
        false,
    )
    .unwrap();
    let FsResult::Sed { results, .. } = res else {
        panic!();
    };
    assert!(results[0].success);
    assert_eq!(results[0].replacements, 0);
    assert_eq!(
        std::fs::metadata(&f).unwrap().ino(),
        ino,
        "file was rewritten"
    );
}

/// A rewritten file keeps its owner (root-only: chown needs privilege).
#[test]
fn sed_preserves_the_file_owner() {
    use std::os::unix::fs::MetadataExt;
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("[skip] sed_preserves_the_file_owner: needs root");
        return;
    }
    let dir = tmpdir();
    let f = dir.path().join("x.txt");
    std::fs::write(&f, "old\n").unwrap();
    std::os::unix::fs::chown(&f, Some(1234), Some(4321)).unwrap();
    ops::sed(
        vec![f.to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        "old".into(),
        "new".into(),
        false,
        false,
        false,
    )
    .unwrap();
    let md = std::fs::metadata(&f).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "new\n");
    assert_eq!((md.uid(), md.gid()), (1234, 4321));
}

/// A literal replacement is written as given: `$` is not a capture
/// reference, with or without `ignore_case`.
#[test]
fn sed_literal_ignore_case_keeps_dollar_signs() {
    let dir = tmpdir();
    let f = dir.path().join("x.txt");
    std::fs::write(&f, "HELLO hello\n").unwrap();
    ops::sed(
        vec![f.to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        "hello".into(),
        "$HOME$1".into(),
        false,
        false,
        true,
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "$HOME$1 $HOME$1\n");
}

#[test]
fn sed_per_file_failure_does_not_abort_remaining() {
    let dir = tmpdir();
    let good = dir.path().join("good.txt");
    std::fs::write(&good, "x\n").unwrap();
    let missing = dir.path().join("missing.txt");
    let res = ops::sed(
        vec![
            missing.to_string_lossy().into(),
            good.to_string_lossy().into(),
        ],
        None,
        true,
        Vec::new(),
        Vec::new(),
        "x".into(),
        "Y".into(),
        false,
        false,
        false,
    )
    .unwrap();
    let FsResult::Sed {
        results,
        total_replacements,
    } = res
    else {
        panic!();
    };
    assert_eq!(total_replacements, 1);
    assert_eq!(results.len(), 2);
    assert!(!results[0].success);
    assert!(results[1].success);
    assert_eq!(results[1].replacements, 1);
    assert_eq!(std::fs::read_to_string(&good).unwrap(), "Y\n");
}

#[test]
fn sed_bad_regex_returns_s217() {
    let dir = tmpdir();
    let err = ops::sed(
        vec![dir.path().join("any.txt").to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        "(".into(),
        "".into(),
        true,
        false,
        false,
    )
    .unwrap_err();
    assert_eq!(err.code, "S217");
}

#[test]
fn sed_atomic_on_write_failure_preserves_original() {
    // Simulate "write failed" by pointing the target into a read-only dir.
    let dir = tmpdir();
    let sub = dir.path().join("ro");
    std::fs::create_dir(&sub).unwrap();
    let f = sub.join("x.txt");
    std::fs::write(&f, "orig\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o500)).unwrap();

    let res = ops::sed(
        vec![f.to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        "orig".into(),
        "new".into(),
        false,
        false,
        false,
    )
    .unwrap();
    let FsResult::Sed { results, .. } = res else {
        panic!();
    };
    assert!(!results[0].success, "expected per-file failure");

    // Restore permissions so tempdir cleanup works.
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o700)).unwrap();

    // Original content preserved.
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "orig\n");
}

// ──────────────────────────────────────────────────────────────────────────────
// sed (path-form: walk a directory tree, mirroring grep)
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn sed_path_recursive_walks_tree_and_rewrites_matching_files() {
    // Layout: tmp/a.py, tmp/b.py, tmp/c.rs.
    // Sed with path=tmp, recursive=true, include_glob=["*.py"] →
    // both .py files rewritten, .rs file untouched.
    let dir = tmpdir();
    write_file(dir.path(), "a.py", "value = old\n");
    write_file(dir.path(), "b.py", "x = old\nold\n");
    write_file(dir.path(), "c.rs", "let s = old;\n");

    let res = ops::sed(
        Vec::new(),
        Some(dir.path().to_string_lossy().into()),
        true,
        vec!["*.py".into()],
        Vec::new(),
        "old".into(),
        "NEW".into(),
        false, // literal
        false,
        false,
    )
    .unwrap();

    let FsResult::Sed {
        results,
        total_replacements,
    } = res
    else {
        panic!("expected Sed result");
    };
    assert!(
        total_replacements > 0,
        "expected at least one replacement, got total={total_replacements}"
    );
    // Only .py files reported; .rs filtered out.
    assert_eq!(
        results.len(),
        2,
        "expected 2 matched files (.py), got {} ({results:?})",
        results.len()
    );
    for r in &results {
        assert!(r.success, "expected per-file success: {r:?}");
        assert!(r.path.ends_with(".py"));
    }

    // Concrete content checks.
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.py")).unwrap(),
        "value = NEW\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("b.py")).unwrap(),
        "x = NEW\nNEW\n"
    );
    // .rs file must remain untouched.
    assert_eq!(
        std::fs::read_to_string(dir.path().join("c.rs")).unwrap(),
        "let s = old;\n"
    );
}

#[test]
fn sed_path_with_exclude_glob_skips_matching_files() {
    // include + exclude both apply: include selects .py, exclude
    // strips files under "skip/" → only top-level a.py rewritten.
    let dir = tmpdir();
    write_file(dir.path(), "a.py", "v = old\n");
    write_file(dir.path(), "skip/b.py", "v = old\n");

    let res = ops::sed(
        Vec::new(),
        Some(dir.path().to_string_lossy().into()),
        true,
        vec!["*.py".into()],
        vec!["skip/*".into()],
        "old".into(),
        "NEW".into(),
        false,
        false,
        false,
    )
    .unwrap();
    let FsResult::Sed { results, .. } = res else {
        panic!();
    };
    assert_eq!(
        results.len(),
        1,
        "expected exclude_glob to filter skip/b.py, got {results:?}"
    );
    assert!(results[0].path.ends_with("a.py"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("skip/b.py")).unwrap(),
        "v = old\n",
        "skip/b.py should be untouched"
    );
}

#[test]
fn sed_files_form_still_works_regression() {
    // Belt-and-suspenders: the legacy `files: [...]` call path still
    // works after adding the new fields.
    let dir = tmpdir();
    let f = dir.path().join("x.txt");
    std::fs::write(&f, "abc abc\n").unwrap();
    let res = ops::sed(
        vec![f.to_string_lossy().into()],
        None,
        true,
        Vec::new(),
        Vec::new(),
        "abc".into(),
        "Z".into(),
        false,
        false,
        false,
    )
    .unwrap();
    let FsResult::Sed {
        results,
        total_replacements,
    } = res
    else {
        panic!();
    };
    assert_eq!(total_replacements, 2);
    assert_eq!(results.len(), 1);
    assert!(results[0].success);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "Z Z\n");
}

#[test]
fn sed_path_form_on_single_file_rewrites_just_that_file() {
    // path that points at a single regular file is equivalent to
    // files=[path]. include_glob still applies to the basename.
    let dir = tmpdir();
    let f = dir.path().join("only.py");
    std::fs::write(&f, "old\n").unwrap();

    let res = ops::sed(
        Vec::new(),
        Some(f.to_string_lossy().into()),
        true,
        Vec::new(),
        Vec::new(),
        "old".into(),
        "NEW".into(),
        false,
        false,
        false,
    )
    .unwrap();
    let FsResult::Sed {
        results,
        total_replacements,
    } = res
    else {
        panic!();
    };
    assert_eq!(total_replacements, 1);
    assert_eq!(results.len(), 1);
    assert!(results[0].success);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "NEW\n");
}

#[test]
fn sed_path_form_symlink_to_dir_walks_target() {
    // Regression: when `path` is a symlink to a directory we must
    // resolve the link and walk it, not treat it as a single file.
    // Previously `is_file() || is_symlink()` short-circuited into
    // single-file rewrite, which then tried to read a directory.
    let dir = tmpdir();
    let real_dir = dir.path().join("real_dir");
    std::fs::create_dir(&real_dir).unwrap();
    write_file(&real_dir, "a.py", "x = old\n");
    write_file(&real_dir, "b.py", "y = old\n");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real_dir, &link).unwrap();

    let res = ops::sed(
        Vec::new(),
        Some(link.to_string_lossy().into()),
        true,
        vec!["*.py".into()],
        Vec::new(),
        "old".into(),
        "NEW".into(),
        false,
        false,
        false,
    )
    .unwrap();
    let FsResult::Sed {
        results,
        total_replacements,
    } = res
    else {
        panic!("expected Sed result");
    };
    assert_eq!(
        results.len(),
        2,
        "expected to walk into the symlink target and rewrite both \
         .py files; got {results:?}"
    );
    for r in &results {
        assert!(r.success, "per-file failure: {r:?}");
    }
    assert_eq!(total_replacements, 2);
    assert_eq!(
        std::fs::read_to_string(real_dir.join("a.py")).unwrap(),
        "x = NEW\n"
    );
    assert_eq!(
        std::fs::read_to_string(real_dir.join("b.py")).unwrap(),
        "y = NEW\n"
    );
}

#[test]
fn sed_path_form_recursive_false_on_dir_returns_s210() {
    // Mirrors grep: `recursive=false` on a directory `path` is rejected
    // with S210. Sed used to silently walk depth-1 here, which diverged
    // from grep without good reason.
    let dir = tmpdir();
    write_file(dir.path(), "a.py", "old\n");
    let err = ops::sed(
        Vec::new(),
        Some(dir.path().to_string_lossy().into()),
        false, // recursive=false on a directory
        Vec::new(),
        Vec::new(),
        "old".into(),
        "NEW".into(),
        false,
        false,
        false,
    )
    .unwrap_err();
    assert_eq!(err.code, "S210");
    // File must remain untouched — the rejection is up-front.
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.py")).unwrap(),
        "old\n"
    );
}

#[test]
fn sed_path_form_recursive_false_on_single_file_is_ok() {
    // Single-file `path` form: `recursive=false` is allowed because the
    // rejection is keyed on `target_is_dir`. Belt-and-suspenders so a
    // future refactor doesn't accidentally over-reject.
    let dir = tmpdir();
    let f = dir.path().join("only.py");
    std::fs::write(&f, "old\n").unwrap();
    let res = ops::sed(
        Vec::new(),
        Some(f.to_string_lossy().into()),
        false,
        Vec::new(),
        Vec::new(),
        "old".into(),
        "NEW".into(),
        false,
        false,
        false,
    )
    .unwrap();
    let FsResult::Sed {
        total_replacements, ..
    } = res
    else {
        panic!();
    };
    assert_eq!(total_replacements, 1);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "NEW\n");
}

/// A tty the host names does not become PID 1's controlling tty: a forked
/// session leader without one reads a pty slave through `open_read`, and
/// `/dev/tty` then still has nothing to open.
#[test]
fn reading_a_tty_does_not_make_it_the_controlling_tty() {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: plain syscalls on a new fd and locals.
    let master = unsafe { libc::open(c"/dev/ptmx".as_ptr(), flags) };
    assert!(master >= 0, "{}", std::io::Error::last_os_error());
    let (unlock, mut n): (libc::c_int, libc::c_uint) = (0, 0);
    unsafe {
        assert_eq!(libc::ioctl(master, libc::TIOCSPTLCK, &unlock), 0);
        assert_eq!(libc::ioctl(master, libc::TIOCGPTN, &mut n), 0);
    }
    let slave = std::path::PathBuf::from(format!("/dev/pts/{n}"));
    // SAFETY: the child makes syscalls only (a short path is not
    // allocated), then `_exit`.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0);
    if pid == 0 {
        let step = unsafe {
            if libc::setsid() < 0 {
                1
            } else if ops::open_read(&slave).is_err() {
                2
            } else if libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR) >= 0 {
                3
            } else {
                0
            }
        };
        unsafe { libc::_exit(step) }
    }
    let mut status = 0;
    // SAFETY: valid out pointer; the master is ours.
    unsafe {
        assert_eq!(libc::waitpid(pid, &mut status, 0), pid);
        libc::close(master);
    }
    assert!(libc::WIFEXITED(status), "{status:#x}");
    assert_eq!(libc::WEXITSTATUS(status), 0, "failed step");
}

/// A file that stays PID 1's loses its set-ID bits; one given to its owner
/// keeps them (only root may give a file away).
#[test]
fn a_file_that_stays_ours_loses_its_set_id_bits() {
    use std::os::unix::fs::MetadataExt;
    let dir = tmpdir();
    let path = dir.path().join("f");
    let f = std::fs::File::create(&path).unwrap();
    ops::take_owner_and_mode(&f, 0, 0, 0o106_755).unwrap();
    let mode = f.metadata().unwrap().mode() & 0o7777;
    // SAFETY: no failure mode.
    if unsafe { libc::geteuid() } == 0 {
        assert_eq!(mode, 0o6755);
    } else {
        assert_eq!(mode, 0o755);
    }
}

/// A failed copy leaves no temp file; an existing destination is kept.
#[test]
fn a_failed_copy_leaves_no_file() {
    let dir = tmpdir();
    let to = dir.path().join("to");
    // A regular file whose read fails (EIO at address 0).
    assert!(ops::copy_file(std::path::Path::new("/proc/self/mem"), &to).is_err());
    assert!(!to.exists());

    write_file(dir.path(), "from", "new");
    write_file(dir.path(), "to", "old");
    assert!(ops::copy_file(&dir.path().join("from"), &to).is_err());
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "old");
}

fn mkfifo(path: &std::path::Path) {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: valid C string.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
}

/// `op`'s result, or a failure when it still waits after 5 s; a writer
/// then opens `fifo`, so a blocked open of it ends.
fn without_a_writer<T: Send + 'static>(
    fifo: &std::path::Path,
    op: impl FnOnce() -> T + Send + 'static,
) -> T {
    use std::os::unix::fs::OpenOptionsExt;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(op());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(v) => v,
        Err(_) => {
            let _writer = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(fifo);
            panic!("blocked on a FIFO without a writer");
        }
    }
}

/// A FIFO does not hold the open, and the file reads blocking after it.
#[test]
fn open_read_does_not_wait_for_a_fifo_writer() {
    use std::os::fd::AsRawFd;
    let dir = tmpdir();
    let fifo = dir.path().join("fifo");
    mkfifo(&fifo);
    let path = fifo.clone();
    let f = without_a_writer(&fifo, move || ops::open_read(&path)).unwrap();
    // SAFETY: fcntl on an open fd.
    let fl = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GETFL) };
    assert_eq!(fl & libc::O_NONBLOCK, 0);
}

/// sed, grep and mv read regular files only: a FIFO or a device is refused
/// on the open file.
#[test]
fn open_regular_refuses_a_fifo_and_a_device() {
    let dir = tmpdir();
    let fifo = dir.path().join("fifo");
    mkfifo(&fifo);
    let path = fifo.clone();
    let err = without_a_writer(&fifo, move || ops::open_regular(&path, 0)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    let err = ops::open_regular(std::path::Path::new("/dev/null"), 0).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    write_file(dir.path(), "f", "x");
    assert!(ops::open_regular(&dir.path().join("f"), 0).is_ok());
}

/// mv's copy does not follow a link: mv recreates links itself.
#[test]
fn the_copy_refuses_a_link() {
    let dir = tmpdir();
    write_file(dir.path(), "f", "x");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(dir.path().join("f"), &link).unwrap();
    let to = dir.path().join("to");
    let err = ops::copy_file(&link, &to).unwrap_err();
    assert_eq!(err.raw_os_error(), Some(libc::ELOOP));
    assert!(!to.exists());
}

#[test]
fn read_text_refuses_more_than_its_limit() {
    let dir = tmpdir();
    write_file(dir.path(), "four", "abcd");
    write_file(dir.path(), "five", "abcde");
    let open = |name| std::fs::File::open(dir.path().join(name)).unwrap();
    assert_eq!(ops::read_text(open("four"), 4).unwrap(), "abcd");
    let err = ops::read_text(open("five"), 4).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::FileTooLarge);
}

/// A line longer than one reply frame is skipped; the lines after it keep
/// their numbers.
#[test]
fn grep_skips_a_line_longer_than_a_frame() {
    let dir = tmpdir();
    let mut body = "needle".to_string();
    body.push_str(&"a".repeat(ops::GREP_MAX_LINE));
    body.push_str("\nneedle\r\n");
    write_file(dir.path(), "f", &body);
    let path = dir.path().join("f").to_string_lossy().into_owned();
    let Ok(FsResult::Grep { matches, truncated }) =
        ops::grep(path, "needle".into(), false, false, vec![], vec![], 0, 0)
    else {
        panic!("grep failed");
    };
    assert!(!truncated);
    assert_eq!(matches.len(), 1);
    assert_eq!(
        (matches[0].line, matches[0].content.as_str()),
        (2, "needle")
    );
}

/// download, grep, sed and mv read through `open_read`: a FIFO without a
/// writer holds none of them, where a plain open would wait for a writer.
#[test]
fn download_reads_through_open_read() {
    let dir = tmpdir();
    let fifo = dir.path().join("fifo");
    mkfifo(&fifo);
    let path = fifo.to_string_lossy().into_owned();
    let msgs = without_a_writer(&fifo, move || {
        let (writer, rx) = mock_writer();
        streaming::handle_read_start(path, &writer, 1, &Window::new(u32::MAX)).unwrap();
        drop(writer);
        collect_messages(rx)
    });
    assert!(matches!(msgs.last(), Some(ShellMessage::FsEnd)), "{msgs:?}");
}

#[test]
fn grep_reads_through_open_read() {
    let dir = tmpdir();
    let fifo = dir.path().join("fifo");
    mkfifo(&fifo);
    let path = fifo.to_string_lossy().into_owned();
    let res = without_a_writer(&fifo, move || {
        ops::grep(path, "x".into(), false, false, vec![], vec![], 0, 0)
    });
    assert!(res.is_err());
}

#[test]
fn sed_reads_through_open_read() {
    let dir = tmpdir();
    let fifo = dir.path().join("fifo");
    mkfifo(&fifo);
    let path = fifo.to_string_lossy().into_owned();
    let res = without_a_writer(&fifo, move || {
        ops::sed(
            vec![path],
            None,
            false,
            vec![],
            vec![],
            "x".into(),
            "y".into(),
            false,
            false,
            false,
        )
    });
    let Ok(FsResult::Sed { results, .. }) = res else {
        panic!("sed failed: {res:?}");
    };
    assert!(!results[0].success);
}

/// Across filesystems mv copies, through `open_read` too. Skipped where no
/// second filesystem is at hand.
#[test]
fn mv_reads_through_open_read() {
    use std::os::unix::fs::MetadataExt;
    let Ok(shm) = tempfile::tempdir_in("/dev/shm") else {
        eprintln!("[skip] mv test: no /dev/shm");
        return;
    };
    let dir = tmpdir();
    let dev = |p: &std::path::Path| std::fs::metadata(p).unwrap().dev();
    if dev(shm.path()) == dev(dir.path()) {
        eprintln!("[skip] mv test: /dev/shm and the temp dir share a filesystem");
        return;
    }
    let fifo = shm.path().join("fifo");
    mkfifo(&fifo);
    let (src, dst) = (
        fifo.to_string_lossy().into_owned(),
        dir.path().join("moved").to_string_lossy().into_owned(),
    );
    let res = without_a_writer(&fifo, move || ops::mv(src, dst, false));
    assert!(res.is_err());
    assert!(fifo.exists());
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        0,
        "a temp file is left"
    );
}

/// The line limit counts no line ending: a line of exactly the limit is
/// matched with an LF or a CRLF ending, and one byte more is skipped.
#[test]
fn grep_keeps_a_line_of_exactly_the_limit_with_either_ending() {
    let dir = tmpdir();
    let line = |len: usize| format!("needle{}", "a".repeat(len - "needle".len()));
    let max = ops::GREP_MAX_LINE;
    let body = [
        line(max) + "\n",
        line(max) + "\r\n",
        line(max + 1) + "\r\n",
        line(max + 1) + "\n",
        "needle".to_string(),
    ]
    .concat();
    write_file(dir.path(), "f", &body);
    let path = dir.path().join("f").to_string_lossy().into_owned();
    let Ok(FsResult::Grep { matches, .. }) =
        ops::grep(path, "needle".into(), false, false, vec![], vec![], 0, 0)
    else {
        panic!("grep failed");
    };
    let got: Vec<_> = matches.iter().map(|m| (m.line, m.content.len())).collect();
    assert_eq!(got, [(1, max), (2, max), (5, 6)]);
}

/// A refused chown, EPERM or EINVAL (an id with no mapping, as in the
/// jail), keeps the copy and drops its set-ID bits; another error fails it.
/// A source with an overflow id drops them even when its chown works, as
/// root's does.
#[test]
fn a_refused_chown_keeps_the_file_without_set_id_bits() {
    let err = std::io::Error::from_raw_os_error;
    let over = (65534, 65534);
    let cases = [
        (Ok(()), (1, 2), 0o6755),
        (Ok(()), (65534, 2), 0o755),
        (Ok(()), (1, 65534), 0o755),
        (Ok(()), (65534, 65534), 0o755),
        (Err(libc::EPERM), (1, 2), 0o755),
        (Err(libc::EINVAL), (1, 2), 0o755),
        (Err(libc::EINVAL), (1, 65534), 0o755),
    ];
    for (chown, ids, want) in cases {
        let got = ops::mode_after_chown(chown.map_err(err), 0o6755, ids, over).unwrap();
        assert_eq!(got, want, "{chown:?} {ids:?}");
    }
    assert!(ops::mode_after_chown(Err(err(libc::EIO)), 0o6755, (1, 2), over).is_err());
}

/// sed refuses a result larger than its limit, before it is built: an empty
/// match with a long replacement, a literal one, and an expansion of `$0`.
/// The file stays as it was.
#[test]
fn sed_refuses_a_result_larger_than_its_limit() {
    let dir = tmpdir();
    write_file(dir.path(), "f", &"a".repeat(1000));
    let path = dir.path().join("f");
    let long = "b".repeat(1 << 20);
    let dollars = "$0".repeat(40_000);
    let cases: [(&str, &str, bool, bool); 4] = [
        ("", &long, true, false),
        ("a", &long, false, false),
        ("A", &long, false, true),
        ("a+", &dollars, true, false),
    ];
    for (pattern, replacement, regex, ignore_case) in cases {
        let Ok(FsResult::Sed { results, .. }) = ops::sed(
            vec![path.to_string_lossy().into()],
            None,
            false,
            vec![],
            vec![],
            pattern.into(),
            replacement.into(),
            regex,
            false,
            ignore_case,
        ) else {
            panic!("sed failed");
        };
        assert!(!results[0].success, "{pattern:?}");
        assert!(results[0].error.as_deref().unwrap().contains("larger than"));
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a".repeat(1000));
}

/// Runs sed on a file of `text`; the file's text after it.
fn sed_text(text: &str, pattern: &str, replacement: &str, first_only: bool) -> String {
    let dir = tmpdir();
    write_file(dir.path(), "f", text);
    let path = dir.path().join("f");
    let res = ops::sed(
        vec![path.to_string_lossy().into()],
        None,
        false,
        vec![],
        vec![],
        pattern.into(),
        replacement.into(),
        true,
        first_only,
        false,
    );
    let Ok(FsResult::Sed { results, .. }) = res else {
        panic!("sed failed: {res:?}");
    };
    assert!(results[0].success, "{:?}", results[0].error);
    std::fs::read_to_string(&path).unwrap()
}

/// sed gives what `Regex::replace_all` and `replacen` give, line by line.
#[test]
fn sed_replaces_as_the_regex_crate_does() {
    let cases = [
        ("(a)(b)", "$1a"),
        ("(a)(b)", "${1}a"),
        ("(a)(b)", "[$2$1]"),
        ("b", "$$"),
        ("(a)", "$9"),
        ("(?P<w>[a-z]+)", "<$w>"),
        ("(?P<w>[a-z]+)", "<${w}_>"),
        ("(?P<w>[a-z]+)", "<$w_>"),
        ("a*", "-"),
        ("x*", "-"),
        ("é+", "[$0]"),
        ("(a)", "${1"),
        ("(a)", "a$"),
        ("(a)", "$ {1} $-"),
        ("(a)|(b)", "[$1|$2]"),
        ("(b)?c", "<$1>"),
    ];
    let text = "ab ab baaac\ncafé éé abc\n\nxyz";
    for (pattern, replacement) in cases {
        let re = regex::Regex::new(pattern).unwrap();
        for first_only in [false, true] {
            let want: String = text
                .split_inclusive('\n')
                .map(|full| {
                    let line = full.strip_suffix('\n').unwrap_or(full);
                    let done = match first_only {
                        true => re.replacen(line, 1, replacement),
                        false => re.replace_all(line, replacement),
                    };
                    done.into_owned() + &full[line.len()..]
                })
                .collect();
            let got = sed_text(text, pattern, replacement, first_only);
            assert_eq!(
                got, want,
                "{pattern:?} {replacement:?} first_only={first_only}"
            );
        }
    }
}

/// The size of each expansion is exact, for any template: it is compared
/// with `Captures::expand` on generated templates.
#[test]
fn a_templates_size_is_its_expansion() {
    let alphabet = [
        '$', '{', '}', '0', '1', '2', '9', 'a', 'w', '_', 'x', 'é', ' ',
    ];
    // Groups 2 of the 2nd and 4th take no part in the match.
    let regexes = [
        r"(?P<w>a)(b)?(c*)",
        r"(?P<w>a)(x)?(c*)",
        r"abc",
        r"(a)|(b)",
        r"(?P<a1>a)(?P<_x>b)(c)",
    ];
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for pattern in regexes {
        let re = regex::Regex::new(pattern).unwrap();
        let caps = re.captures("zabcc").unwrap();
        for _ in 0..20_000 {
            let len = (next() % 12) as usize;
            let raw: String = (0..len)
                .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
                .collect();
            let mut expanded = String::new();
            caps.expand(&raw, &mut expanded);
            let template = ops::Template::parse(&raw, &re);
            assert_eq!(template.size(&caps), expanded.len(), "{pattern:?} {raw:?}");
        }
    }
}

/// A result of exactly `SED_MAX_BYTES` is in the limit.
#[test]
fn sed_accepts_a_result_of_exactly_its_limit() {
    let max = ops::SED_MAX_BYTES as usize;
    let text = "a".repeat(max - 3) + "\nab";
    let got = sed_text(&text, "b", "$$", false);
    assert_eq!(got.len(), max);
    assert!(got.ends_with("\na$"));
}

/// The expansion size holds when it is the whole budget: one byte less is
/// refused (a 17 MiB line through `(.)(.*)` -> `$2$1`, made small).
#[test]
fn replace_line_takes_an_expansion_of_exactly_its_budget() {
    let re = regex::Regex::new("(.)(.*)").unwrap();
    let template = ops::Template::parse("$2$1", &re);
    let got = ops::replace_line(&re, "abcdef", &template, false, 6);
    assert_eq!(got, Some(("bcdefa".to_string(), 1)));
    assert_eq!(ops::replace_line(&re, "abcdef", &template, false, 5), None);
}

/// sed gives its result the owner and mode of the file it read, not of
/// what the path holds after the read.
#[test]
fn sed_takes_the_mode_of_the_file_it_read() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = tmpdir();
    write_file(dir.path(), "f", "a\n");
    let path = dir.path().join("f");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    fn chmod(p: &std::path::Path) {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o604)).unwrap();
    }
    ops::SED_AFTER_READ.set(Some(chmod));
    let res = ops::sed(
        vec![path.to_string_lossy().into()],
        None,
        false,
        vec![],
        vec![],
        "a".into(),
        "b".into(),
        false,
        false,
        false,
    );
    ops::SED_AFTER_READ.set(None);
    let Ok(FsResult::Sed { results, .. }) = res else {
        panic!("sed failed: {res:?}");
    };
    assert!(results[0].success, "{:?}", results[0].error);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "b\n");
    assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o7777, 0o640);
}

/// A chown gives only the ids that differ; an overflow id always counts as
/// different.
#[test]
fn the_chown_gives_only_the_ids_that_differ() {
    let over = (65534, 65534);
    let cases = [
        ((1, 2), (1, 2), (None, None)),
        ((1, 2), (3, 2), (Some(1), None)),
        ((1, 2), (1, 3), (None, Some(2))),
        ((1, 2), (3, 4), (Some(1), Some(2))),
        ((65534, 2), (65534, 2), (Some(65534), None)),
        ((1, 65534), (1, 65534), (None, Some(65534))),
    ];
    for (want, now, give) in cases {
        assert_eq!(ops::ids_to_give(want, now, over), give, "{want:?} {now:?}");
    }
}

/// A file given its own ids keeps its set-ID bits.
#[test]
fn a_file_given_its_own_ids_keeps_its_set_id_bits() {
    use std::os::unix::fs::MetadataExt;
    let dir = tmpdir();
    let path = dir.path().join("f");
    let f = std::fs::File::create(&path).unwrap();
    // Our gid, not that of a set-GID temp dir: else chmod drops set-GID.
    // SAFETY: no failure mode.
    std::os::unix::fs::fchown(&f, None, Some(unsafe { libc::getegid() })).unwrap();
    let md = f.metadata().unwrap();
    ops::take_owner_and_mode(&f, md.uid(), md.gid(), 0o6755).unwrap();
    assert_eq!(f.metadata().unwrap().mode() & 0o7777, 0o6755);
}
