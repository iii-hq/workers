//! C: the request loop (many in flight), the revoke and the drain.
//!
//! ```text
//! reader (this thread) --(id, request)--> queue --> WORKERS threads --> reply
//! control thread: R or EOF on fd 0 -> revoke
//! end of reading, for any cause -> revoke: the queued requests are dropped
//!     and none still in the socket buffer runs; the requests already
//!     started finish; DRAIN_WRITE later, a reply still unread fails
//!   -> stream shut -> every handle and directory closes -> Ok(End)
//! ```
//!
//! `End` is the exit code (rev 3.5): 0 when the view closed the stream (EOF,
//! also inside a frame, or ECONNRESET when it exits with replies unread)
//! or the manager revoked; 3 when the proxy ended the stream itself (a
//! malformed frame, a first request other than HELLO or a second HELLO, a
//! duplicate id, another read error, a reply write that fails for another
//! cause than the view's close) or the view sent ABORT. The first cause
//! wins. A reply write that finds the view gone (EPIPE, ECONNRESET) only
//! revokes: the reader still reads what the view sent, and its EOF
//! (Closed) or a buffered ABORT (Fault) is the cause.
use super::tree::{Errno, Tree};
use super::{read, write};
use iii_filesystem::tree_proto::{self, Reply, Request};
use std::collections::{HashSet, VecDeque};
use std::io::{self, Read};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Barrier, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

/// Threads that serve requests at the same time.
pub(super) const WORKERS: usize = 8;
/// Requests read but not yet taken by a worker.
const QUEUE: usize = 64;
/// After a revoke, how long one reply may wait for the view to read it.
const DRAIN_WRITE: Duration = Duration::from_secs(2);

/// How the served stream ended: the proxy's exit code (`code`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// The view closed the stream (exit 0).
    Closed,
    /// The manager revoked and the drain ended (exit 0).
    Revoked,
    /// The proxy ended the stream itself, or the view sent ABORT (exit 3).
    Fault,
}

impl End {
    pub(crate) fn code(self) -> i32 {
        match self {
            Self::Closed | Self::Revoked => 0,
            Self::Fault => 3,
        }
    }
}

struct Shared {
    tree: Arc<Tree>,
    writer: Mutex<UnixStream>,
    /// Shuts the stream down; the reader then sees its end.
    stream: UnixStream,
    in_flight: Mutex<HashSet<u64>>,
    queue: Queue,
    /// Why the stream ended: the first cause wins.
    end: Mutex<Option<End>>,
    /// Workers still running; `idle` wakes at the end of each.
    running: Mutex<usize>,
    idle: Condvar,
}

/// Requests read but not yet taken by a worker. The revoke is set under its
/// lock: at the revoke the queued requests are dropped (never started,
/// never answered) and no request enters after it.
#[derive(Default)]
struct Queue {
    state: Mutex<Jobs>,
    /// A job was added, or the queue was revoked.
    ready: Condvar,
    /// A job was taken, or the manager revoked.
    room: Condvar,
}

#[derive(Default)]
struct Jobs {
    items: VecDeque<(u64, Request)>,
    revoked: bool,
}

impl Queue {
    fn wait<'a>(on: &Condvar, g: MutexGuard<'a, Jobs>) -> MutexGuard<'a, Jobs> {
        on.wait(g).unwrap_or_else(|e| e.into_inner())
    }
    /// `false`: revoked, `job` dropped. Waits while the queue is full.
    fn push(&self, job: (u64, Request)) -> bool {
        let mut g = lock(&self.state);
        while g.items.len() >= QUEUE && !g.revoked {
            g = Self::wait(&self.room, g);
        }
        if g.revoked {
            return false;
        }
        g.items.push_back(job);
        self.ready.notify_one();
        true
    }
    /// The next job; `None` once revoked.
    fn take(&self) -> Option<(u64, Request)> {
        let mut g = lock(&self.state);
        loop {
            if g.revoked {
                return None;
            }
            if let Some(job) = g.items.pop_front() {
                self.room.notify_one();
                return Some(job);
            }
            g = Self::wait(&self.ready, g);
        }
    }
    fn revoked(&self) -> bool {
        lock(&self.state).revoked
    }
    fn revoke(&self) {
        {
            let mut g = lock(&self.state);
            g.revoked = true;
            g.items.clear();
        }
        self.room.notify_all();
        self.ready.notify_all();
    }
}

