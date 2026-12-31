//! The one Chromium that is named for drawing, when the worker starts or in the
//! settings (`render_chromium`), by its path and its SHA-256. With it set, only
//! that program draws, for every caller, and whatever is wrong with it is a
//! refusal: no other browser on the machine takes its place.

use std::fs::{File, Metadata};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::chromium::MISSING_CODE;
use crate::config::WorkerConfig;
use crate::configuration::{PinnedBy, pinned_by};

/// The pinned program, opened: what is looked at is what is started.
pub(super) struct Pinned {
    pub path: PathBuf,
    sha256: String,
    file: File,
    pub mark: Mark,
}

/// What tells that a file is still the one that was read whole. No program can
/// set the last one, when the file was changed, back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Mark {
    sha256: String,
    #[cfg(unix)]
    file: [i64; 7],
    #[cfg(not(unix))]
    file: (u64, Option<std::time::SystemTime>),
}

impl Mark {
    fn of(sha256: &str, file: &Metadata) -> Self {
        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::MetadataExt;
            [
                file.dev() as i64,
                file.ino() as i64,
                file.size() as i64,
                file.mtime(),
                file.mtime_nsec(),
                file.ctime(),
                file.ctime_nsec(),
            ]
        };
        #[cfg(not(unix))]
        let file = (file.len(), file.modified().ok());
        Self {
            sha256: sha256.into(),
            file,
        }
    }
}

fn refused(path: &Path, why: &str) -> String {
    let named = match pinned_by() {
        PinnedBy::Start => "`--render-chromium` named when the worker started",
        PinnedBy::Settings => "`render_chromium` names in the browser settings",
    };
    format!(
        "{MISSING_CODE}: the Chromium for drawing {why} ({}); it is the one {named}, and no other \
         takes its place",
        path.display()
    )
}

/// What is wrong with a pin that names no program.
fn unusable() -> String {
    let needs = match pinned_by() {
        PinnedBy::Start => {
            "the start options for drawing can't be used: `--render-chromium` needs an absolute \
             path and `--render-chromium-sha256` its checksum"
        }
        PinnedBy::Settings => {
            "the settings for drawing can't be used: `render_chromium` needs both an absolute \
             `executable` and its `sha256`"
        }
    };
    format!("{MISSING_CODE}: {needs}, 64 hexadecimal characters")
}

impl Pinned {
    /// `None` where none is named. Opens it, and doesn't read it.
    pub fn of(config: &WorkerConfig) -> Result<Option<Self>, String> {
        let Some(pin) = &config.render_chromium else {
            return Ok(None);
        };
        let sha256 = pin.sha256.trim().to_ascii_lowercase();
        let path = PathBuf::from(pin.executable.trim());
        let is_whole = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_whole || !path.is_absolute() {
            return Err(unusable());
        }
        let unread = |error: std::io::Error| match error.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => {
                refused(&path, "isn't installed")
            }
            _ => refused(&path, &format!("can't be read: {error}")),
        };
        let file = open(&path).and_then(above).map_err(unread)?;
        let metadata = file.metadata().map_err(unread)?;
        if !metadata.is_file() {
            return Err(refused(&path, "can't be read: it is no file"));
        }
        let mark = Mark::of(&sha256, &metadata);
        Ok(Some(Self {
            path,
            sha256,
            file,
            mark,
        }))
    }

    /// Reads it whole: before each start.
    pub async fn check(self) -> Result<Self, String> {
        tokio::task::spawn_blocking(move || self.is_the_one().map(|()| self))
            .await
            .map_err(|error| format!("failed: the Chromium for drawing wasn't checked: {error}"))?
    }

    fn is_the_one(&self) -> Result<(), String> {
        // A link may lead to it: what it runs lies beside the program itself.
        let real = self.path.canonicalize().unwrap_or_default();
        if let Some(path) = changeable(&real) {
            tracing::warn!(
                path = %path.display(),
                "the worker's own user can change this, and the Chromium for drawing runs from \
                 there: its checksum covers the program alone"
            );
        }
        let unread =
            |error: std::io::Error| refused(&self.path, &format!("can't be read: {error}"));
        let mut file = &self.file;
        file.rewind().map_err(unread)?;
        let mut digest = Sha256::new();
        let mut bytes = vec![0; 1 << 20];
        let mut first = true;
        loop {
            let read = file.read(&mut bytes).map_err(unread)?;
            // A script could start the program without its sandbox.
            if std::mem::take(&mut first) && !is_program(&bytes[..read]) {
                return Err(refused(&self.path, "isn't a program of its own"));
            }
            if read == 0 {
                break;
            }
            digest.update(&bytes[..read]);
        }
        let changed = Mark::of(&self.sha256, &self.file.metadata().map_err(unread)?) != self.mark;
        if changed || format!("{:x}", digest.finalize()) != self.sha256 {
            return Err(refused(&self.path, "isn't the one that is pinned"));
        }
        Ok(())
    }

    /// Starts the opened file itself, whatever stands at its path by then.
    pub fn command(&self) -> Command {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            use std::os::unix::process::CommandExt;
            let mut command = Command::new(format!("/proc/self/fd/{}", self.file.as_raw_fd()));
            command.arg0(&self.path);
            command
        }
        #[cfg(not(target_os = "linux"))]
        Command::new(&self.path)
    }

    /// Whether `process` runs this very file, unchanged since it was read.
    #[cfg(target_os = "linux")]
    pub fn runs_as(&self, process: u32) -> bool {
        std::fs::metadata(format!("/proc/{process}/exe"))
            .is_ok_and(|exe| Mark::of(&self.sha256, &exe) == self.mark)
    }

    #[cfg(not(target_os = "linux"))]
    pub fn runs_as(&self, _process: u32) -> bool {
        false
    }
}

