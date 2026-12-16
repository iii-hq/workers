use super::*;
use crate::folder_proxy::MAX_NODES;
use iii_filesystem::tree_proto::{TOP, VERSION, op};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::thread;

/// An in-process proxy on `folders`: the view's stream, the manager's
/// control and the serving thread.
pub(crate) fn proxy(
    folders: &[(&Path, bool)],
) -> (UnixStream, UnixStream, JoinHandle<io::Result<()>>) {
    let roots = folders
        .iter()
        .map(|(p, ro)| (OwnedFd::from(File::open(p).unwrap()), *ro))
        .collect();
    let tree = Arc::new(Tree::new(roots, Default::default(), MAX_NODES).unwrap());
    let (view, served) = UnixStream::pair().unwrap();
    let (manager, control) = UnixStream::pair().unwrap();
    let server = Server::start(tree, served, control).unwrap();
    (view, manager, thread::spawn(move || server.run()))
}

fn call(s: &mut UnixStream, id: u64, req: &Request) -> Result<Reply, i32> {
    tree_proto::write_request(s, id, req).unwrap();
    let (got, raw) = tree_proto::read_reply(s).unwrap().unwrap();
    assert_eq!(got, id);
    raw.map(|body| Reply::decode(req.op(), &body).unwrap())
}
fn hello(s: &mut UnixStream) -> u64 {
    match call(s, 0, &Request::Hello { version: VERSION }) {
        Ok(Reply::Hello { folders }) => folders,
        other => panic!("{other:?}"),
    }
}
fn node(r: Result<Reply, i32>) -> u64 {
    match r {
        Ok(Reply::Entry(a)) => a.node,
        other => panic!("{other:?}"),
    }
}
fn handle(r: Result<Reply, i32>) -> u64 {
    match r {
        Ok(Reply::Handle(h)) => h,
        other => panic!("{other:?}"),
    }
}

#[test]
fn many_requests_are_in_flight_and_answered_in_any_order() {
    let d = tempfile::tempdir().unwrap();
    let data: Vec<u8> = (0..=255u8).cycle().take(1 << 20).collect();
    std::fs::write(d.path().join("f"), &data).unwrap();
    let (mut view, _manager, served) = proxy(&[(d.path(), true)]);
    assert_eq!(hello(&mut view), 1);
    let root = node(call(
        &mut view,
        1,
        &Request::Lookup {
            parent: TOP,
            name: b"0".to_vec(),
        },
    ));
    let f = node(call(
        &mut view,
        2,
        &Request::Lookup {
            parent: root,
            name: b"f".to_vec(),
        },
    ));
    let h = handle(call(&mut view, 3, &Request::Open { node: f, flags: 0 }));
    // 256 reads at once, before any reply is read.
    let mut writer = view.try_clone().unwrap();
    let sender = thread::spawn(move || {
        for i in 0..256u64 {
            let req = Request::Read {
                handle: h,
                offset: i * 4096,
                size: 4096,
            };
            tree_proto::write_request(&mut writer, 1000 + i, &req).unwrap();
        }
    });
    let mut seen = HashMap::new();
    for _ in 0..256 {
        let (id, raw) = tree_proto::read_reply(&mut view).unwrap().unwrap();
        let Reply::Data(got) = Reply::decode(op::READ, &raw.unwrap()).unwrap() else {
            panic!()
        };
        assert!(seen.insert(id, got).is_none());
    }
    sender.join().unwrap();
    for i in 0..256u64 {
        let at = (i * 4096) as usize;
        assert_eq!(seen[&(1000 + i)], data[at..at + 4096]);
    }
    drop(view);
    served.join().unwrap().unwrap();
}

#[test]
fn a_revoke_or_a_lost_manager_drains_and_ends_the_stream() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("f"), b"x").unwrap();
    for revoke in [Some(b'R'), Some(b'?'), None] {
        let (mut view, mut manager, served) = proxy(&[(d.path(), true)]);
        hello(&mut view);
        let root = node(call(
            &mut view,
            1,
            &Request::Lookup {
                parent: TOP,
                name: b"0".to_vec(),
            },
        ));
        let f = node(call(
            &mut view,
            2,
            &Request::Lookup {
                parent: root,
                name: b"f".to_vec(),
            },
        ));
        handle(call(&mut view, 3, &Request::Open { node: f, flags: 0 }));
        match revoke {
            Some(byte) => manager.write_all(&[byte]).unwrap(),
            None => drop(manager),
        }
        served.join().unwrap().unwrap();
        // The proxy shut the stream: the view reads its end.
        assert!(tree_proto::read_reply(&mut view).unwrap().is_none());
    }
}

