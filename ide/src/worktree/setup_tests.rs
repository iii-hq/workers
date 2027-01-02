use std::path::{Path, PathBuf};

use super::super::create::{CreateRequest, CreateResponse, create};
use super::*;
use crate::config::ShellConfig;

fn sh(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(cwd)
        // As a hook that starts these tests would have them.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A clone of a remote with one commit on `main`.
fn cloned() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let remote = top.join("remote");
    std::fs::create_dir(&remote).unwrap();
    sh(&remote, &["init", "-q", "-b", "main"]);
    std::fs::write(remote.join("base.txt"), "base").unwrap();
    sh(&remote, &["add", "."]);
    sh(&remote, &["commit", "-q", "-m", "base"]);
    sh(&top, &["clone", "-q", "remote", "repo"]);
    (dir, top.join("repo"))
}

async fn make(
    all: &Arc<Setups>,
    repo: &Path,
    id: &str,
    branch: &str,
) -> Result<CreateResponse, FsError> {
    let mut cfg = ShellConfig::default();
    cfg.worktrees.packages = false;
    cfg.fs.allow_unjailed = true;
    // Nobody knows how full the disk is a test runs on.
    cfg.worktrees.keep_free_mb = 0;
    let req = CreateRequest {
        path: repo.to_string_lossy().into_owned(),
        branch: Some(branch.into()),
        base: None,
        from_remote: true,
        setup: Some(id.into()),
    };
    let setup = all.begin(id)?;
    create(req, Arc::new(cfg), None, Some(setup)).await
}

fn answer() -> CreateResponse {
    CreateResponse {
        path: "/w/repo.a".into(),
        folder: "/w/repo.a".into(),
        branch: "a".into(),
        created: true,
        base: None,
        commit: None,
        note: None,
        disk: None,
    }
}

fn step(snapshot: &Snapshot, id: &str) -> Step {
    let found = snapshot.steps.iter().find(|step| step.id == id);
    found.unwrap().clone()
}

