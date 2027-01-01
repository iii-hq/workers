use super::super::testing::{commit, sh, write};
use super::*;

/// As when it comes after everything was looked at.
#[test]
fn what_is_added_during_the_deletion_stays() {
    let dir = tempfile::tempdir().unwrap();
    let place = dir.path().join("web");
    write(&place.join(".git/HEAD"), "ref: refs/heads/main\n");
    write(&place.join(README), &readme("web"));
    write(&place.join("theirs.txt"), "theirs");
    assert!(take_away(&place, &readme("web")).is_err());
    let theirs = fs::read_to_string(place.join("theirs.txt")).unwrap();
    assert_eq!(theirs, "theirs");
    assert!(!place.join(README).exists());

    // Nor does a README go that is another one by now.
    fs::remove_file(place.join("theirs.txt")).unwrap();
    write(&place.join(README), "theirs");
    assert!(take_away(&place, &readme("web")).is_err());
    assert!(place.join(README).exists());

    fs::remove_file(place.join(README)).unwrap();
    take_away(&place, &readme("web")).unwrap();
    assert!(!place.exists());
}

#[test]
fn a_git_folder_with_work_or_a_remote_in_it_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let new = |name: &str| {
        let place = dir.path().join(name);
        fs::create_dir(&place).unwrap();
        sh(&place, &["init", "-q", "-b", "main"]);
        assert!(is_unused(&place.join(".git")), "{name}");
        place
    };
    // Not even begun, and begun only.
    assert!(is_unused(&dir.path().join("none/.git")));
    fs::create_dir_all(dir.path().join("half/.git/refs")).unwrap();
    assert!(is_unused(&dir.path().join("half/.git")));

    let work = new("commit");
    commit(&work, "a.txt", "a");
    let packed = new("packed");
    commit(&packed, "a.txt", "a");
    sh(&packed, &["pack-refs", "--all"]);
    let detached = new("detached");
    commit(&detached, "a.txt", "a");
    sh(&detached, &["checkout", "-q", "--detach"]);
    sh(&detached, &["branch", "-q", "-D", "main"]);
    let stash = new("stash");
    commit(&stash, "a.txt", "a");
    write(&stash.join("a.txt"), "b");
    sh(&stash, &["stash", "-q"]);
    sh(&stash, &["update-ref", "-d", "refs/heads/main"]);
    let logged = new("logged");
    commit(&logged, "a.txt", "a");
    sh(&logged, &["update-ref", "-d", "refs/heads/main"]);
    let remote = new("remote");
    sh(&remote, &["remote", "add", "origin", "https://git.test/a"]);
    for place in [work, packed, detached, stash, logged, remote] {
        assert!(!is_unused(&place.join(".git")), "{}", place.display());
    }
}
