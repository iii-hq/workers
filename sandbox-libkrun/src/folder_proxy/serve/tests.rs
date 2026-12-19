use super::*;
use crate::folder_proxy::MAX_NODES;
use iii_filesystem::tree_proto::{TOP, VERSION, op};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;

/// The time a test may take. A test ends in seconds; the bound is wide for
/// a loaded host.
const LIMIT: Duration = Duration::from_secs(60);

/// Runs `body` on a thread of its own: a body that blocks on the proxy (a
/// read, a join) fails the test after `LIMIT` instead of hanging the run.
fn bounded(body: impl FnOnce() + Send + 'static) {
    let (done, end) = mpsc::channel();
    let name = thread::current().name().unwrap_or("test").to_owned();
    let runner = thread::Builder::new()
        .name(name)
        .spawn(move || {
            body();
            let _ = done.send(());
        })
        .unwrap();
    match end.recv_timeout(LIMIT) {
        Ok(()) => runner.join().unwrap(),
        // The body panicked: its message is the failure.
        Err(RecvTimeoutError::Disconnected) => {
            std::panic::resume_unwind(runner.join().unwrap_err())
        }
        Err(RecvTimeoutError::Timeout) => panic!("blocked for over {LIMIT:?}"),
    }
}

/// An in-process proxy on `folders`: the view's stream, the manager's
/// control and the serving thread.
pub(crate) fn proxy(
    folders: &[(&Path, bool)],
) -> (UnixStream, UnixStream, JoinHandle<io::Result<End>>) {
    let (view, manager, served, _) = tapped(folders);
    (view, manager, served)
}

/// A proxy's view, manager and serving thread, plus a copy of the proxy's
/// end of the stream: a test writes frames to the view on it as if the
/// proxy sent them.
type Tapped = (
    UnixStream,
    UnixStream,
    JoinHandle<io::Result<End>>,
    UnixStream,
);

/// `proxy`, plus the tap (`Tapped`).
pub(crate) fn tapped(folders: &[(&Path, bool)]) -> Tapped {
    let (view, manager, server, tap) = started(folders);
    (view, manager, thread::spawn(move || server.run()), tap)
}

/// `proxy` for tests outside the folder proxy: how the stream ended is
/// not their concern.
#[cfg_attr(
    not(any(target_os = "linux", feature = "integration-vm")),
    allow(dead_code, reason = "users: the jail (Linux), the macOS VM test")
)]
pub(crate) fn test_proxy(
    folders: &[(&Path, bool)],
) -> (UnixStream, UnixStream, JoinHandle<io::Result<()>>) {
    let (view, manager, server, _) = started(folders);
    (view, manager, thread::spawn(move || server.run().map(drop)))
}

/// `proxy` with a small send buffer on the proxy's end: a 1 MiB reply
/// that the view does not read blocks its worker on any host.
fn blocking(folders: &[(&Path, bool)]) -> (UnixStream, UnixStream, JoinHandle<io::Result<End>>) {
    let (view, manager, served, _) = watched(folders);
    (view, manager, served)
}

/// `blocking`, plus the proxy's state for `until_revoked`.
fn watched(
    folders: &[(&Path, bool)],
) -> (
    UnixStream,
    UnixStream,
    JoinHandle<io::Result<End>>,
    Arc<Shared>,
) {
    let (view, manager, server, tap) = started(folders);
    small_send_buffer(&tap);
    let shared = server.shared.clone();
    (view, manager, thread::spawn(move || server.run()), shared)
}

/// Waits for the revoke. After it no queued request starts, so the view
/// can read replies: a read before it can free a worker for a queued
/// request.
fn until_revoked(shared: &Shared) {
    while !shared.queue.revoked() {
        thread::sleep(Duration::from_millis(5));
    }
}

