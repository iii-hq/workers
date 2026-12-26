#![cfg(all(unix, feature = "test-fixtures"))]
//! The agent PATH through the manager: the worker's PATH, then what the login
//! shell adds, then the usual folders. Every shell here is a script in a temp
//! folder; none is the person's own.

mod support;

use std::path::PathBuf;
use std::time::Duration;

use acp_client::agent_path::{END_MARKER, PathSources, START_MARKER};
use acp_client::config::RawConfig;
use acp_client::manager::ManagerOptions;
use acp_client::turn::iii_cli_note;
use serde_json::{Value, json};
use support::{Started, boot_with_options, eventually, fake_shell, fast_run, options, path_folder};

const ENGINE: &str = "ws://127.0.0.1:49999";

/// The folders one test's agent PATH is built from.
struct Folders {
    worker: tempfile::TempDir,
    home: tempfile::TempDir,
    /// A usual folder inside `home`, so it belongs to the person.
    known: PathBuf,
    /// The fake shell and the files it writes.
    shell_dir: tempfile::TempDir,
}

impl Folders {
    fn new() -> Folders {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let known = home.path().join("known");
        std::fs::create_dir(&known).unwrap();
        // Whatever the umask: a group-writable folder is not used.
        std::fs::set_permissions(&known, std::fs::Permissions::from_mode(0o755)).unwrap();
        Folders {
            worker: tempfile::tempdir().unwrap(),
            home,
            known,
            shell_dir: tempfile::tempdir().unwrap(),
        }
    }

    fn worker(&self) -> &str {
        self.worker.path().to_str().unwrap()
    }

    /// The agent PATH with nothing from the shell.
    fn fallback(&self) -> String {
        format!("{}:{}", self.worker(), self.known.display())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.shell_dir.path().join(name)
    }

    /// How many times the shell ran, for a shell that starts with `count()`.
    fn runs(&self) -> usize {
        let text = std::fs::read_to_string(self.file("count")).unwrap_or_default();
        text.lines().count()
    }

    /// A shell line that adds one line to the count file.
    fn count(&self) -> String {
        format!("echo x >> '{}'", self.file("count").display())
    }

    fn sources(&self, body: &str) -> PathSources {
        PathSources {
            worker: Some(self.worker().to_string()),
            shell: Some(fake_shell(self.shell_dir.path(), body)),
            home: Some(self.home.path().to_path_buf()),
            well_known: vec![self.known.clone(), self.home.path().join("missing")],
            shell_timeout: Duration::from_secs(2),
            shell_retry_timeout: Duration::from_secs(3),
        }
    }
}

/// Shell lines that print `path` the way a login shell prints its PATH.
fn prints(path: &str) -> String {
    format!("echo {START_MARKER}\necho '{path}'\necho {END_MARKER}")
}

fn says_ok() -> Value {
    let ok =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "ok"}});
    json!({"prompts": [{"updates": [ok]}]})
}

async fn boot(entry_extra: Value, top: Value, paths: PathSources, engine: Option<&str>) -> Started {
    let options = ManagerOptions {
        paths,
        ..options(fast_run(), engine)
    };
    boot_with_options(says_ok(), entry_extra, top, options).await
}

/// Waits until the manager's agent PATH has the entry `entry`.
async fn holds(s: &Started, entry: &str) {
    eventually(&format!("the agent PATH holds {entry}"), || async {
        s.manager
            .agent_path()
            .is_some_and(|path| path.split(':').any(|e| e == entry))
    })
    .await;
}

/// Runs one turn and gives the `PATH` its agent process got.
async fn turn_path(s: &Started) -> Value {
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    s.agent.envs().last().unwrap()["PATH"].clone()
}

async fn apply(s: &Started, config: &Value) {
    s.manager.apply_config(RawConfig::from_value(config)).await;
}

#[tokio::test]
async fn an_agent_gets_the_agent_path() {
    let f = Folders::new();
    let shell = prints(&format!("{}:/s1:rel", f.worker()));
    let s = boot(json!({}), json!({}), f.sources(&shell), None).await;
    holds(&s, "/s1").await;
    let expected = format!("{}:/s1:{}", f.worker(), f.known.display());
    assert_eq!(turn_path(&s).await, expected);
}

#[tokio::test]
async fn the_entrys_own_path_still_wins() {
    let f = Folders::new();
    let own = json!({"env": {"PATH": "/own"}});
    let s = boot(own, json!({}), f.sources(&prints("/s1")), None).await;
    holds(&s, "/s1").await;
    assert_eq!(turn_path(&s).await, "/own");
}

