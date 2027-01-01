//! One read of each file a stream start uses, including a trust card it opens.

use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const MIB: u64 = 1024 * 1024;

pub(super) fn account(path: &Path) -> Result<Option<Value>, String> {
    read(path, None, 64)
}

/// A missing path under a broken link is not an absent file.
fn absent(path: &Path, folder: Option<&Path>) -> bool {
    for parent in path.ancestors() {
        match parent.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Ok(_) if parent != path => {
                return parent.canonicalize().is_ok_and(|real| {
                    real.is_dir() && folder.is_none_or(|base| real.starts_with(base))
                });
            }
            _ => return false,
        }
    }
    false
}

/// Check the opened file as well as the name. A pipe must not wait for a writer.
pub(super) fn read(path: &Path, folder: Option<&Path>, mib: u64) -> Result<Option<Value>, String> {
    let why = || {
        let name = crate::cli::labels::sanitize(&path.to_string_lossy(), false);
        let where_ = if folder.is_some() {
            " inside its folder"
        } else {
            ""
        };
        format!(
            "cannot check `{name}`. Make it a readable JSON file{where_} of at most {mib} MiB or remove it, then try again."
        )
    };
    let real = match path.canonicalize() {
        Ok(real) => real,
        Err(e) if e.kind() == ErrorKind::NotFound && absent(path, folder) => {
            return Ok(None);
        }
        Err(_) => return Err(why()),
    };
    if folder.is_some_and(|base| !real.starts_with(base)) {
        return Err(why());
    }
    let limit = mib * MIB;
    let before = real.symlink_metadata().map_err(|_| why())?;
    if !before.is_file() || before.len() > limit {
        return Err(why());
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
        .open(&real)
        .map_err(|_| why())?;
    let opened = file.metadata().map_err(|_| why())?;
    if !opened.is_file()
        || opened.len() > limit
        || (opened.dev(), opened.ino()) != (before.dev(), before.ino())
        || path.canonicalize().ok().as_ref() != Some(&real)
    {
        return Err(why());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| why())?;
    if bytes.len() as u64 > limit {
        return Err(why());
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(bytes).map(Some).map_err(|_| why())
}

/// The settings used by the start. Keep missing files too.
#[derive(Default, Debug)]
pub(crate) struct Files(HashMap<PathBuf, Option<Value>>);

impl Files {
    pub(super) fn keep(&mut self, path: PathBuf, value: Option<Value>) {
        self.0.insert(path, value);
    }

    pub(crate) fn get(&self, path: &Path) -> Option<Value> {
        self.0.get(path).cloned().unwrap_or_else(|| setting(path))
    }
}

/// A default outside the consent check, e.g. at boot.
pub(crate) fn setting(path: &Path) -> Option<Value> {
    read(path, None, 1).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::link::servers::scan;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn project() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let app = root.join("app");
        fs::create_dir_all(app.join(".claude")).unwrap();
        fs::write(app.join(".mcp.json"), r#"{"mcpServers":{"notes":{}}}"#).unwrap();
        (
            dir,
            app,
            root.join(".claude.json"),
            root.join("settings.json"),
        )
    }

    #[test]
    fn only_a_missing_file_counts_as_absent() {
        let (_dir, app, state, settings) = project();
        assert_eq!(scan(&app, &state, &settings).unwrap().off, ["notes"]);
        let deep = format!(r#"{{"a":{}0{}}}"#, "[".repeat(129), "]".repeat(129));
        for path in [
            app.join(".mcp.json"),
            app.join(".claude/settings.local.json"),
            app.join(".claude/settings.json"),
            state.clone(),
            settings.clone(),
        ] {
            let refused = || {
                let why = scan(&app, &state, &settings).unwrap_err();
                assert!(why.contains(path.to_str().unwrap()), "{why}");
                assert!(why.contains("try again"), "{why}");
            };
            for bad in [deep.as_str(), r#"{"a":"\ud800"}"#, ""] {
                fs::write(&path, bad).unwrap();
                refused();
            }
            let mib = if path == state { 64 } else { 1 };
            let file = File::create(&path).unwrap();
            file.set_len(mib * MIB + 1).unwrap();
            refused();
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
            refused();
            fs::remove_dir(&path).unwrap();
            symlink("missing", &path).unwrap();
            refused();
            fs::remove_file(&path).unwrap();
            symlink("/dev/null", &path).unwrap();
            refused();
            fs::remove_file(&path).unwrap();
            fs::write(&path, "{}").unwrap();
            // SAFETY: geteuid takes no arguments.
            if unsafe { libc::geteuid() } != 0 {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
                refused();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            }
        }
    }

    #[test]
    fn a_pipe_never_waits_for_a_writer() {
        let (_dir, app, state, settings) = project();
        for path in [app.parent().unwrap().join(".mcp.json"), app.join(".git")] {
            pipe_scan(&app, &state, &settings, &path);
        }
    }

    fn pipe_scan(app: &Path, state: &Path, settings: &Path, path: &Path) {
        let (app, state, settings) = (
            app.to_path_buf(),
            state.to_path_buf(),
            settings.to_path_buf(),
        );
        assert!(
            std::process::Command::new("mkfifo")
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let task = std::thread::spawn(move || {
            let _ = tx.send(scan(&app, &state, &settings));
        });
        let result = rx.recv_timeout(std::time::Duration::from_secs(3));
        if result.is_err() {
            // Release a reader if a regression blocked it.
            let _ = File::options()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path);
            panic!("the pipe blocked the scan");
        }
        task.join().unwrap();
        let result = result.unwrap();
        if path.ends_with(".git") {
            assert_eq!(result.unwrap().off, ["notes"]);
        } else {
            assert!(result.unwrap_err().contains(path.to_str().unwrap()));
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn only_account_links_can_leave_the_folder() {
        let (dir, app, state, settings) = project();
        let outside = dir.path().join("outside");
        fs::write(&outside, r#"{"enableAllProjectMcpServers":true}"#).unwrap();
        symlink(&outside, &settings).unwrap();
        let large = dir.path().join("history");
        fs::write(&large, format!("{{}}{}", " ".repeat(MIB as usize))).unwrap();
        symlink(&large, &state).unwrap();
        assert!(scan(&app, &state, &settings).unwrap().off.is_empty());
        for path in [
            app.join(".claude/settings.local.json"),
            app.join(".mcp.json"),
        ] {
            let _ = fs::remove_file(&path);
            symlink(&outside, &path).unwrap();
            assert!(
                scan(&app, &state, &settings)
                    .unwrap_err()
                    .contains(path.to_str().unwrap())
            );
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(app.join(".claude")).unwrap();
        symlink(dir.path(), app.join(".claude")).unwrap();
        assert!(scan(&app, &state, &settings).is_err());
    }

    #[test]
    fn the_card_and_the_start_use_the_same_files() {
        let (_dir, app, state, settings) = project();
        let checked = scan(&app, &state, &settings).unwrap();
        fs::write(app.join(".mcp.json"), "{}").unwrap();
        fs::write(app.join(".claude/settings.local.json"), "{}").unwrap();
        let found = crate::cli::folder::found_in(&app, |path| checked.files.get(path));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["what"], "1 MCP server: notes");
        assert_eq!(checked.off, ["notes"]);
    }
}
