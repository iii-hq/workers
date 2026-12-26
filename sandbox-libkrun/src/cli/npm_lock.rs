// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! The lock file of npm in a guest that installs. npm names a folder out of the project by the
//! shortest path to it. The guest has the worker at `/workspace`, less deep than on the host, so
//! npm looks there for another name of a mounted folder, as `worker-clients`, and does not
//! install without it.
//!
//! ```text
//! the lock of workers/orders         in the guest, from /workspace    the name that npm makes there
//! ../../worker-clients/javascript ─▶ /worker-clients/javascript ─▶ ../worker-clients/javascript
//! ```
//!
//! Only a path that reads the mounted folder on the host changes. At `/workspace` a `..` stops at
//! `/`, so the library of another project, `../../../worker-clients`, would have the same name
//! there. The guest does not know the folders of the host: [`names`] makes the exact names here.
//!
//! `fx::check` of iii has the same rule for its VMs (`npm_lock.rs` in `iii-compose`).

use std::path::Path;

use super::local_worker::shell_quote;

/// Changes the locks in the folder of its first argument: the names of `packages`, and the
/// `resolved` of a link, that are at or under a name of the other arguments, which are pairs of a
/// name and its place in the guest. The node of the image runs it.
const CHANGE: &str = include_str!("npm_lock.js");

/// The guest's own copy of the worker.
const WORKSPACE: &str = "/workspace";

/// The names that a lock in the worker folder `worker` of the host can have for the folders of
/// `mounts` (a folder of the host, its place in the guest), each with its place. npm makes
/// another name in the guest only for a folder two or more folders up: from `/workspace`, one
/// folder up is `/`. The paths of the host are read here, and are not in the result.
pub(crate) fn names<'a>(
    worker: &Path,
    mounts: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<(String, String)> {
    let Ok(worker) = worker.canonicalize() else {
        return Vec::new();
    };
    let depth = worker.components().count();
    let mut names = Vec::new();
    for (host, guest) in mounts {
        let Ok(host) = Path::new(host).canonicalize() else {
            continue;
        };
        let found = (2..depth)
            .map(|up| format!("{}{guest}", vec![".."; up].join("/")))
            .filter(|name| worker.join(name).canonicalize().is_ok_and(|at| at == host));
        names.extend(found.map(|name| (name, guest.to_owned())));
    }
    names
}