/// The served stream with its threads, started before the process is
/// confined (the filter allows no new thread).
pub(super) struct Server {
    shared: Arc<Shared>,
    reader: UnixStream,
    workers: Vec<JoinHandle<()>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    /// Record why the stream ends, unless a cause is already known.
    fn ended(&self, why: End) {
        lock(&self.end).get_or_insert(why);
    }
    fn stop(&self) {
        let _ = self.stream.shutdown(Shutdown::Read);
    }
    /// Revoke: no new request starts, also none queued or still in the
    /// socket buffer; a reply the view does not read in time ends the stream
    /// instead of the drain.
    fn revoke(&self) {
        self.queue.revoke();
        let _ = self.stream.set_write_timeout(Some(DRAIN_WRITE));
        self.stop();
    }
    /// The drain's bound: a reply write already blocked at the revoke does
    /// not see the new send timeout. If a worker still runs `DRAIN_WRITE`
    /// later, shut the stream's write side: that write fails at once.
    fn bound_drain(&self) {
        let running = lock(&self.running);
        let (running, _) = self
            .idle
            .wait_timeout_while(running, DRAIN_WRITE, |n| *n > 0)
            .unwrap_or_else(|e| e.into_inner());
        if *running > 0 {
            let _ = self.stream.shutdown(Shutdown::Write);
        }
    }
}

impl Server {
    /// The workers and the control thread for `stream` (fd 1) and
    /// `control` (fd 0). Nothing is read from `stream` before `run`.
    pub(super) fn start(
        tree: Arc<Tree>,
        stream: UnixStream,
        control: UnixStream,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            tree,
            writer: Mutex::new(stream.try_clone()?),
            stream: stream.try_clone()?,
            in_flight: Mutex::default(),
            queue: Queue::default(),
            end: Mutex::default(),
            running: Mutex::new(WORKERS),
            idle: Condvar::new(),
        });
        // Every thread is fully started before `start` returns: the
        // caller's syscall filter comes next, and glibc aborts a thread that
        // cannot register rseq (the process then dies of SIGSEGV).
        let started = Arc::new(Barrier::new(WORKERS + 2));
        let workers = (0..WORKERS)
            .map(|i| {
                let (shared, started) = (shared.clone(), started.clone());
                std::thread::Builder::new()
                    .name(format!("folder-proxy-{i}"))
                    .spawn(move || {
                        settled(&started);
                        work(&shared)
                    })
            })
            .collect::<io::Result<Vec<_>>>()?;
        let (watch, control_started) = (shared.clone(), started.clone());
        std::thread::Builder::new()
            .name("folder-proxy-control".into())
            .spawn(move || {
                settled(&control_started);
                // `R`, any other byte, an error or EOF: revoke.
                let _ = (&control).read(&mut [0]);
                watch.ended(End::Revoked);
                watch.revoke();
            })?;
        started.wait();
        Ok(Self {
            shared,
            reader: stream,
            workers,
        })
    }

    /// Serve until the stream ends (see `End`) or the manager revokes,
    /// then drain. `Ok` = every started request answered or abandoned,
    /// every handle closed.
    pub(super) fn run(self) -> io::Result<End> {
        let Self {
            shared,
            mut reader,
            workers,
        } = self;
        let mut first = true;
        let why = loop {
            let (id, req) = match tree_proto::read_request(&mut reader) {
                Ok(Some(frame)) => frame,
                // The view's end, also inside a frame (a VMM killed mid
                // write), or its exit with replies unread.
                Ok(None) => break End::Closed,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break End::Closed,
                Err(e) if e.raw_os_error() == Some(libc::ECONNRESET) => break End::Closed,
                // A malformed frame, or another read error.
                Err(_) => break End::Fault,
            };
            // Before the revoke check: a reply write may have revoked when
            // the view went away right after its ABORT.
            if matches!(req, Request::Abort) {
                break End::Fault;
            }
            // Revoked: no request starts; read on to the end (the revoke
            // shut the read side, so only what is buffered remains).
            if shared.queue.revoked() {
                continue;
            }
            // HELLO not first or not once.
            if first != matches!(req, Request::Hello { .. }) {
                break End::Fault;
            }
            first = false;
            if let Request::Forget { node, count } = req {
                shared.tree.forget(node, count);
                continue;
            }
            if !lock(&shared.in_flight).insert(id) {
                break End::Fault;
            }
            if !shared.queue.push((id, req)) {
                continue;
            }
        };
        shared.ended(why);
        // Any end of reading is a revoke: a queued request never runs.
        shared.revoke();
        shared.bound_drain();
        let mut clean = true;
        for w in workers {
            clean &= w.join().is_ok();
        }
        let _ = shared.stream.shutdown(Shutdown::Both);
        // macOS (R8): after the revoke's SHUT_RD, SHUT_RDWR fails
        // (ENOTCONN) and leaves the write side open: the view would see no
        // EOF while this process lives. SHUT_WR alone still works.
        #[cfg(target_os = "macos")]
        let _ = shared.stream.shutdown(Shutdown::Write);
        shared.tree.close_all();
        if clean {
            Ok(lock(&shared.end).unwrap_or(why))
        } else {
            Err(io::Error::other("a folder proxy worker failed"))
        }
    }
}

