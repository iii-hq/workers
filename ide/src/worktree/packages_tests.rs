use std::os::unix::fs::{PermissionsExt, symlink};
use std::time::Duration;

use super::*;
use crate::worktree::packages_fit::LOCK;

const LOCKFILE: &str = "lockfileVersion: '9.0'\nimporters:\n  .: {}\n  app/api: {}\n  app/web:\n    dependencies:\n      a: {version: '1'}\n";

fn sh(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(cwd)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Stands in for the disk's own copy, so that these tests run on every disk.
fn plain_copy(from: &Path, to: &Path) -> io::Result<()> {
    let meta = from.symlink_metadata()?;
    if meta.is_symlink() {
        return symlink(fs::read_link(from)?, to);
    }
    if meta.is_file() {
        return fs::copy(from, to).map(|_| ());
    }
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        plain_copy(&entry.path(), &to.join(entry.file_name()))?;
    }
    fs::set_permissions(to, meta.permissions())
}

fn no_copy(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

struct Repo {
    _dir: tempfile::TempDir,
    main: PathBuf,
    worktree: PathBuf,
}

/// A main checkout as pnpm leaves it, and a worktree beside it without packages.
fn repo() -> Repo {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let (main, worktree) = (top.join("repo"), top.join("repo.a"));
    fs::create_dir(&main).unwrap();
    sh(&main, &["init", "-q", "-b", "main"]);
    write(&main.join(".gitignore"), "node_modules/\n");
    write(&main.join(LOCK), LOCKFILE);
    write(&main.join("app/web/package.json"), "{}");
    write(&main.join("app/api/package.json"), "{}");
    sh(&main, &["add", "."]);
    sh(&main, &["commit", "-q", "-m", "first"]);

    write(&main.join(INSTALLED), LOCKFILE);
    let here = main.display();
    write(
        &main.join(WORKSPACE_STATE),
        &format!(r#"{{"projects":{{"{here}":{{}},"{here}/app/web":{{}}}}}}"#),
    );
    write(
        &main.join("node_modules/.pnpm/a@1/node_modules/a/a.js"),
        "a",
    );
    let web = main.join("app/web/node_modules");
    write(&web.join(".vite/deps/a.js"), "kept by vite");
    let tool = web.join(".bin/tool");
    write(
        &tool,
        &format!("#!/bin/sh\nNODE_PATH=\"{here}/node_modules\"\n"),
    );
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    symlink(
        "../../../node_modules/.pnpm/a@1/node_modules/a",
        web.join("a"),
    )
    .unwrap();
    symlink("../../api", web.join("api")).unwrap();

    let folder = worktree.to_str().unwrap();
    sh(&main, &["worktree", "add", "-q", "-b", "a", folder]);
    Repo {
        _dir: dir,
        main,
        worktree,
    }
}

fn cfg() -> ShellConfig {
    let mut cfg = ShellConfig::default();
    cfg.fs.allow_unjailed = true;
    // The disk these tests run on is not the question.
    cfg.worktrees.keep_free_mb = 0;
    cfg
}

async fn bring_to(r: &Repo) -> PackagesResponse {
    bring(&r.main, &r.worktree, &cfg(), plain_copy)
        .await
        .unwrap()
}

/// Nothing was copied, `why` says so, and nothing is left of a try.
async fn is_left(r: &Repo, why: &str) {
    let answer = bring_to(r).await;
    let note = answer.note.unwrap();
    assert!(note.contains(why), "{note}");
    assert_eq!((answer.ready, answer.copied), (false, 0));
    assert_nothing_there(r);
}

fn assert_nothing_there(r: &Repo) {
    assert!(!r.worktree.join(MODULES).exists());
    assert!(!r.worktree.join("app/web/node_modules").exists());
    assert_eq!(sh(&r.worktree, &["status", "--porcelain", "--ignored"]), "");
}

#[tokio::test]
async fn a_worktree_gets_the_packages_as_its_own() {
    let r = repo();
    let answer = bring_to(&r).await;
    assert_eq!((answer.ready, answer.copied, answer.note), (true, 2, None));

    let web = r.worktree.join("app/web/node_modules");
    assert_eq!(fs::read_to_string(web.join("a/a.js")).unwrap(), "a");
    // A project of the repository is the worktree's own, not the other one's.
    let api = web.join("api").canonicalize().unwrap();
    assert_eq!(api, r.worktree.join("app/api"));

    // Prevents: a tool that silently finds packages in the main checkout.
    let tool = fs::read_to_string(web.join(".bin/tool")).unwrap();
    let own = format!("NODE_PATH=\"{}/node_modules\"", r.worktree.display());
    assert!(tool.contains(&own), "{tool}");
    let mode = fs::metadata(web.join(".bin/tool")).unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o755);
    // Prevents: an install that says "Already up to date" and runs none of the
    // repository's own scripts.
    assert!(!r.worktree.join(WORKSPACE_STATE).exists());
    assert!(r.main.join(WORKSPACE_STATE).exists());

    assert!(!web.join(".vite").exists());
    assert_eq!(sh(&r.worktree, &["status", "--porcelain"]), "");
    // The main checkout stays as it was.
    let tool = fs::read_to_string(r.main.join("app/web/node_modules/.bin/tool")).unwrap();
    assert!(tool.contains(&format!("\"{}/node_modules\"", r.main.display())));
    assert!(r.main.join("app/web/node_modules/.vite/deps/a.js").exists());

    // Asked again, the packages are there and stay as they are.
    let again = bring_to(&r).await;
    assert_eq!((again.ready, again.copied, again.note), (true, 0, None));
}

#[tokio::test]
async fn only_packages_the_worktrees_lockfile_asks_for() {
    let r = repo();
    // The main checkout's lockfile is the same, but was never installed.
    write(&r.main.join(INSTALLED), "lockfileVersion: '9.0'\n");
    is_left(&r, "another pnpm-lock.yaml").await;
    // Installed is the right one, but the main checkout is at another by now.
    write(&r.main.join(INSTALLED), LOCKFILE);
    write(&r.main.join(LOCK), "lockfileVersion: '9.0'\n");
    is_left(&r, "another pnpm-lock.yaml").await;
    write(&r.main.join(LOCK), LOCKFILE);
    fs::remove_file(r.main.join(INSTALLED)).unwrap();
    is_left(&r, "installed no packages").await;
}

#[tokio::test]
async fn other_settings_need_an_install_of_their_own() {
    let r = repo();
    write(&r.main.join(".npmrc"), "node-linker=hoisted\n");
    is_left(&r, ".npmrc is not the same").await;

    let r = repo();
    for overrides in [
        r#"{"pnpm":{"overrides":{"a":"2"}}}"#,
        r#"{"resolutions":{"a":"2"}}"#,
    ] {
        write(&r.main.join("package.json"), overrides);
        is_left(&r, "settings in package.json").await;
    }
    fs::remove_file(r.main.join("package.json")).unwrap();
    for checkout in [&r.main, &r.worktree] {
        write(&checkout.join(".npmrc"), "pnpmfile=tools/own.cjs\n");
    }
    let answer = bring_to(&r).await;
    assert!(answer.note.unwrap().contains("names a pnpmfile"));
    for checkout in [&r.main, &r.worktree] {
        fs::remove_file(checkout.join(".npmrc")).unwrap();
    }
    // Prevents: two files nobody could read counting as the same.
    for checkout in [&r.main, &r.worktree] {
        // YAML would take it.
        write(&checkout.join("package.json"), "pnpm: {}");
    }
    let answer = bring_to(&r).await;
    assert!(
        answer
            .note
            .unwrap()
            .contains("package.json could not be read")
    );
    assert!(!r.worktree.join(MODULES).exists());
}

// Prevents: packages with the main checkout's patch, where the branch has
// another one under the same name.
#[tokio::test]
async fn a_changed_patch_needs_an_install_of_its_own() {
    let r = repo();
    let settings = "patchedDependencies:\n  a@1: patches/a.patch\n";
    for checkout in [&r.main, &r.worktree] {
        write(&checkout.join("pnpm-workspace.yaml"), settings);
        write(&checkout.join("patches/a.patch"), "one");
        sh(checkout, &["add", "."]);
        sh(checkout, &["commit", "-q", "-m", "patch"]);
    }
    write(&r.main.join("patches/a.patch"), "two");
    is_left(&r, "patches/a.patch is not the same").await;
    write(&r.main.join("patches/a.patch"), "one");
    assert!(bring_to(&r).await.ready);
}

#[tokio::test]
async fn only_real_folders_of_the_worktree_are_used() {
    let r = repo();
    let elsewhere = r.main.with_file_name("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::remove_dir_all(r.worktree.join("app/web")).unwrap();
    symlink(&elsewhere, r.worktree.join("app/web")).unwrap();
    let answer = bring_to(&r).await;
    assert!(answer.note.unwrap().contains("has no folder app/web"));
    assert!(!r.worktree.join(MODULES).exists());

    let r = repo();
    symlink(&elsewhere, r.worktree.join(MODULES)).unwrap();
    let answer = bring_to(&r).await;
    assert_eq!((answer.ready, answer.copied), (false, 0));
    assert!(answer.note.unwrap().contains("not a folder"));
    assert_eq!(fs::read_dir(&elsewhere).map_or(0, Iterator::count), 0);
}

#[tokio::test]
async fn a_disk_that_cannot_share_files_gets_no_copy() {
    let r = repo();
    let answer = bring(&r.main, &r.worktree, &cfg(), no_copy).await.unwrap();
    assert!(!answer.ready);
    assert!(answer.note.unwrap().contains("cannot share the packages"));
    assert_nothing_there(&r);
}

#[tokio::test]
async fn a_link_out_of_the_repository_stops_it() {
    for target in ["/etc", "../../../../elsewhere", "a/../b"] {
        let r = repo();
        symlink(target, r.main.join("app/web/node_modules/out")).unwrap();
        is_left(&r, "leads out of the repository").await;
    }
}

// Prevents: the clean-up of the copy reaching the packages behind the link.
#[tokio::test]
async fn packages_behind_a_link_are_left_alone() {
    let r = repo();
    let (modules, real) = (r.main.join(MODULES), r.main.with_file_name("real"));
    fs::rename(&modules, &real).unwrap();
    symlink(&real, &modules).unwrap();
    write(&real.join(".cache/kept"), "kept");
    let state = fs::read(r.main.join(WORKSPACE_STATE)).unwrap();
    is_left(&r, "node_modules in the main checkout is a link").await;
    assert!(real.join(".cache/kept").exists());
    assert_eq!(fs::read(r.main.join(WORKSPACE_STATE)).unwrap(), state);
}

#[tokio::test]
async fn packages_git_would_commit_are_not_copied() {
    let r = repo();
    write(&r.worktree.join(".gitignore"), "/node_modules/\n");
    let answer = bring_to(&r).await;
    assert!(answer.note.unwrap().contains("does not ignore"));
    assert!(!r.worktree.join(MODULES).exists());
}

#[tokio::test]
async fn a_folder_that_is_there_stays_and_nothing_comes() {
    let r = repo();
    write(&r.main.join("app/api/node_modules/x/x.js"), "x");
    let there = r.worktree.join("app/web/node_modules");
    write(&there.join("mine"), "mine");
    let answer = bring_to(&r).await;
    assert!(answer.note.unwrap().ends_with("is there already."));
    assert!(there.join("mine").exists());
    assert!(!r.worktree.join(MODULES).exists());
    assert!(!r.worktree.join("app/api/node_modules").exists());
}

/// As newer versions of pnpm write it.
#[tokio::test]
async fn a_lockfile_with_a_document_about_pnpm_itself() {
    let r = repo();
    let whole = format!("---\nlockfileVersion: '9.0'\n\n---\n{LOCKFILE}");
    for checkout in [&r.main, &r.worktree] {
        write(&checkout.join(LOCK), &whole);
        sh(checkout, &["commit", "-q", "-a", "-m", "two documents"]);
    }
    assert!(bring_to(&r).await.ready);
}

#[tokio::test]
async fn packages_that_are_missing_or_made_of_a_folder_need_an_install() {
    let r = repo();
    fs::remove_dir_all(r.main.join("app/web/node_modules")).unwrap();
    is_left(&r, "app/web has no packages").await;

    let r = repo();
    let own =
        "packages:\n  b@file:app/api:\n    resolution: {directory: app/api, type: directory}\n";
    let lock = format!("{LOCKFILE}{own}");
    write(&r.main.join(INSTALLED), &lock);
    for checkout in [&r.main, &r.worktree] {
        write(&checkout.join(LOCK), &lock);
        sh(checkout, &["commit", "-q", "-a", "-m", "a folder"]);
    }
    is_left(&r, "copies of folders").await;
}

#[tokio::test]
async fn only_ordinary_files_are_read() {
    for name in [LOCK, ".npmrc"] {
        let r = repo();
        let _ = fs::remove_file(r.worktree.join(name));
        symlink("/dev/zero", r.worktree.join(name)).unwrap();
        let answer = bring_to(&r).await;
        assert!(answer.note.unwrap().contains("not an ordinary file"));
        assert!(!r.worktree.join(MODULES).exists());
    }
    let r = repo();
    let large = fs::File::create(r.worktree.join(".npmrc")).unwrap();
    large.set_len(65 * 1024 * 1024).unwrap();
    let answer = bring_to(&r).await;
    assert!(answer.note.unwrap().contains("too large"));
}

// Prevents: a full disk or a missing right told as "this disk cannot".
#[tokio::test]
async fn another_error_is_not_a_note() {
    fn denied(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::ErrorKind::PermissionDenied.into())
    }
    let r = repo();
    let failed = bring(&r.main, &r.worktree, &cfg(), denied).await;
    assert_eq!(failed.unwrap_err().code, "S216");
    assert_nothing_there(&r);
}

// Prevents: a program of the repository run by a question to git.
#[tokio::test]
async fn no_program_of_the_repository_runs() {
    let r = repo();
    let (ran, hooks) = (r.main.with_file_name("ran"), r.main.with_file_name("hooks"));
    let program = hooks.join("post-index-change");
    write(
        &program,
        &format!("#!/bin/sh\necho x >> '{}'\ncat\n", ran.display()),
    );
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let program = program.to_str().unwrap();
    write(
        &r.main.join(".git/info/attributes"),
        "* filter=own diff=own\n",
    );
    for (name, value) in [
        ("core.hooksPath", hooks.to_str().unwrap()),
        ("filter.own.clean", program),
        ("filter.own.smudge", program),
        ("diff.own.textconv", program),
        ("core.fsmonitor", program),
    ] {
        sh(&r.main, &["config", name, value]);
    }
    // A file that was written again makes git look into it.
    write(&r.worktree.join(".gitignore"), "node_modules/\n");
    assert!(bring_to(&r).await.ready);
    assert!(!ran.exists());
    // The programs do run when git is asked something that needs them.
    sh(&r.worktree, &["status"]);
    assert!(ran.exists());
}

// Prevents: a branch's name read as a command by a start script.
#[tokio::test]
async fn a_path_scripts_cannot_hold_gets_no_packages() {
    let mut r = repo();
    for name in ["$(date)", "`date`", "a\"b", "a'b"] {
        r.worktree = r.main.with_file_name(format!("repo.{name}"));
        let folder = r.worktree.to_str().unwrap();
        sh(&r.main, &["worktree", "add", "-q", "--detach", folder]);
        is_left(&r, "start scripts cannot hold").await;
    }
}

#[tokio::test]
async fn while_it_is_made_only_its_owner_can_write_there() {
    use std::sync::Mutex;
    static SEEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    fn mode(folder: &Path) -> u32 {
        folder.metadata().unwrap().permissions().mode() & 0o777
    }
    fn looking(from: &Path, to: &Path) -> io::Result<()> {
        let staging = to.parent().unwrap();
        let modes = [mode(staging), mode(staging.parent().unwrap())];
        SEEN.lock().unwrap().extend(modes);
        plain_copy(from, to)
    }
    let r = repo();
    let git = PathBuf::from(sh(&r.worktree, &["rev-parse", "--absolute-git-dir"]));
    fs::set_permissions(&git, fs::Permissions::from_mode(0o775)).unwrap();
    let answer = bring(&r.main, &r.worktree, &cfg(), looking).await.unwrap();
    assert!(answer.ready);
    let seen = SEEN.lock().unwrap();
    assert!(!seen.is_empty());
    // The first one is the try, before anything is changed.
    assert_eq!(seen[..2], [0o700, 0o775]);
    let packages = seen[2..].chunks(2);
    assert!(packages.into_iter().all(|modes| modes == [0o700, 0o755]));
}

// Prevents: people who share a repository locked out of a worktree's git
// folder, or a mode changed where nothing is copied.
#[tokio::test]
async fn a_shared_git_folder_stays_shared() {
    let mode = |folder: &Path| folder.metadata().unwrap().permissions().mode() & 0o777;
    for (shared, copy) in [(true, plain_copy as Copy), (false, no_copy as Copy)] {
        let r = repo();
        if shared {
            sh(&r.main, &["config", "core.sharedRepository", "group"]);
        }
        let git = PathBuf::from(sh(&r.worktree, &["rev-parse", "--absolute-git-dir"]));
        fs::set_permissions(&git, fs::Permissions::from_mode(0o775)).unwrap();
        let answer = bring(&r.main, &r.worktree, &cfg(), copy).await.unwrap();
        assert_eq!((answer.ready, mode(&git)), (shared, 0o775));
    }
}

// Prevents: packages with another path in their start scripts, or other
// patches, taken for a part of these.
#[test]
fn packages_for_another_path_or_patch_are_others() {
    let r = repo();
    let of = |worktree: &Path| fitting(&r.main, worktree).unwrap().packages;
    let first = of(&r.worktree);
    assert_eq!(first, of(&r.worktree));
    let moved = r.main.with_file_name("moved");
    sh(
        &r.main,
        &[
            "worktree",
            "move",
            r.worktree.to_str().unwrap(),
            moved.to_str().unwrap(),
        ],
    );
    assert_ne!(first, of(&moved));

    let with_patch = |text: &str| {
        for checkout in [&r.main, &moved] {
            write(
                &checkout.join("package.json"),
                r#"{"pnpm":{"patchedDependencies":{"a":"p/a.patch"}}}"#,
            );
            write(&checkout.join("p/a.patch"), text);
        }
        of(&moved)
    };
    assert_ne!(with_patch("one"), with_patch("two"));
}

// Prevents: packages moved into a worktree while it is removed or emptied.
#[tokio::test]
async fn it_waits_for_whoever_works_on_the_worktree() {
    let r = repo();
    let held = hold(&real(&r.worktree)).await;
    let cfg = cfg();
    let mut bringing = std::pin::pin!(bring(&r.main, &r.worktree, &cfg, plain_copy));
    let waited = tokio::time::timeout(Duration::from_millis(300), &mut bringing).await;
    assert!(waited.is_err());
    assert_nothing_there(&r);
    drop(held);
    assert!(bringing.await.unwrap().ready);
}

#[tokio::test]
async fn a_full_disk_and_a_denied_folder_get_none() {
    let r = repo();
    let mut full = cfg();
    full.worktrees.keep_free_mb = u64::MAX;
    let answer = bring(&r.main, &r.worktree, &full, plain_copy).await;
    assert!(answer.unwrap().note.unwrap().contains("keep_free_mb"));
    assert_nothing_there(&r);

    let web = r.main.join("app/web");
    for path in [
        web.clone(),
        web.join("node_modules/.bin"),
        r.worktree.join("app/web"),
    ] {
        let mut denying = cfg();
        denying.fs.denylist_paths = vec![path];
        let answer = bring(&r.main, &r.worktree, &denying, plain_copy).await;
        let note = answer.unwrap().note.unwrap();
        assert!(note.ends_with("out of app/web/node_modules."), "{note}");
        assert_nothing_there(&r);
    }
}

#[tokio::test]
async fn two_calls_at_once_copy_once() {
    let r = repo();
    let (a, b) = tokio::join!(bring_to(&r), bring_to(&r));
    assert!(a.ready && b.ready);
    assert_eq!(a.copied + b.copied, 2);
}

// Prevents: a folder nobody can delete, and what a stopped worker left.
#[tokio::test]
async fn a_read_only_folder_and_an_old_try_are_no_obstacle() {
    let r = repo();
    let read_only = r.main.join("app/web/node_modules/locked");
    write(&read_only.join("file"), "x");
    fs::set_permissions(&read_only, fs::Permissions::from_mode(0o555)).unwrap();
    let git = PathBuf::from(sh(&r.worktree, &["rev-parse", "--absolute-git-dir"]));
    write(&git.join(".staging-old/0/half"), "x");
    let answer = bring_to(&r).await;
    fs::set_permissions(&read_only, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(answer.ready);
    assert!(!git.join(".staging-old").exists());
    fs::remove_dir_all(r.worktree.join("app/web/node_modules")).unwrap();
}

/// `create` answers first; the packages follow by themselves, unless the
/// setting is off.
#[tokio::test]
async fn a_new_worktree_gets_them_without_being_asked() {
    use crate::worktree::{CreateRequest, create};
    let r = repo();
    let can_share = clone_dir::probe(&r.main).is_some();
    for (branch, on) in [("on", true), ("off", false)] {
        let mut cfg = cfg();
        cfg.worktrees.packages = on;
        let req = CreateRequest {
            path: r.main.to_string_lossy().into_owned(),
            branch: Some(branch.into()),
            base: None,
            from_remote: false,
            setup: None,
        };
        let made = create(req, Arc::new(cfg), None, None).await.unwrap();
        let modules = Path::new(&made.path).join(MODULES);
        let wait = if on && can_share { 200 } else { 10 };
        for _ in 0..wait {
            if modules.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(modules.exists(), on && can_share, "{branch}");
    }
}

/// As pnpm does when it installs while the copy is being made.
fn copy_while_installing(from: &Path, to: &Path) -> io::Result<()> {
    plain_copy(from, to)?;
    if from.ends_with("repo/node_modules") {
        let lock = fs::File::options()
            .write(true)
            .open(from.join(".pnpm/lock.yaml"))?;
        lock.set_modified(SystemTime::now() + Duration::from_secs(60))?;
    }
    Ok(())
}

#[tokio::test]
async fn an_install_meanwhile_makes_the_copy_worthless() {
    let r = repo();
    let answer = bring(&r.main, &r.worktree, &cfg(), copy_while_installing)
        .await
        .unwrap();
    assert!(
        answer
            .note
            .unwrap()
            .contains("changed while they were copied")
    );
    assert_nothing_there(&r);
}

#[tokio::test]
async fn the_function_takes_a_folder_in_a_worktree_only() {
    let r = repo();
    let ask = |path: &Path| PackagesRequest {
        path: path.to_string_lossy().into_owned(),
        wait_only: false,
    };
    let refused = packages(ask(&r.main.join("app")), Arc::new(cfg())).await;
    assert_eq!(refused.unwrap_err().code, "S223");
    // Whatever this disk can do, a subfolder is taken for its worktree.
    let answer = packages(ask(&r.worktree.join("app/web")), Arc::new(cfg()))
        .await
        .unwrap();
    assert_eq!(answer.ready, r.worktree.join(MODULES).exists());
    assert_eq!(answer.ready, answer.note.is_none());
}

// Prevents: a disk that can do it never being used, unseen: the tests above
// stand in for it. The macOS job runs this one.
#[tokio::test]
async fn the_disks_own_copy_works_where_there_is_one() {
    let r = repo();
    if clone_dir::probe(&r.main).is_none() {
        let must = std::env::var_os("III_TEST_MUST_CLONE").is_some();
        assert!(!must, "no copy-on-write here");
        eprintln!("skipped: no copy-on-write in {}", r.main.display());
        return;
    }
    let answer = bring(&r.main, &r.worktree, &cfg(), clone_dir::clone)
        .await
        .unwrap();
    assert_eq!((answer.ready, answer.copied), (true, 2));
    let file = "node_modules/.pnpm/a@1/node_modules/a/a.js";
    fs::write(r.worktree.join(file), "changed").unwrap();
    assert_eq!(fs::read_to_string(r.main.join(file)).unwrap(), "a");
}

#[test]
fn a_path_is_only_replaced_as_a_whole() {
    let (from, to) = (Path::new("/a/repo"), Path::new("/a/repo.x"));
    let own = |text: &str| {
        let own = with_path(text.as_bytes(), from, to)?;
        Some(String::from_utf8(own).unwrap())
    };
    assert_eq!(
        own("P=/a/repo/m:/a/repo").as_deref(),
        Some("P=/a/repo.x/m:/a/repo.x")
    );
    for other in ["/a/repo.y/m", "/a/repository", "/b/a/repo", "/a/rep", ""] {
        assert_eq!(own(other), None, "{other}");
    }
}

#[tokio::test]
async fn waiting_for_packages_does_not_begin_another_copy() {
    let r = repo();
    let path = real(&r.worktree);
    let held = hold(&path).await;
    let req = PackagesRequest {
        path: path.to_string_lossy().into_owned(),
        wait_only: true,
    };
    let waiting = tokio::spawn(packages(req, Arc::new(cfg())));
    super::super::git::somebody_waits(&path).await;
    drop(held);
    let answer = waiting.await.unwrap().unwrap();
    assert_eq!((answer.ready, answer.copied), (false, 0));
    assert_eq!(
        answer.note.as_deref(),
        Some("This worktree has no node_modules folder.")
    );
    assert_nothing_there(&r);
}
