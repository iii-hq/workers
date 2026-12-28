// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! One-shot filesystem operation handlers.
//!
//! Each function maps to an `FsOp` variant except `WriteStart` /
//! `ReadStart`, which are handled by the `streaming` sibling module.
//! All handlers are **sync** (`fn`, not `async fn`) and use only
//! `std::fs` / `std::io` — no tokio anywhere in this file.

use std::io::{BufRead, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use iii_shell_proto::{FsEntry, FsMatch, FsResult, FsSedFileResult};

use super::{FsCallResult, FsError, parse_mode};

// ──────────────────────────────────────────────────────────────────────────────
// Internal helpers
// ──────────────────────────────────────────────────────────────────────────────

/// Build an `FsEntry` from a path and its already-fetched metadata.
/// Uses `symlink_metadata` semantics — callers must pass metadata
/// obtained without following the symlink so `is_symlink` is accurate.
pub(super) fn entry_from_metadata(name: String, _path: &Path, md: &std::fs::Metadata) -> FsEntry {
    let mode_bits = md.mode() & 0o7777;
    let mtime = md.mtime();
    FsEntry {
        name,
        is_dir: md.is_dir(),
        size: md.len(),
        mode: format!("{mode_bits:04o}"),
        mtime,
        is_symlink: md.file_type().is_symlink(),
    }
}

/// The most sed reads of one file, and the most it makes of one: it holds
/// both in memory, and a VM has 512 MiB by default.
pub(super) const SED_MAX_BYTES: u64 = 32 << 20;

/// The longest line grep reads, its ending not counted. A longer line could
/// never go back whole in a reply of one frame, so grep skips it, as it
/// skips lines that are not UTF-8, and does not hold it in memory. A line at
/// the limit can still make a reply too large for a frame (with the path,
/// the JSON and other matches); that grep then fails.
pub(super) const GREP_MAX_LINE: usize = iii_shell_proto::MAX_FRAME_SIZE;

/// Opens a host-named file to read. `O_NOCTTY`: in the jail, PID 1 leads a
/// session without a controlling tty, and a tty named here must not become
/// one (the VM's PID 1 leads no session, so it gets none either way).
/// `O_NONBLOCK` only while it opens: a FIFO without a writer does not hold
/// the open.
pub(super) fn open_read(path: &Path) -> std::io::Result<std::fs::File> {
    open_with(path, 0)
}

/// [`open_read`] of a regular file only, with `flags` added (such as
/// `O_NOFOLLOW`). The type is checked on the open file.
pub(super) fn open_regular(path: &Path, flags: libc::c_int) -> std::io::Result<std::fs::File> {
    let f = open_with(path, flags)?;
    if !f.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(f)
}

fn open_with(path: &Path, flags: libc::c_int) -> std::io::Result<std::fs::File> {
    use std::os::fd::AsRawFd;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK | flags)
        .open(path)?;
    let fd = f.as_raw_fd();
    // SAFETY: fcntl on an fd we own.
    let fl = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if fl < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, fl & !libc::O_NONBLOCK) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(f)
}

/// All of `f` as text, or an error when it is longer than `limit` bytes.
pub(super) fn read_text(f: std::fs::File, limit: u64) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    f.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::FileTooLarge,
            format!("larger than {limit} bytes"),
        ));
    }
    String::from_utf8(bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Copies the regular file `from` to `to`, a new file, for a mv across
/// filesystems. Like an upload's temp file, `to` is private until its bytes
/// are in; then it takes the source's owner and mode ([`take_owner_and_mode`]).
/// `to` is removed on an error.
pub(super) fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
    // mv recreates a link; one made since is refused.
    let mut src = open_regular(from, libc::O_NOFOLLOW)?;
    let md = src.metadata()?;
    let mut dst = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)?;
    let done = std::io::copy(&mut src, &mut dst)
        .and_then(|_| take_owner_and_mode(&dst, md.uid(), md.gid(), md.mode()));
    if done.is_err() {
        let _ = std::fs::remove_file(to);
    }
    done
}

/// Gives a new file the owner and mode of the one it replaces. A chown that
/// is refused keeps PID 1 the owner ([`mode_after_chown`]).
pub(super) fn take_owner_and_mode(
    f: &std::fs::File,
    uid: u32,
    gid: u32,
    mode: u32,
) -> std::io::Result<()> {
    let now = f.metadata()?;
    let overflow = overflow_ids();
    // Before the mode: chown clears the set-ID bits.
    let chown = match ids_to_give((uid, gid), (now.uid(), now.gid()), overflow) {
        (None, None) => Ok(()),
        (uid, gid) => std::os::unix::fs::fchown(f, uid, gid),
    };
    let mode = mode_after_chown(chown, mode & 0o7777, (uid, gid), overflow)?;
    f.set_permissions(std::fs::Permissions::from_mode(mode))
}

/// The ids a chown must give: each one that differs from the file's now. An
/// overflow id is never equal, as two of them can hide two different ids.
pub(super) fn ids_to_give(
    want: (u32, u32),
    now: (u32, u32),
    overflow: (u32, u32),
) -> (Option<u32>, Option<u32>) {
    let give = |want, now, overflow| (want != now || want == overflow).then_some(want);
    (
        give(want.0, now.0, overflow.0),
        give(want.1, now.1, overflow.1),
    )
}