async fn until(all: &Setups, id: &str, is: impl Fn(&Snapshot) -> bool) {
    for _ in 0..500 {
        if all.get(id).is_some_and(|snapshot| is(&snapshot)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never got there: {:?}", all.get(id));
}

/// The checkout lasts until somebody stops it.
#[cfg(unix)]
fn endless_checkout(repo: &Path) {
    after_checkout(repo, "sleep 600");
}

/// `script` runs once the files are written.
#[cfg(unix)]
fn after_checkout(repo: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    let hook = repo.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn each_step_is_told_and_what_it_made() {
    let (_dir, repo) = cloned();
    let all = Setups::new(None);
    let made = make(&all, &repo, "chat", "a").await.unwrap();
    let told = all.get("chat").unwrap();
    assert_eq!(told.phase, Phase::Done);
    assert_eq!(told.path.as_deref(), Some(made.path.as_str()));
    assert_eq!(told.branch.as_deref(), Some("a"));
    assert_eq!(told.base.as_deref(), Some("origin/main"));
    let fetch = step(&told, FETCH);
    assert_eq!(fetch.status, Status::Done);
    assert_eq!(fetch.detail.as_deref(), Some("origin/main"));
    let checkout = step(&told, CHECKOUT);
    assert_eq!((checkout.status, checkout.percent), (Status::Done, None));
    for step in [fetch, checkout] {
        assert!(step.started_at_ms <= step.ended_at_ms, "{step:?}");
        assert!(step.ended_at_ms <= told.ended_at_ms, "{step:?}");
    }
    assert_eq!(told.answer, Some(made));
    assert!(all.get("another").is_none());
}

#[tokio::test]
async fn an_unreachable_remote_is_a_warning_without_its_address() {
    let (_dir, repo) = cloned();
    let gone = "https://user:hunter2@127.0.0.1:9/x.git";
    sh(&repo, &["remote", "set-url", "origin", gone]);
    let all = Setups::new(None);
    make(&all, &repo, "chat", "a").await.unwrap();
    let told = all.get("chat").unwrap();
    assert_eq!(told.phase, Phase::Done);
    assert_eq!(step(&told, FETCH).status, Status::Warning);
    let text = serde_json::to_string(&told).unwrap();
    assert!(
        !text.contains("hunter2") && !text.contains("127.0.0.1"),
        "{text}"
    );
}

#[tokio::test]
async fn a_failure_says_why_and_which_step_it_was() {
    let (_dir, repo) = cloned();
    std::fs::create_dir(repo.with_file_name("repo.a")).unwrap();
    let all = Setups::new(None);
    let error = make(&all, &repo, "chat", "a").await.unwrap_err();
    let told = all.get("chat").unwrap();
    assert_eq!(told.phase, Phase::Failed);
    assert_eq!(told.error.as_deref(), Some(error.message.as_str()));
    assert_eq!(told.answer, None);
    assert_eq!(step(&told, CHECKOUT).status, Status::Pending);
}

#[cfg(unix)]
#[tokio::test]
async fn cancelling_takes_back_what_the_call_made_and_nothing_else() {
    let (_dir, repo) = cloned();
    sh(&repo, &["branch", "before"]);
    endless_checkout(&repo);
    let all = Setups::new(None);
    for (id, branch, stays) in [("new", "a", false), ("old", "before", true)] {
        let made = {
            let (all, repo) = (all.clone(), repo.clone());
            tokio::spawn(async move { make(&all, &repo, id, branch).await })
        };
        until(&all, id, |s| step(s, CHECKOUT).status == Status::Running).await;
        // Git has made the folder by the time its hook runs.
        let folder = repo.with_file_name(format!("repo.{branch}"));
        for _ in 0..500 {
            if folder.join("base.txt").exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let answer = all.cancel(id).await;
        assert!(answer.cancelled, "{answer:?}");
        assert_eq!(answer.setup.unwrap().phase, Phase::Cancelled);
        // It is all gone already when the cancel answers.
        assert!(!folder.exists());
        assert_eq!(sh(&repo, &["worktree", "list"]).lines().count(), 1);
        assert_eq!(!sh(&repo, &["branch", "--list", branch]).is_empty(), stays);
        assert_eq!(made.await.unwrap().unwrap_err().code, "S225");
    }
}

#[tokio::test]
async fn cancelling_what_has_ended_removes_nothing() {
    let (_dir, repo) = cloned();
    let all = Setups::new(None);
    let made = make(&all, &repo, "chat", "a").await.unwrap();
    let answer = all.cancel("chat").await;
    assert!(!answer.cancelled);
    assert_eq!(answer.setup.unwrap().phase, Phase::Done);
    assert!(Path::new(&made.path).join("base.txt").exists());
    let unknown = all.cancel("another").await;
    assert_eq!((unknown.cancelled, unknown.setup), (false, None));
}

#[tokio::test]
async fn one_id_is_one_worktree_at_a_time() {
    let all = Setups::new(None);
    let first = all.begin("chat").unwrap();
    assert_eq!(all.begin("chat").err().unwrap().code, "S210");
    assert!(all.begin("other").is_ok());
    assert!(all.begin(" ").is_err() && all.begin(&"x".repeat(201)).is_err());
    first.end(Err(&FsError::new("S216", "no room")));
    let ended = all.get("chat").unwrap();
    // The next try is newer than all that was said about the first.
    let _second = all.begin("chat").unwrap();
    let again = all.get("chat").unwrap();
    assert!(again.revision > ended.revision);
    assert_eq!((again.phase, again.error), (Phase::Running, None));
}

#[tokio::test]
async fn a_call_that_was_dropped_does_not_run_forever() {
    let all = Setups::new(None);
    let setup = all.begin("chat").unwrap();
    setup.step(CHECKOUT, Status::Running, None);
    setup.percent(Some(43));
    drop(setup);
    let told = all.get("chat").unwrap();
    assert_eq!(told.phase, Phase::Failed);
    let checkout = step(&told, CHECKOUT);
    assert_eq!((checkout.status, checkout.percent), (Status::Failed, None));
    assert!(checkout.ended_at_ms.is_some());
    assert!(!all.cancel("chat").await.cancelled);
}

#[tokio::test]
async fn only_the_last_ones_are_kept_and_none_that_runs_goes() {
    let all = Setups::new(None);
    let running = all.begin("running").unwrap();
    for n in 0..KEPT + 5 {
        all.begin(&format!("{n}")).unwrap().end(Ok(&answer()));
    }
    assert!(all.get("4").is_none() && all.get("5").is_some());
    assert_eq!(all.get("running").unwrap().phase, Phase::Running);
    running.end(Ok(&answer()));
    assert_eq!(all.lock().len(), KEPT);
    // It began before all of them and ended after: its page still asks.
    assert!(all.get("running").is_some() && all.get("5").is_none());
}

#[tokio::test]
async fn a_cancel_answers_for_the_try_it_stopped() {
    let all = Setups::new(None);
    let first = all.begin("chat").unwrap();
    let cancel = {
        let all = all.clone();
        tokio::spawn(async move { all.cancel("chat").await })
    };
    first.cancelled().await;
    first.end(Err(&cancelled()));
    // The same id again, before the cancel hears of the end.
    let _second = all.begin("chat").unwrap();
    let answer = cancel.await.unwrap();
    assert!(answer.cancelled);
    assert_eq!(answer.setup.unwrap().phase, Phase::Cancelled);
}

#[cfg(unix)]
#[tokio::test]
async fn a_cancel_that_leaves_the_folder_says_so() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: a plain syscall. Root can remove everything.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_dir, repo) = cloned();
    endless_checkout(&repo);
    let hook = repo.join(".git/hooks/post-checkout");
    let locks = "#!/bin/sh\nmkdir kept && touch kept/file && chmod 500 kept\nsleep 600\n";
    std::fs::write(&hook, locks).unwrap();
    let all = Setups::new(None);
    let made = {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, "chat", "a").await })
    };
    let kept = repo.with_file_name("repo.a").join("kept");
    let mode = |path: &Path| std::fs::metadata(path).map(|m| m.permissions().mode() & 0o777);
    for _ in 0..500 {
        if mode(&kept).is_ok_and(|mode| mode == 0o500) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let answer = all.cancel("chat").await;
    // So that the test's own folder can go.
    std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!answer.cancelled, "{answer:?}");
    let told = answer.setup.unwrap();
    assert_eq!(told.phase, Phase::Failed);
    assert!(told.error.unwrap().contains("repo.a"));
    assert_eq!(made.await.unwrap().unwrap_err().code, "S226");
}

