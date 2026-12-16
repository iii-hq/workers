//! C: the request loop (many in flight), the revoke and the drain.
//!
//! ```text
//! reader (this thread) --(id, request)--> queue --> WORKERS threads --> reply
//! control thread: R or EOF on fd 0 -> stop reading the stream
//! end of reading -> queued and running requests finish -> stream shut
//!                -> every handle and directory closes -> Ok (exit 0)
//! ```
use super::tree::{Errno, Tree};
use super::{read, write};
use iii_filesystem::tree_proto::{self, Reply, Request};
use std::collections::HashSet;
use std::io::{self, Read};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Threads that serve requests at the same time.
pub(super) const WORKERS: usize = 8;
/// Requests read but not yet taken by a worker.
const QUEUE: usize = 64;
/// After a revoke, how long one reply may wait for the view to read it.
const DRAIN_WRITE: Duration = Duration::from_secs(2);

struct Shared {
    tree: Arc<Tree>,
    writer: Mutex<UnixStream>,
    /// Shuts the stream down; the reader then sees its end.
    stream: UnixStream,
    in_flight: Mutex<HashSet<u64>>,
    revoked: AtomicBool,
}

/// The served stream with its threads, started before the process is
/// confined (the filter allows no new thread).
pub(super) struct Server {
    shared: Arc<Shared>,
    reader: UnixStream,
    queue: SyncSender<(u64, Request)>,
    workers: Vec<JoinHandle<()>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn stop(&self) {
        let _ = self.stream.shutdown(Shutdown::Read);
    }
    /// Revoke: no new request; a reply the view does not read in time ends
    /// the stream instead of the drain.
    fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
        let _ = self.stream.set_write_timeout(Some(DRAIN_WRITE));
        self.stop();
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
            revoked: AtomicBool::new(false),
        });
        let (queue, jobs) = sync_channel(QUEUE);
        let jobs = Arc::new(Mutex::new(jobs));
        // Every thread is fully started before `start` returns: the
        // caller's syscall filter comes next, and glibc aborts a thread that
        // cannot register rseq (the process then dies of SIGSEGV).
        let started = Arc::new(Barrier::new(WORKERS + 2));
        let workers = (0..WORKERS)
            .map(|i| {
                let (shared, jobs, started) = (shared.clone(), jobs.clone(), started.clone());
                std::thread::Builder::new()
                    .name(format!("folder-proxy-{i}"))
                    .spawn(move || {
                        settled(&started);
                        work(&shared, &jobs)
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
                watch.revoke();
            })?;
        started.wait();
        Ok(Self {
            shared,
            reader: stream,
            queue,
            workers,
        })
    }

    /// Serve until the view ends the stream or the manager revokes, then
    /// drain. `Ok` = every request answered or abandoned, every handle closed.
    pub(super) fn run(self) -> io::Result<()> {
        let Self {
            shared,
            mut reader,
            queue,
            workers,
        } = self;
        let mut first = true;
        while let Ok(Some((id, req))) = tree_proto::read_request(&mut reader) {
            // HELLO first; a duplicate id in flight ends the stream.
            if first != matches!(req, Request::Hello { .. }) {
                break;
            }
            first = false;
            if let Request::Forget { node, count } = req {
                shared.tree.forget(node, count);
                continue;
            }
            if !lock(&shared.in_flight).insert(id) || queue.send((id, req)).is_err() {
                break;
            }
        }
        drop(queue);
        let mut clean = true;
        for w in workers {
            clean &= w.join().is_ok();
        }
        let _ = shared.stream.shutdown(Shutdown::Both);
        shared.tree.close_all();
        if clean {
            Ok(())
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

fn work(shared: &Shared, jobs: &Mutex<Receiver<(u64, Request)>>) {
    loop {
        let Ok((id, req)) = lock(jobs).recv() else {
            return;
        };
        // A failed operation is its errno, never the end of the proxy.
        let reply =
            catch_unwind(AssertUnwindSafe(|| answer(&shared.tree, req))).unwrap_or(Err(libc::EIO));
        let sent = {
            let mut writer = lock(&shared.writer);
            // Free before the reply leaves: the view may reuse the id at once.
            lock(&shared.in_flight).remove(&id);
            tree_proto::write_reply(&mut *writer, id, reply.as_ref().map_err(|e| *e))
        };
        if sent.is_err() {
            shared.stop();
        }
    }
}

/// One request's reply.
pub(super) fn answer(t: &Tree, req: Request) -> Result<Reply, Errno> {
    match req {
        Request::Hello { version } => read::hello(t, version),
        Request::Lookup { parent, name } => read::lookup(t, parent, &name),
        Request::Forget { .. } => Err(libc::EINVAL),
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