/// Doesn't wait for anybody to write, where a pipe stands at `path`.
fn open(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    options.read(true).open(path)
}

/// What this worker could change of what the program runs: its folder, what
/// lies in it (Chromium loads libraries from there) and the folders above.
/// Nothing for root, which can change anything.
#[cfg(unix)]
fn changeable(program: &Path) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    // SAFETY: it only answers a number.
    let me = unsafe { libc::geteuid() };
    if me == 0 {
        return None;
    }
    let is_mine = |path: &PathBuf| {
        let own = std::fs::symlink_metadata(path).is_ok_and(|it| it.uid() == me);
        let name = std::ffi::CString::new(path.as_os_str().as_bytes());
        // SAFETY: `name` is a C string that lives through the call.
        own || name.is_ok_and(|name| unsafe { libc::access(name.as_ptr(), libc::W_OK) } == 0)
    };
    let beside = program.parent().and_then(|folder| folder.read_dir().ok());
    let beside = beside.into_iter().flatten().flatten().map(|it| it.path());
    let folders = program.ancestors().skip(1).map(Path::to_path_buf);
    folders.chain(beside).find(is_mine)
}

#[cfg(not(unix))]
fn changeable(_program: &Path) -> Option<PathBuf> {
    None
}

/// `file` with a number no pipe to a Chromium takes in the process that starts
/// it: the program is started by that number.
#[cfg(unix)]
fn above(file: File) -> std::io::Result<File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    // SAFETY: the number is a new one, and this file alone owns it.
    match unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 64) } {
        -1 => Err(std::io::Error::last_os_error()),
        fd => Ok(unsafe { File::from_raw_fd(fd) }),
    }
}

#[cfg(not(unix))]
fn above(file: File) -> std::io::Result<File> {
    Ok(file)
}

