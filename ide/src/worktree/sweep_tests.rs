use std::fs;

use super::super::create::create;
use super::super::remove::remove;
use super::super::testing::*;
use super::*;

/// Every worktree unused for 30 days, but those in use.
fn unused(path: &Path, in_use: &[&Path], dry_run: bool) -> SweepRequest {
    SweepRequest {
        path: path.to_string_lossy().into_owned(),
        in_use: in_use
            .iter()
            .map(|folder| folder.to_string_lossy().into_owned())
            .collect(),
        unused_days: NonZeroU32::new(30).unwrap(),
        dry_run,
    }
}

fn in_days(days: u64) -> SystemTime {
    SystemTime::now() + Duration::from_secs(days * 86_400)
}

async fn sweep_in(days: u64, request: SweepRequest) -> SweepResponse {
    sweep_at(request, cfg(), None, in_days(days)).await.unwrap()
}

fn paths(removed: &[Removed]) -> Vec<&Path> {
    removed.iter().map(|gone| Path::new(&gone.path)).collect()
}

/// The one that stayed, and why.
fn only_kept(answer: &SweepResponse) -> (&Path, &str) {
    assert_eq!(answer.kept.len(), 1, "{answer:?}");
    let kept = &answer.kept[0];
    (Path::new(&kept.path), &kept.why)
}

#[tokio::test]
async fn unused_worktrees_go_and_the_others_say_why_not() {
    let r = repos();
    let (clean, dirty) = (made(&r, "clean").await, made(&r, "dirty").await);
    fs::write(dirty.join("new.txt"), "new").unwrap();
    let by_hand = r.repo.with_file_name("by-hand");
    let path = by_hand.to_string_lossy();
    sh(&r.repo, &["worktree", "add", "-q", "-b", "mine", &path]);

    let early = sweep_in(29, unused(&r.repo, &[], false)).await;
    assert!(early.removed.is_empty());
    assert_eq!(early.kept.len(), 2);
    for kept in &early.kept {
        assert_eq!(kept.why, "it was used in the last 30 days");
    }

    // Asked from inside the very worktree that goes.
    let answer = sweep_in(31, unused(&clean, &[], false)).await;
    assert_eq!(paths(&answer.removed), [clean.as_path()]);
    assert_eq!(answer.removed[0].branch.as_deref(), Some("clean"));
    assert_eq!(
        only_kept(&answer),
        (dirty.as_path(), "it has untracked files")
    );
    assert!(!clean.exists() && dirty.join("new.txt").exists());
    // One without the mark is not even named.
    assert!(by_hand.join("base.txt").exists());
    // Nobody uses it any more; the one before was too young to say so.
    assert!(answer.kept[0].unused && !early.kept[0].unused);
}

#[tokio::test]
async fn a_worktree_a_chat_works_in_stays() {
    let r = repos();
    let (a, ab) = (made(&r, "a").await, made(&r, "ab").await);
    let shout = PathBuf::from(a.to_string_lossy().to_uppercase());
    let top = r.repo.parent().unwrap();
    // The worktree itself, folders in it, also one that is gone, and another
    // spelling, which on many disks is the same folder.
    for used in [&a, &a.join("web/app"), &shout] {
        let answer = sweep_in(31, unused(&r.repo, &[used], true)).await;
        assert_eq!(only_kept(&answer), (a.as_path(), "it is in use"));
        // Its name only starts the same.
        assert_eq!(paths(&answer.removed), [ab.as_path()]);
    }
    // A chat further up, such as in the home folder, keeps none of them.
    let answer = sweep_in(31, unused(&r.repo, &[top], true)).await;
    assert_eq!((answer.removed.len(), answer.kept.len()), (2, 0));
}