/// A fragment of a guest script for `/workspace`, after the copy of the worker and its
/// `scripts.setup`, which can install node, and before its `scripts.install`. `names`: of
/// [`names`]. Empty with none. With no node in the image, or after an error, the locks stay as
/// they are and the install runs. Only for a copy: never where `/workspace` is a folder of the
/// host.
pub(crate) fn script(names: &[(String, String)]) -> String {
    if names.is_empty() {
        return String::new();
    }
    let names: String = names
        .iter()
        .map(|(name, place)| format!(" {} {}", shell_quote(name), shell_quote(place)))
        .collect();
    // The options of the worker's own node can name a file that the install makes.
    format!(
        "if command -v node >/dev/null 2>&1; then\n\
         NODE_OPTIONS= node -e {} {WORKSPACE}{names} </dev/null >/dev/null 2>&1 || true\n\
         fi\n",
        shell_quote(CHANGE)
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use serde_json::{Value, json};

    use super::*;

    /// A lock with a link to the folder `library`.
    fn lock(library: &str) -> Value {
        json!({
            "name": "orders",
            "lockfileVersion": 3,
            "packages": {
                "": { "dependencies": { "ms": "2.1.3", "worker-clients": format!("file:{library}") } },
                library: { "name": "worker-clients", "version": "0.0.0" },
                "node_modules/ms": { "version": "2.1.3", "resolved": "https://registry.npmjs.org/ms/-/ms-2.1.3.tgz" },
                "node_modules/worker-clients": { "resolved": library, "link": true }
            }
        })
    }

    /// The lock of the host for the library at `host`, with the two names that npm makes in the
    /// guest.
    fn moved(host: &str, guest: &str) -> Value {
        let mut lock = lock(guest);
        lock["packages"][""]["dependencies"]["worker-clients"] = json!(format!("file:{host}"));
        lock
    }

    /// A guest in a folder: `/workspace` is `<root>/ws`, and the library, `../../lib's` for the
    /// worker on the host, is at `<root>/lib's`.
    struct Guest {
        _dir: tempfile::TempDir,
        root: PathBuf,
        path: String,
    }

    impl Guest {
        /// None, with a note, on a host with no node. The CI must have it.
        fn new() -> Option<Guest> {
            let node = Command::new("node").arg("--version").output();
            if !node.is_ok_and(|done| done.status.success()) {
                assert!(std::env::var_os("CI").is_none(), "no node in the CI");
                eprintln!("[skip] no node on this host");
                return None;
            }
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            fs::create_dir_all(root.join("ws/ui")).unwrap();
            Some(Guest {
                _dir: dir,
                root,
                path: std::env::var("PATH").unwrap(),
            })
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let path = self.root.join(name);
            fs::write(&path, text).unwrap();
            path
        }

        /// Runs the script as a guest does: the next line runs after it.
        fn run(&self) {
            let place = self.root.join("lib's").to_str().unwrap().to_owned();
            let script = script(&[("../../lib's".into(), place)]);
            let ws = shell_quote(self.root.join("ws").to_str().unwrap());
            let script = script.replace(&format!(" {WORKSPACE} "), &format!(" {ws} "));
            let done = Command::new("/bin/sh")
                .args(["-c", &format!("set -e\n{script}\necho install")])
                .env("PATH", &self.path)
                // Of the worker: the file is there only after the install.
                .env("NODE_OPTIONS", "--require ./not-there.js")
                .current_dir(&self.root)
                .output()
                .unwrap();
            assert!(done.status.success(), "{done:?}");
            assert_eq!(done.stdout, b"install\n");
        }
    }

    fn json_of(path: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn no_name_gives_no_script_and_each_name_is_one_word() {
        assert_eq!(script(&[]), "");
        let name = "../../a b'; touch /x #".to_owned();
        let script = script(&[(name, "/a b'; touch /x #".into())]);
        let words = " /workspace '../../a b'\\''; touch /x #' '/a b'\\''; touch /x #' </dev/null";
        assert!(script.contains(words), "{script}");
        let checked = Command::new("/bin/sh").args(["-n", "-c", &script]).status();
        assert!(checked.unwrap().success());
    }

    /// `..` stops at `/` in the guest, not on the host: a folder with the same name further up is
    /// another folder.
    #[test]
    fn only_a_path_that_reads_the_mounted_folder_on_the_host_is_a_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for folder in [
            "o/worker-clients",
            "o/p/shared/clients",
            "o/p/workers/a/orders",
            "o/p/one",
            "o/out",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        symlink("shared/clients", root.join("o/p/worker-clients")).unwrap();
        let library = root.join("o/p/worker-clients");
        let library = library.to_str().unwrap();
        let of = |worker: &str, guest: &str| -> Vec<String> {
            let names = names(&root.join(worker), [(library, guest)]);
            assert!(names.iter().all(|(_, place)| place == guest), "{names:?}");
            names.into_iter().map(|(name, _)| name).collect()
        };
        let (place, target) = ("/worker-clients", "/shared/clients");
        assert_eq!(of("o/p/workers/a", place), ["../../worker-clients"]);
        assert_eq!(
            of("o/p/workers/a/orders", place),
            ["../../../worker-clients"]
        );
        assert_eq!(of("o/p/workers/a", target), ["../../shared/clients"]);
        // npm finds these by the same name in the guest.
        assert!(of("o/p/one", place).is_empty());
        assert!(of("o/out", "/p/worker-clients").is_empty());
        // The place of another folder, and no folder.
        assert!(of("o/p/workers/a", "/data").is_empty());
        assert!(of("o/p/workers/not-there", place).is_empty());
        let gone = root.join("gone");
        let gone = [(gone.to_str().unwrap(), place)];
        assert!(names(&root.join("o/p/workers/a"), gone).is_empty());
    }

    #[test]
    fn a_lock_gets_the_shortest_path_to_a_mounted_folder() {
        let Some(guest) = Guest::new() else { return };
        let (host, ui) = ("../../lib's/javascript", "../../../lib's/javascript");
        // npm reads past the byte order mark.
        let text = format!("\u{feff}{}", lock(host));
        let main = guest.write("ws/package-lock.json", &text);
        fs::set_permissions(&main, fs::Permissions::from_mode(0o640)).unwrap();
        let nested = guest.write("ws/ui/npm-shrinkwrap.json", &lock(ui).to_string());
        guest.run();
        assert_eq!(json_of(&main), moved(host, "../lib's/javascript"));
        assert_eq!(fs::metadata(&main).unwrap().mode() & 0o777, 0o640);
        assert_eq!(json_of(&nested), moved(ui, "../../lib's/javascript"));
        let names = |folder: &str| fs::read_dir(guest.root.join(folder)).unwrap().count();
        assert_eq!((names("ws"), names("ws/ui")), (2, 1), "a file is left");
    }

    #[test]
    fn what_npm_finds_or_what_does_not_read_keeps_its_bytes() {
        let Some(guest) = Guest::new() else { return };
        let two = json!({ "packages": { "../lib's/a": {}, "../../lib's/a": {} } }).to_string();
        // The lock of npm 6 has no `packages`, and no trouble.
        let old = r#"{ "lockfileVersion": 1, "dependencies": {} }"#;
        let texts = [
            lock("../lib's/javascript").to_string(),
            // The library of another project, another folder, and a name that starts as the one
            // of the library.
            lock("../../../lib's/javascript").to_string(),
            lock("../../other").to_string(),
            lock("../../lib's-2").to_string(),
            two,
        ];
        let texts = texts.iter().map(String::as_str);
        for text in texts.chain([old, "{", "", "null"]) {
            let file = guest.write("ws/package-lock.json", text);
            guest.run();
            assert_eq!(fs::read_to_string(file).unwrap(), text);
        }
        // A lock that does not read does not stop the next one.
        let nested = lock("../../../lib's/javascript").to_string();
        let nested = guest.write("ws/ui/package-lock.json", &nested);
        guest.run();
        assert!(json_of(&nested)["packages"]["../../lib's/javascript"].is_object());
    }

    #[test]
    fn a_lock_over_the_limit_stays_as_it_is() {
        let Some(guest) = Guest::new() else { return };
        let mut text = lock("../../lib's/javascript").to_string();
        text.push_str(&" ".repeat((16 << 20) - text.len()));
        for (over, changed) in [("", true), (" ", false)] {
            text.push_str(over);
            let file = guest.write("ws/package-lock.json", &text);
            guest.run();
            assert_eq!(fs::read_to_string(file).unwrap() != text, changed);
        }
    }

    /// A guest that stopped before the rename leaves its new file on a disk that stays.
    #[test]
    fn a_new_file_of_a_stopped_guest_does_not_stop_the_change() {
        let Some(guest) = Guest::new() else { return };
        let host = "../../lib's/javascript";
        let out = guest.write("out.json", "of another");
        let left = guest.root.join("ws/package-lock.json.iii-new");
        for link in [false, true] {
            let file = guest.write("ws/package-lock.json", &lock(host).to_string());
            if link {
                symlink("../out.json", &left).unwrap();
            } else {
                fs::write(&left, "{").unwrap();
            }
            guest.run();
            assert_eq!(json_of(&file), moved(host, "../lib's/javascript"), "{link}");
            assert!(fs::symlink_metadata(&file).unwrap().is_file(), "{link}");
            assert!(fs::symlink_metadata(&left).is_err(), "{link}");
            assert_eq!(fs::read_to_string(&out).unwrap(), "of another");
        }
    }

    /// Nothing out of the copy is read or written, and nothing waits.
    #[test]
    fn a_link_is_not_followed_and_a_pipe_is_not_read() {
        let Some(guest) = Guest::new() else { return };
        let text = lock("../../lib's/javascript").to_string();
        let out = guest.write("out.json", &text);
        fs::create_dir(guest.root.join("folder")).unwrap();
        let far = guest.write("folder/package-lock.json", &text);
        let link = guest.root.join("ws/package-lock.json");
        symlink("../out.json", &link).unwrap();
        symlink("../folder", guest.root.join("ws/linked")).unwrap();
        let pipe = guest.root.join("ws/ui/package-lock.json");
        assert!(
            Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        guest.run();
        assert_eq!(fs::read_to_string(&out).unwrap(), text);
        assert_eq!(fs::read_to_string(&far).unwrap(), text);
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("../out.json"));
        // A worker that put a link in place of its folder, before this start.
        fs::rename(guest.root.join("ws"), guest.root.join("was")).unwrap();
        symlink("folder", guest.root.join("ws")).unwrap();
        guest.run();
        assert_eq!(fs::read_to_string(&far).unwrap(), text);
    }

    #[test]
    fn with_no_node_or_a_failed_one_the_install_runs_with_the_old_lock() {
        let Some(mut guest) = Guest::new() else {
            return;
        };
        let text = lock("../../lib's/javascript").to_string();
        let file = guest.write("ws/package-lock.json", &text);
        let bin = guest.root.join("bin");
        fs::create_dir(&bin).unwrap();
        guest.path = bin.display().to_string();
        guest.run();
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        symlink("/bin/false", bin.join("node")).unwrap();
        guest.run();
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }
}