fn is_program(start: &[u8]) -> bool {
    match cfg!(target_os = "linux") {
        true => start.starts_with(b"\x7fELF"),
        false => !start.is_empty() && !start.starts_with(b"#!"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RenderChromium;

    struct Program(PathBuf);

    impl Program {
        fn new(bytes: &[u8]) -> Self {
            let name = format!("browser-pinned-{}", uuid::Uuid::new_v4());
            let program = Self(std::env::temp_dir().join(name));
            std::fs::write(&program.0, bytes).unwrap();
            program
        }

        fn pin(&self, sha256: &str) -> WorkerConfig {
            pin(self.0.to_str().unwrap(), sha256)
        }
    }

    impl Drop for Program {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn pin(executable: &str, sha256: &str) -> WorkerConfig {
        WorkerConfig {
            render_chromium: Some(RenderChromium {
                executable: executable.into(),
                sha256: sha256.into(),
            }),
            ..WorkerConfig::default()
        }
    }

    fn sha256(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    async fn error(config: &WorkerConfig) -> String {
        let error = match Pinned::of(config) {
            Err(error) => error,
            Ok(pinned) => match pinned.expect("a pin").check().await {
                Err(error) => error,
                Ok(_) => panic!("it was taken"),
            },
        };
        assert!(error.starts_with("chromium_missing: "), "{error}");
        error
    }

    const ELF: &[u8] = b"\x7fELF the program";

    #[tokio::test]
    async fn only_the_file_with_the_pinned_checksum_is_taken() {
        let program = Program::new(ELF);
        let good = sha256(ELF);
        for written in [good.clone(), good.to_uppercase(), format!(" {good}\n")] {
            let pinned = Pinned::of(&program.pin(&written)).unwrap().expect("a pin");
            assert!(pinned.check().await.is_ok(), "{written}");
        }
        assert!(Pinned::of(&WorkerConfig::default()).unwrap().is_none());
        let said = error(&program.pin(&sha256(b"another"))).await;
        assert!(said.contains("isn't the one that is pinned"), "{said}");
    }

    // Prevents: a program that was changed after it was looked at once told as
    // the right one.
    #[tokio::test]
    async fn what_is_known_of_it_ends_with_the_file() {
        let program = Program::new(ELF);
        let config = program.pin(&sha256(ELF));
        let named = config.render_chromium.as_ref().expect("a pin");
        for _ in 0..2 {
            assert_eq!(super::super::pin_problem(named).await, None);
        }
        std::fs::write(&program.0, b"\x7fELF another program").unwrap();
        let said = super::super::pin_problem(named).await.expect("a problem");
        assert!(said.contains("isn't the one that is pinned"), "{said}");
        assert!(said.contains("in the browser settings"), "{said}");
        std::fs::write(&program.0, ELF).unwrap();
        assert_eq!(super::super::pin_problem(named).await, None);
    }

    #[tokio::test]
    async fn half_a_pin_is_a_broken_one() {
        let program = Program::new(ELF);
        let good = sha256(ELF);
        for config in [
            program.pin(""),
            program.pin("abc"),
            program.pin(&"g".repeat(64)),
            pin("", &good),
            pin("chrome", &good),
            pin("", ""),
        ] {
            let said = error(&config).await;
            assert!(
                said.contains("settings for drawing can't be used"),
                "{said}"
            );
        }
    }

    #[tokio::test]
    async fn one_that_is_gone_or_no_program_is_a_refusal() {
        let program = Program::new(ELF);
        let gone = program.pin(&sha256(ELF));
        drop(program);
        assert!(error(&gone).await.contains("isn't installed"));
        let folder = std::env::temp_dir();
        let said = error(&pin(folder.to_str().unwrap(), &sha256(ELF))).await;
        // Windows says of a folder that no such file is there.
        assert!(said.contains("can't be read") || cfg!(windows), "{said}");
        // Also with a checksum of its own.
        for script in [&b"#!/bin/sh\nexec chrome --no-sandbox"[..], b""] {
            let program = Program::new(script);
            let said = error(&program.pin(&sha256(script))).await;
            assert!(said.contains("isn't a program"), "{said}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_pipe_in_its_place_holds_nobody_up() {
        use std::os::unix::ffi::OsStrExt;
        let pipe = Program::new(ELF);
        std::fs::remove_file(&pipe.0).unwrap();
        let name = std::ffi::CString::new(pipe.0.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a C string that lives through the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let config = pipe.pin(&sha256(ELF));
        let asked = tokio::task::spawn_blocking(move || Pinned::of(&config).err());
        let error = tokio::time::timeout(std::time::Duration::from_secs(5), asked);
        let error = error.await.expect("it waits for nobody").unwrap().unwrap();
        assert!(error.contains("can't be read"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_its_own_user_can_change_is_noticed() {
        // SAFETY: it only answers a number.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let program = Program::new(ELF);
        assert!(changeable(&program.0).is_some());
        // The kernel's, like the folders above it. A folder of programs may
        // hold some of the user's own.
        assert_eq!(changeable(Path::new("/sys/kernel/notes")), None);
    }

    #[tokio::test]
    async fn a_changed_file_is_another_one() {
        let program = Program::new(ELF);
        let config = program.pin(&sha256(ELF));
        let before = Pinned::of(&config).unwrap().unwrap();
        let mark = before.mark.clone();
        assert!(Pinned::of(&config).unwrap().unwrap().mark == mark);
        // Changed after it was opened, also with as many bytes.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&program.0, b"\x7fELF the progran").unwrap();
        assert!(before.check().await.is_err());
        assert!(Pinned::of(&config).unwrap().unwrap().mark != mark);
        // Another file at its place, with the same bytes.
        std::fs::remove_file(&program.0).unwrap();
        std::fs::write(&program.0, ELF).unwrap();
        assert!(Pinned::of(&config).unwrap().unwrap().mark != mark);
    }
}
