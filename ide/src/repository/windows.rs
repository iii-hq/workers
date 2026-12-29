//! What is different on Windows: how a folder is recognised, how git ends with
//! all it started, and how a path is written.

use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};

use tokio::process::Child;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    GetFileInformationByHandle,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

/// The disk and the number of the folder there, which it keeps under another
/// name. Of a link itself, not of what it points to.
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
    (known != 0).then(|| (is.dwVolumeSerialNumber.into(), number))
}

/// Git and all it starts. They end when this goes, and with the worker, however
/// that ends: the system closes what it had open.
pub struct Tree(#[allow(dead_code)] OwnedHandle);

impl Tree {
    /// `None` where the system does not allow it: then git ends alone.
    pub fn of(git: &Child) -> Option<Self> {
        let git = git.raw_handle()?;
        // SAFETY: both may be null: no name, and only for this process.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return None;
        }
        // SAFETY: it was just made, and nobody else closes it.
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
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

/// `\\?\D:\web` as `D:\web`: the first is how the system writes a path without
/// links, and nobody else does.
pub fn plain(path: PathBuf) -> PathBuf {
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return path;
    };
    let Prefix::VerbatimDisk(letter) = prefix.kind() else {
        return path;
    };
    let mut plain = PathBuf::from(format!("{}:", char::from(letter)));
    plain.push(parts.as_path());
    plain
}
