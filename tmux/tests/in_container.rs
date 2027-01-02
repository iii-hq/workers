//! Claude Code in a container keeps the account's folder it was given, under
//! whatever path it has there. Namespaces are what makes a container, so
//! `unshare` stands in for one. A file of its own: every Claude Code on this
//! computer is asked, those of a test beside it too.
#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use tmux::accounts::in_use::check;

const CONTAINER: [&str; 6] = [
    "--user",
    "--map-root-user",
    "--mount",
    "--pid",
    "--fork",
    "--kill-child",
];

struct Folders(PathBuf);

impl Drop for Folders {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Container(Child);

impl Container {
    /// A stand-in for Claude Code on `config`, where `config` is `folder`.
    fn run(base: &Path, folder: &Path, config: &Path) -> Self {
        let up = base.join("up");
        let _ = std::fs::remove_file(&up);
        let script = r#"mount --bind "$1" "$2" && exec env -i "CLAUDE_CONFIG_DIR=$2" "$3" "$4""#;
        let child = Command::new("unshare")
            .args(CONTAINER)
            .args(["sh", "-c", script, "sh"])
            .args([folder, config, &base.join("claude"), &up])
            .spawn()
            .unwrap();
        let container = Self(child);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !up.exists() {
            assert!(Instant::now() < deadline, "the container never started");
            std::thread::sleep(Duration::from_millis(20));
        }
        container
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn claude_code_in_a_container_is_asked_by_what_it_sees() {
    let folders = Folders(
        std::env::temp_dir().join(format!("tmux-container-{}", uuid::Uuid::new_v4().simple())),
    );
    let base = &folders.0;
    let [team, other, there] = ["team", "other", "there"].map(|name| base.join(name));
    for dir in [&team, &other, &there] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let allowed = Command::new("unshare")
        .args(CONTAINER)
        .args(["mount", "--bind"])
        .args([&team, &there])
        .output();
    if !allowed.is_ok_and(|output| output.status.success()) {
        eprintln!("no namespaces for this user; skipping");
        return;
    }
    let claude = base.join("claude");
    // Ends by itself, should this test be killed.
    let script = "#!/bin/sh\n: > \"$1\"\nn=0\n\
                  while [ $n -lt 60 ]; do /bin/sleep 1; n=$((n+1)); done\n";
    std::fs::write(&claude, script).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let panes = HashMap::new();

    // The account's folder under another path, which is an empty folder here.
    let container = Container::run(base, &team, &there);
    let refused = check(&team, &panes).unwrap_err();
    assert!(
        refused.contains("still runs on it in a container"),
        "{refused}"
    );
    assert_eq!(check(&other, &panes), Ok(()));
    drop(container);

    // Another folder under the account's path.
    let _container = Container::run(base, &other, &team);
    assert_eq!(check(&team, &panes), Ok(()));
    assert!(check(&other, &panes).is_err());
}
