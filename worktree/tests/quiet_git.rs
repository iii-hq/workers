//! What git starts for the worker in a repository whose settings name
//! programs: none of them to look at a worktree, and no hook to change one.
#![cfg(unix)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use support::{
    TestEnv, commit_file, create_request, git, head_sha, init_repo, make_env, test_config,
};
use worktree::error::codes;
use worktree::functions::{create, get, land, list, remove, status};
use worktree::land::run_step;
use worktree::state;
use worktree::types::{LandPhase, WorktreeStatus};

/// Programs for a repository's settings to name. Each one leaves a note when
/// it runs.
struct Programs(tempfile::TempDir);

impl Programs {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn write(&self, path: &Path, name: &str, then: &str) {
        let note = self.0.path().join(format!("{name}.ran"));
        let script = format!("#!/bin/sh\n: > '{}'\n{then}\n", note.display());
        std::fs::write(path, script).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The path of a program that notes it ran and then does `then`.
    fn add(&self, name: &str, then: &str) -> String {
        let path = self.0.path().join(name);
        self.write(&path, name, then);
        path.to_str().unwrap().to_string()
    }

    /// The programs that ran since the last call.
    fn ran(&self) -> Vec<String> {
        let mut ran = Vec::new();
        for entry in std::fs::read_dir(self.0.path()).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "ran") {
                std::fs::remove_file(&path).unwrap();
                ran.push(path.file_stem().unwrap().to_str().unwrap().to_string());
            }
        }
        ran.sort();
        ran
    }
}

/// Git that may fail, as a conflict does.
fn plain(dir: &Path, args: &[&str]) {
    let mut git = std::process::Command::new("git");
    git.args(args).current_dir(dir).output().unwrap();
}

/// A `shown` file on disk is `stored` in the repository.
fn add_filter(repo: &Path, programs: &Programs) {
    let clean = programs.add("clean", "exec sed s/shown/stored/");
    let smudge = programs.add("smudge", "exec sed s/stored/shown/");
    git(repo, &["config", "filter.f.clean", &clean]);
    git(repo, &["config", "filter.f.smudge", &smudge]);
    git(repo, &["config", "filter.f.required", "true"]);
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap()
}

async fn status_of(env: &TestEnv, worktree_id: &str) -> WorktreeStatus {
    let worktree_id = worktree_id.to_string();
    status::handle(&env.deps, status::Request { worktree_id })
        .await
        .unwrap()
        .status
}

/// Land into `main`, keeping the worktree; the phase it got to, and what
/// stopped it.
async fn land(env: &TestEnv, worktree_id: &str) -> (LandPhase, Option<String>) {
    let request = land::Request {
        worktree_id: worktree_id.to_string(),
        target_branch: "main".into(),
        test_cmd: None,
        force_restart: false,
        keep: true,
    };
    let job = land::handle(&env.deps, request).await.unwrap().job_id;
    let cfg = env.deps.cfg().await;
    run_step(&env.deps.land_deps(&cfg), &job).await.unwrap();
    let job = state::get_job(env.state.as_ref(), &job).await.unwrap();
    job.map(|job| (job.phase, job.blocked_code)).unwrap()
}