// Prevents: "nothing is left" because git could not be asked about the branch.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_is_left_is_told_also_when_git_fails_after_it() {
    let (_dir, repo) = cloned();
    let config = repo.join(".git/config");
    let whole = std::fs::read(&config).unwrap();
    let started = repo.with_file_name("started");
    let script = format!(
        "echo '[broken' >> '{}'\ntouch '{}'\nsleep 600",
        config.display(),
        started.display()
    );
    after_checkout(&repo, &script);
    let all = Setups::new(None);
    let made = {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, "chat", "a").await })
    };
    for _ in 0..500 {
        if started.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(started.exists());
    let answer = all.cancel("chat").await;
    assert!(!answer.cancelled, "{answer:?}");
    assert!(answer.setup.unwrap().error.unwrap().contains("repo.a"));
    assert_eq!(made.await.unwrap().unwrap_err().code, "S226");
    assert!(repo.with_file_name("repo.a").exists());
    // By hand, as it says: the branch is still there for it.
    std::fs::write(&config, whole).unwrap();
    assert_eq!(sh(&repo, &["branch", "--list", "a"]), "+ a");
}

#[cfg(unix)]
#[tokio::test]
async fn nobody_is_given_a_worktree_a_cancel_can_still_take_back() {
    let (_dir, repo) = cloned();
    endless_checkout(&repo);
    let all = Setups::new(None);
    let start = |id: &'static str| {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, id, "a").await })
    };
    let first = start("first");
    let folder = repo.with_file_name("repo.a");
    for _ in 0..500 {
        if folder.join("base.txt").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Git lists it by now, and its hook still runs.
    assert_eq!(sh(&repo, &["worktree", "list"]).lines().count(), 2);
    let second = start("second");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!second.is_finished());
    std::fs::remove_file(repo.join(".git/hooks/post-checkout")).unwrap();
    assert!(all.cancel("first").await.cancelled);
    assert_eq!(first.await.unwrap().unwrap_err().code, "S225");
    // It makes its own, which nobody takes away.
    let made = second.await.unwrap().unwrap();
    assert!(made.created && folder.join("base.txt").exists());
}