/// The kernel's overflow uid and gid: what an id with no mapping shows.
/// Read on each call, with no lock that a fork could leave held.
fn overflow_ids() -> (u32, u32) {
    let read = |file| {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(65534)
    };
    (
        read("/proc/sys/kernel/overflowuid"),
        read("/proc/sys/kernel/overflowgid"),
    )
}

/// The mode a new file gets after its chown. Only root may give a file away
/// (EPERM), and an id with no mapping here cannot be given (EINVAL: the jail
/// maps one uid and one gid, and shows any other as 65534). The file then
/// stays PID 1's, and loses its set-ID bits, which would run as PID 1's ids.
/// A source `ids` with an overflow id loses them too, though its chown
/// works: the overflow id hides which id the source had.
pub(super) fn mode_after_chown(
    chown: std::io::Result<()>,
    mode: u32,
    ids: (u32, u32),
    overflow: (u32, u32),
) -> std::io::Result<u32> {
    let unknown = ids.0 == overflow.0 || ids.1 == overflow.1;
    match chown {
        Ok(()) if !unknown => Ok(mode),
        Ok(()) => Ok(mode & !0o6000),
        Err(e) if matches!(e.raw_os_error(), Some(libc::EPERM | libc::EINVAL)) => {
            Ok(mode & !0o6000)
        }
        Err(e) => Err(e),
    }
}

/// Build a sibling path `<path>.iii-tmp-<uuid>` for atomic write
/// patterns. The random suffix keeps concurrent writers from colliding
/// on the same temp name.
pub(super) fn temp_sibling(target: &Path) -> std::path::PathBuf {
    let mut t = target.as_os_str().to_os_string();
    t.push(".iii-tmp-");
    t.push(uuid::Uuid::new_v4().to_string());
    t.into()
}

/// `rename` that fails with `EEXIST` instead of replacing an existing `dst`.
/// virtio-fs passes `RENAME_NOREPLACE` through to the host (FUSE rename2),
/// and overlayfs, ext4 and tmpfs support it natively.
fn rename_noreplace(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c_src = std::ffi::CString::new(src.as_os_str().as_bytes())?;
    let c_dst = std::ffi::CString::new(dst.as_os_str().as_bytes())?;
    // The raw syscall: older musl has no renameat2 wrapper.
    let res = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            c_src.as_ptr(),
            libc::AT_FDCWD,
            c_dst.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if res == 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    // A filesystem without the flag: EINVAL (a FUSE server without rename2),
    // EOPNOTSUPP, or EIO (a macOS host has no Linux errno for its ENOTSUP).
    // shortcut: such a filesystem gets the racy check-then-rename; make it
    // race-free only if one must hold concurrent no-replace moves.
    if !matches!(
        err.raw_os_error(),
        Some(libc::EINVAL | libc::EOPNOTSUPP | libc::EIO)
    ) {
        return Err(err);
    }
    if dst.symlink_metadata().is_ok() {
        return Err(std::io::Error::from_raw_os_error(libc::EEXIST));
    }
    std::fs::rename(src, dst)
}

/// Match a glob `pattern` against a relative path with gitignore-style
/// semantics:
///
/// - If `pattern` contains `/`, match against the full relative path.
///   E.g. `src/*.py` matches `src/main.py` but not `data/foo.py`.
/// - If `pattern` has no `/`, match against the **basename** of
///   `relpath`. E.g. `*.py` matches `src/main.py`, `data/foo.py`, and
///   any `.py` file at any depth.
///
/// A leading `**/` is handled by [`glob_match`]: the pattern `**/*.py`
/// matches at any depth, including the root.
pub(super) fn glob_matches_path(pattern: &str, relpath: &str) -> bool {
    if pattern.contains('/') {
        glob_match(pattern, relpath)
    } else {
        let base = relpath.rsplit('/').next().unwrap_or(relpath);
        glob_match(pattern, base)
    }
}

/// Match a filename against a simple glob. Supports `*` (zero or more
/// of any char **except** `/`) and `?` (single char except `/`).
/// Designed for `*.rs` / `target/*` patterns against the base filename
/// or the relative path under the grep root.
///
/// A leading `**/` is treated as "any depth": `**/*.py` matches both
/// `main.py` (depth 0) and `src/main.py` (depth 1+). The bare pattern
/// `**` matches everything.
pub(super) fn glob_match(pattern: &str, path: &str) -> bool {
    if pattern == "**" {
        return true;
    }
    if let Some(rest) = pattern.strip_prefix("**/") {
        // `**/foo` matches at any depth. Try the basename first
        // (covers depth 0, e.g. `**/*.py` against `main.py`), then
        // fall back to the full path (covers nested cases).
        let base = path.rsplit('/').next().unwrap_or(path);
        if glob_match_simple(rest, base) {
            return true;
        }
        return glob_match_simple(rest, path);
    }
    glob_match_simple(pattern, path)
}