#[tokio::test]
async fn status_get_and_list_run_nothing_the_worktree_names() {
    let tmp = tempfile::tempdir().unwrap();
    let programs = Programs::new();
    let env = make_env(tmp.path(), test_config(tmp.path()));
    let (repo, lib) = (tmp.path().join("repo"), tmp.path().join("lib"));
    init_repo(&lib);
    init_repo(&repo);
    let attributes = "*.f filter=f\n*.kept merge=keep\n*.diff diff=d\n";
    commit_file(&repo, ".gitattributes", attributes, "attributes");
    for file in ["a.f", "a.kept", "a.diff", "same.txt"] {
        commit_file(&repo, file, "one\n", file);
    }
    let url = lib.to_str().unwrap();
    let file = "protocol.file.allow=always";
    git(&repo, &["-c", file, "submodule", "add", "-q", url, "sub"]);
    git(&repo, &["commit", "-q", "-m", "sub"]);

    let made = create::handle(&env.deps, create_request(&repo)).await;
    let worktree_id = made.unwrap().worktree_id;
    let record = state::get_record(env.state.as_ref(), &worktree_id).await;
    let wt = PathBuf::from(record.unwrap().unwrap().path);
    git(&wt, &["-c", file, "submodule", "update", "-q", "--init"]);
    // Both sides change a file whose merge driver keeps the target's.
    commit_file(&repo, "a.kept", "target\n", "target side");
    commit_file(&wt, "a.kept", "branch\n", "branch side");

    add_filter(&repo, &programs);
    for (key, then) in [
        ("core.fsmonitor", ""),
        ("diff.external", ""),
        ("diff.d.command", ""),
        ("diff.d.textconv", "exec cat \"$1\""),
        ("merge.keep.driver", ""),
        ("hook.named.command", ""),
    ] {
        git(&repo, &["config", key, &programs.add(key, then)]);
    }
    git(&repo, &["config", "hook.named.event", "post-index-change"]);
    let hook = repo.join(".git/hooks/post-index-change");
    programs.write(&hook, "hook", "");
    let sub = wt.join("sub");
    for (key, then) in [("core.fsmonitor", ""), ("filter.in.clean", "exec cat")] {
        let program = programs.add(&format!("sub.{key}"), then);
        git(&sub, &["config", key, &program]);
    }
    std::fs::write(sub.join(".gitattributes"), "* filter=in\n").unwrap();
    // As long as they were: git has to compare what is in them.
    for (file, body) in [
        ("a.f", "two\n"),
        ("a.diff", "two\n"),
        ("sub/README.md", "HELLO\n"),
    ] {
        std::fs::write(wt.join(file), body).unwrap();
    }
    // A new date and the same body: git writes the index, and tells a hook.
    let touch = |seconds| {
        let date = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        let same = std::fs::File::options()
            .write(true)
            .open(wt.join("same.txt"));
        same.unwrap().set_modified(date).unwrap();
    };

    touch(1_000);
    plain(&wt, &["status", "--porcelain=v2"]);
    plain(&wt, &["merge-tree", "--write-tree", "main", "HEAD"]);
    let mut ran = programs.ran();
    // A git that does not know hooks with a name leaves that one alone.
    ran.retain(|name| name != "hook.named.command");
    let expected = [
        "clean",
        "core.fsmonitor",
        "hook",
        "merge.keep.driver",
        "sub.core.fsmonitor",
        "sub.filter.in.clean",
    ];
    assert_eq!(ran, expected, "plain git");

    touch(2_000);
    let seen = status_of(&env, &worktree_id).await;
    assert_eq!(programs.ran(), Vec::<String>::new(), "status");
    // Two files and the submodule.
    assert_eq!((seen.staged, seen.unstaged), (0, 3), "{seen:?}");
    assert!(!seen.integrated, "{seen:?}");
    assert!(seen.diffstat.contains("1 file changed"), "{seen:?}");

    touch(3_000);
    let request = get::Request {
        worktree_id: worktree_id.clone(),
    };
    let got = get::handle(&env.deps, request).await.unwrap();
    assert_eq!(programs.ran(), Vec::<String>::new(), "get");
    assert_eq!(got.status.unwrap().unstaged, 3);

    touch(4_000);
    let request = list::Request {
        repo_path: Some(repo.to_string_lossy().into_owned()),
        session_id: None,
        include_status: true,
    };
    let listed = list::handle(&env.deps, request).await.unwrap();
    assert_eq!(programs.ran(), Vec::<String>::new(), "list");
    assert_eq!(listed.worktrees[0].status.as_ref().unwrap().unstaged, 3);
}