#[tokio::test]
async fn a_folder_in_use_that_cannot_be_told_stops_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    for used in ["", "repo.a", "~/repo.a"] {
        let request = unused(&r.repo, &[Path::new(used)], false);
        let err = sweep_at(request, cfg(), None, in_days(31))
            .await
            .unwrap_err();
        assert_eq!(err.code, "S210", "{}", err.message);
    }
    assert!(folder.exists());
    // Nor does it start without the list, or without an age.
    for request in [
        serde_json::json!({ "path": "/r", "unused_days": 30 }),
        serde_json::json!({ "path": "/r", "in_use": [] }),
        serde_json::json!({ "path": "/r", "in_use": [], "unused_days": 0 }),
    ] {
        assert!(serde_json::from_value::<SweepRequest>(request).is_err());
    }
}

/// Each trace alone makes a worktree a used one, and so does opening it again.
#[cfg(unix)]
#[tokio::test]
async fn whatever_a_use_leaves_behind_counts() {
    let r = repos();
    let folder = made(&r, "a").await;
    let admin = mark::of(&r.repo.join(".git"), &folder).unwrap().admin;
    let set = |path: &Path, time: SystemTime| {
        let file = fs::File::open(path).unwrap();
        file.set_modified(time).unwrap();
    };
    let long_ago = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let mut there = traces(&folder, &admin);
    there.retain(|path| path.exists());
    for trace in [
        folder.clone(),
        folder.join("base.txt"),
        admin.join("index"),
        admin.join("logs/HEAD"),
        admin.join(mark::FILE),
    ] {
        assert!(there.contains(&trace), "{}", trace.display());
    }
    for path in &there {
        set(path, long_ago);
    }
    assert_eq!(last_use(&folder, &admin), Some(long_ago));
    let later = long_ago + Duration::from_secs(60);
    for path in &there {
        set(path, later);
        assert_eq!(last_use(&folder, &admin), Some(later), "{path:?}");
        set(path, long_ago);
    }

    // Looking at it is no use of it.
    let answer = sweep(unused(&r.repo, &[], true), cfg(), None)
        .await
        .unwrap();
    assert_eq!(paths(&answer.removed), [folder.as_path()]);
    assert_eq!(last_use(&folder, &admin), Some(long_ago));
    let again = create(ask(&r.repo, Some("a")), cfg(), None, None)
        .await
        .unwrap();
    assert!(!again.created);
    let answer = sweep(unused(&r.repo, &[], false), cfg(), None)
        .await
        .unwrap();
    assert_eq!(only_kept(&answer).1, "it was used in the last 30 days");
}

#[tokio::test]
async fn a_dry_run_gives_the_same_answer_and_changes_nothing() {
    let r = repos();
    let (clean, dirty) = (made(&r, "clean").await, made(&r, "dirty").await);
    fs::write(dirty.join("new.txt"), "new").unwrap();
    let list = ["worktree", "list", "--porcelain"];
    let before = sh(&r.repo, &list);
    let said = sweep_in(31, unused(&r.repo, &[], true)).await;
    assert_eq!(sh(&r.repo, &list), before);
    assert!(clean.join("base.txt").exists());
    assert_eq!(sweep_in(31, unused(&r.repo, &[], false)).await, said);
    assert!(!clean.exists());
}

#[tokio::test]
async fn two_at_once_remove_each_worktree_once() {
    let r = repos();
    let folders = [made(&r, "a").await, made(&r, "b").await];
    let (one, two) = tokio::join!(
        sweep_in(31, unused(&r.repo, &[], false)),
        sweep_in(31, unused(&r.repo, &[], false))
    );
    let mut removed = [paths(&one.removed), paths(&two.removed)].concat();
    removed.sort();
    assert_eq!(removed, [folders[0].as_path(), folders[1].as_path()]);
    assert!(folders.iter().all(|folder| !folder.exists()));
}

