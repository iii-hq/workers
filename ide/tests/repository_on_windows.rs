//! Repositories on Windows, where the worker's other tests do not compile.
//! Cloning with a real server, as only https and ssh are followed.
#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ide::config::ShellConfig;
use ide::repository::{
    Calls, CloneRequest, CloneStatus, Clones, CreateRequest, Feed, Reason, State, StatusRequest,
    create,
};
use iii_sdk::errors::Error;
use serde_json::Value;

const SMALL: &str = "https://github.com/octocat/Hello-World.git";
/// Long enough to be stopped, or killed, in the middle.
const LARGE: &str = "https://github.com/git/git.git";
/// Where the worker that is to be killed works.
const DIR: &str = "REPOSITORY_ON_WINDOWS_DIR";

/// No other worker is there.
struct Nobody;

#[async_trait::async_trait]
impl Calls for Nobody {
    async fn call(&self, function: &str, _: Value, _: Duration) -> Result<Value, Error> {
        Err(Error::Remote {
            code: "function_not_found".into(),
            message: function.into(),
            stacktrace: None,
        })
    }
}

fn world() -> tempfile::TempDir {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    fs::create_dir(dir.path().join("projects")).unwrap();
    dir
}

fn worker(dir: &Path) -> Clones {
    Clones::new(dir.join("own"), Feed::new(None), Arc::new(Nobody))
}

async fn start(clones: &Clones, dir: &Path, url: &str) -> String {
    let mut cfg = ShellConfig::default();
    cfg.fs.allow_unjailed = true;
    let ask = CloneRequest {
        url: url.into(),
        path: dir.join("projects/web").to_string_lossy().into_owned(),
        key: None,
        older_files_later: false,
    };
    clones.start(ask, Arc::new(cfg)).await.unwrap().clone.id
}

async fn until(clones: &Clones, id: &str, found: impl Fn(&CloneStatus) -> bool) -> CloneStatus {
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        let ask = StatusRequest {
            id: Some(id.into()),
        };
        let now = clones.status(&ask).unwrap().clones.remove(0);
        if found(&now) {
            return now;
        }
        assert!(Instant::now() < end, "{now:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// In the middle of it, with something on the disk.
fn is_under_way(status: &CloneStatus) -> bool {
    assert!(status.state.is_active(), "{status:?}");
    status.received_bytes.is_some_and(|bytes| bytes > 1 << 20)
}

/// Every git on this computer, and what git starts to reach a server.
fn gits() -> Vec<String> {
    let out = Command::new("tasklist").output().unwrap().stdout;
    let all = String::from_utf8_lossy(&out);
    let gits = all.lines().filter(|line| line.starts_with("git"));
    gits.map(str::to_string).collect()
}

/// A process that is ended is still listed for a moment.
fn no_git_is_left() {
    let end = Instant::now() + Duration::from_secs(5);
    while !gits().is_empty() {
        assert!(Instant::now() < end, "{:?}", gits());
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn beside(dir: &Path) -> Vec<PathBuf> {
    let all = fs::read_dir(dir.join("projects")).unwrap();
    all.map(|entry| entry.unwrap().path()).collect()
}

/// One after the other, as they look at every git there is.
#[tokio::test]
async fn clones_end_and_are_stopped_and_outlived_by_nothing() {
    a_new_repository_is_made_and_its_key_known_again().await;
    no_git_is_left();
    let dir = world();
    let clones = worker(dir.path());
    let id = start(&clones, dir.path(), SMALL).await;
    let done = until(&clones, &id, |s| !s.state.is_active()).await;
    assert_eq!(done.state, State::Done, "{done:?}");
    assert_eq!(
        Path::new(&done.path),
        dir.path().join("projects").join("web")
    );
    assert!(dir.path().join("projects/web/README").exists());

    let dir = world();
    let clones = worker(dir.path());
    let id = start(&clones, dir.path(), LARGE).await;
    until(&clones, &id, is_under_way).await;
    assert!(gits().len() > 1, "{:?}", gits());
    clones.stop(&id).await.unwrap();
    until(&clones, &id, |s| s.state == State::Stopped).await;
    no_git_is_left();
    assert_eq!(beside(dir.path()), Vec::<PathBuf>::new());

    // What a killed worker began goes at the next start.
    let dir = world();
    let half = killed(dir.path());
    let clones = next(dir.path()).await;
    assert!(!half.exists());
    let interrupted = until(&clones, &only(&clones), |s| !s.state.is_active()).await;
    assert_eq!(interrupted.failure.unwrap().reason, Reason::Interrupted);

    // But not a folder that only has its name, nor does one count as cloned.
    let dir = world();
    let half = killed(dir.path());
    fs::rename(&half, dir.path().join("elsewhere")).unwrap();
    fs::create_dir(&half).unwrap();
    fs::write(half.join("theirs.txt"), "theirs").unwrap();
    fs::create_dir(dir.path().join("projects/web")).unwrap();
    let clones = next(dir.path()).await;
    assert!(half.join("theirs.txt").exists());
    let interrupted = until(&clones, &only(&clones), |s| !s.state.is_active()).await;
    assert_eq!(interrupted.state, State::Interrupted);
}

async fn a_new_repository_is_made_and_its_key_known_again() {
    let dir = world();
    let mut cfg = ShellConfig::default();
    cfg.fs.allow_unjailed = true;
    let ask = || CreateRequest {
        name: "Web".into(),
        parent: dir.path().join("projects").to_string_lossy().into_owned(),
        key: Some("a click".into()),
    };
    let made = create(ask(), &cfg, &dir.path().join("own")).await.unwrap();
    let folder = dir.path().join("projects").join("web");
    // As a person writes it, without the system's `\\?\` in front.
    assert_eq!(Path::new(&made.path), folder);
    assert!(folder.join(".git").exists() && folder.join("README.md").exists());
    let again = create(ask(), &cfg, &dir.path().join("own")).await.unwrap();
    assert_eq!(again, made);
    assert_eq!(beside(dir.path()), [folder]);
}

/// The next worker, once it has cleared up.
async fn next(dir: &Path) -> Clones {
    let clones = worker(dir);
    let (left, busy) = clones.read_back();
    clones.clone().clear(left, busy).await;
    clones
}

fn only(clones: &Clones) -> String {
    let mut all = clones.status(&StatusRequest::default()).unwrap().clones;
    assert_eq!(all.len(), 1);
    all.remove(0).id
}

/// A worker of its own clones into `dir` and is killed in the middle. Gives
/// the folder git was filling.
fn killed(dir: &Path) -> PathBuf {
    let mut worker = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "the_worker_that_is_killed"])
        .env(DIR, dir)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(120);
    while !dir.join("under-way").exists() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(20));
    }
    worker.kill().unwrap();
    worker.wait().unwrap();
    no_git_is_left();
    let half = beside(dir);
    assert_eq!(half.len(), 1, "{half:?}");
    half[0].clone()
}

#[tokio::test]
#[ignore = "started, and killed, by the other one"]
async fn the_worker_that_is_killed() {
    let dir = PathBuf::from(std::env::var_os(DIR).unwrap());
    let clones = worker(&dir);
    let id = start(&clones, &dir, LARGE).await;
    until(&clones, &id, is_under_way).await;
    fs::write(dir.join("under-way"), "").unwrap();
    std::future::pending::<()>().await;
}