#[test]
fn a_bad_first_request_or_a_malformed_frame_ends_the_stream() {
    let d = tempfile::tempdir().unwrap();
    let (mut view, _m, served) = proxy(&[(d.path(), true)]);
    tree_proto::write_request(&mut view, 1, &Request::Getattr { node: TOP }).unwrap();
    served.join().unwrap().unwrap();
    assert!(tree_proto::read_reply(&mut view).unwrap().is_none());

    let (mut view, _m, served) = proxy(&[(d.path(), true)]);
    hello(&mut view);
    view.write_all(&[3, 0, 0, 0, 1, 2, 3]).unwrap();
    served.join().unwrap().unwrap();
    assert!(tree_proto::read_reply(&mut view).unwrap().is_none());

    let (mut view, _m, served) = proxy(&[(d.path(), true)]);
    hello(&mut view);
    // A second HELLO.
    tree_proto::write_request(&mut view, 9, &Request::Hello { version: VERSION }).unwrap();
    served.join().unwrap().unwrap();
    assert!(tree_proto::read_reply(&mut view).unwrap().is_none());
}

#[test]
fn operations_of_the_writable_part_never_end_the_proxy() {
    let d = tempfile::tempdir().unwrap();
    let (mut view, _m, served) = proxy(&[(d.path(), false)]);
    hello(&mut view);
    let root = node(call(
        &mut view,
        1,
        &Request::Lookup {
            parent: TOP,
            name: b"0".to_vec(),
        },
    ));
    // Whatever the writable part answers, the stream stays served.
    let _ = call(
        &mut view,
        2,
        &Request::Mkdir {
            parent: root,
            mode: 0o755,
            name: b"n".to_vec(),
        },
    );
    assert!(matches!(
        call(&mut view, 3, &Request::Getattr { node: root }),
        Ok(Reply::Attr(_))
    ));
    drop(view);
    served.join().unwrap().unwrap();
}

/// Rev 3.3: at the revoke only the requests already started finish. Unread
/// 1 MiB replies hold every worker; MKDIRs wait in the queue and in the
/// socket buffer. After `R`, none of them may run on the host.
#[test]
fn requests_queued_or_buffered_at_a_revoke_never_run() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("big"), vec![1u8; tree_proto::MAX_DATA]).unwrap();
    let (mut view, mut manager, served) = proxy(&[(d.path(), false)]);
    assert_eq!(hello(&mut view), 1);
    let root = 2;
    let big = node(call(
        &mut view,
        1,
        &Request::Lookup {
            parent: root,
            name: b"big".to_vec(),
        },
    ));
    let h = handle(call(
        &mut view,
        2,
        &Request::Open {
            node: big,
            flags: 0,
        },
    ));
    for i in 0..WORKERS as u64 {
        let read = Request::Read {
            handle: h,
            offset: 0,
            size: tree_proto::MAX_DATA as u32,
        };
        tree_proto::write_request(&mut view, 100 + i, &read).unwrap();
    }
    // More than the queue holds: the rest stays in the socket buffer.
    for i in 0..(QUEUE + 20) as u64 {
        let mkdir = Request::Mkdir {
            parent: root,
            mode: 0o755,
            name: format!("m{i}").into_bytes(),
        };
        tree_proto::write_request(&mut view, 10_000 + i, &mkdir).unwrap();
    }
    thread::sleep(std::time::Duration::from_millis(200));
    manager.write_all(&[crate::folder_proxy::REVOKE]).unwrap();
    // The revoke shuts the stream's read side: a write then fails (EPIPE).
    let probe = Request::Getattr { node: root };
    let mut tries = 0;
    while tree_proto::write_request(&mut view, 20_000 + tries, &probe).is_ok() {
        tries += 1;
        assert!(tries < 1000, "no revoke");
        thread::sleep(std::time::Duration::from_millis(5));
    }
    let mut answered = Vec::new();
    while let Ok(Some((id, _))) = tree_proto::read_reply(&mut view) {
        answered.push(id);
    }
    served.join().unwrap().unwrap();
    answered.sort();
    let started: Vec<u64> = (100..100 + WORKERS as u64).collect();
    assert_eq!(answered, started, "only the started reads answer");
    let made: Vec<_> = std::fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n != "big")
        .collect();
    assert!(made.is_empty(), "ran after the revoke: {made:?}");
}

/// A reply write already blocked when `R` comes ends `DRAIN_WRITE` later:
/// the view never reads it, and the drain still ends.
#[test]
fn a_reply_write_blocked_at_the_revoke_ends_after_the_drain_bound() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("big"), vec![1u8; tree_proto::MAX_DATA]).unwrap();
    let (mut view, mut manager, served) = proxy(&[(d.path(), true)]);
    assert_eq!(hello(&mut view), 1);
    let big = node(call(
        &mut view,
        1,
        &Request::Lookup {
            parent: 2,
            name: b"big".to_vec(),
        },
    ));
    let h = handle(call(
        &mut view,
        2,
        &Request::Open {
            node: big,
            flags: 0,
        },
    ));
    let read = Request::Read {
        handle: h,
        offset: 0,
        size: tree_proto::MAX_DATA as u32,
    };
    tree_proto::write_request(&mut view, 3, &read).unwrap();
    thread::sleep(std::time::Duration::from_millis(200));
    let revoked = std::time::Instant::now();
    manager.write_all(&[crate::folder_proxy::REVOKE]).unwrap();
    while !served.is_finished() {
        assert!(
            revoked.elapsed() < DRAIN_WRITE * 3,
            "the drain waits on the blocked reply"
        );
        thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(revoked.elapsed() >= DRAIN_WRITE / 2);
    served.join().unwrap().unwrap();
    drop(view);
}