/// The blobs a partial clone lacks stay where they are; what the status says
/// without them is still said.
#[tokio::test]
async fn a_status_fetches_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let programs = Programs::new();
    let env = make_env(tmp.path(), test_config(tmp.path()));
    let (origin, repo) = (tmp.path().join("origin"), tmp.path().join("repo"));
    init_repo(&origin);
    let base = head_sha(&origin);
    commit_file(&origin, "README.md", "newer\n", "newer");
    git(&origin, &["config", "uploadpack.allowFilter", "true"]);
    let url = format!("file://{}", origin.display());
    let clone = ["clone", "-q", "--filter=blob:none", &url, "repo"];
    git(tmp.path(), &clone);
    let made = create::handle(&env.deps, create_request(&repo)).await;
    let made = made.unwrap();
    let wt = Path::new(&made.path);
    // Made from the commit before, whose file was never checked out here.
    let store = env.state.as_ref();
    let record = state::get_record(store, &made.worktree_id).await;
    let mut record = record.unwrap().unwrap();
    record.base_sha = base.clone();
    state::put_record(store, &record).await.unwrap();
    let fetch = programs.add("fetch", "exit 1");
    git(wt, &["config", "remote.origin.uploadpack", &fetch]);
    git(wt, &["config", "protocol.file.allow", "always"]);

    plain(wt, &["diff", "--shortstat", &format!("{base}..HEAD")]);
    assert_eq!(programs.ran(), ["fetch"], "plain git");
    let request = status::Request {
        worktree_id: made.worktree_id.clone(),
    };
    let seen = status::handle(&env.deps, request).await;
    assert_eq!(programs.ran(), Vec::<String>::new());
    let seen = seen.unwrap().status;
    assert!(seen.clean, "{seen:?}");
    assert_eq!((seen.ahead, seen.diffstat.as_str()), (1, ""));
}

/// A submodule is asked about by itself, and what is in it still counts.
#[tokio::test]
async fn work_in_a_submodule_keeps_its_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let env = make_env(tmp.path(), test_config(tmp.path()));
    let file = "protocol.file.allow=always";
    let [inner, outer, repo] = ["inner", "outer", "repo"].map(|name| tmp.path().join(name));
    init_repo(&inner);
    for (into, from) in [(&outer, &inner), (&repo, &outer)] {
        init_repo(into);
        let url = from.to_str().unwrap();
        git(into, &["-c", file, "submodule", "add", "-q", url, "sub"]);
        git(into, &["commit", "-q", "-m", "sub"]);
    }
    let made = create::handle(&env.deps, create_request(&repo)).await;
    let made = made.unwrap();
    let wt = Path::new(&made.path);
    assert!(status_of(&env, &made.worktree_id).await.clean);
    let update = ["submodule", "update", "-q", "--init", "--recursive"];
    git(wt, &[&["-c", file], &update[..]].concat());
    assert!(status_of(&env, &made.worktree_id).await.clean);

    for work in ["sub/README.md", "sub/new.txt", "sub/sub/new.txt"] {
        let path = wt.join(work);
        let before = std::fs::read(&path).ok();
        std::fs::write(&path, "work\n").unwrap();
        let seen = status_of(&env, &made.worktree_id).await;
        assert_eq!((seen.clean, seen.unstaged), (false, 1), "{work}: {seen:?}");
        let request = remove::Request {
            worktree_id: made.worktree_id.clone(),
            force: false,
            delete_branch: false,
        };
        let refused = remove::handle(&env.deps, request).await.unwrap_err();
        assert_eq!(refused.code, codes::DIRTY, "{work}");
        match before {
            Some(body) => std::fs::write(&path, body).unwrap(),
            None => std::fs::remove_file(&path).unwrap(),
        }
    }
    // One line in git's own status too, whatever changed about it.
    commit_file(&wt.join("sub"), "new.txt", "work\n", "work");
    std::fs::write(wt.join("sub/README.md"), "work\n").unwrap();
    assert_eq!(status_of(&env, &made.worktree_id).await.unstaged, 1);
}

