use std::time::SystemTime;

use super::super::sweep::last_use;
use super::super::testing::*;
use super::*;

const MADE: &str = "node_modules/\ntarget/\ndist/\n.env\nvendor/\n";

fn ask(folder: &Path, dry_run: bool) -> FreeRequest {
    FreeRequest {
        path: folder.to_string_lossy().into_owned(),
        dry_run,
        at_least_bytes: 0,
        nobody_there: false,
    }
}

/// With packages, a build, and what nobody can make again.
async fn lived_in(r: &Repos) -> PathBuf {
    ignore(r, MADE);
    let folder = made(r, "a").await;
    let large = "x".repeat(20_000);
    write(&folder.join("node_modules/left/index.js"), &large);
    write(&folder.join("web/node_modules/right.js"), &large);
    write(&folder.join("web/page.txt"), "page");
    write(&folder.join("target/CACHEDIR.TAG"), CACHE_TAG);
    write(&folder.join("target/debug/app"), &large);
    write(
        &folder.join("dist/app.js"),
        "built, or not: nobody can tell",
    );
    write(&folder.join(".env"), "KEY=1");
    write(&folder.join("new.txt"), "not saved anywhere");
    folder
}

#[tokio::test]
async fn only_what_a_build_makes_again_goes() {
    let r = repos();
    let folder = lived_in(&r).await;
    let admin = admin(&folder);
    let stay = ["dist/app.js", ".env", "new.txt", "web/page.txt", "base.txt"];
    let before = last_use(&folder, &admin).unwrap();

    let would = free(ask(&folder, true), cfg(), None).await.unwrap();
    let mut folders = would.folders.clone();
    folders.sort();
    assert_eq!(folders, ["node_modules", "target", "web/node_modules"]);
    assert!(would.freed_bytes >= 60_000, "{would:?}");
    assert!(folder.join("target/debug/app").exists());
    let much = FreeRequest {
        at_least_bytes: would.freed_bytes + 1,
        ..ask(&folder, false)
    };
    let nothing = free(much, cfg(), None).await.unwrap();
    assert!(nothing.folders.is_empty() && folder.join("target").exists());

    let went = free(ask(&folder, false), cfg(), None).await.unwrap();
    assert_eq!(
        (went.freed_bytes, went.folders.len()),
        (would.freed_bytes, 3)
    );
    for gone in ["node_modules", "target", "web/node_modules"] {
        assert!(!folder.join(gone).exists(), "{gone}");
    }
    for file in stay {
        assert!(folder.join(file).exists(), "{file}");
    }
    let left = admin.read_dir().unwrap().flatten();
    let mut left = left.map(|entry| entry.file_name().to_string_lossy().into_owned());
    assert!(!left.any(|name| name.starts_with(ON_ITS_WAY)));
    // It is no use of the worktree, and the list says what came free.
    assert_eq!(last_use(&folder, &admin).unwrap(), before);
    assert_eq!(mark::freed(&admin).unwrap().bytes, went.freed_bytes);
    let again = free(ask(&folder, false), cfg(), None).await.unwrap();
    assert!(again.folders.is_empty());
}

// Prevents: commits deleted that are only in a clone inside `node_modules`.
#[tokio::test]
async fn a_folder_with_a_repository_in_it_stays() {
    let r = repos();
    let folder = lived_in(&r).await;
    let package = folder.join("web/node_modules/@acme/ui");
    fs::create_dir_all(&package).unwrap();
    sh(&package, &["init", "-q"]);
    let went = free(ask(&folder, false), cfg(), None).await.unwrap();
    let mut folders = went.folders;
    folders.sort();
    assert_eq!(folders, ["node_modules", "target"]);
    assert!(package.join(".git").exists() && folder.join("web/node_modules/right.js").exists());
}

// Prevents: files of somebody else's going because their folder has such a name.
#[tokio::test]
async fn nothing_goes_through_a_link_or_out_of_another_repository() {
    let r = repos();
    ignore(&r, MADE);
    let folder = made(&r, "a").await;
    let theirs = r.repo.with_file_name("theirs");
    write(&theirs.join("node_modules/a.js"), "a");
    std::os::unix::fs::symlink(theirs.join("node_modules"), folder.join("node_modules")).unwrap();
    let clone = folder.join("vendor/clone");
    fs::create_dir_all(&clone).unwrap();
    sh(&clone, &["init", "-q"]);
    write(&clone.join("node_modules/b.js"), "b");
    // Nor what git has: `target` is ignored, but not a file that was added.
    write(&folder.join("target/CACHEDIR.TAG"), CACHE_TAG);
    write(&folder.join("target/kept.txt"), "kept");
    sh(&folder, &["add", "-f", "target/kept.txt"]);

    let went = free(ask(&folder, false), cfg(), None).await.unwrap();
    assert_eq!(went.folders, Vec::<String>::new());
    assert!(theirs.join("node_modules/a.js").exists() && clone.join("node_modules/b.js").exists());
    assert!(folder.join("target/kept.txt").exists());
}

#[tokio::test]
async fn one_that_is_locked_or_worked_in_keeps_everything() {
    let r = repos();
    let folder = lived_in(&r).await;
    let refused = async |why: &str| {
        let err = free(ask(&folder, false), cfg(), None).await.unwrap_err();
        assert_eq!(err.code, "S224", "{}", err.message);
        assert!(err.message.contains(why), "{}", err.message);
        assert!(folder.join("node_modules/left/index.js").exists());
    };
    let mut server = std::process::Command::new("sleep")
        .arg("60")
        .current_dir(folder.join("web"))
        .spawn()
        .unwrap();
    refused("a process running in it").await;
    server.kill().unwrap();
    server.wait().unwrap();
    let path = folder.to_string_lossy();
    sh(&r.repo, &["worktree", "lock", &path]);
    refused("is locked").await;
    sh(&r.repo, &["worktree", "unlock", &path]);
    fs::write(admin(&folder).join("index.lock"), "").unwrap();
    refused("another git").await;
    fs::remove_file(admin(&folder).join("index.lock")).unwrap();
    free(ask(&folder, false), cfg(), None).await.unwrap();

    // Only one this worker made.
    let by_hand = r.repo.with_file_name("by-hand");
    let path = by_hand.to_string_lossy();
    sh(&r.repo, &["worktree", "add", "-q", "-b", "mine", &path]);
    write(&by_hand.join("node_modules/a.js"), "a");
    let err = free(ask(&by_hand, false), cfg(), None).await.unwrap_err();
    assert_eq!(err.code, "S210", "{}", err.message);
    assert!(by_hand.join("node_modules/a.js").exists());
}

#[tokio::test]
async fn what_a_worker_that_died_had_moved_out_goes_the_next_time() {
    let r = repos();
    let folder = lived_in(&r).await;
    let left = admin(&folder).join(format!("{ON_ITS_WAY}before"));
    write(&left.join("a.js"), "a");
    free(ask(&folder, false), cfg(), None).await.unwrap();
    assert!(!left.exists());
    assert!(last_use(&folder, &admin(&folder)).unwrap() <= SystemTime::now());
}
