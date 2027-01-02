//! A process first seen while it is still starting: its name, its environment
//! or its folder are not its own yet. In slow motion here, with
//! real processes, so each look falls where it should.
#![cfg(target_os = "linux")]

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use tmux::activity::{ActivityReader, Recorder};
use tmux::procs::{ProcTable, Scanner};

/// `name`, a shell with only `env` in its environment, in `/`. Once `go` has
/// been called it is another program under the same pid, in `/tmp`, with
/// `later` in its environment.
struct Starting {
    child: Child,
    go: PathBuf,
    later: String,
}

impl Starting {
    fn new(name: &str, env: &[(&str, &str)], later: &str) -> Self {
        let go = std::env::temp_dir().join(format!("tmux-start-{}", uuid::Uuid::new_v4().simple()));
        let script = format!(
            "while [ ! -e {} ]; do /bin/sleep 0.02; done; cd /tmp; \\
             exec /usr/bin/env {later} /bin/sleep 60",
            go.display()
        );
        let child = Command::new("/bin/sh")
            .arg0(name)
            .args(["-c", &script])
            .env_clear()
            .envs(env.iter().copied())
            .current_dir("/")
            .spawn()
            .unwrap();
        let later = later.to_string();
        let starting = Self { child, go, later };
        starting.wait_for("cmdline", &format!("{name}\0-c"));
        starting
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Until its own program runs, with its own environment.
    fn go(&self) {
        std::fs::write(&self.go, "").unwrap();
        self.wait_for("cmdline", "/bin/sleep\0");
        self.wait_for("environ", self.later.split(' ').next_back().unwrap());
    }

    fn wait_for(&self, file: &str, part: &str) {
        let path = format!("/proc/{}/{file}", self.pid());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !std::fs::read(&path).is_ok_and(|text| String::from_utf8_lossy(&text).contains(part))
        {
            assert!(Instant::now() < deadline, "{path} never had {part:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.go);
    }
}

#[test]
fn claude_code_seen_too_early_is_still_found_on_its_account() {
    let claude = Starting::new(
        "claude",
        &[],
        "HOME=/home/dev CLAUDE_CONFIG_DIR=/accounts/team",
    );
    let mut reader = ActivityReader::default();
    let mut look = || {
        let agents = [("%1".to_string(), Recorder::Claude, claude.pid())];
        let activity = reader.read(&ProcTable::default(), &agents).remove("%1");
        activity
            .and_then(|activity| activity.claude)
            .map(|claude| claude.config_dir)
    };
    assert_ne!(look().as_deref(), Some(Path::new("/accounts/team")));
    claude.go();
    assert_eq!(look().as_deref(), Some(Path::new("/accounts/team")));
}

#[test]
fn a_worker_seen_too_early_still_gets_its_name_and_folder() {
    let worker = Starting::new("sh", &[("OF", "its-parent")], "III_WORKER_NAME=mail");
    let mut scanner = Scanner::new();
    let mut look = || {
        let table = scanner.processes();
        let env = scanner.iii_env(&[worker.pid()]).remove(&worker.pid());
        let proc = table.get(worker.pid()).unwrap();
        (
            proc.name.clone(),
            proc.cwd.clone(),
            env.and_then(|env| env.worker),
        )
    };
    assert_eq!(look(), ("sh".into(), Some("/".into()), None));
    worker.go();
    assert_eq!(
        look(),
        ("sleep".into(), Some("/tmp".into()), Some("mail".into()))
    );
}
