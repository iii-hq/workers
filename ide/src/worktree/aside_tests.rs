use std::time::Duration;

use super::super::create::create;
use super::super::elsewhere::Remotes;
use super::super::list::listed;
use super::super::remove::{self, AFTER_THE_LOOK, Order};
use super::super::testing::*;
use super::*;

/// The part after the first look, with something happening in between.
async fn delete_after(r: &Repos, folder: &Path, between: impl FnOnce()) -> Vec<String> {
    let cfg = cfg();
    let repo = At {
        dir: &r.repo,
        cfg: &cfg,
    };
    let all = listed(repo).await.unwrap();
    let wt = all.iter().find(|wt| wt.path == folder).unwrap();
    let marked = mark::of(&r.repo.join(".git"), folder).unwrap();
    let order = Order {
        remotes: &Remotes::default(),
        terminals: None,
        nobody_there: true,
        dry_run: false,
    };
    between();
    remove::delete(repo, wt, &marked, &order).await.unwrap()
}

/// Under its own name, not locked, and git works in it.
fn is_back(r: &Repos, folder: &Path) {
    assert!(gone(&place_of(folder)));
    sh(folder, &["rev-parse", "--verify", "HEAD"]);
    sh(folder, &["ls-files", "--error-unmatch", "base.txt"]);
    let list = sh(&r.repo, &["worktree", "list", "--porcelain"]);
    assert!(
        !list.contains("locked") && !list.contains("prunable"),
        "{list}"
    );
}

// Prevents: a full disk that no worktree can be removed from.
#[tokio::test]
async fn on_a_full_disk_it_gives_up_what_was_kept_for_that() {
    let r = repos();
    let folder = made(&r, "a").await;
    let admin = admin(&folder);
    let reserve = admin.join(mark::RESERVE);
    assert_eq!(reserve.metadata().unwrap().len(), 16 << 10);
    FULL.set(true);
    let aside = Aside::put(&folder, &admin).unwrap();
    assert!(!folder.exists() && !reserve.exists());
    // It has one again when it comes back.
    aside.back().unwrap();
    is_back(&r, &folder);
    assert!(reserve.exists());
    drop(aside);
    FULL.set(false);
    goes(&folder).await;
}

// Prevents: a link in git's folder that makes this worker write somewhere else.
#[cfg(unix)]
#[tokio::test]
async fn nothing_is_written_through_a_link() {
    let r = repos();
    let folder = made(&r, "a").await;
    let admin = admin(&folder);
    let elsewhere = r.repo.with_file_name("elsewhere");
    for name in [mark::RESERVE, mark::FILE] {
        fs::remove_file(admin.join(name)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, admin.join(name)).unwrap();
    }
    mark::reserve(&admin);
    let (dir, cfg) = (folder.as_path(), cfg());
    let mark = mark::Mark::new("a".into(), None, Default::default());
    mark::write(At { dir, cfg: &cfg }, &mark).await;
    assert!(gone(&elsewhere));
}

#[tokio::test]
async fn what_appears_after_the_first_look_keeps_it() {
    let r = repos();
    ignore(&r, ".env\n");
    let folder = made(&r, "a").await;
    let new = folder.join("new.txt");
    let env = folder.join(".env");

    let found = delete_after(&r, &folder, || write(&new, "new")).await;
    assert_eq!(found, ["has untracked files"]);
    is_back(&r, &folder);
    assert_eq!(fs::read_to_string(&new).unwrap(), "new");
    fs::remove_file(&new).unwrap();

    let found = delete_after(&r, &folder, || write(&env, "KEY=1")).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].ends_with("such as .env"), "{found:?}");
    is_back(&r, &folder);
    fs::remove_file(&env).unwrap();

    // Git's status says nothing of this one, nor of what is in it.
    ignore(&r, "node_modules/\n");
    let inner = folder.join("node_modules/inner");
    let path = inner.to_string_lossy();
    let add = ["worktree", "add", "-q", "-b", "inner", &path];
    let found = delete_after(&r, &folder, || drop(sh(&r.repo, &add))).await;
    let why = "has another worktree inside it";
    assert!(found.iter().any(|lost| lost.starts_with(why)), "{found:?}");
    assert!(inner.join("base.txt").exists());
    sh(&r.repo, &["worktree", "remove", &path]);

    sh(&folder, &["switch", "-q", "--detach"]);
    let late = || drop(commit(&folder, "late.txt", "late"));
    let found = delete_after(&r, &folder, late).await;
    assert_eq!(found, ["has another commit checked out than a moment ago"]);
    is_back(&r, &folder);
    assert!(folder.join("late.txt").exists());

    let other = made(&r, "b").await;
    let on_b = || {
        write(&other.join("base.txt"), "stashed");
        sh(&other, &["stash", "-q"]);
    };
    let found = delete_after(&r, &other, on_b).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("stash"), "{found:?}");
    is_back(&r, &other);

    let locked = || {
        let path = folder.to_string_lossy();
        sh(&r.repo, &["worktree", "lock", &path]);
    };
    assert_eq!(delete_after(&r, &folder, locked).await, ["is locked"]);
    assert!(folder.join("late.txt").exists());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn a_program_that_starts_after_the_first_look_keeps_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    let mut started = None;
    let start = || {
        let mut sleep = std::process::Command::new("sleep");
        started = sleep.arg("60").current_dir(&folder).spawn().ok();
    };
    let found = delete_after(&r, &folder, start).await;
    let mut server = started.unwrap();
    // Found where its folder is meanwhile.
    let why = format!("has a process running in it, sleep ({})", server.id());
    server.kill().unwrap();
    server.wait().unwrap();
    assert_eq!(found, [why]);
    is_back(&r, &folder);
    goes(&folder).await;
    assert!(gone(&place_of(&folder)));
}

