use super::*;
use std::fs;

struct Repo {
    dir: tempfile::TempDir,
}

fn run(folder: &Path, args: &[&str]) {
    let done = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

impl Repo {
    /// A repository with `build/` in a commit: three files, one in a folder of its own.
    fn new() -> Self {
        Self::with(&["init", "-q", "-b", "main"])
    }

    fn with(init: &[&str]) -> Self {
        let repo = Self::empty();
        run(&repo.at(""), init);
        repo.write("build/a.js", "one\n");
        repo.write("build/b.js", "two two\n");
        repo.write("build/deep/c.js", "three\n");
        repo.write("src/app.ts", "app\n");
        repo.commit();
        repo
    }

    fn empty() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn at(&self, path: &str) -> PathBuf {
        let root = self.dir.path();
        if path.is_empty() {
            root.to_owned()
        } else {
            root.join(path)
        }
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn commit(&self) {
        run(&self.at(""), &["add", "-A"]);
        run(&self.at(""), &["commit", "-q", "-m", "c"]);
    }

    fn all(&self, paths: &[&str], recursive: bool) -> Option<Loss> {
        let paths: Vec<String> = paths
            .iter()
            .map(|path| self.at(path).to_str().unwrap().to_owned())
            .collect();
        count(&paths, recursive, Instant::now() + Duration::from_secs(30))
    }

    /// `(files, undo, how many do not come back)`.
    fn said(&self, path: &str) -> (u64, Option<Undo>, Option<u64>) {
        let loss = self.all(&[path], true).expect(path);
        (loss.count, loss.undo, loss.not_in_git)
    }
}

const GIT: Option<Undo> = Some(Undo::Git);
const NO: Option<Undo> = Some(Undo::No);
const UNKNOWN: Option<Undo> = Some(Undo::Unknown);

#[test]
fn what_is_in_the_commit_as_it_is_comes_back() {
    for init in [
        &["init", "-q", "-b", "main"][..],
        &["init", "-q", "-b", "main", "--object-format=sha256"],
    ] {
        let repo = Repo::with(init);
        assert_eq!(
            repo.all(&["build"], true),
            Some(Loss {
                kind: Kind::Folder,
                count: 3,
                bytes: 18,
                undo: GIT,
                not_in_git: None
            })
        );
        let one = repo.all(&["build/a.js"], false).unwrap();
        assert_eq!((one.kind, one.count, one.undo), (Kind::File, 1, GIT));
    }
}

#[test]
fn a_file_changed_new_or_ignored_does_not() {
    let repo = Repo::new();
    repo.write("build/a.js", "One\n");
    assert_eq!(repo.said("build"), (3, NO, Some(1)), "changed");
    // Changed and staged is not in a commit either.
    run(&repo.at(""), &["add", "-A"]);
    assert_eq!(repo.said("build"), (3, NO, Some(1)), "staged");
    repo.write("build/new/d.js", "d");
    assert_eq!(repo.said("build"), (4, NO, Some(2)), "and a new one");
    repo.commit();
    assert_eq!(repo.said("build"), (4, GIT, None));
    repo.write(".gitignore", "*.log\nbuild/cache\n");
    repo.commit();
    repo.write("build/x.log", "x");
    repo.write("build/cache/y", "y");
    assert_eq!(repo.said("build"), (6, NO, Some(2)), "ignored");
    // Of another folder, nothing of this is said.
    assert_eq!(repo.said("src"), (1, GIT, None));
}

#[test]
fn what_git_never_had_and_the_history_itself_do_not() {
    let outside = Repo::empty();
    outside.write("data/a", "a");
    outside.write("data/b", "b");
    assert_eq!(outside.said("data"), (2, NO, Some(2)), "no repository");
    run(&outside.at(""), &["init", "-q", "-b", "main"]);
    assert_eq!(outside.said("data"), (2, NO, Some(2)), "no commit yet");

    let repo = Repo::new();
    let (all, undo, not) = repo.said("");
    assert_eq!((undo, not), (NO, Some(all)), "the history goes with it");
    let (all, undo, not) = repo.said(".git");
    assert_eq!((undo, not), (NO, Some(all)));
    assert_eq!(repo.said(".git/HEAD"), (1, NO, Some(1)));
    // A repository inside the folder: its files are in its own commits, which go too.
    let inner = repo.at("build/inner");
    fs::create_dir(&inner).unwrap();
    run(&inner, &["init", "-q", "-b", "main"]);
    fs::write(inner.join("f"), "f").unwrap();
    run(&inner, &["add", "-A"]);
    run(&inner, &["commit", "-q", "-m", "c"]);
    let (all, undo, not) = repo.said("build");
    assert_eq!((undo, not), (NO, Some(all - 3)));
    // One made over files the commit above has: those come back, and its history does not.
    run(&repo.at("build"), &["init", "-q", "-b", "main"]);
    fs::remove_dir_all(&inner).unwrap();
    let (all, undo, not) = repo.said("build");
    assert_eq!((undo, not), (NO, Some(all - 3)));
}

#[test]
fn a_folder_with_its_history_elsewhere_is_not_known() {
    let other = Repo::new();
    let repo = Repo::new();
    let from = other.at("").to_str().unwrap().to_owned();
    run(
        &repo.at(""),
        &["submodule", "add", "-q", &from, "build/lib"],
    );
    repo.commit();
    let (count, undo, not) = repo.said("build");
    assert_eq!((count > 3, undo, not), (true, UNKNOWN, None));
    // Certain that one does not come back, and not how many.
    repo.write("build/new.js", "x");
    let (_, undo, not) = repo.said("build");
    assert_eq!((undo, not), (NO, None));
    // Inside a worktree the commit is known: only its history is elsewhere.
    let apart = Repo::empty();
    let tree = apart.at("tree");
    run(
        &repo.at(""),
        &["worktree", "add", "-q", tree.to_str().unwrap()],
    );
    assert_eq!(apart.said("tree/src"), (1, GIT, None));
}

#[test]
fn links_are_not_followed() {
    let repo = Repo::new();
    repo.write("kept/precious", "x");
    std::os::unix::fs::symlink("../kept", repo.at("build/to")).unwrap();
    assert_eq!(
        repo.said("build"),
        (4, NO, Some(1)),
        "the link and not what it is to"
    );
    repo.commit();
    assert_eq!(repo.said("build"), (4, GIT, None));
    // A link in the place of the path: what goes depends on who deletes it.
    assert_eq!(repo.all(&["build/to"], true), None);
    // One on the way is where the file is.
    assert_eq!(repo.said("build/to/precious"), (1, GIT, None));
}

#[test]
fn several_paths_are_counted_once_and_what_is_not_there_takes_nothing() {
    let repo = Repo::new();
    let all = repo.all(
        &["build", "build/deep", "src/app.ts", "gone", "no/where"],
        true,
    );
    let all = all.unwrap();
    assert_eq!((all.kind, all.count, all.undo), (Kind::Several, 4, GIT));
    assert_eq!(repo.all(&["gone"], true), None);
    fs::create_dir(repo.at("void")).unwrap();
    let void = repo.all(&["void"], false).unwrap();
    assert_eq!((void.kind, void.count, void.undo), (Kind::Folder, 0, None));
    // Refused without `recursive`: nothing is known of what goes.
    assert_eq!(repo.all(&["build"], false), None);
}

#[test]
fn names_are_taken_as_they_are() {
    let repo = Repo::new();
    for name in ["*", ":(top)src", "a b", "a\nb", "é", "-r", "\"q\""] {
        repo.write(&format!("build/{name}/f"), name);
        repo.write(&format!("{name}/f"), name);
    }
    repo.commit();
    assert_eq!(repo.said("build"), (10, GIT, None));
    for name in ["*", ":(top)src", "a b", "a\nb", "é", "-r", "\"q\""] {
        assert_eq!(repo.said(name), (1, GIT, None), "{name}");
    }
}

/// Nobody allowed anything yet: what a repository names to be run is not run.
#[test]
fn a_repository_runs_nothing() {
    let repo = Repo::new();
    let ran = repo.at("ran");
    let touch = format!("touch '{}'; cat", ran.display());
    repo.write(".gitattributes", "*.bin filter=mine\n");
    repo.write("build/a.bin", "a");
    repo.commit();
    for (key, value) in [
        ("filter.mine.clean", &touch),
        ("filter.mine.smudge", &touch),
        ("filter.mine.process", &touch),
        ("core.fsmonitor", &touch),
        ("core.pager", &touch),
        ("diff.external", &touch),
    ] {
        run(&repo.at(""), &["config", key, value]);
    }
    assert_eq!(
        repo.said("build"),
        (4, GIT, None),
        "the bytes of the commit"
    );
    // Other bytes, and a filter that may make them the commit's.
    repo.write("build/a.bin", "b");
    assert_eq!(repo.said("build"), (4, UNKNOWN, None));
    assert!(!ran.exists(), "nothing of the repository ran");
}

#[test]
fn line_ends_that_git_may_change_are_not_known() {
    let repo = Repo::new();
    repo.write("build/a.js", "one\r\n");
    assert_eq!(repo.said("build"), (3, UNKNOWN, None));
    repo.write("build/a.js", "ONE\r\n");
    assert_eq!(repo.said("build"), (3, NO, Some(1)));
}

#[test]
fn a_git_that_does_not_answer_is_not_a_no() {
    let repo = Repo::empty();
    repo.write("broken/.git/nothing", "");
    repo.write("broken/build/a", "a");
    assert_eq!(repo.said("broken/build"), (1, UNKNOWN, None));
    // Nor is a commit that cannot be read, or the one of the repository above.
    let repo = Repo::new();
    repo.write("build/.git/nothing", "");
    repo.write("build/x/a", "a");
    assert_eq!(repo.said("build/x"), (1, UNKNOWN, None));
    let repo = Repo::new();
    fs::remove_dir_all(repo.at(".git/objects")).unwrap();
    fs::create_dir(repo.at(".git/objects")).unwrap();
    assert_eq!(repo.said("build"), (3, UNKNOWN, None));
}

#[test]
fn more_than_there_is_time_for_is_not_counted() {
    let repo = Repo::new();
    let paths = [repo.at("build").to_str().unwrap().to_owned()];
    assert_eq!(count(&paths, true, Instant::now()), None);
}