fn glob_match_simple(pattern: &str, path: &str) -> bool {
    let p = pattern.as_bytes();
    let t = path.as_bytes();
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;
    while ti < t.len() {
        let pc = p.get(pi).copied();
        let tc = t[ti];
        match pc {
            Some(b'*') => {
                star_pi = Some(pi);
                star_ti = ti;
                pi += 1;
            }
            Some(b'?') if tc != b'/' => {
                pi += 1;
                ti += 1;
            }
            Some(c) if c == tc => {
                pi += 1;
                ti += 1;
            }
            _ => {
                if let Some(sp) = star_pi {
                    if t[star_ti] == b'/' {
                        return false;
                    }
                    pi = sp + 1;
                    star_ti += 1;
                    ti = star_ti;
                } else {
                    return false;
                }
            }
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// Peek up to 8 KiB and check for null bytes — the classic
/// binary-file heuristic. Returns `true` if the file looks binary and
/// should be skipped by grep.
pub(super) fn looks_binary(path: &Path) -> bool {
    let Ok(mut f) = open_regular(path, 0) else {
        return false;
    };
    let mut buf = [0u8; 8192];
    let n = f.read(&mut buf).unwrap_or(0);
    buf[..n].contains(&0)
}

/// A sed replacement, read once by the rules of `Captures::expand`
/// (regex-automata's `interpolate::string`): `$$` is a `$`; `$name` takes
/// the longest run of `[0-9A-Za-z_]`, and `${name}` all up to the `}`; a
/// name that is a number is a group index; any other `$` stays text. So the
/// size of each expansion is known before it is made.
pub(super) struct Template {
    raw: String,
    expand: bool,
    /// The bytes that are text, `$$` counted as one.
    text: usize,
    /// The group of each reference that names one.
    groups: Vec<usize>,
}

impl Template {
    /// `raw` as it is: literal mode.
    pub(super) fn literal(raw: &str) -> Self {
        Template {
            raw: raw.to_string(),
            expand: false,
            text: raw.len(),
            groups: Vec::new(),
        }
    }

    /// `raw` with references to the groups of `re`.
    pub(super) fn parse(raw: &str, re: &regex::Regex) -> Self {
        let names: std::collections::HashMap<&str, usize> = re
            .capture_names()
            .enumerate()
            .filter_map(|(i, name)| Some((name?, i)))
            .collect();
        let (mut text, mut groups) = (0, Vec::new());
        let mut rest = raw.as_bytes();
        while let Some(i) = rest.iter().position(|&b| b == b'$') {
            text += i;
            rest = &rest[i..];
            if rest.get(1) == Some(&b'$') {
                text += 1;
                rest = &rest[2..];
                continue;
            }
            match reference(rest) {
                Some((name, end)) => {
                    groups.extend(match name.parse::<usize>() {
                        Ok(index) => Some(index),
                        Err(_) => names.get(name).copied(),
                    });
                    rest = &rest[end..];
                }
                None => {
                    text += 1;
                    rest = &rest[1..];
                }
            }
        }
        Template {
            raw: raw.to_string(),
            expand: true,
            text: text + rest.len(),
            groups,
        }
    }

    /// The exact size of the expansion for `caps`.
    pub(super) fn size(&self, caps: &regex::Captures) -> usize {
        self.groups.iter().fold(self.text, |n, &g| {
            n.saturating_add(caps.get(g).map_or(0, |m| m.len()))
        })
    }

    fn write(&self, caps: &regex::Captures, out: &mut String) {
        if self.expand {
            caps.expand(&self.raw, out);
        } else {
            out.push_str(&self.raw);
        }
    }
}

/// The reference that starts `rep` (at its `$`): the name and where it ends.
fn reference(rep: &[u8]) -> Option<(&str, usize)> {
    if rep.len() <= 1 {
        return None;
    }
    if rep[1] == b'{' {
        let close = 2 + rep[2..].iter().position(|&b| b == b'}')?;
        return Some((std::str::from_utf8(&rep[2..close]).ok()?, close + 1));
    }
    let end = 1 + rep[1..]
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
        .count();
    (end > 1).then(|| (std::str::from_utf8(&rep[1..end]).expect("ASCII"), end))
}

/// `line` with each match of `re` replaced by `template` (only the first
/// with `first_only`), and the count; `None` when the result would pass
/// `budget` bytes. Each expansion is sized before it is made.
pub(super) fn replace_line(
    re: &regex::Regex,
    line: &str,
    template: &Template,
    first_only: bool,
    budget: usize,
) -> Option<(String, u64)> {
    let mut out = String::new();
    let (mut last, mut n) = (0, 0u64);
    for caps in re.captures_iter(line) {
        let whole = caps.get(0).expect("group 0 is the match");
        out.push_str(&line[last..whole.start()]);
        if out.len().saturating_add(template.size(&caps)) > budget {
            return None;
        }
        template.write(&caps, &mut out);
        last = whole.end();
        n += 1;
        if first_only {
            break;
        }
    }
    out.push_str(&line[last..]);
    (out.len() <= budget).then_some((out, n))
}

/// Case-sensitive literal replace: a byte search, with no regex to build.
/// Returns `(new_line, replacement_count)`, or `None` when the result would
/// pass `budget` bytes.
fn literal_replace_line(
    line: &str,
    needle: &str,
    replacement: &str,
    first_only: bool,
    budget: usize,
) -> Option<(String, u64)> {
    if line.is_empty() || needle.is_empty() {
        return (line.len() <= budget).then(|| (line.to_string(), 0));
    }
    // Same-byte-length needle and haystack (both `line`), so the byte walk
    // is sound.
    let mut out = String::with_capacity(line.len().min(budget));
    let mut n = 0u64;
    let mut i = 0usize;
    let bytes = line.as_bytes();
    let needle_bytes = needle.as_bytes();
    while i < line.len() {
        if i + needle_bytes.len() <= bytes.len()
            && &bytes[i..i + needle_bytes.len()] == needle_bytes
        {
            if out.len() + replacement.len() > budget {
                return None;
            }
            out.push_str(replacement);
            i += needle_bytes.len();
            n += 1;
            if first_only {
                out.push_str(&line[i..]);
                break;
            }
        } else {
            // Advance by one char boundary.
            let next = line[i..]
                .char_indices()
                .nth(1)
                .map(|(b, _)| i + b)
                .unwrap_or(line.len());
            out.push_str(&line[i..next]);
            i = next;
        }
    }
    (out.len() <= budget).then_some((out, n))
}

// ──────────────────────────────────────────────────────────────────────────────
// Public handlers
// ──────────────────────────────────────────────────────────────────────────────

/// List the immediate children of a directory.
///
/// Errors:
/// - `S211` — path does not exist.
/// - `S212` — path exists but is not a directory.
/// - `S216` — I/O error reading the directory.
pub fn ls(path: String) -> FsCallResult {
    let p = Path::new(&path);
    let md = match p.symlink_metadata() {
        Ok(m) => m,
        Err(e) => return Err(FsError::from_io(&path, e)),
    };
    if !md.is_dir() {
        return Err(FsError::new("S212", format!("not a directory: {path}")));
    }
    let rd = match std::fs::read_dir(p) {
        Ok(r) => r,
        Err(e) => return Err(FsError::from_io(&path, e)),
    };
    let mut entries = Vec::new();
    for entry in rd {
        let ent = match entry {
            Ok(e) => e,
            Err(_) => continue, // raced — skip
        };
        let name = ent.file_name().to_string_lossy().into_owned();
        let md = match ent.path().symlink_metadata() {
            Ok(m) => m,
            Err(_) => continue, // raced — skip
        };
        entries.push(entry_from_metadata(name, &ent.path(), &md));
    }
    Ok(FsResult::Ls { entries })
}

/// Stat a single path. Reports the path itself (not its symlink target).
///
/// Errors:
/// - `S211` — path does not exist.
/// - `S216` — I/O error.
pub fn stat(path: String) -> FsCallResult {
    let p = Path::new(&path);
    let md = match p.symlink_metadata() {
        Ok(m) => m,
        Err(e) => return Err(FsError::from_io(&path, e)),
    };
    let name = p
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    Ok(FsResult::Stat(entry_from_metadata(name, p, &md)))
}

/// Create a directory.
///
/// - `parents=true` → `mkdir -p` semantics; existing path is OK.
/// - `parents=false` → fail with `S213` if path already exists;
///   fail with `S211` if the parent does not exist.
///
/// Errors:
/// - `S210` — `mode` is not valid octal.
/// - `S211` — parent dir missing (`parents=false`).
/// - `S213` — path already exists (`parents=false`).
/// - `S215` / `S216` — permission / I/O error.
pub fn mkdir(path: String, mode: String, parents: bool) -> FsCallResult {
    let bits = parse_mode(&mode)?;
    let p = Path::new(&path);

    if p.exists() {
        if parents {
            return Ok(FsResult::Mkdir { created: false });
        }
        return Err(FsError::new("S213", format!("path already exists: {path}")));
    }

    let result = if parents {
        std::fs::create_dir_all(p)
    } else {
        std::fs::create_dir(p)
    };
    result.map_err(|e| FsError::from_io(&path, e))?;

    let perms = std::fs::Permissions::from_mode(bits);
    std::fs::set_permissions(p, perms).map_err(|e| FsError::from_io(&path, e))?;

    Ok(FsResult::Mkdir { created: true })
}

/// Remove a file or directory.
///
/// - For a directory: `recursive=false` requires it to be empty
///   (returns `S214` otherwise); `recursive=true` removes the entire
///   tree.
/// - For a file or symlink: always uses `remove_file` (one operation,
///   no recursion flag needed).
///
/// Errors:
/// - `S211` — path does not exist.
/// - `S214` — directory not empty and `recursive=false`.
/// - `S215` / `S216` — permission / I/O error.
pub fn rm(path: String, recursive: bool) -> FsCallResult {
    let p = Path::new(&path);
    let md = match p.symlink_metadata() {
        Ok(m) => m,
        Err(e) => return Err(FsError::from_io(&path, e)),
    };

    if md.is_dir() && !md.file_type().is_symlink() {
        if recursive {
            std::fs::remove_dir_all(p).map_err(|e| FsError::from_io(&path, e))?;
        } else {
            // Check emptiness first so we return S214 with a clean
            // message rather than the generic ENOTEMPTY io error.
            let mut rd = std::fs::read_dir(p).map_err(|e| FsError::from_io(&path, e))?;
            if rd.next().is_some() {
                return Err(FsError::new("S214", format!("directory not empty: {path}")));
            }
            std::fs::remove_dir(p).map_err(|e| FsError::from_io(&path, e))?;
        }
    } else {
        // Regular file, symlink (including to a dir), or special file.
        std::fs::remove_file(p).map_err(|e| FsError::from_io(&path, e))?;
    }
    Ok(FsResult::Rm { removed: true })
}

/// Change mode (and optionally ownership) of a path.
///
/// - `recursive=true` → walks the entire tree via `walkdir`; the root
///   entry itself counts in the returned `updated` tally. Symlinks
///   inside the tree are skipped, as `chmod -R` does.
/// - `uid` / `gid` of `None` means "do not change that field".
///
/// Errors:
/// - `S210` — `mode` is not valid octal.
/// - `S211` — path does not exist.
/// - `S215` / `S216` — permission / I/O error.
pub fn chmod(
    path: String,
    mode: String,
    uid: Option<u32>,
    gid: Option<u32>,
    recursive: bool,
) -> FsCallResult {
    use std::os::unix::fs::chown;

    let bits = parse_mode(&mode)?;
    let p = Path::new(&path);

    if !p.exists() {
        return Err(FsError::new("S211", format!("path not found: {path}")));
    }

    let apply = |target: &Path| -> Result<(), FsError> {
        let perms = std::fs::Permissions::from_mode(bits);
        std::fs::set_permissions(target, perms)
            .map_err(|e| FsError::from_io(&target.to_string_lossy(), e))?;
        if uid.is_some() || gid.is_some() {
            chown(target, uid, gid).map_err(|e| FsError::from_io(&target.to_string_lossy(), e))?;
        }
        Ok(())
    };

    let mut updated: u64 = 0;
    if recursive {
        for entry in walkdir::WalkDir::new(p)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            // chmod and chown follow links: a link inside the tree would
            // change its target. The root follows, as without `recursive`.
            if entry.depth() > 0 && entry.path_is_symlink() {
                continue;
            }
            apply(entry.path())?;
            updated += 1;
        }
    } else {
        apply(p)?;
        updated = 1;
    }
    Ok(FsResult::Chmod { updated })
}

/// Rename / move a path.
///
/// - `overwrite=false` → fail with `S213` if `dst` already exists.
/// - `overwrite=true` → atomically replace `dst` on same-fs moves;
///   copy+unlink on cross-fs moves.
///
/// Errors:
/// - `S211` — `src` does not exist.
/// - `S213` — `dst` exists and `overwrite=false`.
/// - `S215` / `S216` — permission / I/O error.
pub fn mv(src: String, dst: String, overwrite: bool) -> FsCallResult {
    let src_p = Path::new(&src);
    let dst_p = Path::new(&dst);

    if !src_p.exists() {
        return Err(FsError::new("S211", format!("src not found: {src}")));
    }
    // Fast path only: a dst created after this check is caught by the
    // no-replace rename below.
    if dst_p.exists() && !overwrite {
        return Err(FsError::new("S213", format!("dst already exists: {dst}")));
    }
    let rename = |from: &Path, to: &Path| {
        if overwrite {
            std::fs::rename(from, to)
        } else {
            rename_noreplace(from, to)
        }
    };

    match rename(src_p, dst_p) {
        Ok(()) => Ok(FsResult::Mv { moved: true }),
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            // Cross-fs: copy to temp sibling of dst, then rename. A symlink
            // is recreated, not followed (read_link fails on anything else).
            let tmp = temp_sibling(dst_p);
            match std::fs::read_link(src_p) {
                Ok(target) => std::os::unix::fs::symlink(target, &tmp),
                Err(_) => copy_file(src_p, &tmp),
            }
            .map_err(|e| FsError::from_io(&dst, e))?;
            if let Err(e) = rename(&tmp, dst_p) {
                let _ = std::fs::remove_file(&tmp);
                return Err(FsError::from_io(&dst, e));
            }
            std::fs::remove_file(src_p).map_err(|e| FsError::from_io(&src, e))?;
            Ok(FsResult::Mv { moved: true })
        }
        Err(e) => Err(FsError::from_io(&dst, e)),
    }
}

/// Search files for lines matching `pattern` (a Rust regex).
///
/// - `recursive=true` walks the tree; `false` requires `path` to be a
///   regular file.
/// - `include_glob` / `exclude_glob` filter by filename suffix.
/// - Stops after `max_matches` hits (sets `truncated=true`).
/// - Lines longer than `max_line_bytes` are truncated with `…`.
/// - Binary files (NUL in first 8 KiB) are silently skipped, and so are
///   lines longer than [`GREP_MAX_LINE`]. Only regular files are read.
///
/// Errors:
/// - `S211` — path does not exist.
/// - `S217` — `pattern` is not a valid regex.
#[allow(clippy::too_many_arguments)]
pub fn grep(
    path: String,
    pattern: String,
    recursive: bool,
    ignore_case: bool,
    include_glob: Vec<String>,
    exclude_glob: Vec<String>,
    max_matches: u64,
    max_line_bytes: u64,
) -> FsCallResult {
    let root = Path::new(&path);
    let md = match root.symlink_metadata() {
        Ok(m) => m,
        Err(e) => return Err(FsError::from_io(&path, e)),
    };

    let re = regex::RegexBuilder::new(&pattern)
        .case_insensitive(ignore_case)
        .build()
        .map_err(|e| FsError::new("S217", format!("bad regex: {e}")))?;

    let max_matches_usize = max_matches as usize;
    let max_line_usize = max_line_bytes as usize;

    let mut out: Vec<FsMatch> = Vec::new();
    let mut truncated = false;

    let should_scan = |rel: &str| -> bool {
        if !include_glob.is_empty() && !include_glob.iter().any(|g| glob_matches_path(g, rel)) {
            return false;
        }
        if exclude_glob.iter().any(|g| glob_matches_path(g, rel)) {
            return false;
        }
        true
    };

    // Returns Ok(true) when this scan filled `out` to `max_matches_usize`
    // and the caller should stop walking. Closure mutably borrows `out`
    // only — `truncated` is decided by the caller from the return value
    // so the post-call `if truncated` read doesn't conflict with the
    // closure's lingering capture.
    let mut scan = |file_path: &Path| -> Result<bool, FsError> {
        if looks_binary(file_path) {
            return Ok(false);
        }
        let f = open_regular(file_path, 0)
            .map_err(|e| FsError::from_io(&file_path.to_string_lossy(), e))?;
        let mut reader = std::io::BufReader::new(f);
        for idx in 0u64.. {
            // A line without its `\n` or `\r\n`, as `BufRead::lines` gives it;
            // the limit counts neither. A read error ends the file.
            let mut buf = Vec::new();
            match (&mut reader)
                .take(GREP_MAX_LINE as u64 + 2)
                .read_until(b'\n', &mut buf)
            {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let ended = buf.last() == Some(&b'\n');
            if ended {
                buf.pop();
                if buf.last() == Some(&b'\r') {
                    buf.pop();
                }
            }
            if buf.len() > GREP_MAX_LINE {
                // The read stopped inside the line: skip its rest.
                if !ended && reader.skip_until(b'\n').is_err() {
                    break;
                }
                continue;
            }
            let Ok(mut line) = String::from_utf8(buf) else {
                continue; // non-UTF-8 line — skip
            };
            if re.is_match(&line) {
                if max_line_usize > 0 && line.len() > max_line_usize {
                    // String::truncate panics on a non-char-boundary index.
                    // Floor max_line_usize to the nearest boundary so a
                    // multi-byte UTF-8 codepoint straddling the cut doesn't
                    // crash the per-op thread (terminal frame would never
                    // ship and the host call would hang to outer timeout).
                    let cut = (0..=max_line_usize)
                        .rev()
                        .find(|&i| line.is_char_boundary(i))
                        .unwrap_or(0);
                    line.truncate(cut);
                    line.push('…');
                }
                out.push(FsMatch {
                    path: file_path.to_string_lossy().into_owned(),
                    line: idx + 1,
                    content: line,
                });
                if max_matches_usize > 0 && out.len() >= max_matches_usize {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    };

    if md.is_dir() {
        if !recursive {
            return Err(FsError::new(
                "S210",
                "recursive=false on a directory is unsupported; \
                 pass a file path or set recursive=true",
            ));
        }
        for entry in walkdir::WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
        {
            let rel = entry
                .path()
                .strip_prefix(root)
                .unwrap_or(entry.path())
                .to_string_lossy()
                .into_owned();
            if !should_scan(&rel) {
                continue;
            }
            if scan(entry.path())? {
                truncated = true;
                break;
            }
        }
    } else {
        // Single-file grep — include/exclude globs still apply to the
        // filename so the caller can pre-filter a list.
        let rel = root
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if should_scan(&rel) && scan(root)? {
            truncated = true;
        }
    }

    Ok(FsResult::Grep {
        matches: out,
        truncated,
    })
}

/// Walk `root` and collect every regular-file path that survives
/// `include_glob` / `exclude_glob` filtering. Mirrors the grep walker:
/// `walkdir::WalkDir` with `follow_links(false)` and gitignore-style
/// glob matching against the path **relative to `root`**.
///
/// `root` may be a regular file (returns a single-element list after
/// glob-filtering by basename), a directory (walks it), or a symlink
/// (resolved via `std::fs::metadata`: link-to-file → single-element,
/// link-to-dir → walk the link as if it were the directory using
/// `follow_links(true)` for that one entry-point so `walkdir` will
/// descend into the target).
///
/// Caller is expected to have already validated that `root` exists; a
/// broken symlink here yields an empty result rather than an error
/// (it would have been caught upstream by the metadata probe).
fn collect_files_to_sed(
    root: &Path,
    recursive: bool,
    include_glob: &[String],
    exclude_glob: &[String],
) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let lmd = match root.symlink_metadata() {
        Ok(m) => m,
        Err(_) => return out,
    };

    let passes = |rel: &str| -> bool {
        if !include_glob.is_empty() && !include_glob.iter().any(|g| glob_matches_path(g, rel)) {
            return false;
        }
        if exclude_glob.iter().any(|g| glob_matches_path(g, rel)) {
            return false;
        }
        true
    };

    // Resolve "what is `root` really?" — for a symlink we have to follow
    // it to know whether the caller meant "rewrite this one file" or
    // "walk this directory." `is_symlink()` alone can't tell.
    //
    // - regular file (or symlink → file)  → single-file branch
    // - directory (or symlink → dir)      → walker branch
    // - broken symlink / metadata error   → empty (upstream already
    //   validated existence; treat as nothing-to-do)
    let target_is_dir = if lmd.file_type().is_symlink() {
        match std::fs::metadata(root) {
            Ok(m) => m.is_dir(),
            Err(_) => return out,
        }
    } else {
        lmd.is_dir()
    };

    if !target_is_dir {
        let rel = root
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if passes(&rel) {
            out.push(root.to_path_buf());
        }
        return out;
    }

    // Walker branch. `follow_links` only matters for the *root* entry
    // — we still don't want to follow links discovered mid-walk
    // because they could point outside the tree (mirrors grep's
    // policy). When `root` itself is a symlink-to-dir we'd need
    // `follow_links(true)` so walkdir descends into it; resolve to the
    // canonical target instead, which keeps the inner-walk policy
    // (no-follow) intact.
    let resolved_root: std::path::PathBuf = if lmd.file_type().is_symlink() {
        match std::fs::canonicalize(root) {
            Ok(p) => p,
            Err(_) => return out,
        }
    } else {
        root.to_path_buf()
    };

    let walker = walkdir::WalkDir::new(&resolved_root).follow_links(false);
    let walker = if recursive {
        walker
    } else {
        walker.max_depth(1)
    };
    for entry in walker
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
    {
        let rel = entry
            .path()
            .strip_prefix(&resolved_root)
            .unwrap_or(entry.path())
            .to_string_lossy()
            .into_owned();
        if passes(&rel) {
            out.push(entry.path().to_path_buf());
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    /// Runs on each path after sed reads it: a test changes the path there.
    pub(super) static SED_AFTER_READ: std::cell::Cell<Option<fn(&Path)>> =
        const { std::cell::Cell::new(None) };
}

/// Apply a find-and-replace, atomically, to either an explicit list of
/// files (`files`) or every file under `path` that matches the glob
/// filters.
///
/// Caller must supply **exactly one** of `files` (non-empty) or `path`
/// (a directory, a single file, or a symlink to either) — both/neither
/// returns `S210`. The path-form mirrors grep's walker: `walkdir` with
/// `follow_links=false`, gitignore-style glob filtering relative to
/// `path`. Symlink-to-dir is resolved via `canonicalize` so the walker
/// descends into the target.
///
/// `recursive=false` on a directory `path` is rejected with `S210`,
/// matching grep. Use `files: [...]` or `recursive=true` (with a
/// tighter glob) instead.
///
/// - `regex=true` → treat `pattern` as a Rust regex with `$N` / `$name`
///   capture references in `replacement`.
/// - `regex=false` → literal string match.
/// - `first_only=true` → replace only the first match per line.
/// - Each line is matched without its terminator (`\n` or `\r\n`), as
///   grep reads it, so `$` anchors before a CRLF and `\s+$` keeps it; a
///   pattern can never match the terminator, the CR of a CRLF included.
/// - Per-file failures are isolated; the handler continues to the next
///   file and reports `success=false` in that entry's result. A file that
///   is not regular, or whose text or result is larger than
///   [`SED_MAX_BYTES`], is such a failure.
/// - Writes are atomic: content goes to a temp sibling and is renamed
///   over the original only on success. A file without a match is not
///   rewritten.
///
/// Returns `Err` for: bad regex (S217), empty literal pattern (S210),
/// missing `path` form root (S211), invalid input form (S210), or
/// `recursive=false` on a directory (S210). Per-file I/O errors
/// surface in `FsSedFileResult.success`.
#[allow(clippy::too_many_arguments)]
pub fn sed(
    files: Vec<String>,
    path: Option<String>,
    recursive: bool,
    include_glob: Vec<String>,
    exclude_glob: Vec<String>,
    pattern: String,
    replacement: String,
    regex_mode: bool,
    first_only: bool,
    ignore_case: bool,
) -> FsCallResult {
    // Discriminate between the two input forms. We treat an empty
    // `files` vec as "not the files form" so old guests that send only
    // `files` still parse, and new callers can use `path`. Exactly one
    // form must be present.
    let files = match (files.is_empty(), path.as_ref()) {
        (false, None) => files,
        (true, Some(root)) => {
            // Path-form: walk and filter.
            let root_path = Path::new(root);
            // Surface a missing-root error up front so the caller can
            // distinguish it from the "no files matched" case below.
            // We use the symlink-following metadata here so a broken
            // symlink (which only `metadata` notices) also surfaces
            // S211 — same as grep's behaviour on a missing root.
            let _ = root_path
                .symlink_metadata()
                .map_err(|e| FsError::from_io(root, e))?;
            // Resolve target type so we can mirror grep's
            // `recursive=false` rejection on directories. Symlinks
            // here are followed because the caller's intent is "what
            // does this path point at?", not "what is this link".
            let target_is_dir = match std::fs::metadata(root_path) {
                Ok(m) => m.is_dir(),
                Err(e) => return Err(FsError::from_io(root, e)),
            };
            if target_is_dir && !recursive {
                // Mirror grep's policy verbatim. Sed used to silently
                // walk depth-1 here; that diverged from grep without
                // good reason. Realign: callers asking for a depth-1
                // sweep can pass `files: [...]` after enumerating, or
                // pass `recursive: true` with a tighter `include_glob`.
                return Err(FsError::new(
                    "S210",
                    "recursive=false on a directory is unsupported; \
                     pass a file path or set recursive=true",
                ));
            }
            let collected =
                collect_files_to_sed(root_path, recursive, &include_glob, &exclude_glob);
            collected
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        }
        (false, Some(_)) => {
            return Err(FsError::new(
                "S210",
                "sed: provide exactly one of `files` or `path`, not both",
            ));
        }
        (true, None) => {
            return Err(FsError::new(
                "S210",
                "sed: must provide exactly one of `files` or `path`",
            ));
        }
    };

    // Compile the matcher and read the replacement once; a bad pattern
    // aborts the whole call. A case-insensitive literal goes through the
    // regex engine with `(?i)` and the escaped pattern: hand-rolling case
    // fold over UTF-8 is unsound, since `to_lowercase()` does not keep byte
    // lengths (`'İ'` U+0130 becomes `"i\u{0307}"`, 2 bytes to 3). A
    // case-sensitive literal stays a byte search.
    let matcher: Option<regex::Regex> = if regex_mode {
        Some(
            regex::RegexBuilder::new(&pattern)
                .case_insensitive(ignore_case)
                .build()
                .map_err(|e| FsError::new("S217", format!("bad regex: {e}")))?,
        )
    } else if pattern.is_empty() {
        return Err(FsError::new("S210", "pattern is empty"));
    } else if ignore_case {
        Some(
            regex::RegexBuilder::new(&regex::escape(&pattern))
                .case_insensitive(true)
                .build()
                .map_err(|e| FsError::new("S217", format!("bad pattern: {e}")))?,
        )
    } else {
        None
    };
    let template = match &matcher {
        Some(re) if regex_mode => Template::parse(&replacement, re),
        _ => Template::literal(&replacement),
    };

    let mut results: Vec<FsSedFileResult> = Vec::with_capacity(files.len());
    let mut total: u64 = 0;

    for file in files {
        let p = Path::new(&file);
        // The owner and mode of the file read, not of the path later.
        let read = open_regular(p, 0).and_then(|f| {
            let md = f.metadata()?;
            Ok((read_text(f, SED_MAX_BYTES)?, md))
        });
        let (original, original_md) = match read {
            Ok(read) => read,
            Err(e) => {
                results.push(FsSedFileResult {
                    path: file.clone(),
                    replacements: 0,
                    success: false,
                    error: Some(format!("{e}")),
                });
                continue;
            }
        };
        #[cfg(test)]
        if let Some(hook) = SED_AFTER_READ.get() {
            hook(p);
        }

        let mut replacements: u64 = 0;
        let mut output = String::with_capacity(original.len());
        let mut too_large = false;

        for full_line in original.split_inclusive('\n') {
            // Match the line without its terminator, as grep's `lines()` does.
            let line = full_line
                .strip_suffix("\r\n")
                .or_else(|| full_line.strip_suffix('\n'))
                .unwrap_or(full_line);
            let budget = (SED_MAX_BYTES as usize).saturating_sub(output.len());
            let replaced = match &matcher {
                Some(re) => replace_line(re, line, &template, first_only, budget),
                None => literal_replace_line(line, &pattern, &replacement, first_only, budget),
            };
            let Some((new_line, n)) = replaced else {
                too_large = true;
                break;
            };
            replacements += n;
            output.push_str(&new_line);
            output.push_str(&full_line[line.len()..]);
        }

        if too_large || output.len() as u64 > SED_MAX_BYTES {
            results.push(FsSedFileResult {
                path: file,
                replacements: 0,
                success: false,
                error: Some(format!("the result is larger than {SED_MAX_BYTES} bytes")),
            });
            continue;
        }
        if replacements == 0 {
            results.push(FsSedFileResult {
                path: file,
                replacements: 0,
                success: true,
                error: None,
            });
            continue;
        }

        // Atomic write-to-temp + rename. On any failure we report
        // per-file failure and leave the original intact.
        let tmp = temp_sibling(p);
        let write_result: Result<(), std::io::Error> = (|| {
            // Private until complete, like an upload's temp file.
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(output.as_bytes())?;
            take_owner_and_mode(&f, original_md.uid(), original_md.gid(), original_md.mode())?;
            drop(f);
            std::fs::rename(&tmp, p)?;
            Ok(())
        })();

        match write_result {
            Ok(()) => {
                total += replacements;
                results.push(FsSedFileResult {
                    path: file,
                    replacements,
                    success: true,
                    error: None,
                });
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                results.push(FsSedFileResult {
                    path: file,
                    replacements: 0,
                    success: false,
                    error: Some(format!("{e}")),
                });
            }
        }
    }

    Ok(FsResult::Sed {
        results,
        total_replacements: total,
    })
}