/// As a worker leaves it that dies right after the rename.
fn die(r: &Repos, folder: &Path) -> PathBuf {
    let marked = mark::of(&r.repo.join(".git"), folder).unwrap();
    let aside = Aside::put(folder, &marked.admin).unwrap();
    assert!(gone(folder) && aside.place.join("base.txt").exists());
    // Git takes it for gone, and must not forget it.
    sh(&r.repo, &["worktree", "prune"]);
    // Not only closed: a program another test starts right now has the file
    // open as well until it runs.
    aside.lock.unlock().unwrap();
    aside.place
}

#[test]
fn a_folder_has_the_same_name_aside_whether_it_is_there_or_not() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("a");
    fs::create_dir(&folder).unwrap();
    let there = place_of(&real(&folder));
    fs::remove_dir(&folder).unwrap();
    assert_eq!(place_of(&real(&folder)), there);
}

#[tokio::test]
async fn one_that_was_left_aside_comes_back() {
    use super::super::sweep::{SweepRequest, sweep};
    let r = repos();
    let folder = made(&r, "a").await;

    // By asking for another worktree, and for this one.
    die(&r, &folder);
    made(&r, "b").await;
    is_back(&r, &folder);
    die(&r, &folder);
    let again = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!((again.created, Path::new(&again.path)), (false, &*folder));
    is_back(&r, &folder);

    // By a clean-up that has no other reason to touch it.
    die(&r, &folder);
    let request = SweepRequest {
        path: r.repo.to_string_lossy().into_owned(),
        in_use: vec![folder.to_string_lossy().into_owned()],
        unused_days: std::num::NonZeroU32::MIN,
        dry_run: false,
    };
    sweep(request, cfg(), None).await.unwrap();
    is_back(&r, &folder);

    // And when its removal is asked for again, or it died after the deletion.
    die(&r, &folder);
    assert_eq!(goes(&folder).await.branch.as_deref(), Some("a"));
    let folder = made(&r, "c").await;
    let place = die(&r, &folder);
    // Whose folder a server that still runs has made again since.
    fs::create_dir(&folder).unwrap();
    made(&r, "d").await;
    is_back(&r, &folder);
    die(&r, &folder);
    delete(&place).unwrap();
    fs::create_dir(&place).unwrap();
    assert_eq!(goes(&folder).await.branch.as_deref(), Some("c"));
    assert!(gone(&place));
}

/// Without anybody asking for something in that repository.
#[tokio::test]
async fn the_next_start_brings_everything_back() {
    let r = repos();
    let (a, b) = (made(&r, "a").await, made(&r, "b").await);
    let left = || fs::read_dir(notes()).unwrap().count();
    die(&r, &a);
    die(&r, &b);
    assert_eq!(left(), 2);
    bring_all_back();
    is_back(&r, &a);
    is_back(&r, &b);
    assert_eq!(left(), 0);

    // The disk with the repository and the folder is not connected at first.
    let place = die(&r, &a);
    let git = r.repo.join(".git");
    let (no_place, no_git) = (r.repo.with_file_name("away"), r.repo.join("no-git"));
    fs::rename(&place, &no_place).unwrap();
    fs::rename(&git, &no_git).unwrap();
    bring_all_back();
    assert_eq!((gone(&a), left()), (true, 1));
    fs::rename(&no_place, &place).unwrap();
    fs::rename(&no_git, &git).unwrap();
    bring_all_back();
    is_back(&r, &a);
    assert_eq!(left(), 0);
}

