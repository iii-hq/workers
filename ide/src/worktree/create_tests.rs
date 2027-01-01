use super::super::testing::*;
use super::*;

#[tokio::test]
async fn starts_from_the_remotes_newest_commit_not_the_local_branch() {
    let r = repos();
    let newest = commit(&r.remote, "new.txt", "new on the remote");
    let old = sh(&r.repo, &["rev-parse", "main"]);

    let made = create(ask(&r.repo, Some("feat/a")), cfg(), None, None)
        .await
        .unwrap();

    let folder = PathBuf::from(&made.path);
    assert_eq!(folder, r.repo.with_file_name("repo.feat-a"));
    assert_eq!(sh(&folder, &["rev-parse", "HEAD"]), newest);
    assert_eq!(made.commit.as_deref(), Some(newest.as_str()));
    assert_eq!(made.base.as_deref(), Some("origin/main"));
    assert_eq!((made.created, made.note), (true, None));
    assert_eq!(sh(&folder, &["status", "--porcelain"]), "");
    // The person's own branch stays where it was, and a plain push of the
    // new one does not aim at `main`.
    assert_eq!(sh(&r.repo, &["rev-parse", "main"]), old);
    assert_eq!(
        sh(&r.repo, &["config", "--default", "", "branch.feat/a.merge"]),
        ""
    );
}

#[tokio::test]
async fn from_remote_false_starts_from_what_is_here() {
    let r = repos();
    commit(&r.remote, "new.txt", "new on the remote");
    let here = sh(&r.repo, &["rev-parse", "main"]);
    let mut req = ask(&r.repo, Some("a"));
    req.from_remote = false;
    let made = create(req, cfg(), None, None).await.unwrap();
    assert_eq!((made.commit, made.base), (Some(here), Some("main".into())));
}

#[tokio::test]
async fn local_commits_the_remote_lacks_are_named() {
    let r = repos();
    commit(&r.repo, "mine.txt", "not pushed");
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    let note = made.note.unwrap();
    assert!(
        note.contains("a commit here that is not in origin/main"),
        "{note}"
    );
    assert!(!Path::new(&made.path).join("mine.txt").exists());
}

#[tokio::test]
async fn an_unreachable_remote_still_gives_a_worktree_and_says_so() {
    let r = repos();
    let gone = "https://user:hunter2@127.0.0.1:9/x.git";
    sh(&r.repo, &["remote", "set-url", "origin", gone]);
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    let note = made.note.unwrap();
    assert!(note.contains("Fetching from origin failed"), "{note}");
    assert!(!note.contains("hunter2"), "{note}");

    // Offline with local commits: the note names those as well.
    commit(&r.repo, "mine.txt", "not pushed");
    let made = create(ask(&r.repo, Some("b")), cfg(), None, None)
        .await
        .unwrap();
    let note = made.note.unwrap();
    assert!(note.contains("Fetching from origin failed"), "{note}");
    assert!(
        note.contains("a commit here that is not in origin/main"),
        "{note}"
    );
}

/// Never fetched before, or cleaned away since: there is no old `origin/main`
/// to start from, and the start from here must not pass for the newest.
#[tokio::test]
async fn an_unreachable_remote_nothing_is_known_of_is_named_too() {
    let r = repos();
    let gone = "https://user:hunter2@127.0.0.1:9/x.git";
    sh(&r.repo, &["remote", "set-url", "origin", gone]);
    sh(&r.repo, &["update-ref", "-d", "refs/remotes/origin/main"]);
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!(made.base.as_deref(), Some("main"));
    let note = made.note.unwrap();
    assert!(note.contains("Fetching from origin failed"), "{note}");
    assert!(!note.contains("hunter2"), "{note}");

    // With nothing to start from it is refused, and says why.
    let mut req = ask(&r.repo, Some("b"));
    req.base = Some("dev".into());
    let err = create(req, cfg(), None, None).await.unwrap_err();
    assert_eq!(err.code, "S210");
    let why = "dev is not a commit here. Fetching from origin failed.";
    assert!(err.message.contains(why), "{}", err.message);
}