#[tokio::test]
async fn the_end_of_one_try_is_not_the_end_of_the_next() {
    let all = Setups::new(None);
    let first = all.begin("chat").unwrap();
    // What `end` does before the first one is dropped.
    first.change(|snapshot| snapshot.phase = Phase::Failed);
    let second = all.begin("chat").unwrap();
    first.step(FETCH, Status::Failed, None);
    drop(first);
    let told = all.get("chat").unwrap();
    assert_eq!((told.phase, told.error.as_deref()), (Phase::Running, None));
    assert_eq!(step(&told, FETCH).status, Status::Pending);
    second.end(Ok(&answer()));
    assert_eq!(all.get("chat").unwrap().phase, Phase::Done);
}

#[tokio::test]
async fn a_cancel_does_not_wait_in_the_line_of_others() {
    let (_dir, repo) = cloned();
    let all = Setups::new(None);
    // Somebody else fetches from a slow remote.
    let others = super::super::git::hold(&repo).await;
    let made = {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, "chat", "a").await })
    };
    until(&all, "chat", |s| step(s, FETCH).status == Status::Running).await;
    let answer = tokio::time::timeout(Duration::from_secs(5), all.cancel("chat"));
    assert!(answer.await.unwrap().cancelled);
    assert_eq!(made.await.unwrap().unwrap_err().code, "S225");
    assert!(!repo.with_file_name("repo.a").exists());
    drop(others);
}

#[tokio::test]
async fn a_percent_is_told_once_and_goes_with_the_last_file() {
    let all = Setups::new(None);
    let setup = all.begin("chat").unwrap();
    let percent = || step(&all.get("chat").unwrap(), CHECKOUT).percent;
    // Nothing is being written yet.
    setup.percent(Some(3));
    assert_eq!(percent(), None);
    setup.step(CHECKOUT, Status::Running, None);
    setup.percent(Some(43));
    let revision = all.get("chat").unwrap().revision;
    setup.percent(Some(43));
    assert_eq!(all.get("chat").unwrap().revision, revision);
    assert_eq!(percent(), Some(43));
    setup.percent(None);
    assert_eq!(percent(), None);
}

#[cfg(unix)]
#[tokio::test]
async fn cancelling_a_call_that_waits_for_another_leaves_that_ones_worktree() {
    let (_dir, repo) = cloned();
    endless_checkout(&repo);
    let all = Setups::new(None);
    let start = |id: &'static str| {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, id, "a").await })
    };
    let first = start("first");
    let file = repo.with_file_name("repo.a").join("base.txt");
    for _ in 0..500 {
        if file.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let second = start("second");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!second.is_finished());
    let answer = tokio::time::timeout(Duration::from_secs(5), all.cancel("second"));
    assert!(answer.await.unwrap().cancelled);
    assert_eq!(second.await.unwrap().unwrap_err().code, "S225");
    // The first one goes on, with all it has made.
    assert!(file.exists() && !first.is_finished());
    assert_eq!(all.get("first").unwrap().phase, Phase::Running);
    assert_eq!(sh(&repo, &["worktree", "list"]).lines().count(), 2);
    assert!(all.cancel("first").await.cancelled);
}