fn small_send_buffer(tap: &UnixStream) {
    let size: libc::c_int = 64 << 10;
    // SAFETY: a valid socket and an int option of its size.
    let set = unsafe {
        libc::setsockopt(
            std::os::fd::AsRawFd::as_raw_fd(tap),
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&size as *const libc::c_int).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    assert_eq!(set, 0);
}

fn started(folders: &[(&Path, bool)]) -> (UnixStream, UnixStream, Server, UnixStream) {
    let roots = folders
        .iter()
        .map(|(p, ro)| (OwnedFd::from(File::open(p).unwrap()), *ro))
        .collect();
    let tree = Arc::new(Tree::new(roots, Default::default(), MAX_NODES).unwrap());
    let (view, served) = UnixStream::pair().unwrap();
    let tap = served.try_clone().unwrap();
    let (manager, control) = UnixStream::pair().unwrap();
    let server = Server::start(tree, served, control).unwrap();
    (view, manager, server, tap)
}

fn ended(served: JoinHandle<io::Result<End>>) -> End {
    served.join().unwrap().unwrap()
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
    bounded(|| {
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
        assert_eq!(ended(served), End::Closed);
    });
}

#[test]
fn a_revoke_or_a_lost_manager_drains_and_ends_the_stream() {
    bounded(|| {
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
            assert_eq!(ended(served), End::Revoked);
            assert_eq!(End::Revoked.code(), 0);
            // The proxy shut the stream: the view reads its end.
            assert!(tree_proto::read_reply(&mut view).unwrap().is_none());
        }
    });
}

/// Rev 3.5: every end of the stream that the proxy makes itself, and the
/// view's ABORT, is a fault (exit 3), never an orderly close.
#[test]
fn a_bad_first_request_or_a_malformed_frame_ends_the_stream() {
    bounded(|| {
        let d = tempfile::tempdir().unwrap();
        type Send<'a> = &'a dyn Fn(&mut UnixStream);
        let cases: [(&str, Send); 4] = [
            ("first not HELLO", &|v| {
                tree_proto::write_request(v, 1, &Request::Getattr { node: TOP }).unwrap()
            }),
            ("malformed frame", &|v| {
                hello(v);
                v.write_all(&[3, 0, 0, 0, 1, 2, 3]).unwrap();
            }),
            ("second HELLO", &|v| {
                hello(v);
                tree_proto::write_request(v, 9, &Request::Hello { version: VERSION }).unwrap();
            }),
            ("ABORT", &|v| {
                hello(v);
                tree_proto::write_request(v, 0, &Request::Abort).unwrap();
            }),
        ];
        for (case, send) in cases {
            let (mut view, _m, served) = proxy(&[(d.path(), true)]);
            send(&mut view);
            assert_eq!(ended(served), End::Fault, "{case}");
            assert!(tree_proto::read_reply(&mut view).unwrap().is_none());
        }
        assert_eq!(End::Fault.code(), 3);
    });
}

/// A frame cut by the view's end is its close (exit 0) wherever the cut
/// falls: a VMM killed mid-write is one killed with a reply unread.
#[test]
fn a_frame_cut_by_the_views_end_is_a_close() {
    bounded(|| {
        let d = tempfile::tempdir().unwrap();
        let mut frame = Vec::new();
        tree_proto::write_request(&mut frame, 9, &Request::Getattr { node: TOP }).unwrap();
        for (case, cut) in [("length", 2), ("id", 7), ("body", frame.len() - 2)] {
            let (mut view, _m, served) = proxy(&[(d.path(), true)]);
            hello(&mut view);
            view.write_all(&frame[..cut]).unwrap();
            view.shutdown(std::net::Shutdown::Write).unwrap();
            assert_eq!(ended(served), End::Closed, "{case}");
        }
    });
}