#[tokio::test]
async fn a_start_that_is_not_the_remotes_newest_says_why() {
    let r = repos();
    // Deleted on the remote, while an old `origin/dev` is still here.
    sh(&r.remote, &["branch", "dev"]);
    sh(&r.repo, &["fetch", "-q"]);
    sh(&r.remote, &["branch", "-D", "dev"]);
    let mut req = ask(&r.repo, Some("a"));
    req.base = Some("dev".into());
    let made = create(req, cfg(), None, None).await.unwrap();
    assert_eq!(made.base.as_deref(), Some("origin/dev"));
    let why = "origin has no branch dev, so this starts from origin/dev as it is here.";
    assert_eq!(made.note.as_deref(), Some(why));

    // Nobody can tell which branch is the default one.
    sh(&r.repo, &["remote", "set-head", "origin", "--delete"]);
    sh(&r.repo, &["branch", "-m", "main", "trunk"]);
    let made = create(ask(&r.repo, Some("b")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!(made.base.as_deref(), Some("HEAD"));
    let why = "No default branch is known here, so this starts from HEAD as it is here.";
    assert_eq!(made.note.as_deref(), Some(why));
}

#[tokio::test]
async fn a_repository_without_a_remote_uses_its_default_branch() {
    let r = repos();
    sh(&r.remote, &["switch", "-q", "-c", "side"]);
    commit(&r.remote, "side.txt", "side");
    let main = sh(&r.remote, &["rev-parse", "main"]);
    let made = create(ask(&r.remote, None), cfg(), None, None)
        .await
        .unwrap();
    assert!(made.branch.starts_with("chat-"), "{}", made.branch);
    assert_eq!((made.commit, made.base), (Some(main), Some("main".into())));
}

#[tokio::test]
async fn an_existing_branch_is_opened_and_its_worktree_given_back() {
    let r = repos();
    sh(&r.repo, &["branch", "topic"]);
    let first = create(ask(&r.repo, Some("topic")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!((first.created, first.base), (true, None));
    // Also when asked from inside another worktree.
    let again = create(
        ask(Path::new(&first.path), Some("topic")),
        cfg(),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!((again.created, &again.path), (false, &first.path));

    sh(&r.repo, &["branch", "taken"]);
    let mut req = ask(&r.repo, Some("taken"));
    req.base = Some("main".into());
    assert!(
        create(req, cfg(), None, None)
            .await
            .unwrap_err()
            .message
            .contains("exists already")
    );
}

#[tokio::test]
async fn two_callers_at_once_end_with_one_whole_worktree() {
    let r = repos();
    let cfg = cfg();
    let (a, b) = tokio::join!(
        create(ask(&r.repo, Some("same")), cfg.clone(), None, None),
        create(ask(&r.repo, Some("same")), cfg.clone(), None, None)
    );
    // One of them makes it. The other is refused, or finds it in git's list
    // already and gets the same one.
    let both = [&a, &b];
    let made = both.iter().filter_map(|r| r.as_ref().ok());
    assert_eq!(made.filter(|r| r.created).count(), 1, "{a:?} {b:?}");
    if let (Ok(a), Ok(b)) = (&a, &b) {
        assert_eq!(a.path, b.path);
    }
    let made = a.or(b).unwrap();
    assert_eq!(sh(Path::new(&made.path), &["status", "--porcelain"]), "");
    assert_eq!(
        sh(Path::new(&made.path), &["branch", "--show-current"]),
        "same"
    );
}

// Prevents: a worktree handed out while its files are still being written.
#[cfg(unix)]
#[tokio::test]
async fn one_that_is_being_made_is_handed_out_when_it_is_whole() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos();
    let (started, go) = (
        r.repo.with_file_name("started"),
        r.repo.with_file_name("go"),
    );
    let hook = r.repo.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let script = format!(
        "#!/bin/sh\ntouch '{}'\nn=0\nwhile [ ! -e '{}' ] && [ $n -lt 200 ]; do sleep 0.1; n=$((n+1)); done\necho whole > whole.txt\n",
        started.display(),
        go.display()
    );
    std::fs::write(&hook, script).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    let first = tokio::spawn(create(ask(&r.repo, Some("a")), cfg(), None, None));
    while !started.exists() {
        assert!(!first.is_finished());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let listed = sh(&r.repo, &["worktree", "list"]);
    assert_eq!(listed.lines().count(), 2, "git lists it already");
    let second = tokio::spawn(create(ask(&r.repo, Some("a")), cfg(), None, None));
    super::super::git::somebody_waits(&r.repo.with_file_name("repo.a")).await;
    assert!(!second.is_finished());
    std::fs::write(&go, "").unwrap();
    let second = second.await.unwrap().unwrap();
    assert!(!second.created);
    assert!(Path::new(&second.path).join("whole.txt").exists());
    let first = first.await.unwrap().unwrap();
    assert_eq!((first.created, first.path), (true, second.path));
}

// Prevents: the path of a worktree that was taken back while a call waited for it.
#[tokio::test]
async fn one_that_was_taken_back_is_made_again() {
    let r = repos();
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    let held = super::super::git::hold(Path::new(&made.path)).await;
    let second = tokio::spawn(create(ask(&r.repo, Some("a")), cfg(), None, None));
    super::super::git::somebody_waits(Path::new(&made.path)).await;
    assert!(!second.is_finished());
    sh(&r.repo, &["worktree", "remove", &made.path]);
    drop(held);
    let second = second.await.unwrap().unwrap();
    assert_eq!((second.created, &second.path), (true, &made.path));
    assert!(Path::new(&second.path).join("base.txt").exists());
}

#[tokio::test]
async fn a_refusal_leaves_nothing_behind() {
    let r = repos();
    std::fs::create_dir(r.repo.with_file_name("repo.a")).unwrap();
    let err = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap_err();
    assert_eq!(err.code, "S213");
    for name in ["@{-1}", "-x", "two words"] {
        assert!(
            create(ask(&r.repo, Some(name)), cfg(), None, None)
                .await
                .is_err(),
            "{name}"
        );
    }
    for base in ["no-such-ref", "--detach"] {
        let mut req = ask(&r.repo, Some("b"));
        req.base = Some(base.into());
        let err = create(req, cfg(), None, None).await.unwrap_err();
        assert!(err.message.contains("not a commit"), "{}", err.message);
    }
    assert_eq!(
        sh(&r.repo, &["branch", "--format=%(refname:short)"]),
        "main"
    );
}

/// A chat that only prefers a worktree tells these apart by the code.
#[tokio::test]
async fn a_folder_that_can_have_no_worktree_says_so_by_its_code() {
    let r = repos();
    let plain = create(ask(r.dir.path(), None), cfg(), None, None)
        .await
        .unwrap_err();
    assert_eq!(plain.code, "S223");
    let empty = r.dir.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    sh(&empty, &["init", "-q", "-b", "main"]);
    let unborn = create(ask(&empty, None), cfg(), None, None)
        .await
        .unwrap_err();
    assert_eq!(unborn.code, "S223", "{}", unborn.message);
    // Once a worktree, whose repository is gone: going on without a word
    // would hide that.
    let broken = r.dir.path().join("broken");
    std::fs::create_dir(&broken).unwrap();
    std::fs::write(broken.join(".git"), "gitdir: /nowhere/at/all").unwrap();
    let lost = create(ask(&broken, None), cfg(), None, None)
        .await
        .unwrap_err();
    assert_eq!(lost.code, "S216", "{}", lost.message);
}

#[tokio::test]
async fn goes_on_in_the_same_subfolder_when_the_worktree_has_it() {
    let r = repos();
    std::fs::create_dir_all(r.remote.join("web/app")).unwrap();
    commit(&r.remote, "web/app/a.txt", "a");
    for sub in ["web/app", "only-here"] {
        std::fs::create_dir_all(r.repo.join(sub)).unwrap();
    }
    let web = create(ask(&r.repo.join("web/app"), Some("a")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!(
        PathBuf::from(&web.folder),
        Path::new(&web.path).join("web/app")
    );
    let lost = create(ask(&r.repo.join("only-here"), Some("b")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!(lost.folder, lost.path);
    // One that is denied is not handed out, the worktree is.
    let mut config = ShellConfig::clone(&cfg());
    config.fs.denylist_paths = vec![r.repo.with_file_name("repo.d").join("web/app")];
    let config = Arc::new(config);
    for created in [true, false] {
        let from = ask(&r.repo.join("web/app"), Some("d"));
        let denied = create(from, config.clone(), None, None).await.unwrap();
        assert_eq!((denied.created, &denied.folder), (created, &denied.path));
    }
    // From one worktree into another.
    let next = create(ask(Path::new(&web.folder), Some("c")), cfg(), None, None)
        .await
        .unwrap();
    assert!(next.folder.ends_with("repo.c/web/app"), "{}", next.folder);
}

fn denying(paths: &[&Path]) -> Arc<ShellConfig> {
    let mut cfg = ShellConfig::default();
    cfg.worktrees.packages = false;
    cfg.fs.denylist_paths = paths.iter().map(|path| path.to_path_buf()).collect();
    // Nobody knows how full the disk is a test runs on.
    cfg.worktrees.keep_free_mb = 0;
    Arc::new(cfg)
}

/// `path` gets no worktree `branch` under `cfg`, and nothing is there after.
async fn denied(r: &Repos, path: &Path, branch: &str, cfg: Arc<ShellConfig>) {
    let before = everything_beside(r);
    let answer = create(ask(path, Some(branch)), cfg, None, None).await;
    let error = answer.expect_err(&format!("{} for {branch}", path.display()));
    // The answer for a folder that is not there: it says nothing about it.
    assert_eq!(error.code, "S211", "{}", error.message);
    assert_eq!(everything_beside(r), before, "{branch}");
    assert_eq!(sh(&r.repo, &["branch", "--list", branch]), "");
}

fn everything_beside(r: &Repos) -> Vec<PathBuf> {
    let beside = std::fs::read_dir(r.repo.parent().unwrap()).unwrap();
    let mut all: Vec<PathBuf> = beside.map(|entry| entry.unwrap().path()).collect();
    all.sort();
    all
}

// Prevents: a worktree in a folder the person has closed.
#[tokio::test]
async fn a_denied_folder_gets_no_worktree() {
    let r = repos();
    let top = r.repo.parent().unwrap();
    // The very folder, one above it, and the repository's own.
    denied(
        &r,
        &r.repo,
        "a",
        denying(&[&r.repo.with_file_name("repo.a")]),
    )
    .await;
    denied(&r, &r.repo, "a", denying(&[top])).await;
    denied(&r, &r.repo, "a", denying(&[&r.repo])).await;
    // A neighbour does not count, also one whose name begins the same.
    let near = denying(&[
        &r.repo.with_file_name("rep"),
        &r.repo.with_file_name("other"),
    ]);
    assert!(
        create(ask(&r.repo, Some("a")), near, None, None)
            .await
            .is_ok()
    );
}

/// A denied folder is the same folder when it is named through a link.
#[cfg(unix)]
#[tokio::test]
async fn a_denied_folder_behind_a_link_gets_none_either() {
    let r = repos();
    let top = r.repo.parent().unwrap().to_path_buf();
    let link = top.join("link");
    std::os::unix::fs::symlink(&top, &link).unwrap();
    let through = link.join("repo");
    // Asked for through the link, and denied by its own name.
    denied(&r, &through, "a", denying(&[&top])).await;
    denied(&r, &through, "a", denying(&[&top.join("repo.a")])).await;
    // Denied through the link, and asked for by its own name.
    denied(&r, &r.repo, "a", denying(&[&link])).await;
    denied(&r, &r.repo, "a", denying(&[&through])).await;
    // The same for a folder that is not there yet.
    denied(&r, &r.repo, "a", denying(&[&link.join("repo.a")])).await;
}

/// A worktree belongs to its repository, wherever its own folder is.
#[tokio::test]
async fn a_denied_repository_gets_none_from_a_worktree_elsewhere() {
    let r = repos();
    let made = create(ask(&r.repo, Some("out")), cfg(), None, None)
        .await
        .unwrap();
    let out = PathBuf::from(made.path);
    denied(&r, &out, "a", denying(&[&r.repo])).await;
    // One that is there already is not handed out from a denied folder.
    let error = create(ask(&r.repo, Some("out")), denying(&[&out]), None, None).await;
    assert_eq!(error.unwrap_err().code, "S211");
}

/// The folder it starts from and the main checkout count, not only the new one.
#[tokio::test]
async fn git_does_not_work_outside_the_host_roots() {
    let r = repos();
    let inside = |roots: &[&Path]| {
        let mut cfg = ShellConfig::default();
        cfg.worktrees.packages = false;
        cfg.fs.host_roots = roots.iter().map(|root| root.to_path_buf()).collect();
        Arc::new(cfg)
    };
    let out = create(ask(&r.repo, Some("out")), cfg(), None, None)
        .await
        .unwrap();
    let out = PathBuf::from(out.path);
    let plain = r.repo.with_file_name("plain");
    std::fs::create_dir(&plain).unwrap();
    // A repository that is not inside: nothing in it changes, no fetch either.
    commit(&r.remote, "newer.txt", "newer on the remote");
    let state = || {
        let refs = sh(&r.repo, &["for-each-ref"]);
        let fetched = r.repo.join(".git/FETCH_HEAD").metadata().ok();
        let fetched = fetched.map(|file| file.modified().unwrap());
        (refs, fetched, everything_beside(&r))
    };
    let before = state();
    let error = create(ask(&r.repo, Some("a")), inside(&[&plain]), None, None).await;
    assert_eq!(error.unwrap_err().code, "S215");
    assert_eq!(state(), before);
    // Refused for where it is, before git was asked whether it is a repository.
    let error = create(ask(&plain, Some("a")), inside(&[&out]), None, None).await;
    assert_eq!(error.unwrap_err().code, "S215");
    // A worktree that is inside, of a repository that is not.
    let error = create(ask(&out, Some("out")), inside(&[&out]), None, None).await;
    assert_eq!(error.unwrap_err().code, "S215");
    // Both inside: it is given back as before.
    let given = create(ask(&out, Some("out")), inside(&[&out, &r.repo]), None, None).await;
    assert!(!given.unwrap().created);
}

#[tokio::test]
async fn a_folder_outside_the_host_roots_is_refused() {
    let r = repos();
    let mut cfg = ShellConfig::default();
    cfg.worktrees.packages = false;
    cfg.fs.host_roots = vec![r.repo.clone()];
    assert!(
        create(ask(&r.repo, Some("a")), Arc::new(cfg), None, None)
            .await
            .is_err()
    );
    assert!(!r.repo.with_file_name("repo.a").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_failing_hook_keeps_the_worktree_and_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos();
    let hook = r.repo.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let says = "fatal: destination path already exists";
    // Git's own exit code too, as a hook that runs git itself can end.
    for (branch, code) in [("a", 3), ("b", 128)] {
        std::fs::write(&hook, format!("#!/bin/sh\necho {says} >&2\nexit {code}\n")).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let made = create(ask(&r.repo, Some(branch)), cfg(), None, None)
            .await
            .unwrap();
        assert!(made.note.unwrap().contains("post-checkout hook failed"));
        assert!(Path::new(&made.path).join("base.txt").exists());
    }
    // And git's own words about this very branch, from a git the hook runs.
    let again = "#!/bin/sh\ngit branch \"$(git branch --show-current)\"\n";
    std::fs::write(&hook, again).unwrap();
    let made = create(ask(&r.repo, Some("c")), cfg(), None, None)
        .await
        .unwrap();
    assert!(made.note.unwrap().contains("post-checkout hook failed"));
    assert!(Path::new(&made.path).join("base.txt").exists());
}

/// A hook of the repository's own, as `sh`.
#[cfg(unix)]
fn after_checkout(r: &Repos, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    let hook = r.repo.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
}

// Prevents: an error, or "cancelled", for a worktree that is there.
#[cfg(unix)]
#[tokio::test]
async fn a_hook_that_breaks_the_settings_does_not_lose_the_worktree() {
    let r = repos();
    let config = r.repo.join(".git/config");
    after_checkout(&r, &format!("echo '[broken' >> '{}'", config.display()));
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    assert!(made.created);
    assert_eq!(made.commit, None);
    assert!(made.note.unwrap().contains("which commit it is on"));
    assert!(Path::new(&made.path).join("base.txt").exists());
}

// Prevents: git's bare words about a setting, while a whole worktree is there.
#[cfg(unix)]
#[tokio::test]
async fn a_hook_that_breaks_the_settings_and_fails_leaves_a_folder_that_is_named() {
    let r = repos();
    let config = r.repo.join(".git/config");
    let before = std::fs::read(&config).unwrap();
    let breaks = format!("echo '[broken' >> '{}'\nexit 1", config.display());
    after_checkout(&r, &breaks);
    let error = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap_err();
    let folder = r.repo.with_file_name("repo.a");
    // Not the code a cancel in this moment would turn into "nothing is left".
    assert_eq!(error.code, "S226");
    let named = format!("{} is there", folder.display());
    assert!(error.message.contains(&named), "{}", error.message);
    assert!(folder.join("base.txt").exists());
    // Git can be asked again, and still has all of it.
    std::fs::write(&config, before).unwrap();
    assert_eq!(sh(&folder, &["branch", "--show-current"]), "a");
    assert_eq!(sh(&folder, &["status", "--porcelain"]), "");
}

/// An empty `core.hooksPath` turns hooks off, and is no reason to refuse.
#[cfg(unix)]
#[tokio::test]
async fn with_hooks_turned_off_there_is_a_worktree_and_no_hook_runs() {
    let r = repos();
    after_checkout(&r, "touch ran.txt");
    sh(&r.repo, &["config", "core.hooksPath", ""]);
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!(made.note, None);
    assert!(Path::new(&made.path).join("base.txt").exists());
    assert!(!Path::new(&made.path).join("ran.txt").exists());
}

/// The fast checkout starts the hook itself: one that is turned off stays off.
#[cfg(unix)]
#[tokio::test]
async fn the_fast_checkout_runs_no_hook_that_is_turned_off() {
    let r = repos();
    after_checkout(&r, "touch ran.txt");
    let cache = Arc::new(CheckoutCache::new(r.repo.with_file_name("kept")));
    let first = create(ask(&r.repo, Some("a")), cfg(), Some(cache.clone()), None)
        .await
        .unwrap();
    let first = PathBuf::from(first.path);
    let ran = first.join("ran.txt");
    std::fs::remove_file(&ran).unwrap();
    cache.remember(&first, &cfg()).await;

    // What it does once the files are there, also on a disk that cannot clone.
    let config = cfg();
    let at = |dir| At { dir, cfg: &config };
    let on = hooks_of(at(&r.repo)).await.unwrap();
    assert_eq!(post_checkout(at(&first), &on, None).await.unwrap(), None);
    assert!(ran.exists(), "the same hook, while hooks are on");
    std::fs::remove_file(&ran).unwrap();
    sh(&r.repo, &["config", "core.hooksPath", ""]);
    let off = hooks_of(at(&r.repo)).await.unwrap();
    assert_eq!(post_checkout(at(&first), &off, None).await.unwrap(), None);
    assert!(!ran.exists());

    let made = create(ask(&r.repo, Some("b")), cfg(), Some(cache), None)
        .await
        .unwrap();
    assert_eq!((made.created, made.note), (true, None));
    assert!(Path::new(&made.path).join("base.txt").exists());
    assert!(!Path::new(&made.path).join("ran.txt").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn the_hooks_are_the_main_checkouts_and_not_the_start_branchs() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos();
    let log = r.dir.path().join("ran.txt");
    // A folder of hooks that is in git, as many repositories have it.
    let hooks_say = |who: &str| {
        let folder = r.repo.join(".hooks");
        std::fs::create_dir_all(&folder).unwrap();
        for name in [
            "post-checkout",
            "post-index-change",
            "reference-transaction",
        ] {
            let hook = folder.join(name);
            let text = format!("#!/bin/sh\necho {who} {name} >> '{}'\n", log.display());
            std::fs::write(&hook, text).unwrap();
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        sh(&r.repo, &["add", ".hooks"]);
        sh(&r.repo, &["commit", "-q", "-m", who]);
    };
    hooks_say("main");
    sh(&r.repo, &["switch", "-q", "-c", "other"]);
    hooks_say("other");
    sh(&r.repo, &["switch", "-q", "main"]);
    sh(&r.repo, &["config", "core.hooksPath", ".hooks"]);
    // Asked for from inside a worktree, too: its hooks are not the main ones.
    let mut from = r.repo.clone();
    for branch in ["a", "b"] {
        let _ = std::fs::remove_file(&log);
        let made = create(
            CreateRequest {
                base: Some("other".into()),
                from_remote: false,
                ..ask(&from, Some(branch))
            },
            cfg(),
            None,
            None,
        )
        .await
        .unwrap();
        let ran = std::fs::read_to_string(&log).unwrap();
        assert!(ran.contains("main post-checkout"), "{ran}");
        assert!(ran.contains("main post-index-change"), "{ran}");
        assert!(!ran.contains("other"), "{ran}");
        from = PathBuf::from(made.path);
    }
    // The hook of a worktree whose files were not written by git.
    let _ = std::fs::remove_file(&log);
    let cfg = cfg();
    let at = |dir| At { dir, cfg: &cfg };
    let hooks = hooks_of(at(&r.repo)).await.unwrap();
    assert_eq!(post_checkout(at(&from), &hooks, None).await.unwrap(), None);
    let ran = std::fs::read_to_string(&log).unwrap();
    assert_eq!(ran.trim(), "main post-checkout");
}

/// Somebody can make the folder during the fetch. A call that is cancelled then has
/// made nothing, and so takes nothing back.
#[tokio::test]
async fn a_cancel_before_git_starts_removes_nobodys_worktree() {
    let r = repos();
    let folder = r.repo.with_file_name("repo.a");
    let theirs = folder.to_str().unwrap();
    sh(&r.repo, &["worktree", "add", "-q", "-b", "a", theirs]);
    std::fs::write(folder.join("mine.txt"), "not committed").unwrap();
    let all = crate::worktree::setup::Setups::new(None);
    let setup = all.begin("chat").unwrap();
    let cancel = tokio::spawn({
        let all = all.clone();
        async move { all.cancel("chat").await }
    });
    while !setup.is_cancelled() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let cfg = cfg();
    let repo = At {
        dir: &r.repo,
        cfg: &cfg,
    };
    assert!(
        add(repo, repo, &folder, "a", None, None, Some(&setup))
            .await
            .is_err()
    );
    assert!(folder.join("mine.txt").exists());
    cancel.abort();
}

#[tokio::test]
async fn a_remote_branch_as_start_point_becomes_the_upstream() {
    let r = repos();
    sh(&r.remote, &["branch", "theirs"]);
    sh(&r.repo, &["fetch", "-q"]);
    let mut req = ask(&r.repo, Some("theirs"));
    (req.base, req.from_remote) = (Some("origin/theirs".into()), false);
    let made = create(req, cfg(), None, None).await.unwrap();
    let upstream = ["rev-parse", "--abbrev-ref", "@{upstream}"];
    assert_eq!(sh(Path::new(&made.path), &upstream), "origin/theirs");
}

#[tokio::test]
async fn a_submodule_gets_no_worktree_and_a_bare_repository_one_beside_it() {
    let r = repos();
    let remote = r.remote.to_string_lossy().into_owned();
    let allow = ["-c", "protocol.file.allow=always"];
    sh(
        &r.repo,
        &[&allow[..], &["submodule", "add", "-q", &remote, "mod"]].concat(),
    );
    let err = create(ask(&r.repo.join("mod"), Some("a")), cfg(), None, None)
        .await
        .unwrap_err();
    assert!(err.message.contains("submodule"), "{}", err.message);

    let bare = r.repo.with_file_name("proj.git");
    sh(
        &r.remote,
        &["clone", "-q", "--bare", ".", &bare.to_string_lossy()],
    );
    let made = create(ask(&bare, Some("feat/b")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!(
        PathBuf::from(made.path),
        r.repo.with_file_name("proj.feat-b")
    );
}

/// A chat that only prefers a worktree goes on in the folder after S223: a
/// repository git cannot read must never end there.
#[tokio::test]
async fn a_repository_git_cannot_read_is_not_a_folder_without_one() {
    let r = repos();
    std::fs::write(r.repo.join(".git/config"), "[core\n").unwrap();
    let err = create(ask(&r.repo, None), cfg(), None, None)
        .await
        .unwrap_err();
    assert_eq!(err.code, "S216", "{}", err.message);
}

#[tokio::test]
async fn a_base_only_the_remote_has_is_found_there() {
    let r = repos();
    sh(&r.remote, &["switch", "-q", "-c", "dev"]);
    let dev = commit(&r.remote, "dev.txt", "dev");
    for (branch, from_remote) in [("a", true), ("b", false)] {
        let mut req = ask(&r.repo, Some(branch));
        (req.base, req.from_remote) = (Some("dev".into()), from_remote);
        let made = create(req, cfg(), None, None).await.unwrap();
        assert_eq!(made.base.as_deref(), Some("origin/dev"));
        assert_eq!(made.commit.as_deref(), Some(dev.as_str()));
    }
    // An expression is looked up here, not asked of the remote.
    let mut req = ask(&r.repo, Some("c"));
    req.base = Some("origin/dev~1".into());
    let made = create(req, cfg(), None, None).await.unwrap();
    assert_eq!(made.base.as_deref(), Some("origin/dev~1"));
    assert_eq!(made.note, None);
}

#[tokio::test]
async fn the_remotes_default_branch_counts_before_a_local_main() {
    let r = repos();
    sh(&r.remote, &["switch", "-q", "-c", "develop"]);
    let develop = commit(&r.remote, "d.txt", "develop");
    sh(&r.repo, &["fetch", "-q"]);
    sh(&r.repo, &["remote", "set-head", "origin", "develop"]);
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!(made.commit, Some(develop));
}

// Prevents: a new branch left behind because its base moved on just before.
#[tokio::test]
async fn a_failed_checkout_leaves_no_branch_also_when_its_base_moved_on() {
    let r = repos();
    sh(&r.repo, &["config", "filter.no.clean", "cat"]);
    sh(&r.repo, &["config", "filter.no.smudge", "false"]);
    sh(&r.repo, &["config", "filter.no.required", "true"]);
    let before = sh(&r.repo, &["rev-parse", "main"]);
    commit(&r.repo, ".gitattributes", "*.no filter=no");
    commit(&r.repo, "file.no", "cannot be checked out");
    let start = Start {
        rev: "main".into(),
        name: "main".into(),
        commit: before,
        note: None,
        remote: Remote::NotAsked,
    };
    let config = cfg();
    let at = At {
        dir: &r.repo,
        cfg: &config,
    };
    let folder = folder_for(&r.repo, "a");
    let refused = add(at, at, &folder, "a", Some(&start), None, None).await;
    assert_eq!(refused.unwrap_err().code, "S216");
    assert!(!folder.exists());
    assert_eq!(sh(&r.repo, &["branch", "--list", "a"]), "");
}

// Prevents: a worktree over something that is there already, an empty folder
// too, which git by itself would take.
#[cfg(unix)]
#[tokio::test]
async fn whatever_has_the_name_already_stays_as_it_is() {
    let r = repos();
    let elsewhere = r.repo.with_file_name("elsewhere");
    let at = |branch: &str| r.repo.with_file_name(format!("repo.{branch}"));
    for dir in [&elsewhere, &at("full"), &at("empty")] {
        std::fs::create_dir(dir).unwrap();
    }
    std::fs::write(at("full").join("theirs.txt"), "theirs").unwrap();
    std::fs::write(at("file"), "a file").unwrap();
    std::os::unix::fs::symlink(&elsewhere, at("link")).unwrap();
    std::os::unix::fs::symlink("no/such/folder", at("dangling")).unwrap();
    for branch in ["full", "empty", "file", "link", "dangling"] {
        let error = create(ask(&r.repo, Some(branch)), cfg(), None, None)
            .await
            .unwrap_err();
        assert_eq!(error.code, "S213", "{branch}: {}", error.message);
    }
    let theirs = std::fs::read_to_string(at("full").join("theirs.txt"));
    assert_eq!(theirs.unwrap(), "theirs");
    assert_eq!(std::fs::read_to_string(at("file")).unwrap(), "a file");
    for empty in [&elsewhere, &at("empty")] {
        assert_eq!(std::fs::read_dir(empty).unwrap().count(), 0);
    }
    assert!(at("link").is_symlink() && at("dangling").is_symlink());
    let branches = sh(&r.repo, &["branch", "--format=%(refname:short)"]);
    assert_eq!(branches, "main");
}

// Prevents: a branch's name that leads the folder somewhere else.
#[tokio::test]
async fn it_is_always_right_beside_the_main_checkout() {
    let r = repos();
    let beside = r.repo.parent().unwrap().to_path_buf();
    for name in [
        "a/b/c",
        "a.b",
        "~x",
        "a\\b",
        "../x",
        "a/../../x",
        "/etc/x",
        "C:x",
    ] {
        match create(ask(&r.repo, Some(name)), cfg(), None, None).await {
            Ok(made) => {
                let folder = PathBuf::from(&made.path);
                assert_eq!(folder.parent(), Some(&*beside), "{name}: {}", made.path);
                let last = folder.file_name().unwrap().to_string_lossy().into_owned();
                assert!(last.starts_with("repo."), "{name}: {last}");
            }
            Err(error) => assert_eq!(error.code, "S210", "{name}: {}", error.message),
        }
    }
    // Also when it is asked for from inside another worktree.
    let first = create(ask(&r.repo, Some("one")), cfg(), None, None)
        .await
        .unwrap();
    let second = ask(Path::new(&first.path), Some("two"));
    let second = create(second, cfg(), None, None).await.unwrap();
    assert_eq!(PathBuf::from(second.path), beside.join("repo.two"));
}

// Prevents: the same, when it moves on once more during the checkout.
#[cfg(unix)]
#[tokio::test]
async fn a_failed_checkout_leaves_no_branch_when_its_base_moves_twice() {
    let r = repos();
    let first = sh(&r.repo, &["rev-parse", "main"]);
    commit(&r.repo, ".gitattributes", "*.no filter=no");
    let second = commit(&r.repo, "file.no", "cannot be checked out");
    let third = commit(&r.repo, "later.txt", "later");
    sh(&r.repo, &["update-ref", "refs/heads/main", &second]);
    let moves = format!("git update-ref refs/heads/main {third}; false");
    sh(&r.repo, &["config", "filter.no.smudge", &moves]);
    sh(&r.repo, &["config", "filter.no.required", "true"]);
    let start = Start {
        rev: "main".into(),
        name: "main".into(),
        commit: first,
        note: None,
        remote: Remote::NotAsked,
    };
    let config = cfg();
    let at = At {
        dir: &r.repo,
        cfg: &config,
    };
    let folder = folder_for(&r.repo, "a");
    assert!(
        add(at, at, &folder, "a", Some(&start), None, None)
            .await
            .is_err()
    );
    assert_eq!(sh(&r.repo, &["rev-parse", "main"]), third);
    assert_eq!(sh(&r.repo, &["branch", "--list", "a"]), "");
}

// Prevents: a branch somebody made anew during the checkout going with its commit.
#[cfg(unix)]
#[tokio::test]
async fn a_failed_checkout_leaves_a_branch_with_a_commit_of_its_own() {
    let r = repos();
    let first = sh(&r.repo, &["rev-parse", "main"]);
    sh(&r.repo, &["switch", "-q", "-c", "side"]);
    let theirs = commit(&r.repo, "theirs.txt", "theirs");
    sh(&r.repo, &["switch", "-q", "main"]);
    commit(&r.repo, ".gitattributes", "*.no filter=no");
    commit(&r.repo, "file.no", "cannot be checked out");
    let anew = format!(
        "git update-ref -d refs/heads/a; git update-ref --create-reflog refs/heads/a {theirs}; false"
    );
    sh(&r.repo, &["config", "filter.no.smudge", &anew]);
    sh(&r.repo, &["config", "filter.no.required", "true"]);
    let start = Start {
        rev: "main".into(),
        name: "main".into(),
        commit: first,
        note: None,
        remote: Remote::NotAsked,
    };
    let config = cfg();
    let at = At {
        dir: &r.repo,
        cfg: &config,
    };
    let folder = folder_for(&r.repo, "a");
    assert!(
        add(at, at, &folder, "a", Some(&start), None, None)
            .await
            .is_err()
    );
    assert_eq!(sh(&r.repo, &["rev-parse", "a"]), theirs);
}

// Prevents: another branch going because the new one's name leads to it by now.
#[cfg(unix)]
#[tokio::test]
async fn a_failed_checkout_leaves_the_branch_a_name_leads_to() {
    let r = repos();
    commit(&r.repo, ".gitattributes", "*.no filter=no");
    let start = commit(&r.repo, "file.no", "cannot be checked out");
    sh(&r.repo, &["branch", "keep"]);
    let leads = "git symbolic-ref refs/heads/a refs/heads/keep; false";
    sh(&r.repo, &["config", "filter.no.smudge", leads]);
    sh(&r.repo, &["config", "filter.no.required", "true"]);
    let mut req = ask(&r.repo, Some("a"));
    req.from_remote = false;
    assert_eq!(
        create(req, cfg(), None, None).await.unwrap_err().code,
        "S216"
    );
    assert_eq!(sh(&r.repo, &["rev-parse", "keep"]), start);
    let all = sh(&r.repo, &["for-each-ref", "--format=%(refname:short)"]);
    assert!(!all.lines().any(|name| name == "a"), "{all}");
}

/// Git does not call a locked worktree without a folder gone.
#[tokio::test]
async fn a_locked_worktree_without_its_folder_is_not_handed_out() {
    let r = repos();
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    sh(&r.repo, &["worktree", "lock", &made.path]);
    std::fs::remove_dir_all(&made.path).unwrap();
    let error = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "S210");
    assert!(
        error.message.contains("unlock and prune"),
        "{}",
        error.message
    );
}

/// A folder's name can end in a space, also the one with the hooks.
#[cfg(unix)]
#[tokio::test]
async fn hooks_in_a_folder_that_ends_in_a_space_run() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos();
    let hooks = r.dir.path().join("my hooks ");
    std::fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("post-checkout");
    std::fs::write(&hook, "#!/bin/sh\ntouch ran.txt\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    sh(
        &r.repo,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    assert!(Path::new(&made.path).join("ran.txt").exists());
}

// Prevents: a disk that is filled up by an ordinary checkout, made after a fast
// one that was to take nothing did not work out.
#[tokio::test]
async fn without_a_fast_checkout_there_has_to_be_room() {
    let r = repos();
    let mut full = ShellConfig::clone(&cfg());
    full.worktrees.keep_free_mb = u64::MAX;
    let repo = At {
        dir: &r.repo,
        cfg: &full,
    };
    let start = base::resolve(repo, None, false, None).await.unwrap();
    let before = state(&r);
    let folder = folder_for(&r.repo, "a");
    // Nothing is kept yet.
    let kept = tempfile::tempdir().unwrap();
    let cache = CheckoutCache::new(kept.path().join("kept"));
    let made = add(repo, repo, &folder, "a", Some(&start), Some(&cache), None).await;
    assert_eq!(made.unwrap_err().code, "S227");
    assert_eq!(state(&r), before);
}

/// Git makes the branch first and finds the folder taken after that.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_taken_in_the_last_moment_leaves_no_branch() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos();
    let folder = r.repo.with_file_name("repo.a");
    let seen = r.repo.with_file_name("seen");
    // Later than any look of this worker: git has made the branch by then.
    let hook = r.repo.join(".git/hooks/reference-transaction");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let script = format!(
        r#"#!/bin/sh
[ "$1" = committed ] || exit 0
while read -r old new ref; do
  if [ "$ref" = refs/heads/a ] && [ ! -e '{seen}' ]; then
    git rev-parse refs/heads/a > '{seen}'
    mkdir '{folder}' && echo theirs > '{folder}/theirs.txt'
  fi
done
exit 0
"#,
        seen = seen.display(),
        folder = folder.display()
    );
    std::fs::write(&hook, script).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let start = Start {
        rev: "origin/main".into(),
        name: "origin/main".into(),
        commit: sh(&r.repo, &["rev-parse", "origin/main"]),
        note: None,
        remote: Remote::Fetched,
    };
    let cfg = cfg();
    let repo = At {
        dir: &r.repo,
        cfg: &cfg,
    };
    assert!(
        add(repo, repo, &folder, "a", Some(&start), None, None)
            .await
            .is_err()
    );
    let made = std::fs::read_to_string(&seen).unwrap();
    assert_eq!(made.trim(), start.commit, "the branch was there");
    assert_eq!(sh(&r.repo, &["branch", "--list", "a"]), "");
    let merge = ["config", "--default", "", "branch.a.merge"];
    assert_eq!(sh(&r.repo, &merge), "");
    assert!(folder.join("theirs.txt").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_process_a_hook_leaves_behind_holds_nothing_up() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos();
    let hook = r.repo.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nsleep 30 &\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let began = std::time::Instant::now();
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!((made.created, made.note), (true, None));
    assert!(began.elapsed() < Duration::from_secs(20));
}

/// `env.inherit` and `env.allow` hold for a hook as they do for `shell::exec`.
#[cfg(unix)]
#[tokio::test]
async fn a_hook_sees_the_environment_shell_exec_gives() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos();
    let hook = r.repo.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nenv > seen.txt\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Cargo sets this for every test; it stands in for the worker's own keys.
    assert!(std::env::var_os("CARGO_PKG_NAME").is_some());
    for (branch, inherit) in [("a", false), ("b", true)] {
        let mut cfg = ShellConfig::default();
        cfg.worktrees.packages = false;
        cfg.fs.allow_unjailed = true;
        cfg.worktrees.keep_free_mb = 0;
        cfg.env.inherit = inherit;
        let made = create(ask(&r.repo, Some(branch)), Arc::new(cfg), None, None)
            .await
            .unwrap();
        let seen = std::fs::read_to_string(Path::new(&made.path).join("seen.txt")).unwrap();
        assert_eq!(seen.contains("CARGO_PKG_NAME="), inherit, "{seen}");
        assert!(seen.contains("PATH="), "{seen}");
    }
}

/// The first worktree leaves a checkout behind, the second is made of it. On
/// a disk that cannot share files both are plain ones, with the same result.
#[cfg(unix)]
#[tokio::test]
async fn a_worktree_from_the_kept_checkout_is_like_a_plain_one() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos();
    std::fs::create_dir_all(r.repo.join(".git/hooks")).unwrap();
    let hook = r.repo.join(".git/hooks/post-checkout");
    std::fs::write(
        &hook,
        "#!/bin/sh\necho \"$1 $2 $3\" > \"$(git rev-parse --git-dir)/ran\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cache = Arc::new(CheckoutCache::new(r.repo.with_file_name("kept")));
    let first = create(ask(&r.repo, Some("a")), cfg(), Some(cache.clone()), None)
        .await
        .unwrap();
    cache.remember(Path::new(&first.path), &cfg()).await;
    let newest = commit(&r.remote, "new.txt", "new on the remote");

    let made = create(ask(&r.repo, Some("feat/b")), cfg(), Some(cache), None)
        .await
        .unwrap();
    let folder = Path::new(&made.path);
    assert_eq!((made.created, made.note), (true, None));
    assert_eq!(sh(folder, &["rev-parse", "HEAD"]), newest);
    assert_eq!(sh(folder, &["branch", "--show-current"]), "feat/b");
    assert_eq!(sh(folder, &["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::read_to_string(folder.join("new.txt")).unwrap(),
        "new on the remote"
    );
    let ran = sh(folder, &["rev-parse", "--git-path", "ran"]);
    let ran = std::fs::read_to_string(folder.join(ran)).unwrap();
    assert_eq!(ran.trim(), format!("{} {newest} 1", "0".repeat(40)));
}

#[tokio::test]
async fn a_worktree_outside_the_allowed_folders_is_not_handed_out() {
    let r = repos();
    let made = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    let mut narrow = ShellConfig::default();
    narrow.worktrees.packages = false;
    narrow.fs.host_roots = vec![r.repo.clone()];
    let error = create(ask(&r.repo, Some("a")), Arc::new(narrow), None, None).await;
    assert!(error.is_err(), "{} was handed out", made.path);
}