#[tokio::test]
async fn iii_only_on_the_shell_path_gets_the_note() {
    let f = Folders::new();
    let iii = path_folder(true);
    let iii = iii.path().to_str().unwrap();
    let s = boot(json!({}), json!({}), f.sources(&prints(iii)), Some(ENGINE)).await;
    holds(&s, iii).await;
    turn_path(&s).await;
    let prompts: Vec<Value> = s
        .log()
        .into_iter()
        .filter(|frame| frame["method"] == "session/prompt")
        .map(|frame| frame["params"]["prompt"].clone())
        .collect();
    let note = json!({"type": "text", "text": iii_cli_note(fast_run().turn_idle.unwrap(), None)});
    let hi = json!({"type": "text", "text": "hi"});
    assert_eq!(prompts, [json!([note, hi])]);
}

#[tokio::test]
async fn login_shell_path_off_runs_no_shell() {
    let f = Folders::new();
    let marker = f.file("marker");
    let shell = format!("touch '{}'\n{}", marker.display(), prints("/s1"));
    let off = json!({"login_shell_path": false});
    let s = boot(json!({}), off, f.sources(&shell), None).await;
    assert_eq!(turn_path(&s).await, f.fallback());
    assert!(!marker.exists(), "the shell ran");
}

#[tokio::test]
async fn a_failed_shell_read_falls_back() {
    let f = Folders::new();
    let shell = format!("{}\nexit 1", f.count());
    let s = boot(json!({}), json!({}), f.sources(&shell), None).await;
    eventually("the shell ran", || async { f.runs() == 1 }).await;
    assert_eq!(turn_path(&s).await, f.fallback());
    // A failure that is not a timeout is not tried again.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(f.runs(), 1);
}

#[tokio::test]
async fn a_read_that_timed_out_is_tried_once_more_with_the_longer_bound() {
    let f = Folders::new();
    let shell = format!("{}\nsleep 1\n{}", f.count(), prints("/s1"));
    let paths = PathSources {
        shell_timeout: Duration::from_millis(300),
        shell_retry_timeout: Duration::from_secs(3),
        ..f.sources(&shell)
    };
    let s = boot(json!({}), json!({}), paths, None).await;
    holds(&s, "/s1").await;
    assert_eq!(f.runs(), 2);
}

#[tokio::test]
async fn a_shell_that_always_hangs_is_run_twice_only() {
    let f = Folders::new();
    // Each run writes its pid, so the test can see the retry's group go.
    let shell = format!(
        "echo $$ >> '{}'\n{}\nsleep 30",
        f.file("pids").display(),
        f.count()
    );
    let paths = PathSources {
        shell_timeout: Duration::from_millis(200),
        shell_retry_timeout: Duration::from_millis(300),
        ..f.sources(&shell)
    };
    let s = boot(json!({}), json!({}), paths, None).await;
    eventually("the retry ran", || async { f.runs() == 2 }).await;
    let pids = std::fs::read_to_string(f.file("pids")).unwrap();
    let retry: i32 = pids.lines().nth(1).unwrap().trim().parse().unwrap();
    // SAFETY: signal 0 sends nothing; it only asks whether the group has a member.
    let gone = || async { (unsafe { libc::kill(-retry, 0) }) == -1 };
    eventually("the read stopped the retry's group", gone).await;
    // A third run would start right after the retry was stopped.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(f.runs(), 2);
    assert_eq!(s.manager.agent_path(), Some(f.fallback()));
}

#[tokio::test]
async fn the_shell_is_read_once_until_the_setting_goes_off_and_on() {
    let f = Folders::new();
    let shell = format!("{}\n{}", f.count(), prints("/s1"));
    let s = boot(json!({}), json!({}), f.sources(&shell), None).await;
    holds(&s, "/s1").await;
    apply(&s, &s.config).await;
    apply(&s, &s.config).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(f.runs(), 1);
    let mut off = s.config.clone();
    off["login_shell_path"] = json!(false);
    apply(&s, &off).await;
    apply(&s, &s.config).await;
    eventually("the shell ran again", || async { f.runs() == 2 }).await;
}

#[tokio::test]
async fn boot_does_not_wait_for_the_shell() {
    let f = Folders::new();
    // The shell prints only once the test opens the gate. A boot that waited
    // for it would see the read time out first, and `/s1` would never come.
    let gate = f.file("gate");
    let shell = format!(
        "while [ ! -e '{}' ]; do sleep 0.02; done\n{}",
        gate.display(),
        prints("/s1")
    );
    let paths = PathSources {
        shell_timeout: Duration::from_secs(30),
        ..f.sources(&shell)
    };
    let s = boot(json!({}), json!({}), paths, None).await;
    let described = s.host.invoke("acp-fake::harness::describe", json!({}));
    described.await.unwrap();
    let path = s.manager.agent_path().unwrap();
    assert!(!path.split(':').any(|e| e == "/s1"), "{path}");
    std::fs::write(&gate, "").unwrap();
    holds(&s, "/s1").await;
}