/// Another worker that starts, or has something to do in that repository, sees
/// the lock of the first and leaves its folder where it is.
#[tokio::test]
async fn nobody_brings_back_what_is_being_removed() {
    let r = repos();
    let folder = made(&r, "a").await;
    let marked = mark::of(&r.repo.join(".git"), &folder).unwrap();
    let first = Aside::put(&folder, &marked.admin).unwrap();
    assert_eq!(bring_back(&folder, &marked.admin).unwrap(), Back::Busy);
    bring_all_back();
    made(&r, "b").await;
    assert!(gone(&folder) && first.place.join("base.txt").exists());

    // Nor when the one who asked is gone, while the folder is being deleted.
    for n in 0..500 {
        write(&first.place.join(format!("{}/{n}", n % 50)), "x");
    }
    let asked = tokio::time::timeout(Duration::ZERO, first.delete()).await;
    drop((asked, first));
    let ended = async {
        while bring_back(&folder, &marked.admin).unwrap() == Back::Busy {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    let limit = Duration::from_secs(30);
    tokio::time::timeout(limit, ended).await.unwrap();
    assert!(gone(&folder) && gone(&place_of(&folder)));
    goes(&folder).await;
}

/// Somebody starts one in the folder by its new name, once its files were looked at.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn a_program_that_starts_during_the_last_look_keeps_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    let place = place_of(&folder);
    let started = std::rc::Rc::new(std::cell::Cell::new(None));
    let program = started.clone();
    AFTER_THE_LOOK.set(Some(Box::new(move || {
        let mut sleep = std::process::Command::new("sleep");
        program.set(Some(sleep.arg("60").current_dir(place).spawn().unwrap()));
    })));
    let found = delete_after(&r, &folder, || {}).await;
    let mut program = started.take().unwrap();
    program.kill().unwrap();
    program.wait().unwrap();
    let seen = |why: &String| why.starts_with("has a process running in it, sleep");
    assert!(found.iter().any(seen), "{found:?}");
    is_back(&r, &folder);
}

/// A program changes a file git has just looked at, and ends: git's status
/// says nothing of it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn a_program_that_ends_during_the_last_look_is_seen() {
    let r = repos();
    let folder = made(&r, "a").await;
    let looked = r.repo.with_file_name("looked");
    let edit = format!(
        "while [ ! -e '{}' ]; do sleep 0.02; done; printf edited > base.txt",
        looked.display()
    );
    let mut program = std::process::Command::new("sh")
        .args(["-c", &edit])
        .current_dir(&folder)
        .spawn()
        .unwrap();
    AFTER_THE_LOOK.set(Some(Box::new(move || {
        write(&looked, "");
        program.wait().unwrap();
    })));
    let found = delete_after(&r, &folder, || {}).await;
    let seen = |why: &String| why.starts_with("has a process running in it, ");
    assert!(found.iter().any(seen), "{found:?}");
    is_back(&r, &folder);
    assert_eq!(
        fs::read_to_string(folder.join("base.txt")).unwrap(),
        "edited"
    );
}

#[tokio::test]
async fn a_taken_name_is_left_alone_on_both_sides() {
    let r = repos();
    let folder = made(&r, "a").await;
    // Somebody's own folder that happens to have the name.
    let theirs = place_of(&folder).join("theirs.txt");
    write(&theirs, "theirs");
    made(&r, "b").await;
    stays(&folder, "it cannot be moved aside").await;
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "theirs");
    fs::remove_dir_all(place_of(&folder)).unwrap();

    // The old name is taken: it waits.
    let place = die(&r, &folder);
    write(&folder.join("theirs.txt"), "theirs");
    made(&r, "c").await;
    assert!(place.join("base.txt").exists() && folder.join("theirs.txt").exists());
    fs::remove_dir_all(&folder).unwrap();

    // Something else is there by now, and only the name is the same.
    let away = r.repo.with_file_name("away");
    fs::rename(&place, &away).unwrap();
    write(&place.join("theirs.txt"), "theirs");
    made(&r, "d").await;
    assert!(gone(&folder) && place.join("theirs.txt").exists());
    fs::remove_dir_all(&place).unwrap();
    fs::rename(&away, &place).unwrap();
    made(&r, "e").await;
    is_back(&r, &folder);
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_cannot_be_renamed_stays() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos();
    let folder = made(&r, "a").await;
    let top = r.repo.parent().unwrap();
    let mode = |mode| fs::set_permissions(top, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    let as_root = fs::write(top.join("probe"), "").is_ok();
    if !as_root {
        stays(&folder, "it cannot be moved aside: ").await;
    }
    mode(0o755);
    is_back(&r, &folder);
}

#[cfg(unix)]
#[test]
fn what_cannot_be_deleted_can_still_go_back() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (folder, sub) = (dir.path().join("a"), dir.path().join("a/sub"));
    write(&folder.join(".git"), "gitdir: /somewhere\n");
    write(&sub.join("file"), "x");
    let mode = |mode| fs::set_permissions(&sub, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    let as_root = fs::write(sub.join("probe"), "").is_ok();
    if !as_root {
        assert!(delete(&folder).is_err());
        assert!(folder.join(".git").exists() && sub.join("file").exists());
    }
    mode(0o755);
    delete(&folder).unwrap();
    assert!(gone(&folder));
}

#[cfg(unix)]
#[tokio::test]
async fn a_partial_deletion_says_how_to_restore_tracked_files() {
    use std::os::unix::fs::PermissionsExt;

    let r = repos();
    ignore(&r, "node_modules/\n");
    let folder = made(&r, "a").await;
    let sub = folder.join("node_modules/pkg");
    write(&sub.join("file"), "x");
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(sub.join("probe"), "").is_err() {
        let asked = super::super::testing::take(&folder, false);
        let err = remove::remove(asked, cfg(), None).await.unwrap_err();
        assert_eq!(err.code, "S216");
        assert!(err.message.contains("git restore ."), "{}", err.message);
        sh(&folder, &["restore", "."]);
        assert_eq!(fs::read_to_string(folder.join("base.txt")).unwrap(), "base");
    }
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
}