/// What a person does in a worktree they were given stays, whatever happens to
/// the call that made it.
#[cfg(unix)]
#[tokio::test]
async fn work_in_a_worktree_a_second_call_was_given_outlives_a_cancel_of_the_first() {
    let (_dir, repo) = cloned();
    endless_checkout(&repo);
    let all = Setups::new(None);
    let start = |id: &'static str| {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, id, "a").await })
    };
    let first = start("first");
    let folder = repo.with_file_name("repo.a");
    for _ in 0..500 {
        if folder.join("base.txt").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut second = start("second");
    // Given at once, or only when the first one has ended.
    let early = tokio::time::timeout(Duration::from_secs(2), &mut second).await;
    let work = folder.join("work.txt");
    if early.is_ok() {
        std::fs::write(&work, "an hour of work").unwrap();
    }
    std::fs::remove_file(repo.join(".git/hooks/post-checkout")).unwrap();
    assert!(all.cancel("first").await.cancelled);
    assert!(first.await.unwrap().is_err());
    let given = match early {
        Ok(given) => given,
        Err(_) => {
            let given = second.await;
            std::fs::write(&work, "an hour of work").unwrap();
            given
        }
    };
    let given = given.unwrap().unwrap();
    assert_eq!(Path::new(&given.path), folder);
    assert!(work.exists(), "the cancel deleted the second call's work");
}

#[tokio::test]
async fn a_cancel_after_a_worktree_was_handed_out_removes_nothing() {
    let (_dir, repo) = cloned();
    let all = Setups::new(None);
    let made = make(&all, &repo, "first", "a").await.unwrap();
    let given = make(&all, &repo, "second", "a").await.unwrap();
    assert_eq!((given.created, &given.path), (false, &made.path));
    let work = Path::new(&given.path).join("work.txt");
    std::fs::write(&work, "an hour of work").unwrap();
    for id in ["second", "first"] {
        let answer = all.cancel(id).await;
        assert!(!answer.cancelled);
        assert_eq!(answer.setup.unwrap().phase, Phase::Done);
    }
    assert!(work.exists());
    assert_eq!(sh(&repo, &["worktree", "list"]).lines().count(), 2);
    assert!(!sh(&repo, &["branch", "--list", "a"]).is_empty());
}

