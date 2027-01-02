//! Remember the start before the upload. A worker killed during startup
//! cannot rely on scrcpy having opened its sockets or removed the file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use iii_device_control::android::scrcpy::Start;
use tokio::fs;
use tokio::time::timeout;

use crate::adb::Adb;

const FAILED: &str = "could not clean up the previous video server";

pub(super) fn note(root: &Path, udid: &str) -> PathBuf {
    root.join("video").join(format!("{udid}.scid"))
}

pub(super) async fn remember(path: &Path, start: &Start) -> Result<(), String> {
    let dir = path.parent().ok_or(FAILED)?;
    fs::create_dir_all(dir).await.map_err(|_| FAILED)?;
    let file = tempfile::NamedTempFile::new_in(dir).map_err(|_| FAILED)?;
    std::fs::write(file.path(), start.mark()).map_err(|_| FAILED)?;
    file.persist(path).map_err(|_| FAILED)?;
    Ok(())
}

pub(super) async fn clear(path: &Path, adb: &Adb, port: u16) -> Result<(), String> {
    let mark = match fs::read_to_string(path).await {
        Ok(mark) => mark,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(FAILED.into()),
    };
    let id = mark.strip_prefix("scid=").ok_or(FAILED)?;
    let start = Start::new(u32::from_str_radix(id, 16).map_err(|_| FAILED)?);
    if start.mark() != mark {
        return Err(FAILED.into());
    }
    // The class, the recorded start and the jar must all be ours.
    let file = start.file();
    let line = format!(
        "for p in /proc/[0-9]*; do \
         tr '\\000' '\\n' < \"$p/cmdline\" 2>/dev/null | grep -Fxq 'com.genymobile.scrcpy.Server' || continue; \
         tr '\\000' '\\n' < \"$p/cmdline\" 2>/dev/null | grep -Fxq '{mark}' || continue; \
         tr '\\000' '\\n' < \"$p/environ\" 2>/dev/null | grep -Fxq 'CLASSPATH={file}' || continue; \
         kill -TERM \"${{p##*/}}\" 2>/dev/null || exit 1; done; rm -f {file}"
    );
    timeout(
        Duration::from_secs(3),
        super::guard::query(adb, port, &line),
    )
    .await
    .map_err(|_| FAILED)?
    .map_err(|_| FAILED)?;
    fs::remove_file(path).await.map_err(|_| FAILED.into())
}