/// A duplicate id in flight is a fault. Unread 1 MiB replies hold every
/// worker, so the first request of the id waits in the queue, in flight.
/// The view reads no reply before the revoke: a read frees a worker, which
/// can answer the first request before the reader reads the second.
#[test]
fn a_duplicate_id_in_flight_is_a_fault() {
    bounded(|| {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("big"), vec![1u8; tree_proto::MAX_DATA]).unwrap();
        let (mut view, _m, served, shared) = watched(&[(d.path(), true)]);
        hello(&mut view);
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
        for i in 0..WORKERS as u64 {
            tree_proto::write_request(&mut view, 100 + i, &read).unwrap();
        }
        let getattr = Request::Getattr { node: 2 };
        tree_proto::write_request(&mut view, 500, &getattr).unwrap();
        tree_proto::write_request(&mut view, 500, &getattr).unwrap();
        until_revoked(&shared);
        while let Ok(Some(_)) = tree_proto::read_reply(&mut view) {}
        assert_eq!(ended(served), End::Fault);
    });
}

/// The view's close is an orderly end (exit 0): EOF between frames, or
/// ECONNRESET when the view exits with replies unread.
#[test]
fn the_views_close_is_an_orderly_end() {
    bounded(|| {
        let d = tempfile::tempdir().unwrap();
        let (mut view, _m, served) = proxy(&[(d.path(), true)]);
        hello(&mut view);
        drop(view);
        assert_eq!(ended(served), End::Closed);
        assert_eq!(End::Closed.code(), 0);

        // The replies stay unread in the view's buffer: its close resets.
        let (mut view, _m, served) = proxy(&[(d.path(), true)]);
        tree_proto::write_request(&mut view, 1, &Request::Hello { version: VERSION }).unwrap();
        tree_proto::write_request(&mut view, 2, &Request::Getattr { node: 2 }).unwrap();
        thread::sleep(std::time::Duration::from_millis(100));
        drop(view);
        assert_eq!(ended(served), End::Closed);
    });
}

#[test]
fn a_reply_that_cannot_be_written_is_a_fault_only_when_the_view_is_there() {
    // The view gone: no cause here, the reader finds its EOF or ABORT.
    for (e, end) in [
        (libc::EPIPE, None),
        (libc::ECONNRESET, None),
        (libc::EAGAIN, Some(End::Fault)),
        (libc::EIO, Some(End::Fault)),
    ] {
        assert_eq!(reply_failed(&io::Error::from_raw_os_error(e)), end, "{e}");
    }
    let refused = io::Error::new(io::ErrorKind::InvalidInput, "long name");
    assert_eq!(reply_failed(&refused), Some(End::Fault));
}

/// Any end of reading is a revoke: the requests still queued when the view
/// ends its write side never run, though it reads every reply (no reply
/// write fails).
#[test]
fn requests_queued_when_the_view_closes_never_run() {
    bounded(|| {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("big"), vec![1u8; tree_proto::MAX_DATA]).unwrap();
        let (mut view, _manager, served, shared) = watched(&[(d.path(), false)]);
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
        for i in 0..WORKERS as u64 {
            let read = Request::Read {
                handle: h,
                offset: 0,
                size: tree_proto::MAX_DATA as u32,
            };
            tree_proto::write_request(&mut view, 100 + i, &read).unwrap();
        }
        for i in 0..10u64 {
            let mkdir = Request::Mkdir {
                parent: 2,
                mode: 0o755,
                name: format!("m{i}").into_bytes(),
            };
            tree_proto::write_request(&mut view, 10_000 + i, &mkdir).unwrap();
        }
        thread::sleep(std::time::Duration::from_millis(200));
        view.shutdown(std::net::Shutdown::Write).unwrap();
        // The reader meets the end while every worker waits on a reply.
        until_revoked(&shared);
        let mut replies = 0;
        while let Ok(Some(_)) = tree_proto::read_reply(&mut view) {
            replies += 1;
        }
        assert_eq!(replies, WORKERS, "only the started READs answer");
        assert_eq!(ended(served), End::Closed);
        let made = std::fs::read_dir(d.path()).unwrap().count() - 1;
        assert_eq!(made, 0, "queued requests ran after the stream closed");
    });
}

