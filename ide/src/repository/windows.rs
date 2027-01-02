//! What is different on Windows: how a folder is recognised, how git ends with
//! all it started, and how a path is written.

use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};

use super::text::short;
use tokio::process::Child;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, GetFileInformationByHandle,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};

/// The disk and the number of the folder there, which it keeps under another
/// name. `None` for a file, for a link of any kind, and on a drive that has no
/// numbers: some on the network say 0 for everything.
pub fn on_disk(folder: &Path) -> Option<(u64, u64)> {
    let mut how = OpenOptions::new();
    // To ask about it, not to read it. A folder only opens with the first flag.
    how.access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
    let folder = how.open(folder).ok()?;
    let mut is = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open for as long as `folder` is there, and `is` is a
    // valid place for the answer. It is only read when the call says so.
    let known = unsafe { GetFileInformationByHandle(folder.as_raw_handle(), &mut is) };
    let number = (u64::from(is.nFileIndexHigh) << 32) | u64::from(is.nFileIndexLow);
    let is_a = |kind: u32| is.dwFileAttributes & kind != 0;
    // An empty folder can become a link in its place, and keeps its number.
    let real = is_a(FILE_ATTRIBUTE_DIRECTORY) && !is_a(FILE_ATTRIBUTE_REPARSE_POINT);
    (known != 0 && real && number != 0).then(|| (is.dwVolumeSerialNumber.into(), number))
}

/// Git and all it starts. One made by [`Tree::of`] ends when this goes, and with
/// the worker, however that ends: the system closes what it had open.
pub struct Tree(OwnedHandle);

impl Tree {
    /// `None` where the system does not allow it: then git ends alone.
    pub fn of(git: &Child) -> Option<Self> {
        Self::with(git, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
    }

    /// One that only ends by [`Self::end`]: what a git leaves behind that ended by
    /// itself goes on.
    pub fn loose(git: &Child) -> Option<Self> {
        Self::with(git, 0)
    }

    pub fn end(&self) {
        // SAFETY: the handle is open for as long as `self` is there.
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
    }

    fn with(git: &Child, flags: u32) -> Option<Self> {
        let git = git.raw_handle()?;
        // SAFETY: both may be null: no name, and only for this process.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return None;
        }
        // SAFETY: it was just made, and nobody else closes it.
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = flags;
        let size = u32::try_from(size_of_val(&limits)).ok()?;
        // SAFETY: `limits` is what this kind of question takes, of that size, and
        // both handles are open: `git` is not waited for yet.
        let done = unsafe {
            let kind = JobObjectExtendedLimitInformation;
            let limits = (&raw const limits).cast();
            SetInformationJobObject(job.as_raw_handle(), kind, limits, size) != 0
                && AssignProcessToJobObject(job.as_raw_handle(), git) != 0
        };
        done.then_some(Self(job))
    }
}

/// `path` as a person writes it, where that means the same.
pub fn plain(path: PathBuf) -> PathBuf {
    let short = path.to_str().and_then(short).map(PathBuf::from);
    short.unwrap_or(path)
}