/// One that git cannot read, and one whose folder is something else by now.
#[tokio::test]
async fn a_broken_worktree_stays_and_the_others_still_go() {
    let r = repos();
    let (a, b, c) = (
        made(&r, "a").await,
        made(&r, "b").await,
        made(&r, "c").await,
    );
    let admin = mark::of(&r.repo.join(".git"), &a).unwrap().admin;
    fs::write(admin.join("index"), "not an index").unwrap();
    fs::remove_dir_all(&b).unwrap();
    fs::create_dir(&b).unwrap();
    fs::write(b.join("other.txt"), "other").unwrap();

    let answer = sweep_in(31, unused(&r.repo, &[], false)).await;
    assert_eq!(paths(&answer.removed), [c.as_path()]);
    let why = |folder: &Path| {
        let kept = answer.kept.iter().find(|k| Path::new(&k.path) == folder);
        kept.unwrap().why.clone()
    };
    assert!(why(&a).starts_with("git failed"), "{}", why(&a));
    assert_eq!(why(&b), "it is no longer the folder git made for it");
    assert!(a.join("base.txt").exists() && b.join("other.txt").exists());
}

#[tokio::test]
async fn a_folder_that_is_gone_goes_only_where_its_disk_is_there() {
    let r = repos();
    let (here, moved) = (made(&r, "here").await, made(&r, "moved").await);
    let disk = r.repo.with_file_name("disk");
    fs::create_dir(&disk).unwrap();
    let away = disk.join("moved");
    let to = away.to_string_lossy();
    sh(
        &r.repo,
        &["worktree", "move", &moved.to_string_lossy(), &to],
    );
    fs::rename(&disk, r.repo.with_file_name("unplugged")).unwrap();
    fs::remove_dir_all(&here).unwrap();

    let answer = sweep_in(31, unused(&r.repo, &[], false)).await;
    assert_eq!(paths(&answer.removed), [here.as_path()]);
    let (path, why) = only_kept(&answer);
    assert_eq!(path, away);
    assert!(why.contains("a disk that is not connected"), "{why}");
}

/// Another engine on this computer has its own chats, and one from before the
/// marks had an owner could be anybody's.
#[tokio::test]
async fn a_worktree_of_another_worker_is_left_alone() {
    let r = repos();
    let folder = made(&r, "a").await;
    let file = admin(&folder).join(mark::FILE);
    let ours = fs::read_to_string(&file).unwrap();
    let mut mark: serde_json::Value = serde_json::from_str(&ours).unwrap();
    // It says nothing of where that is.
    let owner = mark["owner"].as_str().unwrap();
    assert!(owner.len() == 16 && owner.bytes().all(|b| b.is_ascii_hexdigit()));
    for owner in [
        serde_json::json!("0123456789abcdef"),
        serde_json::Value::Null,
    ] {
        mark["owner"] = owner;
        fs::write(&file, mark.to_string()).unwrap();
        let answer = sweep_in(31, unused(&r.repo, &[], false)).await;
        assert_eq!(answer, SweepResponse::default());
        let err = remove(take(&folder, false), cfg(), None).await.unwrap_err();
        assert_eq!(err.code, "S210", "{}", err.message);
    }
    fs::write(&file, ours).unwrap();
    let answer = sweep_in(31, unused(&r.repo, &[], false)).await;
    assert_eq!(paths(&answer.removed), [folder.as_path()]);
}

/// A chat can name it through a link, which leads nowhere while a worker that
/// died has left the folder aside.
#[cfg(unix)]
#[tokio::test]
async fn one_in_use_through_a_link_stays_after_a_removal_that_broke_off() {
    let r = repos();
    let folder = made(&r, "a").await;
    fs::create_dir(folder.join("web")).unwrap();
    write(&folder.join("web/app.txt"), "app");
    sh(&folder, &["add", "."]);
    sh(&folder, &["commit", "-q", "-m", "web"]);
    sh(&folder, &["push", "-q", "origin", "a"]);
    let link = r.repo.with_file_name("link");
    std::os::unix::fs::symlink(folder.join("web"), &link).unwrap();
    drop(super::super::aside::Aside::put(&folder, &admin(&folder)).unwrap());
    assert!(!folder.exists());

    // Only a look: it says so, and sets nothing right.
    let answer = sweep_in(31, unused(&r.repo, &[&link], true)).await;
    assert!(only_kept(&answer).1.contains("that broke off"));
    assert!(!folder.exists());
    let answer = sweep_in(31, unused(&r.repo, &[&link], false)).await;
    assert_eq!(only_kept(&answer), (folder.as_path(), "it is in use"));
    assert!(folder.join("web/app.txt").exists());
}

