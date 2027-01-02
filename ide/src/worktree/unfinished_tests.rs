use std::time::{Duration, SystemTime};

use super::super::create::{CreateRequest, CreateResponse, create};
use super::super::testing::*;
use super::*;

async fn again(r: &Repos, base: Option<&str>) -> Result<CreateResponse, FsError> {
    let asked = CreateRequest {
        base: base.map(str::to_string),
        ..ask(&r.repo, Some("a"))
    };
    create(asked, cfg(), None, None).await
}

/// As a fast checkout leaves it that was stopped before it wrote anything.
fn begun(r: &Repos) -> (PathBuf, PathBuf) {
    let folder = r.repo.with_file_name("repo.a");
    let path = folder.to_str().unwrap();
    let add = ["worktree", "add", "-q", "--no-checkout", "-b", "a", path];
    sh(&r.repo, &add);
    let admin = admin(&folder);
    assert!(!admin.join("index").exists());
    (folder, admin)
}

fn written_long_ago(file: &Path) {
    let file = fs::File::options().write(true).open(file).unwrap();
    let then = SystemTime::now() - CHECKOUT_LIMIT - Duration::from_secs(1);
    file.set_modified(then).unwrap();
}

fn is_whole(folder: &Path) {
    assert!(folder.join("base.txt").exists());
    assert_eq!(sh(folder, &["status", "--porcelain"]), "");
    assert_eq!(sh(folder, &["branch", "--show-current"]), "a");
    assert!(!admin(folder).join("locked").exists());
}

// Prevents: a worktree without a single file handed out as one that is there,
// where the next commit of everything deletes the whole project.
#[tokio::test]
async fn an_empty_one_is_made_again_with_its_files() {
    // Whoever asks again names the same base, and the branch is there by now.
    for base in [None, Some("main")] {
        let r = repos();
        let (folder, _) = begun(&r);
        let made = again(&r, base).await.unwrap();
        assert!(made.created);
        assert!(made.note.unwrap().contains("An earlier try"));
        assert_eq!(Path::new(&made.path), folder);
        is_whole(&folder);
        // And now it is there.
        assert!(!again(&r, None).await.unwrap().created);
    }
}

#[tokio::test]
async fn one_that_is_asked_for_from_inside_is_made_again_too() {
    let r = repos();
    let (folder, _) = begun(&r);
    let made = create(ask(&folder, Some("a")), cfg(), None, None).await;
    assert_eq!(Path::new(&made.unwrap().folder), folder);
    is_whole(&folder);
}

// Prevents: a worktree taken away from a git that still writes it.
#[tokio::test]
async fn what_git_can_still_be_writing_stays() {
    let r = repos();
    let (folder, admin) = begun(&r);
    fs::write(admin.join("locked"), "initializing").unwrap();
    fs::write(admin.join("index.lock"), "").unwrap();
    let error = again(&r, None).await.unwrap_err();
    assert_eq!(error.code, "S210");
    assert!(
        error.message.contains("still being made"),
        "{}",
        error.message
    );
    assert!(folder.join(".git").exists());

    // No git of this worker's lasts that long.
    written_long_ago(&admin.join("locked"));
    assert!(again(&r, None).await.is_err(), "the other one is new");
    written_long_ago(&admin.join("index.lock"));
    assert!(again(&r, None).await.unwrap().created);
    is_whole(&folder);
}

#[tokio::test]
async fn nothing_with_a_file_in_it_or_locked_by_a_person_is_taken() {
    let r = repos();
    let (folder, admin) = begun(&r);
    fs::write(folder.join("mine.txt"), "mine").unwrap();
    let error = again(&r, None).await.unwrap_err();
    assert_eq!(error.code, "S210");
    assert!(
        error.message.contains("is not finished"),
        "{}",
        error.message
    );
    assert_eq!(fs::read(folder.join("mine.txt")).unwrap(), b"mine");

    fs::remove_file(folder.join("mine.txt")).unwrap();
    fs::write(admin.join("locked"), "on my other disk").unwrap();
    assert!(again(&r, None).await.is_err());
    assert!(folder.join(".git").exists());
}

#[tokio::test]
async fn one_that_only_kept_gits_lock_is_whole() {
    let r = repos();
    let folder = made(&r, "a").await;
    fs::write(admin(&folder).join("locked"), "initializing\n").unwrap();
    assert!(!again(&r, None).await.unwrap().created);
    is_whole(&folder);
}

// A branch without a commit has no files, and no index either.
#[tokio::test]
async fn one_on_a_branch_without_a_commit_is_whole() {
    let r = repos();
    let folder = r.repo.with_file_name("repo.a");
    let path = folder.to_str().unwrap();
    sh(
        &r.repo,
        &["worktree", "add", "-q", "--orphan", "-b", "a", path],
    );
    assert!(!again(&r, None).await.unwrap().created);
    assert!(folder.join(".git").exists());
}

/// As a `restore` leaves it that was stopped: the index is there, with what was
/// staged, and not every file.
#[tokio::test]
async fn one_that_was_being_filled_again_gets_the_rest() {
    let r = repos();
    let folder = made(&r, "a").await;
    fs::write(folder.join("staged.txt"), "staged").unwrap();
    sh(&folder, &["add", "staged.txt"]);
    let admin = admin(&folder);
    for file in ["base.txt", "staged.txt"] {
        fs::remove_file(folder.join(file)).unwrap();
    }
    begin_filling(&admin).unwrap();
    assert!(!again(&r, None).await.unwrap().created);
    assert_eq!(fs::read(folder.join("staged.txt")).unwrap(), b"staged");
    assert_eq!(sh(&folder, &["status", "--porcelain"]), "A  staged.txt");
    assert!(!admin.join(FILLING).exists());

    // With something in it nobody can say what is missing for a reason.
    fs::remove_file(folder.join("base.txt")).unwrap();
    begin_filling(&admin).unwrap();
    let error = again(&r, None).await.unwrap_err();
    assert!(error.message.contains("git restore ."), "{}", error.message);
    sh(&folder, &["restore", "."]);
    assert!(!again(&r, None).await.unwrap().created);
    assert!(!admin.join(FILLING).exists());
}
