//! Chromium in a process group of its own, and gone when the worker is.
//!
//! A supervisor stops the worker by signalling its whole process group. A
//! Chromium in that group gets the signal too and exits at once, before the
//! worker can close it: what it had not written yet (up to a minute or so of
//! cookies, so a login just made) is lost. In its own group it stays up until
//! the worker closes it.
//!
//! The group is also how a supervisor clears up after a worker that was
//! killed, so that part has to come from elsewhere: on Linux the kernel ends
//! Chromium when the worker dies, and everywhere the next worker ends one it
//! finds on its profile when it starts (`session::reap_orphan_chromium`).
//!
//! chromiumoxide starts the process itself and has no option for either, and
//! a parent cannot change a child that already runs another program. So the
//! worker starts its own binary, which arranges both and becomes Chromium.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Set for the start in between only: the worker's pid, a colon, and the
/// program to become.
const PROGRAM_ENV: &str = "III_BROWSER_OWN_GROUP_PROGRAM";

/// Unset in a process that is no worker; None when it could not be found.
static WORKER_BINARY: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Call first thing in `main`, before any thread. Becomes the program a
/// worker asked for, with the arguments this process got; otherwise notes
/// this binary as the one to start programs through. A process that never
/// calls it (a test) starts them directly.
#[cfg(unix)]
pub fn init() {
    use std::os::unix::process::CommandExt;
    if let Ok(asked) = std::env::var(PROGRAM_ENV) {
        let (worker, program) = asked.split_once(':').unwrap_or_default();
        // SAFETY: a plain prctl on this process; it survives the exec.
        #[cfg(target_os = "linux")]
        unsafe {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong);
        }
        // Dead before that took hold: nobody is left to use a Chromium.
        if worker != std::os::unix::process::parent_id().to_string() {
            std::process::exit(1);
        }
        let error = std::process::Command::new(program)
            .args(std::env::args_os().skip(1))
            .env_remove(PROGRAM_ENV)
            .process_group(0)
            .exec();
        // Only a failed exec returns. The launcher reads stderr for the reason.
        eprintln!("cannot run {program}: {error}");
        std::process::exit(127);
    }
    let _ = WORKER_BINARY.set(std::env::current_exe().ok());
}

/// Windows has no process groups that signals go to.
#[cfg(not(unix))]
pub fn init() {}

/// What to start so that `program` runs in a group of its own: the executable
/// and the environment entry it needs. `program` itself, with a warning, when
/// that cannot be arranged: a browser that may lose a login beats none.
pub fn command(program: &Path) -> (PathBuf, Option<(&'static str, String)>) {
    match WORKER_BINARY.get().map(|worker| through(worker, program)) {
        Some(Ok((binary, asked))) => return (binary, Some((PROGRAM_ENV, asked))),
        Some(Err(why)) => tracing::warn!(
            why,
            "Chromium starts in the worker's own process group: a login made shortly before the \
             worker is stopped may be lost"
        ),
        None => {}
    }
    (program.to_path_buf(), None)
}

/// Why `program` cannot have a group of its own, if so. For `browser::doctor`.
pub fn unprotected(program: &Path) -> Option<&'static str> {
    through(WORKER_BINARY.get()?, program).err()
}

/// The worker's binary, and what to ask it to become.
fn through(worker: &Option<PathBuf>, program: &Path) -> Result<(PathBuf, String), &'static str> {
    let worker = worker
        .as_ref()
        .filter(|binary| binary.is_file())
        .ok_or("the worker's program file is gone, as after an update; restart the worker")?;
    let program = resolve(program);
    let program = program
        .to_str()
        .ok_or("the path of Chromium is not UTF-8; put it at one that is")?;
    Ok((worker.clone(), format!("{}:{program}", std::process::id())))
}

/// chromiumoxide resolves what it starts, since a Chromium reached through a
/// symlink looks for its files beside the link. It only sees the worker's
/// binary now, so that happens here, with its exception: a snap has to be
/// started by its link.
fn resolve(program: &Path) -> PathBuf {
    std::fs::canonicalize(program)
        .ok()
        .filter(|path| !path.ends_with("snap"))
        .or_else(|| std::path::absolute(program).ok())
        .unwrap_or_else(|| program.to_path_buf())
}

type Job = Box<dyn FnOnce() + Send>;

/// Run `future`, which starts a process, on a thread that lives as long as
/// this one does. Linux ties a child to the *thread* that started it: from a
/// runtime's own thread, Chromium would be killed whenever that thread ended.
///
/// An error when `future` panicked; the thread lives on.
pub async fn on_lasting_thread<F>(future: F) -> Result<F::Output, String>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    static JOBS: OnceLock<std::sync::mpsc::Sender<Job>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (jobs, queue) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("chromium-parent".to_string())
            .spawn(move || {
                for job in queue {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                }
            })
            .expect("start the thread that starts Chromium");
        jobs
    });
    let runtime = tokio::runtime::Handle::current();
    let (done, result) = tokio::sync::oneshot::channel();
    let job: Job = Box::new(move || {
        let _ = done.send(runtime.block_on(future));
    });
    jobs.send(job)
        .expect("the thread that starts Chromium runs");
    result
        .await
        .map_err(|_| "starting the browser failed unexpectedly".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_worker_binary_the_program_starts_directly() {
        let program = Path::new("/opt/chrome");
        assert_eq!(command(program), (program.to_path_buf(), None));
        assert_eq!(unprotected(program), None);
    }

    #[test]
    fn what_keeps_chromium_in_the_workers_group_is_named() {
        let program = Path::new("/opt/chrome");
        let worker = std::env::current_exe().unwrap();
        let (binary, asked) = through(&Some(worker.clone()), program).unwrap();
        assert_eq!(binary, worker);
        assert!(asked.ends_with(":/opt/chrome"), "{asked}");
        for gone in [None, Some(worker.join("gone"))] {
            assert!(through(&gone, program).unwrap_err().contains("restart"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let odd = Path::new(std::ffi::OsStr::from_bytes(b"/opt/\xff"));
            assert!(through(&Some(worker), odd).unwrap_err().contains("UTF-8"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_resolved_unless_it_leads_to_snap() {
        let dir = std::env::temp_dir().join(format!("browser-group-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let dir = std::fs::canonicalize(dir).unwrap();
        for target in ["chrome", "snap"] {
            std::fs::write(dir.join(target), "").unwrap();
            let link = dir.join(format!("{target}-link"));
            std::os::unix::fs::symlink(dir.join(target), &link).unwrap();
            let expected = if target == "snap" {
                link.clone()
            } else {
                dir.join(target)
            };
            assert_eq!(resolve(&link), expected);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn every_start_runs_on_the_same_thread() {
        let id = || on_lasting_thread(async { std::thread::current().id() });
        let first = id().await.unwrap();
        assert_ne!(first, std::thread::current().id());
        let broken = on_lasting_thread(async { panic!("one start goes wrong") }).await;
        let _: Result<(), String> = broken;
        assert_eq!(first, id().await.unwrap());
    }
}