/// A new thread's first allocation (its arena), then the start barrier.
fn settled(started: &Barrier) {
    std::hint::black_box(Vec::<u8>::with_capacity(64));
    started.wait();
}

fn work(shared: &Shared) {
    while let Some((id, req)) = shared.queue.take() {
        // A failed operation is its errno, never the end of the proxy.
        let reply =
            catch_unwind(AssertUnwindSafe(|| answer(&shared.tree, req))).unwrap_or(Err(libc::EIO));
        let sent = {
            let mut writer = lock(&shared.writer);
            // Free before the reply leaves: the view may reuse the id at once.
            lock(&shared.in_flight).remove(&id);
            tree_proto::write_reply(&mut *writer, id, reply.as_ref().map_err(|e| *e))
        };
        if let Err(e) = sent {
            // The stream is done: no queued request starts after this.
            if let Some(why) = reply_failed(&e) {
                shared.ended(why);
            }
            shared.revoke();
        }
    }
    *lock(&shared.running) -= 1;
    shared.idle.notify_all();
}

/// A reply that cannot be written: the view gone (EPIPE, ECONNRESET)
/// sets no cause (the reader finds the view's EOF or ABORT); any other
/// failure ends the stream from here.
fn reply_failed(e: &io::Error) -> Option<End> {
    match e.raw_os_error() {
        Some(libc::EPIPE | libc::ECONNRESET) => None,
        _ => Some(End::Fault),
    }
}

/// One request's reply.
pub(super) fn answer(t: &Tree, req: Request) -> Result<Reply, Errno> {
    match req {
        Request::Hello { version } => read::hello(t, version),
        Request::Lookup { parent, name } => read::lookup(t, parent, &name),
        Request::Forget { .. } | Request::Abort => Err(libc::EINVAL),
        Request::Getattr { node } => read::getattr(t, node),
        Request::Setattr {
            node,
            valid,
            mode,
            size,
            atime,
            mtime,
        } => write::setattr(t, node, valid, mode, size, atime, mtime),
        Request::Open { node, flags } => read::open(t, node, flags),
        Request::Read {
            handle,
            offset,
            size,
        } => read::read(t, handle, offset, size),
        Request::Write {
            handle,
            offset,
            data,
        } => write::write(t, handle, offset, &data),
        Request::Release { handle } => read::release(t, handle),
        Request::Fsync { handle, datasync } => write::fsync(t, handle, datasync),
        Request::Opendir { node } => read::opendir(t, node),
        Request::Readdir {
            handle,
            cookie,
            max,
        } => read::readdir(t, handle, cookie, max),
        Request::Releasedir { handle } => read::releasedir(t, handle),
        Request::Create {
            parent,
            mode,
            flags,
            name,
        } => write::create(t, parent, &name, mode, flags),
        Request::Mkdir { parent, mode, name } => write::mkdir(t, parent, &name, mode),
        Request::Unlink { parent, name } => write::unlink(t, parent, &name),
        Request::Rmdir { parent, name } => write::rmdir(t, parent, &name),
        Request::Rename {
            old_parent,
            new_parent,
            flags,
            old_name,
            new_name,
        } => write::rename(t, (old_parent, &old_name), (new_parent, &new_name), flags),
        Request::Statfs { node } => read::statfs(t, node),
    }
}

#[cfg(test)]
pub(super) mod tests;