/// The link is in one worktree and leads into another, which comes later.
#[cfg(unix)]
#[tokio::test]
async fn one_in_use_through_another_worktree_keeps_both() {
    let r = repos();
    ignore(&r, "node_modules/\n");
    let (a, b) = (made(&r, "a").await, made(&r, "b").await);
    let link = a.join("node_modules/link");
    fs::create_dir(a.join("node_modules")).unwrap();
    std::os::unix::fs::symlink(&b, &link).unwrap();
    let answer = sweep_in(31, unused(&r.repo, &[&link], false)).await;
    assert!(answer.removed.is_empty(), "{answer:?}");
    assert!(answer.kept.iter().all(|kept| kept.why == "it is in use"));
    // Without it, both go.
    let answer = sweep_in(31, unused(&r.repo, &[], false)).await;
    assert_eq!(paths(&answer.removed), [a.as_path(), b.as_path()]);
}

/// The link is in another worktree, and that one is aside.
#[cfg(unix)]
#[tokio::test]
async fn one_in_use_through_a_worktree_that_is_aside_stays() {
    let r = repos();
    let (a, b) = (made(&r, "a").await, made(&r, "b").await);
    let link = b.join("link");
    std::os::unix::fs::symlink(&a, &link).unwrap();
    let why = |answer: &SweepResponse| {
        let kept = answer.kept.iter().find(|k| Path::new(&k.path) == a);
        kept.unwrap().why.clone()
    };

    // It is being removed right now, so nobody brings it back.
    let aside = super::super::aside::Aside::put(&b, &admin(&b)).unwrap();
    for dry_run in [true, false] {
        let answer = sweep_in(31, unused(&r.repo, &[&link], dry_run)).await;
        let kept = why(&answer);
        assert!(
            kept.starts_with("a folder in use could lead here"),
            "{kept}"
        );
    }
    // It broke off: both come back into view first.
    drop(aside);
    assert!(!b.exists());
    let answer = sweep_in(31, unused(&r.repo, &[&link], false)).await;
    assert_eq!(why(&answer), "it is in use");
    assert!(a.join("base.txt").exists() && b.join("base.txt").exists());
    // A folder in use that is simply gone keeps none.
    let gone = r.repo.with_file_name("gone");
    let answer = sweep_in(31, unused(&r.repo, &[&gone], false)).await;
    assert!(paths(&answer.removed).contains(&a.as_path()));
}

#[tokio::test]
async fn nothing_outside_the_host_roots_goes() {
    let r = repos();
    let folder = made(&r, "a").await;
    let before = state(&r);
    for (from, root) in [(&r.repo, &r.remote), (&folder, &folder)] {
        let request = unused(from, &[], false);
        let error = sweep_at(request, inside(&[root]), None, in_days(100)).await;
        assert_eq!(error.err().unwrap().code, "S215");
    }
    // The repository is inside and the worktree is not: it stays, and is named.
    let request = unused(&r.repo, &[], false);
    let answer = sweep_at(request, inside(&[&r.repo]), None, in_days(100));
    let answer = answer.await.unwrap();
    assert_eq!(only_kept(&answer).0, folder);
    assert_eq!(state(&r), before);

    // One that a removal left aside is not even brought back.
    drop(super::super::aside::Aside::put(&folder, &admin(&folder)).unwrap());
    let request = unused(&r.repo, &[], false);
    let answer = sweep_at(request, inside(&[&r.repo]), None, in_days(100));
    assert_eq!(only_kept(&answer.await.unwrap()).0, folder);
    assert!(!folder.exists());
    // Where it may, it is.
    let answer = sweep_in(1, unused(&r.repo, &[], false)).await;
    assert_eq!(only_kept(&answer).0, folder);
    assert_eq!(state(&r), before);
}