/// Review: the view goes away right after its ABORT while the reader
/// still waits to queue a request. The reply writes fail first; they set
/// no cause, and the reader reads the buffered ABORT: a fault, not a close.
#[test]
fn an_abort_while_requests_are_in_progress_is_a_fault() {
    bounded(|| {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("big"), vec![1u8; tree_proto::MAX_DATA]).unwrap();
        let (mut view, _manager, served) = blocking(&[(d.path(), true)]);
        hello(&mut view);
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
        // Every worker waits on a reply; the queue fills; the reader waits to
        // queue one more.
        for i in 0..WORKERS as u64 {
            tree_proto::write_request(&mut view, 100 + i, &read).unwrap();
        }
        let getattr = Request::Getattr { node: 2 };
        for i in 0..QUEUE as u64 + 1 {
            tree_proto::write_request(&mut view, 1_000 + i, &getattr).unwrap();
        }
        thread::sleep(std::time::Duration::from_millis(200));
        tree_proto::write_request(&mut view, 0, &Request::Abort).unwrap();
        drop(view);
        assert_eq!(ended(served), End::Fault);
    });
}

/// The drain's bound holds for a fault too: the view holds the stream but
/// never reads a reply that blocks a worker.
#[test]
fn a_fault_with_a_blocked_reply_ends_after_the_drain_bound() {
    bounded(|| {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("big"), vec![1u8; tree_proto::MAX_DATA]).unwrap();
        let (mut view, _m, served) = blocking(&[(d.path(), true)]);
        hello(&mut view);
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
        thread::sleep(std::time::Duration::from_millis(100));
        let fault = std::time::Instant::now();
        tree_proto::write_request(&mut view, 0, &Request::Abort).unwrap();
        while !served.is_finished() {
            assert!(fault.elapsed() < DRAIN_WRITE * 3, "the drain has no bound");
            thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(ended(served), End::Fault);
        drop(view);
    });
}

#[test]
fn operations_of_the_writable_part_never_end_the_proxy() {
    bounded(|| {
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
        assert_eq!(ended(served), End::Closed);
    });
}

/// Rev 3.3: at the revoke only the requests already started finish. Unread
/// 1 MiB replies hold every worker; MKDIRs wait in the queue and in the
/// socket buffer. After `R`, none of them may run on the host.
#[test]
fn requests_queued_or_buffered_at_a_revoke_never_run() {
    bounded(|| {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("big"), vec![1u8; tree_proto::MAX_DATA]).unwrap();
        let (mut view, mut manager, served) = blocking(&[(d.path(), false)]);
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
        // macOS: a write after SHUT_RD still succeeds (and is dropped).
        #[cfg(target_os = "linux")]
        {
            let probe = Request::Getattr { node: root };
            let mut tries = 0;
            while tree_proto::write_request(&mut view, 20_000 + tries, &probe).is_ok() {
                tries += 1;
                assert!(tries < 1000, "no revoke");
                thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        #[cfg(target_os = "macos")]
        thread::sleep(std::time::Duration::from_millis(300));
        let mut answered = Vec::new();
        while let Ok(Some((id, _))) = tree_proto::read_reply(&mut view) {
            answered.push(id);
        }
        assert_eq!(ended(served), End::Revoked);
        answered.sort();
        let started: Vec<u64> = (100..100 + WORKERS as u64).collect();
        assert_eq!(answered, started, "only the started reads answer");
        let made: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n != "big")
            .collect();
        assert!(made.is_empty(), "ran after the revoke: {made:?}");
    });
}

/// A reply write already blocked when `R` comes ends `DRAIN_WRITE` later:
/// the view never reads it, and the drain still ends.
#[test]
fn a_reply_write_blocked_at_the_revoke_ends_after_the_drain_bound() {
    bounded(|| {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("big"), vec![1u8; tree_proto::MAX_DATA]).unwrap();
        let (mut view, mut manager, served) = blocking(&[(d.path(), true)]);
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
        assert_eq!(ended(served), End::Revoked);
        drop(view);
    });
}
