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
/// they are and the install runs. For each lock that stays with a path of the host, stderr has
/// one line with the reason. Only for a copy: never where `/workspace` is a folder of the host.
pub(crate) fn script(names: &[(String, String)]) -> String {
    script_in(WORKSPACE, names)
}

/// [`script`] for the folder `workspace` of the guest.
fn script_in(workspace: &str, names: &[(String, String)]) -> String {
    if names.is_empty() {
        return String::new();
    }
    let pairs: String = names
        .iter()
        .map(|(name, place)| format!(" {} {}", shell_quote(name), shell_quote(place)))
        .collect();
    // As they are in the text of a lock.
    let texts: String = names
        .iter()
        .map(|(name, _)| serde_json::Value::from(name.as_str()).to_string())
        .map(|text| format!(" {}", shell_quote(&text[1..text.len() - 1])))
        .collect();
    // The options of the worker's own node can name a file that the install makes. The script
    // writes its lines on stdout, and node its own trouble on stderr.
    format!(
        r#"(
ws={}
why='the image has no node'
if command -v node >/dev/null 2>&1; then
why='the node of the image cannot run the change'
NODE_OPTIONS= node -e {} "$ws"{pairs} </dev/null 1>&2 2>/dev/null && exit 0
fi
find "$ws" -name node_modules -prune -o -type f \( -name package-lock.json -o -name npm-shrinkwrap.json \) -print 2>/dev/null | while IFS= read -r lock; do
at=${{lock%/*}} up=
while [ "$at" != "${{at#"$ws"/}}" ]; do at=${{at%/*}} up=../$up; done
for name in{texts}; do
if grep -qF -e "\"$up$name/" -e "\"$up$name\"" "$lock" 2>/dev/null; then
printf 'iii: %s is not changed for this guest: %s. It names a mounted folder by its path on the host, so npm can stop with EUSAGE or EMISSINGTARGET.\n' "${{lock#"$ws"/}}" "$why" >&2
break
fi
done
done
) || true
"#,
        shell_quote(workspace),
        shell_quote(CHANGE),
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};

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

    /// Whether the host has `tool`, with a note when it does not. The CI must have it.
    fn has(tool: &str) -> bool {
        let done = Command::new(tool).arg("--version").output();
        let found = done.is_ok_and(|done| done.status.success());
        if !found {
            assert!(std::env::var_os("CI").is_none(), "no {tool} in the CI");
            eprintln!("[skip] no {tool} on this host");
        }
        found
    }

    /// The line of a guest for the lock `file`, which stays as it is.
    fn line(file: &str, why: &str) -> String {
        format!(
            "iii: {file} is not changed for this guest: {why}. It names a mounted folder by its \
             path on the host, so npm can stop with EUSAGE or EMISSINGTARGET.\n"
        )
    }

    impl Guest {
        /// None on a host with no node.
        fn new() -> Option<Guest> {
            if !has("node") {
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

        /// Runs the script as a guest does: the next line runs after it. What it says on stderr.
        fn run(&self) -> String {
            let place = self.root.join("lib's").to_str().unwrap().to_owned();
            let ws = self.root.join("ws");
            let script = script_in(ws.to_str().unwrap(), &[("../../lib's".into(), place)]);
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
            String::from_utf8(done.stderr).unwrap()
        }

        /// npm in `folder`, with no registry and nothing of the user.
        fn npm(&self, folder: &str, args: &[&str]) -> Output {
            Command::new("npm")
                .args(args)
                .args(["--offline", "--no-audit", "--no-fund", "--cache"])
                .arg(self.root.join("cache"))
                .env_clear()
                .env("PATH", &self.path)
                .env("HOME", self.root.join("home"))
                .current_dir(self.root.join(folder))
                .output()
                .unwrap()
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
        let words = " \"$ws\" '../../a b'\\''; touch /x #' '/a b'\\''; touch /x #' </dev/null";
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
        assert_eq!(guest.run(), "");
        assert_eq!(json_of(&main), moved(host, "../lib's/javascript"));
        assert_eq!(fs::metadata(&main).unwrap().mode() & 0o777, 0o640);
        assert_eq!(json_of(&nested), moved(ui, "../../lib's/javascript"));
        let names = |folder: &str| fs::read_dir(guest.root.join(folder)).unwrap().count();
        assert_eq!((names("ws"), names("ws/ui")), (2, 1), "a file is left");
    }

    /// The real npm. In a guest `..` stops at `/`, but not here: the `package.json` of the copy has
    /// the path that npm gets there.
    #[test]
    fn npm_ci_needs_the_changed_lock() {
        let Some(guest) = Guest::new().filter(|_| has("npm")) else {
            return;
        };
        for library in ["host/lib's/javascript", "lib's/javascript"] {
            fs::create_dir_all(guest.root.join(library)).unwrap();
            let package = json!({ "name": "worker-clients", "version": "0.0.0" });
            guest.write(&format!("{library}/package.json"), &package.to_string());
        }
        let package = |library: &str| {
            json!({ "name": "orders", "dependencies": { "worker-clients": library } }).to_string()
        };
        let host = "host/workers/orders";
        fs::create_dir_all(guest.root.join(host)).unwrap();
        let of_host = package("file:../../lib's/javascript");
        guest.write(&format!("{host}/package.json"), &of_host);
        let made = guest.npm(host, &["install", "--package-lock-only"]);
        assert!(made.status.success(), "{made:?}");
        let lock = fs::read_to_string(guest.root.join(host).join("package-lock.json")).unwrap();
        guest.write("ws/package-lock.json", &lock);
        guest.write("ws/package.json", &package("file:../lib's/javascript"));

        let before = guest.npm("ws", &["ci"]);
        assert!(!before.status.success(), "{before:?}");
        let said = String::from_utf8_lossy(&before.stderr);
        assert!(said.contains("EUSAGE"), "{said}");
        assert_eq!(guest.run(), "");
        let after = guest.npm("ws", &["ci"]);
        assert!(after.status.success(), "{after:?}");
        let installed = guest.root.join("ws/node_modules/worker-clients");
        let library = guest.root.join("lib's/javascript");
        assert_eq!(installed.canonicalize().unwrap(), library);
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
        ];
        let quiet = texts.iter().map(String::as_str);
        let quiet = quiet.chain([old, "{", "", "null"]).map(|text| (text, None));
        let cut = r#"{ "packages": { "../../lib's/javascript": {"#;
        let said = [
            (two.as_str(), Some("two of its folders have one place here")),
            (cut, Some("it does not read as a lock of npm")),
        ];
        for (text, why) in quiet.chain(said) {
            let file = guest.write("ws/package-lock.json", text);
            let why = why.map(|why| line("package-lock.json", why));
            assert_eq!(guest.run(), why.unwrap_or_default(), "{text}");
            assert_eq!(fs::read_to_string(file).unwrap(), text);
        }
        // A lock that does not read does not stop the next one.
        let nested = lock("../../../lib's/javascript").to_string();
        let nested = guest.write("ws/ui/package-lock.json", &nested);
        guest.run();
        assert!(json_of(&nested)["packages"]["../../lib's/javascript"].is_object());
    }

    #[test]
    fn a_lock_that_cannot_be_written_says_so() {
        let Some(guest) = Guest::new() else { return };
        let text = lock("../../../lib's/javascript").to_string();
        let file = guest.write("ws/ui/package-lock.json", &text);
        fs::create_dir(guest.root.join("ws/ui/package-lock.json.iii-new")).unwrap();
        let why = "it cannot be written (EEXIST)";
        assert_eq!(guest.run(), line("ui/package-lock.json", why));
        assert_eq!(fs::read_to_string(file).unwrap(), text);
    }

    #[test]
    fn a_lock_over_the_limit_stays_as_it_is() {
        let Some(guest) = Guest::new() else { return };
        let sized = |library: &str, size: usize| {
            // The name is on the end of the first part of 1 MiB that the search reads.
            let text = lock(library).to_string();
            let at = (1 << 20) - text.find(library).unwrap() - 5;
            let text = " ".repeat(at) + &text;
            let rest = " ".repeat(size - text.len());
            text + &rest
        };
        let (most, big) = (16 << 20, line("package-lock.json", "it is over 16 MiB"));
        for (library, size, changed, said) in [
            ("../../lib's/javascript", most, true, ""),
            ("../../lib's/javascript", most + 1, false, big.as_str()),
            ("../../other", most + 1, false, ""),
        ] {
            let text = sized(library, size);
            let file = guest.write("ws/package-lock.json", &text);
            assert_eq!(guest.run(), said, "{library} {size}");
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

    /// As a folder that goes away during the search. Root opens each folder: then it proves less.
    #[test]
    fn a_folder_that_does_not_open_does_not_stop_the_next_one() {
        let Some(guest) = Guest::new() else { return };
        // Less deep than the lock, so the search is there first.
        let closed = guest.root.join("ws/closed");
        fs::create_dir(&closed).unwrap();
        fs::create_dir(guest.root.join("ws/ui/deep")).unwrap();
        let host = "../../../../lib's/javascript";
        let file = guest.write("ws/ui/deep/package-lock.json", &lock(host).to_string());
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let said = guest.run();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(said, "");
        assert_eq!(json_of(&file), moved(host, "../../../lib's/javascript"));
    }

    /// The source sync of a path worker renames an edit of the host over the lock, or removes the
    /// lock, while the script has the old text. The hook does it at the last step before the rename.
    #[test]
    fn an_edit_of_the_host_during_the_change_stays() {
        let Some(mut guest) = Guest::new() else {
            return;
        };
        let hook = guest.write(
            "hook.js",
            r#"const fs = require("fs");
const { fchmodSync } = fs;
const lock = "ws/package-lock.json";
fs.fchmodSync = (...all) => {
  fchmodSync(...all);
  if (fs.existsSync("again")) fs.copyFileSync("again", "edit");
  if (fs.existsSync("edit")) fs.renameSync("edit", lock);
  if (fs.existsSync("removed")) fs.unlinkSync(lock);
};
"#,
        );
        fs::create_dir(guest.root.join("bin")).unwrap();
        let node = format!(
            "#!/bin/sh\nPATH=${{PATH#*:}}\nexec node --require {} \"$@\"\n",
            shell_quote(hook.to_str().unwrap())
        );
        let node = guest.write("bin/node", &node);
        fs::set_permissions(node, fs::Permissions::from_mode(0o755)).unwrap();
        guest.path = format!("{}:{}", guest.root.join("bin").display(), guest.path);

        let host = "../../lib's/javascript";
        let edited = |mut lock: Value| {
            lock["name"] = json!("edited");
            lock
        };
        let edit = edited(lock(host)).to_string();
        let start = || guest.write("ws/package-lock.json", &lock(host).to_string());
        let files = || fs::read_dir(guest.root.join("ws")).unwrap().count();

        let file = start();
        guest.write("edit", &edit);
        assert_eq!(guest.run(), "");
        assert_eq!(json_of(&file), edited(moved(host, "../lib's/javascript")));
        assert_eq!(files(), 2, "a file is left");

        start();
        guest.write("again", &edit);
        let why = "it changes again and again";
        assert_eq!(guest.run(), line("package-lock.json", why));
        assert_eq!(fs::read_to_string(&file).unwrap(), edit);
        assert_eq!(files(), 2, "a file is left");
        fs::remove_file(guest.root.join("again")).unwrap();

        start();
        guest.write("removed", "");
        assert_eq!(guest.run(), "");
        assert_eq!(files(), 1, "the lock is back, or a file is left");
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
        // The library of another project, and the one of ours from a folder down.
        let other = lock("../../../lib's/javascript").to_string();
        guest.write("ws/npm-shrinkwrap.json", &other);
        guest.write("ws/ui/package-lock.json", &other);
        fs::create_dir(guest.root.join("ws/node_modules")).unwrap();
        guest.write("ws/node_modules/package-lock.json", &text);
        let bin = guest.root.join("bin");
        fs::create_dir(&bin).unwrap();
        guest.path = bin.display().to_string();
        // Nor `find` and `grep`: it cannot know.
        assert_eq!(guest.run(), "");
        for tool in ["find", "grep"] {
            symlink(format!("/usr/bin/{tool}"), bin.join(tool)).unwrap();
        }
        for why in [
            "the image has no node",
            "the node of the image cannot run the change",
        ] {
            let said = guest.run();
            let mut said: Vec<&str> = said.split_inclusive('\n').collect();
            said.sort_unstable();
            let both = ["package-lock.json", "ui/package-lock.json"].map(|file| line(file, why));
            assert_eq!(said, both);
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
            if !bin.join("node").exists() {
                symlink("/usr/bin/false", bin.join("node")).unwrap();
            }
        }
    }
}
