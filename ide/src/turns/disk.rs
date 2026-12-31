//! A file that an undo puts back: all at once, as what it was. A link comes back as a
//! link, a script that ran runs again.

use std::path::{Path, PathBuf};

use crate::code::functions::create_file::content_revision;

const LINK: u32 = 0o120000;

/// `body` at `path`, in the place of what is there: a link there is replaced, never
/// written through. `mode` is git's (`100755` runs, `120000` is a link), None where
/// nobody kept it: then the file stays as open as it is.
pub async fn replace(path: &str, body: &[u8], mode: Option<u32>) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("create parent failed: {e}"))?;
    }
    // A name of its own, so nobody else's file is there, and a short one: a name can be as
    // long as the disk takes already.
    let tmp = format!(".iii-revert.{}.tmp", uuid::Uuid::new_v4().simple());
    let tmp = Path::new(path).with_file_name(tmp);
    let tmp = tmp.to_string_lossy().into_owned();
    let outcome = match write(&tmp, body, mode, path).await {
        Ok(())
            if tokio::fs::symlink_metadata(path)
                .await
                .is_ok_and(|m| m.is_dir()) =>
        {
            // Only an empty one goes.
            match tokio::fs::remove_dir(path).await {
                Ok(()) => tokio::fs::rename(&tmp, path)
                    .await
                    .map_err(|e| format!("replace failed: {e}")),
                Err(e) => Err(format!("a folder is there now: {e}")),
            }
        }
        Ok(()) => tokio::fs::rename(&tmp, path)
            .await
            .map_err(|e| format!("replace failed: {e}")),
        Err(e) => Err(format!("write failed: {e}")),
    };
    if outcome.is_err() {
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    outcome
}

/// When an undo comes to `path`: what is a link first, folders last.
pub async fn turn_to_undo(path: &str) -> u8 {
    match tokio::fs::symlink_metadata(path).await {
        Ok(meta) if meta.is_symlink() => 0,
        Ok(meta) if meta.is_dir() => 2,
        _ => 1,
    }
}

/// When the link at `path` came to be there, unix ms; None where there is no link.
pub async fn link_made_at(path: &Path) -> Option<u64> {
    let meta = tokio::fs::symlink_metadata(path).await.ok()?;
    if !meta.is_symlink() {
        return None;
    }
    // Not the time it was changed, which a copy keeps.
    #[cfg(unix)]
    let ms = {
        use std::os::unix::fs::MetadataExt;
        meta.ctime() * 1_000 + meta.ctime_nsec() / 1_000_000
    };
    #[cfg(not(unix))]
    let ms = {
        let made = meta.created().ok()?;
        made.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64
    };
    Some(ms.max(0) as u64)
}

/// What is at `path` itself: whether it is a link, and its revision, a link's of where it
/// leads. A file can hold the same as a link, and is something else.
pub async fn held(path: &str) -> Option<(bool, String)> {
    let path = path.to_string();
    let held = tokio::task::spawn_blocking(move || held_now(&path)).await;
    held.ok().flatten()
}

/// [`held`], for a thread that may wait.
pub fn held_now(path: &str) -> Option<(bool, String)> {
    let (is_link, body) = match std::fs::read_link(path) {
        Ok(to) => (true, link_body(&to)),
        Err(_) => (false, std::fs::read(path).ok()?),
    };
    Some((is_link, content_revision(&body)))
}

/// Where a link leads, as git keeps it.
fn link_body(to: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        to.as_os_str().as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        to.to_string_lossy().into_owned().into_bytes()
    }
}

/// Where a link at `path` leads that git keeps as `body` ([`link_body`]).
pub fn led_to(path: &Path, body: &[u8]) -> PathBuf {
    #[cfg(unix)]
    let to = {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(body)).to_path_buf()
    };
    #[cfg(not(unix))]
    let to = PathBuf::from(String::from_utf8_lossy(body).into_owned());
    path.parent().unwrap_or(path).join(to)
}

/// What a reader finds at `to` once what is at `path` lies there: a link leads somewhere
/// else from another folder.
pub fn read_as_if_at(to: &Path, path: &Path) -> std::io::Result<Vec<u8>> {
    match std::fs::read_link(path) {
        Ok(link) => std::fs::read(to.parent().unwrap_or(to).join(link)),
        Err(_) => std::fs::read(path),
    }
}

/// The file at `path` runs again, or doesn't any more, and is else as it is.
pub async fn set_runs(path: &str, mode: u32) -> Result<(), String> {
    let meta = tokio::fs::symlink_metadata(path).await;
    let meta = meta.map_err(|e| format!("stat failed: {e}"))?;
    if !meta.is_file() {
        return Err("it is no file any more".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = meta.permissions();
        permissions.set_mode(git_bits(permissions.mode() & 0o7777, mode));
        tokio::fs::set_permissions(path, permissions)
            .await
            .map_err(|e| format!("setting the permission failed: {e}"))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

/// `open` with git's word on whether it runs: whoever may read it may run it.
#[cfg(unix)]
fn git_bits(open: u32, mode: u32) -> u32 {
    match mode & 0o111 {
        0 => open & !0o111,
        _ => open | ((open & 0o444) >> 2),
    }
}

#[cfg(unix)]
async fn write(tmp: &str, body: &[u8], mode: Option<u32>, path: &str) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use tokio::io::AsyncWriteExt;
    if mode == Some(LINK) {
        return tokio::fs::symlink(std::ffi::OsStr::from_bytes(body), tmp).await;
    }
    let there = match tokio::fs::symlink_metadata(path).await {
        Ok(meta) if meta.is_file() => Some(meta.mode() & 0o7777),
        _ => None,
    };
    let bits = |open: u32| mode.map_or(open, |mode| git_bits(open, mode));
    // Nobody else reads it before it is as open as it should be.
    let first = there.map_or_else(|| bits(0o666), |_| 0o600);
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true).mode(first);
    let mut file = options.open(tmp).await?;
    file.write_all(body).await?;
    file.flush().await?;
    match there {
        Some(open) => {
            let permissions = std::fs::Permissions::from_mode(bits(open));
            tokio::fs::set_permissions(tmp, permissions).await
        }
        None => Ok(()),
    }
}

#[cfg(not(unix))]
async fn write(tmp: &str, body: &[u8], mode: Option<u32>, _path: &str) -> std::io::Result<()> {
    if mode == Some(LINK) {
        return Err(std::io::Error::other("a link can't be made here"));
    }
    tokio::fs::write(tmp, body).await
}
