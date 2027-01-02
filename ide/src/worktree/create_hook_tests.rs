//! A hook that works in other repositories, as one that sets up a checkout does.

use std::os::unix::fs::PermissionsExt;

use super::super::setup::Setups;
use super::super::testing::{Repos, ask, cfg, commit, repos, sh, state};
use super::*;

fn script(file: &Path, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Without git writing them through the worker, as the fast checkout does.
fn filled(r: &Repos, branch: &str) -> PathBuf {
    let folder = r.repo.with_file_name(format!("repo.{branch}"));
    let path = folder.to_str().unwrap();
    let off = ["-c", "core.hooksPath=/dev/null"];
    let add = ["worktree", "add", "-q", "--no-checkout", "-b", branch, path];
    sh(&r.repo, &[&off[..], &add].concat());
    sh(&folder, &[&off[..], &["reset", "-q", "--hard"]].concat());
    folder
}

/// The three ways git can be told where the hooks are, and the folder.
fn places(r: &Repos) -> [(Option<String>, PathBuf); 3] {
    let own = r.repo.with_file_name("hooks");
    [
        (None, r.repo.join(".git/hooks")),
        (Some(own.to_str().unwrap().into()), own),
        (Some(".hooks".into()), r.repo.join(".hooks")),
    ]
}

fn point_to(r: &Repos, set: &Option<String>) {
    match set {
        Some(folder) => sh(&r.repo, &["config", "core.hooksPath", folder]),
        None => String::new(),
    };
}

// Prevents: the repository's hooks running again inside its submodules, where
// they fail, so that the rest of the hook never runs.
#[tokio::test]
async fn a_hook_that_updates_a_submodule_runs_once_and_to_its_end() {
    let r = repos();
    let part = r.repo.with_file_name("part");
    std::fs::create_dir(&part).unwrap();
    sh(&part, &["init", "-q", "-b", "main"]);
    commit(&part, "part.txt", "part");
    let local = ["-c", "protocol.file.allow=always"];
    let add = ["submodule", "add", "-q", part.to_str().unwrap(), "part"];
    sh(&r.repo, &[&local[..], &add].concat());
    sh(&r.repo, &["commit", "-q", "-m", "a submodule"]);

    for (number, (set, hooks)) in places(&r).into_iter().enumerate() {
        let log = r.dir.path().join(format!("ran-{number}"));
        // In the submodule there is no `part` to update, and it fails.
        let text = format!(
            "#!/bin/sh\necho ran >> '{}'\ngit -c protocol.file.allow=always submodule update --init -q part || exit 1\ntouch ../step-$(basename \"$PWD\")\n",
            log.display()
        );
        script(&hooks.join("post-checkout"), &text);
        point_to(&r, &set);

        let plain = CreateRequest {
            from_remote: false,
            ..ask(&r.repo, Some(&format!("plain{number}")))
        };
        let made = create(plain, cfg(), None, None).await.unwrap();
        assert_eq!(made.note, None, "{set:?}");

        let fast = filled(&r, &format!("fast{number}"));
        let config = cfg();
        let at = |dir| At { dir, cfg: &config };
        let found = hooks_of(at(&r.repo)).await.unwrap();
        assert_eq!(post_checkout(at(&fast), &found, None).await, None);

        for folder in [Path::new(&made.path), &fast] {
            assert!(folder.join("part/part.txt").exists(), "{set:?}");
            let name = folder.file_name().unwrap().to_str().unwrap();
            let step = folder.with_file_name(format!("step-{name}"));
            assert!(step.exists(), "{set:?} {name}");
        }
        let ran = std::fs::read_to_string(&log).unwrap();
        assert_eq!(ran.lines().count(), 2, "{set:?}: once for each worktree");
    }
}

// Prevents: a hook that runs git in another folder and changes the new worktree
// instead, and one that calls itself in every clone it makes.
#[tokio::test]
async fn a_hook_hears_nothing_of_this_repository() {
    let r = repos();
    let other = r.repo.with_file_name("other");
    std::fs::create_dir(&other).unwrap();
    sh(&other, &["init", "-q", "-b", "main"]);
    for (number, (set, hooks)) in places(&r).into_iter().enumerate() {
        let (log, clone) = (r.dir.path().join("seen"), format!("clone-{number}"));
        let text = format!(
            "#!/bin/sh\nenv | grep -E '^GIT_(DIR|WORK_TREE|INDEX_FILE|CONFIG_PARAMETERS)=' >> '{log}'\necho ran >> '{log}'\ncd '{other}' && git switch -q -c from-hook-$$\n[ -e '{clone}' ] || git clone -q '{repo}' '{clone}'\n",
            log = log.display(),
            other = other.display(),
            repo = r.remote.display(),
        );
        script(&hooks.join("post-checkout"), &text);
        point_to(&r, &set);
        let _ = std::fs::remove_file(&log);

        let branch = format!("plain{number}");
        let made = create(ask(&r.repo, Some(&branch)), cfg(), None, None)
            .await
            .unwrap();
        assert_eq!(made.note, None, "{set:?}");
        let seen = std::fs::read_to_string(&log).unwrap();
        assert_eq!(seen.trim(), "ran", "{set:?}");
        assert!(other.join(&clone).join("base.txt").exists());

        let branch = format!("fast{number}");
        let fast = filled(&r, &branch);
        std::fs::remove_file(&log).unwrap();
        let config = cfg();
        let at = |dir| At { dir, cfg: &config };
        let found = hooks_of(at(&r.repo)).await.unwrap();
        assert_eq!(post_checkout(at(&fast), &found, None).await, None);
        let seen = std::fs::read_to_string(&log).unwrap();
        assert_eq!(seen.trim(), "ran", "{set:?}");
        assert_eq!(sh(&fast, &["branch", "--show-current"]), branch);
    }
}

// Git runs these too, and leaves out the ones that are not executable.
#[tokio::test]
async fn a_hook_without_its_first_line_runs_and_one_that_is_no_program_does_not() {
    let r = repos();
    let config = cfg();
    let at = |dir| At { dir, cfg: &config };
    let hook = r.repo.join(".git/hooks/post-checkout");
    script(&hook, "echo \"$1 $2 $3\" > ran\n");
    let folder = filled(&r, "a");
    let hooks = hooks_of(at(&r.repo)).await.unwrap();
    assert_eq!(post_checkout(at(&folder), &hooks, None).await, None);
    let (ran, head) = (folder.join("ran"), sh(&folder, &["rev-parse", "HEAD"]));
    let said = std::fs::read_to_string(&ran).unwrap();
    assert_eq!(said.trim(), format!("{} {head} 1", "0".repeat(40)));

    std::fs::remove_file(&ran).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(post_checkout(at(&folder), &hooks, None).await, None);
    assert!(!ran.exists());
    // One that cannot be started has failed.
    script(&hook, "#!/no/such/program\n");
    let note = post_checkout(at(&folder), &hooks, None).await;
    assert!(note.unwrap().contains("hook failed"));
}

// Prevents: a worktree left behind when the hook this worker starts is cancelled.
#[tokio::test]
async fn a_cancel_during_the_hook_of_a_relative_folder_takes_all_of_it_back() {
    let r = repos();
    let began = r.repo.join(".git/began");
    let text = format!("#!/bin/sh\ntouch '{}'\nsleep 60\n", began.display());
    script(&r.repo.join(".hooks/post-checkout"), &text);
    sh(&r.repo, &["config", "core.hooksPath", ".hooks"]);
    let before = state(&r);
    let setups = Setups::new(None);
    let setup = setups.begin("one").unwrap();
    let asked = ask(&r.repo, Some("a"));
    let making = tokio::spawn(create(asked, cfg(), None, Some(setup)));
    while !began.exists() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    setups.cancel("one").await;
    assert!(making.await.unwrap().is_err());
    assert_eq!(state(&r), before);
}

// A hook that ignores TERM must not get the time git needs to undo a checkout.
#[tokio::test]
async fn cancelling_stops_the_hook_and_what_it_started() {
    for relative in [true, false] {
        let r = repos();
        let (hooks, cache) = if relative {
            sh(&r.repo, &["config", "core.hooksPath", ".hooks"]);
            (r.repo.join(".hooks"), None)
        } else {
            // On a disk with clones, the worker starts this one after
            // --no-checkout. Otherwise git itself runs it.
            let cache = Arc::new(CheckoutCache::new(r.repo.with_file_name("kept")));
            cache.remember(&r.repo, &cfg()).await;
            (r.repo.join(".git/hooks"), Some(cache))
        };
        let pids = r.repo.join(".git/pids");
        let text = format!(
            "#!/bin/sh\ntrap '' TERM\nsleep 30 &\necho $$ $! > '{}'\nwait\n",
            pids.display()
        );
        script(&hooks.join("post-checkout"), &text);
        let before = state(&r);
        let setups = Setups::new(None);
        let setup = setups.begin("one").unwrap();
        let asked = ask(&r.repo, Some("a"));
        let making = tokio::spawn(create(asked, cfg(), cache, Some(setup)));
        let wait = async {
            while !pids.metadata().is_ok_and(|file| file.len() > 0) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(30), wait)
            .await
            .unwrap();
        let began = std::time::Instant::now();
        assert!(setups.cancel("one").await.cancelled);
        let took = began.elapsed();
        assert!(took < Duration::from_secs(10), "{took:?}");
        assert_eq!(making.await.unwrap().unwrap_err().code, "S225");
        assert_eq!(state(&r), before);
        let running = std::fs::read_to_string(pids).unwrap();
        let running: Vec<i32> = running
            .split_whitespace()
            .map(|pid| pid.parse().unwrap())
            .collect();
        assert_eq!(running.len(), 2);
        for pid in running {
            let gone = async {
                // SAFETY: signal zero only asks whether it is still there.
                while unsafe { libc::kill(pid, 0) } == 0 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            tokio::time::timeout(Duration::from_secs(5), gone)
                .await
                .expect("the hook or its child is still running");
        }
    }
}
