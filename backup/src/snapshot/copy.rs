//! Copy the files of a running project: databases in one transaction, stored
//! objects with their data, and only links that a restore can follow.
use crate::{
    Host, ensure_running,
    fault::{Explain, fault},
};
use anyhow::{Result, ensure};
use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use std::{
    fs,
    io::{ErrorKind, Read},
    os::unix::fs::{FileTypeExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use walkdir::WalkDir;

fn database(from: &Path, to: &Path, shown: &str) -> Result<()> {
    let db = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    // One read transaction for the whole copy. Without it SQLite starts over
    // whenever another process writes, and a busy database never finishes.
    db.execute_batch("BEGIN")?;
    db.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })?;
    let mut dest = Connection::open(to)?;
    let mut progress = Instant::now();
    let backup = Backup::new(&db, &mut dest)?;
    loop {
        ensure_running()?;
        ensure!(
            progress.elapsed() < Duration::from_secs(300),
            fault(
                "SOURCE_BUSY",
                format!(
                    "the database {shown} was locked for five minutes; try again when its program is less busy"
                )
            )
        );
        match backup.step(256)? {
            StepResult::Done => break,
            StepResult::More => progress = Instant::now(),
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    drop(backup);
    dest.execute_batch("PRAGMA journal_mode=DELETE;")?;
    Ok(())
}

/// How a failure names a file: by its path below `root`.
pub(super) fn below(root: &Path, path: &Path) -> String {
    let path = path.strip_prefix(root).unwrap_or(path);
    path.to_string_lossy().into_owned()
}

/// Where the `storage` worker keeps local buckets, below `data`.
pub(super) const OBJECTS: &str = "storage/buckets";

/// Folders below `data` that their workers fill again; `*` is any name. The
/// thumbnails would bring back pictures of a bucket that is left out. The
/// checkouts of a build are full of links to the live one.
const MADE_AGAIN: [&str; 3] = ["storage/thumbnails", "stories/*/worktrees", "stories/*/tmp"];

/// Where workers keep files that people gave them, below `data`. Such a file is
/// copied byte for byte, whatever its name and whatever it holds: a piece of an
/// SQLite database is none, and a copy made by SQLite has other bytes.
const FILES: [&str; 11] = [
    "storage",
    "session-manager/attachments",
    "chat-server/files",
    "chat-client/*/files",
    "canvas/*/assets",
    "canvas/*/objects",
    "stories/*/files",
    "shell/turns/objects",
    "iii-cloud/runs/*/left",
    "tailscale/files",
    "browser/downloads",
];

fn is_in(relative: &Path, folders: &[&str]) -> bool {
    folders.iter().any(|folder| {
        let mut path = relative.iter();
        folder
            .split('/')
            .all(|name| path.next().is_some_and(|part| name == "*" || part == name))
    })
}

/// Whether `relative`, a path below `data`, is a file that people gave to a
/// worker.
pub(super) fn opaque(relative: &Path) -> bool {
    is_in(relative, &FILES)
}

pub(super) fn is_sqlite(path: &Path) -> Result<bool> {
    let mut header = [0; 16];
    let n = fs::File::open(path)?.read(&mut header)?;
    Ok(n == 16 && &header == b"SQLite format 3\0")
}

fn skip(relative: &Path, live: Option<&Host>) -> bool {
    if let Some(host) = live {
        if relative.starts_with("queue") || relative.starts_with("state") {
            return true;
        }
        if is_in(relative, &MADE_AGAIN) {
            return true;
        }
        if let Ok(bucket) = relative.strip_prefix(OBJECTS) {
            return host
                .omit_buckets
                .iter()
                .any(|name| bucket.starts_with(name));
        }
        // Even one named *.tmp or *.key is theirs.
        if opaque(relative) {
            return false;
        }
    }
    let name = relative.file_name().unwrap_or_default().to_string_lossy();
    name.ends_with("-token") || name.ends_with(".key") || name.ends_with(".tmp")
}

/// Links Chromium keeps in a profile while it runs, and leaves there when it
/// is killed. They name its process and hold no data.
const CHROMIUM_LINKS: [&str; 4] = [
    "SingletonLock",
    "SingletonCookie",
    "SingletonSocket",
    "RunningChromeVersion",
];

/// Chromium locks the databases of a profile in use, so nothing can read a
/// consistent copy. A killed one leaves this link and perhaps half a write,
/// which only the next start can repair, so its profile counts as locked too.
fn profile_locked(dir: &Path) -> bool {
    dir.join("SingletonLock").symlink_metadata().is_ok()
}

/// Every link must lead to something in the same copy. Any other would leave
/// the snapshot without its target, or point a restore at the live project.
pub(super) fn check_links(root: &Path) -> Result<()> {
    let root = root.canonicalize()?;
    for entry in WalkDir::new(&root) {
        let entry = entry?;
        if entry.file_type().is_symlink() {
            let inside = !fs::read_link(entry.path())?.is_absolute()
                && entry
                    .path()
                    .canonicalize()
                    .is_ok_and(|target| target.starts_with(&root));
            ensure!(
                inside,
                fault(
                    "LINK_OUTSIDE",
                    format!(
                        "{} is a link to something that is not in the backup; replace it with what it points to, or remove it",
                        below(&root, entry.path())
                    )
                )
            );
        }
    }
    Ok(())
}

fn copy_file(from: &Path, to: &Path, opaque: bool, shown: &str) -> Result<()> {
    if !opaque && is_sqlite(from)? {
        database(from, to, shown)?;
        fs::set_permissions(to, from.metadata()?.permissions())?;
        return Ok(());
    }
    // SQLite leaves an empty file when a database is opened and never written.
    ensure!(
        opaque
            || !matches!(
                from.extension().and_then(|s| s.to_str()),
                Some("sqlite" | "sqlite3" | "db")
            )
            || from.metadata()?.len() == 0,
        fault(
            "NOT_A_DATABASE",
            format!(
                "{shown} is named like an SQLite database and is not one; it is damaged, or needs another name"
            )
        )
    );
    fs::copy(from, to)?;
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    // The owner must be able to fill this copy, and to delete it.
    let mode = from.metadata()?.permissions().mode() | 0o700;
    fs::set_permissions(to, fs::Permissions::from_mode(mode))?;
    Ok(())
}

fn gone(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

/// How to read one source.
#[derive(Clone, Copy)]
pub(super) struct Source<'a> {
    /// Leave out what only a graceful stop can capture.
    pub(super) live: Option<&'a Host>,
    /// Writers are running, so a file may go between listing and copying.
    pub(super) moving: bool,
}

/// Returns what was left out and may be missed: locked browser profiles, and
/// the folder of `storage` if the host omits it.
pub(super) fn copy_tree(from: &Path, to: &Path, source: Source) -> Result<Vec<String>> {
    let mut left_out = Vec::new();
    // A link without a target is not an absent source: it fails below.
    if gone(from) {
        return Ok(left_out);
    }
    let top = from.parent().unwrap_or(from);
    let real = from.canonicalize().explain("SOURCE_UNREADABLE", || {
        let path = below(top, from);
        format!("cannot open {path}; check that the worker may read it")
    })?;
    ensure!(
        !to.starts_with(real),
        fault(
            "SOURCE_OVERLAPS",
            "BACKUP_HOME lies inside a folder that is backed up; move it out"
        )
    );
    ensure!(
        !skip(Path::new(from.file_name().unwrap_or_default()), None),
        fault(
            "SOURCE_EXCLUDED",
            format!("{} has a name that is never backed up", below(top, from))
        )
    );
    for entry in WalkDir::new(from)
        .follow_root_links(false)
        .into_iter()
        .filter_entry(|e| {
            let relative = e.path().strip_prefix(from).unwrap();
            if skip(relative, source.live) {
                return false;
            }
            let omitted = source.live.is_some_and(|host| {
                // It may be a link to another disk.
                relative == Path::new("storage") && host.omits("storage")
                    || !opaque(relative) && e.file_type().is_dir() && profile_locked(e.path())
            });
            if omitted {
                left_out.push(relative.to_string_lossy().into_owned());
            }
            !omitted
        })
    {
        ensure_running()?;
        let entry = match entry {
            Err(e)
                if source.moving
                    && e.io_error()
                        .is_some_and(|e| e.kind() == ErrorKind::NotFound) =>
            {
                continue;
            }
            entry => entry.map_err(|e| {
                let path = below(top, e.path().unwrap_or(from));
                (
                    path,
                    e.into_io_error().unwrap_or_else(|| ErrorKind::Other.into()),
                )
            }),
        };
        let entry = match entry {
            Ok(entry) => entry,
            Err((path, e)) => {
                return Err(e).explain("SOURCE_UNREADABLE", || format!("cannot read {path}"));
            }
        };
        let path = entry.path();
        let relative = path.strip_prefix(from)?;
        let kind = entry.file_type();
        let dest = if relative.as_os_str().is_empty() {
            ensure!(
                !kind.is_symlink(),
                fault(
                    "SOURCE_IS_LINK",
                    format!(
                        "{} is a link; back up the folder it points to instead",
                        below(top, path)
                    )
                )
            );
            to.to_owned()
        } else {
            to.join(relative)
        };
        let left_by_chromium =
            kind.is_symlink() && CHROMIUM_LINKS.iter().any(|name| entry.file_name() == *name);
        if kind.is_socket() || kind.is_fifo() || left_by_chromium {
            continue;
        }
        ensure!(
            kind.is_dir() || kind.is_file() || kind.is_symlink(),
            fault(
                "SOURCE_UNREADABLE",
                format!(
                    "{} is a device, which cannot be backed up",
                    below(top, path)
                )
            )
        );
        let opaque = source.live.is_some() && opaque(relative);
        if !opaque && kind.is_file() {
            // The copy of a database already holds what these files add to it.
            let name = entry.file_name().to_string_lossy();
            if ["-wal", "-shm", "-journal"].iter().any(|suffix| {
                name.strip_suffix(suffix)
                    .is_some_and(|base| is_sqlite(&path.with_file_name(base)).unwrap_or(false))
            }) {
                continue;
            }
        }
        fs::create_dir_all(dest.parent().unwrap()).explain("HOST_SETUP", || {
            let path = below(top, path);
            format!(
                "cannot write the copy of {path} to BACKUP_HOME; check its free space and owner"
            )
        })?;
        let copied = if kind.is_dir() {
            copy_dir(path, &dest)
        } else if kind.is_symlink() {
            fs::read_link(path)
                .and_then(|target| symlink(target, &dest))
                .map_err(Into::into)
        } else {
            copy_file(path, &dest, opaque, &below(top, path))
        };
        if let Err(error) = copied {
            // It may be back already, so the error counts too.
            let missing = error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::NotFound);
            if !(source.moving && (missing || gone(path))) {
                return Err(error).explain("SOURCE_UNREADABLE", || {
                    format!(
                        "cannot copy {}; check that the worker may read it and that BACKUP_HOME has space",
                        below(top, path)
                    )
                });
            }
            if kind.is_dir() {
                // Nothing below it was copied: the walk finds it gone as well.
                let _ = fs::remove_dir(&dest);
            } else if !gone(&dest) {
                fs::remove_file(&dest)?;
            }
        }
    }
    Ok(left_out)
}

/// The `storage` worker keeps an object as a JSON file that names its data file
/// beside it.
fn object_data(json: &[u8]) -> Option<String> {
    let object: serde_json::Value = serde_json::from_slice(json).ok()?;
    let name = object["data_file"].as_str()?;
    (Path::new(name).file_name() == Some(name.as_ref())).then(|| name.to_owned())
}

/// The objects below `root` whose data file is not there.
pub(super) fn broken_objects(root: &Path) -> Result<Vec<PathBuf>> {
    let mut broken = Vec::new();
    if gone(root) {
        return Ok(broken);
    }
    for entry in WalkDir::new(root) {
        ensure_running()?;
        let entry = entry?;
        let path = entry.path();
        if entry.file_type().is_file()
            && path.extension().is_some_and(|e| e == "json")
            && let Some(data) = object_data(&fs::read(path)?)
            && !path.with_file_name(data).is_file()
        {
            broken.push(path.to_owned());
        }
    }
    Ok(broken)
}

/// An object replaced during the copy can lack its data. A replacement gets a
/// new data file, which never changes, so reading the JSON first and then the
/// file it names gives a pair that fits.
pub(super) fn repair_objects(from: &Path, to: &Path) -> Result<()> {
    for copy in broken_objects(to)? {
        let source = from.join(copy.strip_prefix(to)?);
        let lost = || {
            fault(
                "OBJECT_WITHOUT_DATA",
                format!(
                    "the stored object {} has lost its data file; delete or replace that object in `storage`",
                    below(from, &source)
                ),
            )
        };
        let mut tries = 0;
        loop {
            ensure_running()?;
            ensure!(tries < 100, lost());
            tries += 1;
            let json = match fs::read(&source) {
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    fs::remove_file(&copy)?;
                    break;
                }
                json => json?,
            };
            let data = object_data(&json).ok_or_else(lost)?;
            match fs::copy(source.with_file_name(&data), copy.with_file_name(&data)) {
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                copied => {
                    copied?;
                    fs::write(&copy, json)?;
                    break;
                }
            }
        }
    }
    Ok(())
}