/// Cancels a call whose hook has got as far as making `started`.
#[cfg(unix)]
async fn cancelled_in_its_hook(repo: &Path, script: &str) -> Duration {
    let started = repo.with_file_name("started");
    after_checkout(
        repo,
        &script.replace("STARTED", &format!("touch '{}'", started.display())),
    );
    let all = Setups::new(None);
    let made = {
        let (all, repo) = (all.clone(), repo.to_path_buf());
        tokio::spawn(async move { make(&all, &repo, "chat", "a").await })
    };
    for _ in 0..500 {
        if started.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(started.exists());
    let asked = std::time::Instant::now();
    let answer = all.cancel("chat").await;
    let took = asked.elapsed();
    assert!(answer.cancelled, "{answer:?}");
    assert_eq!(made.await.unwrap().unwrap_err().code, "S225");
    assert!(!repo.with_file_name("repo.a").exists());
    assert_eq!(sh(repo, &["branch", "--list", "a"]), "");
    took
}

/// Killed at once, git leaves the lock files it holds in that moment.
#[cfg(unix)]
#[tokio::test]
async fn a_cancel_asks_first_and_waits_for_what_git_started() {
    let (_dir, repo) = cloned();
    let ended = repo.with_file_name("ended");
    let script = format!(
        "trap \"sleep 0.3; touch '{}'; exit 1\" TERM\nSTARTED\nsleep 600 & wait",
        ended.display()
    );
    cancelled_in_its_hook(&repo, &script).await;
    assert!(ended.exists());
}

// Prevents: a hook that will not end, and goes on in a folder that is gone.
#[cfg(unix)]
#[tokio::test]
async fn a_cancel_kills_a_hook_that_does_not_listen() {
    let (_dir, repo) = cloned();
    let pid = repo.with_file_name("pid");
    // What it starts does not listen either.
    let script = format!(
        "trap '' TERM\nsleep 600 &\necho $$ $! > '{}'\nSTARTED\nwait",
        pid.display()
    );
    let took = cancelled_in_its_hook(&repo, &script).await;
    assert!(took < Duration::from_secs(20), "{took:?}");
    for pid in std::fs::read_to_string(pid).unwrap().split_whitespace() {
        let pid: i32 = pid.parse().unwrap();
        let mut lives = true;
        for _ in 0..250 {
            // SAFETY: a plain syscall that only asks.
            lives = unsafe { libc::kill(pid, 0) } == 0;
            if !lives {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!lives, "{pid} goes on");
    }
}

// Prevents: a worktree that git was still making when it was killed, handed out as a
// whole one to whoever asks next.
#[cfg(unix)]
#[tokio::test]
async fn a_git_that_somebody_kills_leaves_nothing_behind() {
    let (_dir, repo) = cloned();
    after_checkout(&repo, "kill -9 $PPID");
    let all = Setups::new(None);
    let error = make(&all, &repo, "chat", "a").await.unwrap_err();
    assert!(
        !repo.with_file_name("repo.a").exists(),
        "it stays: {}",
        error.message
    );
    assert_eq!(sh(&repo, &["branch", "--list", "a"]), "");
    std::fs::remove_file(repo.join(".git/hooks/post-checkout")).unwrap();
    assert!(make(&all, &repo, "again", "a").await.unwrap().created);
}

/// While git makes the branch `a`: `before`, then somebody else's worktree in the
/// place git looks at next, then `after`.
#[cfg(unix)]
fn theirs_comes_first(repo: &Path, before: &str, after: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let theirs = repo.with_file_name("repo.a");
    let once = repo.with_file_name("once");
    let hook = repo.join(".git/hooks/reference-transaction");
    let script = format!(
        r#"#!/bin/sh
[ "$1" = committed ] || exit 0
while read -r old new ref; do
  [ "$ref" = refs/heads/a ] && [ ! -e '{once}' ] || continue
  touch '{once}'
  {before}
  (
    unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX
    git -C '{repo}' worktree add -q -b theirs '{at}' main
  )
  echo mine > '{at}/mine.txt'
  {after}
done
exit 0
"#,
        at = theirs.display(),
        repo = repo.display(),
        once = once.display(),
    );
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, script).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    theirs
}

// Prevents: a cancel that takes away the worktree git itself has just found in its
// place.
#[cfg(unix)]
#[tokio::test]
async fn a_cancel_leaves_the_worktree_git_had_just_failed_on() {
    let (_dir, repo) = cloned();
    let theirs = theirs_comes_first(&repo, "sleep 0.5", "");
    let all = Setups::new(None);
    let made = {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, "chat", "a").await })
    };
    let once = repo.with_file_name("once");
    for _ in 0..500 {
        if once.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(once.exists() && !theirs.exists());
    // Holds up the whole test's runtime: git ends, and nobody has heard of it when
    // the cancel comes.
    for _ in 0..500 {
        if theirs.join("mine.txt").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(500));
    let answer = all.cancel("chat").await;
    assert!(
        theirs.join("mine.txt").exists(),
        "the cancel deleted the worktree git had failed on"
    );
    assert_eq!(sh(&theirs, &["branch", "--show-current"]), "theirs");
    assert!(answer.cancelled, "{answer:?}");
    assert_eq!(made.await.unwrap().unwrap_err().code, "S225");
    assert_eq!(sh(&repo, &["branch", "--list", "a"]), "");
}

