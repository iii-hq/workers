//! A `.env` that is a pipe, as 1Password makes them: its text is there for whoever opens it, and the program that gives
//! it knows that somebody did.
#![allow(dead_code)]

use std::fs::File;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

/// A pipe, and nobody who writes to it.
pub fn make(path: &Path) {
    let _ = std::fs::remove_file(path);
    let made = std::process::Command::new("mkfifo").arg(path).status();
    assert!(made.unwrap().success());
}

pub fn is_pipe(path: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt;
    let meta = std::fs::symlink_metadata(path);
    meta.is_ok_and(|m| m.file_type().is_fifo())
}

/// A pipe with a program behind it, until it is dropped.
pub struct Pipe {
    pub path: PathBuf,
    asked: Arc<AtomicUsize>,
    gone: Arc<AtomicBool>,
}

/// For writing, when somebody has it open for reading.
fn opened(path: &Path) -> Option<File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).custom_flags(libc::O_NONBLOCK);
    let file = options.open(path).ok()?;
    let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
    // SAFETY: plain syscalls on a file that is open here: from now on a write waits for room.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
    }
    Some(file)
}

impl Pipe {
    /// `give` is called once for each reader, with how many came before it. `eager`: it doesn't wait for one to go
    /// before it writes again.
    pub fn new(
        path: &Path,
        eager: bool,
        mut give: impl FnMut(&mut File, usize) + Send + 'static,
    ) -> Self {
        make(path);
        let (asked, gone) = (Arc::new(AtomicUsize::new(0)), Arc::default());
        let pipe = Self {
            path: path.to_path_buf(),
            asked: asked.clone(),
            gone: Arc::clone(&gone),
        };
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            while !gone.load(SeqCst) {
                if let Some(mut file) = opened(&path) {
                    give(&mut file, asked.fetch_add(1, SeqCst));
                    drop(file);
                    // Not for long: it may be the next one that has it open already.
                    let until = Instant::now() + Duration::from_millis(200);
                    while !eager && Instant::now() < until && opened(&path).is_some() {
                        std::thread::sleep(Duration::from_micros(200));
                    }
                }
                std::thread::sleep(Duration::from_micros(200));
            }
        });
        pipe
    }

    /// The same text for each reader.
    pub fn giving(path: &Path, text: &str) -> Self {
        let text = text.to_string();
        Self::new(path, false, move |file, _| {
            let _ = file.write_all(text.as_bytes());
        })
    }

    /// How many readers came.
    pub fn asked(&self) -> usize {
        self.asked.load(SeqCst)
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.gone.store(true, SeqCst);
    }
}

/// How often a file is opened, whether or not anybody writes to it.
#[cfg(target_os = "linux")]
pub struct Opens(File);

#[cfg(target_os = "linux")]
impl Opens {
    pub fn of(path: &Path) -> Self {
        use std::os::fd::FromRawFd;
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: plain syscalls; the descriptor is this value's own.
        unsafe {
            let fd = libc::inotify_init1(libc::IN_NONBLOCK);
            assert!(fd >= 0);
            assert!(libc::inotify_add_watch(fd, name.as_ptr(), libc::IN_OPEN) >= 0);
            Self(File::from_raw_fd(fd))
        }
    }

    /// Since the last time this was asked.
    pub fn count(&mut self) -> usize {
        use std::io::Read;
        let mut told = [0u8; 64 << 10];
        // One event of a file that is watched itself has no name after it.
        let one = std::mem::size_of::<libc::inotify_event>();
        self.0.read(&mut told).map_or(0, |n| n / one)
    }
}