#[tokio::test]
async fn writes_keep_filters_and_run_no_hook() {
    let tmp = tempfile::tempdir().unwrap();
    let programs = Programs::new();
    let env = make_env(tmp.path(), test_config(tmp.path()));
    let repo = tmp.path().join("repo");
    init_repo(&repo);
    commit_file(&repo, ".gitattributes", "*.f filter=f\n", "attributes");
    commit_file(&repo, "a.f", "stored\n", "a.f");
    add_filter(&repo, &programs);
    for hook in [
        "post-checkout",
        "post-commit",
        "post-index-change",
        "post-merge",
        "post-rewrite",
        "pre-rebase",
        "reference-transaction",
    ] {
        programs.write(&repo.join(".git/hooks").join(hook), hook, "");
        let named = programs.add(&format!("named-{hook}"), "");
        git(
            &repo,
            &["config", &format!("hook.my-{hook}.command"), &named],
        );
        git(&repo, &["config", &format!("hook.my-{hook}.event"), hook]);
    }
    programs.ran();

    let only_filters = |what: &str| {
        let ran = programs.ran();
        let filters = ["clean".to_string(), "smudge".to_string()];
        assert!(
            ran.iter().all(|name| filters.contains(name)),
            "{what}: {ran:?}"
        );
    };
    let made = create::handle(&env.deps, create_request(&repo)).await;
    let made = made.unwrap();
    only_filters("create");
    let wt = Path::new(&made.path);
    assert_eq!(read(wt.join("a.f")), "shown\n");

    // Main moves, so the land has a commit to replay.
    commit_file(&repo, "main.f", "shown on main\n", "main");
    commit_file(wt, "b.f", "shown too\n", "b.f");
    // Loose objects enough, and old enough, for git to tidy up after a merge.
    for (key, value) in [
        ("gc.recentObjectsHook", &*programs.add("recent-objects", "")),
        ("gc.auto", "1"),
        ("gc.autoDetach", "false"),
        ("maintenance.strategy", "gc"),
    ] {
        git(&repo, &["config", key, value]);
    }
    for body in ["loose 11\n", "loose 258\n", "loose 558\n"] {
        std::fs::write(tmp.path().join("loose"), body).unwrap();
        let object = git(&repo, &["hash-object", "-w", "../loose"]);
        assert!(object.starts_with("17"), "the folder git counts in");
        let path = repo.join(".git/objects/17").join(&object[2..]);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH).unwrap();
    }
    programs.ran();
    assert_eq!(land(&env, &made.worktree_id).await, (LandPhase::Done, None));
    only_filters("land");
    assert_eq!(read(wt.join("main.f")), "shown on main\n");
    assert_eq!(read(repo.join("b.f")), "shown too\n");
    assert_eq!(git(&repo, &["show", "main:b.f"]), "stored too");
}

/// The filters are off for a status, and a file they made is as checked out.
#[tokio::test]
async fn a_filtered_file_does_not_make_a_worktree_dirty() {
    let tmp = tempfile::tempdir().unwrap();
    let programs = Programs::new();
    let env = make_env(tmp.path(), test_config(tmp.path()));
    let repo = tmp.path().join("repo");
    init_repo(&repo);
    add_filter(&repo, &programs);
    commit_file(&repo, ".gitattributes", "*.f filter=f\n", "attributes");
    commit_file(&repo, "a.f", "shown\n", "a.f");
    let made = create::handle(&env.deps, create_request(&repo)).await;
    let made = made.unwrap();
    let seen = status_of(&env, &made.worktree_id).await;
    assert!(seen.clean, "after create: {seen:?}");
    for file in ["b.f", "c.f"] {
        commit_file(&repo, &format!("main-{file}"), "shown\n", "main");
        commit_file(Path::new(&made.path), file, "shown\n", file);
        let landed = land(&env, &made.worktree_id).await;
        assert_eq!(landed, (LandPhase::Done, None), "{file}");
        let seen = status_of(&env, &made.worktree_id).await;
        assert!(seen.clean, "after landing {file}: {seen:?}");
    }
    // What was changed since is still seen, and still stops a land.
    std::fs::write(Path::new(&made.path).join("b.f"), "shown 2\n").unwrap();
    let (phase, blocked) = land(&env, &made.worktree_id).await;
    assert_eq!(phase, LandPhase::Preflight);
    assert_eq!(blocked.as_deref(), Some(codes::DIRTY));
}