// Prevents: a cancel that takes away a worktree git has not even looked at yet.
#[cfg(unix)]
#[tokio::test]
async fn a_cancel_leaves_the_worktree_git_had_not_seen_yet() {
    let (_dir, repo) = cloned();
    let theirs = theirs_comes_first(&repo, "", "sleep 600");
    let all = Setups::new(None);
    let made = {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, "chat", "a").await })
    };
    for _ in 0..500 {
        if theirs.join("mine.txt").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(theirs.join("mine.txt").exists());
    let answer = all.cancel("chat").await;
    assert!(
        theirs.join("mine.txt").exists(),
        "the cancel deleted the worktree git had not seen"
    );
    assert_eq!(sh(&theirs, &["branch", "--show-current"]), "theirs");
    assert!(answer.cancelled, "{answer:?}");
    assert_eq!(made.await.unwrap().unwrap_err().code, "S225");
    assert_eq!(sh(&repo, &["branch", "--list", "a"]), "");
}

// Prevents: somebody told to delete by hand what another one has just put in the
// place of the worktree that was taken back.
#[cfg(unix)]
#[tokio::test]
async fn a_cancel_says_nothing_of_what_comes_after_its_own_folder() {
    let (_dir, repo) = cloned();
    let folder = repo.with_file_name("repo.a");
    let theirs = repo.with_file_name("theirs");
    std::fs::create_dir(&theirs).unwrap();
    std::fs::write(theirs.join("mine.txt"), "mine").unwrap();
    let started = repo.with_file_name("started");
    after_checkout(&repo, &format!("touch '{}'\nsleep 600", started.display()));
    let all = Setups::new(None);
    let made = {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, "chat", "a").await })
    };
    for _ in 0..500 {
        if started.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(started.exists());
    // Without a pause: it has to be there before the worker looks again.
    let moves = {
        let (folder, theirs) = (folder.clone(), theirs.clone());
        std::thread::spawn(move || {
            let until = std::time::Instant::now() + Duration::from_secs(20);
            while folder.symlink_metadata().is_ok() {
                assert!(std::time::Instant::now() < until, "it was never removed");
            }
            std::fs::rename(&theirs, &folder).unwrap();
        })
    };
    let answer = all.cancel("chat").await;
    moves.join().unwrap();
    assert!(folder.join("mine.txt").exists());
    assert!(answer.cancelled, "told to delete theirs: {answer:?}");
    assert_eq!(made.await.unwrap().unwrap_err().code, "S225");
    assert_eq!(sh(&repo, &["branch", "--list", "a"]), "");
}

// Prevents: a folder deleted by guess when git lists it without a branch.
#[cfg(unix)]
#[tokio::test]
async fn a_cancel_names_a_folder_git_lists_without_a_branch() {
    let (_dir, repo) = cloned();
    let started = repo.with_file_name("started");
    let detach = "git update-ref --no-deref HEAD \"$(git rev-parse HEAD)\"";
    let script = format!("{detach}\ntouch '{}'\nsleep 600", started.display());
    after_checkout(&repo, &script);
    let all = Setups::new(None);
    let made = {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, "chat", "a").await })
    };
    for _ in 0..500 {
        if started.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(started.exists());
    let answer = all.cancel("chat").await;
    let folder = repo.with_file_name("repo.a");
    assert!(folder.join("base.txt").exists(), "deleted by guess");
    assert!(!answer.cancelled, "{answer:?}");
    assert!(answer.setup.unwrap().error.unwrap().contains("repo.a"));
    assert_eq!(made.await.unwrap().unwrap_err().code, "S226");
}

/// Still writing the files, git takes its folder back when it is asked to end. The
/// filter it waits for outlives it, and makes a worktree in the same place, by
/// `git worktree add <how>`. It has begun once the second path is there.
#[cfg(unix)]
fn theirs_comes_after(repo: &Path, how: &str) -> (PathBuf, PathBuf) {
    let theirs = repo.with_file_name("repo.a");
    let started = repo.with_file_name("started");
    let script = format!(
        r#"#!/bin/sh
theirs() {{
  while [ -e '{at}' ]; do sleep 0.01; done
  unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX
  git -C '{repo}' -c filter.slow.smudge=cat worktree add -q {how}
  echo mine > '{at}/mine.txt'
  exit 1
}}
trap theirs TERM
touch '{started}'
sleep 600 & wait
"#,
        at = theirs.display(),
        repo = repo.display(),
        started = started.display(),
        how = how.replace("AT", &format!("'{}'", theirs.display())),
    );
    let filter = repo.with_file_name("filter.sh");
    std::fs::write(&filter, script).unwrap();
    let smudge = format!("sh '{}'", filter.display());
    std::fs::write(repo.join(".git/info/attributes"), "*.txt filter=slow\n").unwrap();
    sh(repo, &["config", "filter.slow.smudge", &smudge]);
    (theirs, started)
}

// Prevents: the same, when theirs is on the very branch and this worker is late.
#[cfg(unix)]
#[tokio::test]
async fn a_cancel_leaves_theirs_also_on_the_same_branch() {
    let (_dir, repo) = cloned();
    let (theirs, started) = theirs_comes_after(&repo, "AT a");
    let all = Setups::new(None);
    let made = {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, "chat", "a").await })
    };
    for _ in 0..500 {
        if started.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(started.exists());
    let cancel = {
        let all = all.clone();
        tokio::spawn(async move { all.cancel("chat").await })
    };
    // Far enough for git to be asked, and then nothing here runs until theirs is
    // there: only then does the worker hear that git has ended.
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    for _ in 0..500 {
        if theirs.join("mine.txt").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(theirs.join("mine.txt").exists(), "git was not asked to end");
    let answer = cancel.await.unwrap();
    assert!(
        theirs.join("mine.txt").exists(),
        "the cancel deleted theirs on the same branch"
    );
    assert_eq!(sh(&theirs, &["branch", "--show-current"]), "a");
    assert!(answer.cancelled, "{answer:?}");
    assert_eq!(made.await.unwrap().unwrap_err().code, "S225");
}

// Prevents: a cancel that takes away a worktree somebody else has made where git
// had just cleaned up its own.
#[cfg(unix)]
#[tokio::test]
async fn a_cancel_leaves_what_somebody_made_after_git_had_cleaned_up() {
    let (_dir, repo) = cloned();
    let (theirs, started) = theirs_comes_after(&repo, "-b theirs AT main");
    let all = Setups::new(None);
    let made = {
        let (all, repo) = (all.clone(), repo.clone());
        tokio::spawn(async move { make(&all, &repo, "chat", "a").await })
    };
    for _ in 0..500 {
        if started.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(started.exists());
    let answer = all.cancel("chat").await;
    assert!(
        theirs.join("mine.txt").exists(),
        "the cancel deleted somebody else's worktree"
    );
    assert_eq!(sh(&theirs, &["branch", "--show-current"]), "theirs");
    assert!(answer.cancelled, "{answer:?}");
    assert_eq!(made.await.unwrap().unwrap_err().code, "S225");
    assert_eq!(sh(&repo, &["branch", "--list", "a"]), "");
}

#[tokio::test]
async fn a_cancel_has_its_answer_also_when_the_id_was_used_again_at_once() {
    let all = Setups::new(None);
    let first = all.begin("chat").unwrap();
    let cancel = {
        let all = all.clone();
        tokio::spawn(async move { all.cancel("chat").await })
    };
    first.cancelled().await;
    // What `end` does, before the first one is dropped.
    first.change(|snapshot| snapshot.finish(Phase::Cancelled, now_ms()));
    let _second = all.begin("chat").unwrap();
    let answer = cancel.await.unwrap();
    assert!(answer.cancelled, "{answer:?}");
    assert_eq!(answer.setup.unwrap().phase, Phase::Cancelled);
    drop(first);
    assert_eq!(all.get("chat").unwrap().phase, Phase::Running);
}
