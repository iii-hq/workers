//! What "undo this turn" does to files a snapshot has nothing of. Whatever may have
//! been there before the turn is there afterwards.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;

use super::*;

const CAP: u64 = 64;

struct Turn {
    _dir: tempfile::TempDir,
    root: PathBuf,
    log: Arc<TurnLog>,
}

fn git(dir: &Path, args: &[&str]) {
    let done = std::process::Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "protocol.file.allow=always",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .envs([("GIT_AUTHOR_NAME", "iii"), ("GIT_AUTHOR_EMAIL", "iii@test")])
        .envs([
            ("GIT_COMMITTER_NAME", "iii"),
            ("GIT_COMMITTER_EMAIL", "iii@test"),
        ])
        .output()
        .unwrap();
    assert!(done.status.success(), "git {args:?}: {done:?}");
}

/// A repository at `dir` with `notes.md` committed.
fn repository(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("notes.md"), "old\n").unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "one"]);
}

/// Nobody can give a link an older time. So one from before the turn has to be there for
/// longer than the clock of a disk can be behind.
pub(super) async fn links_settle(dir: &Path) {
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_symlink() {
                return tokio::time::sleep(std::time::Duration::from_millis(2_100)).await;
            }
            if kind.is_dir() {
                folders.push(entry.path());
            }
        }
    }
}

/// An agent's first step comes later than the clock that stamps files is behind.
pub(super) async fn step_later() {
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
}

impl Turn {
    /// A turn in the folder that `prepare` makes, with `min_free` bytes needed on the
    /// disk for a snapshot.
    async fn starts(min_free: u64, prepare: impl FnOnce(&Path)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        let root = std::fs::canonicalize(&root).unwrap();
        prepare(&root);
        links_settle(dir.path()).await;
        let store = TurnStore::new(dir.path().join("turns"), 1024 * 1024)
            .with_snapshot_min_free_bytes(min_free)
            .with_snapshot_max_file_bytes(CAP);
        let log = Arc::new(TurnLog::new(store));
        log.on_turn_started("s", "t").await.unwrap();
        let turn = Self {
            _dir: dir,
            root,
            log,
        };
        turn.log.on_pre_turn(turn.hook(None)).await;
        step_later().await;
        turn
    }

    fn hook(&self, call: Option<HookCall>) -> HookInput {
        HookInput {
            metadata: Some(json!({ "fs_scope": { "root": self.root } })),
            call,
            session_id: Some("s".into()),
            turn_id: Some("t".into()),
            result: None,
        }
    }

    fn path(&self, rel: &str) -> String {
        self.root.join(rel).to_string_lossy().into_owned()
    }

    fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(rel)).ok()
    }

    /// A command writes `rel`; the watch calls that `kind`.
    async fn command(&self, rel: &str, kind: &'static str, text: &str) {
        std::fs::write(self.root.join(rel), text).unwrap();
        let root = self.root.to_string_lossy();
        let seen = vec![(self.path(rel), kind)];
        self.log.fold_observed("s", "t", &root, seen).await;
    }

    /// This worker's own tool writes `rel`, so it has read it before.
    async fn tool(&self, rel: &str, text: &str) {
        self.tool_named("coder::update-file", rel, text).await;
    }

    async fn tool_named(&self, function_id: &str, rel: &str, text: &str) {
        let call = || {
            self.hook(Some(HookCall {
                id: "c".into(),
                function_id: function_id.into(),
                arguments: json!({ "files": [{ "path": self.path(rel) }] }),
            }))
        };
        self.log.on_pre_call(call()).await;
        self.replace(rel, text);
        self.log.on_post_call(call()).await;
    }

    /// A new file in the place of `rel`, as the tools and `sed -i` write one.
    fn replace(&self, rel: &str, text: &str) {
        let new = self.root.join("new.partial");
        std::fs::write(&new, text).unwrap();
        std::fs::rename(new, self.root.join(rel)).unwrap();
    }

    /// The watch saw `rel` change by itself.
    async fn seen(&self, rel: &str, kind: &'static str) {
        let root = self.root.to_string_lossy();
        let seen = vec![(self.path(rel), kind)];
        self.log.fold_observed("s", "t", &root, seen).await;
        // The next step of an agent comes later.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }

    /// A command moves `from` to `to`, in the place of what is there.
    fn moves(&self, from: &str, to: &str) {
        std::fs::rename(self.root.join(from), self.root.join(to)).unwrap();
    }

    /// A command writes something more into `rel`.
    fn adds(&self, rel: &str) {
        let file = std::fs::File::options()
            .append(true)
            .open(self.root.join(rel));
        std::io::Write::write_all(&mut file.unwrap(), b"more\n").unwrap();
    }

    async fn start(&self) -> Start {
        self.log.load("s").await.unwrap().turns[0].start()
    }

    /// `rel` has the time of `ms` before the turn, however long its start took.
    async fn saved(&self, rel: &str, ms: u64) {
        let at = std::time::Duration::from_millis(self.start().await.begun - ms);
        let file = std::fs::File::options()
            .write(true)
            .open(self.root.join(rel));
        let then = std::time::UNIX_EPOCH + at;
        file.unwrap().set_modified(then).unwrap();
    }

    /// Undoes the turn: `rel` stays as it is, with `text`, and the answer says so.
    async fn leaves(&self, rel: &str, text: &str, case: &str) {
        assert_eq!(self.undo(rel).await, "unavailable", "{case}");
        assert_eq!(self.read(rel).as_deref(), Some(text), "{case}");
    }

    /// Ends the turn and undoes it: what was done about `rel`.
    async fn undo(&self, rel: &str) -> String {
        self.log.on_post_turn(self.hook(None)).await;
        self.log.on_turn_completed("s", "t").await.unwrap();
        let out = self.log.revert("s", "t", None, &|_| Ok(())).await.unwrap();
        let path = self.path(rel);
        let result = out.results.iter().find(|result| result.path == path);
        let result = result.unwrap_or_else(|| panic!("nothing about {rel}: {:?}", out.results));
        result.action.to_string()
    }
}

/// Written an hour ago, like most files somebody would miss.
fn an_hour_old(file: &Path) {
    is_old(file, 3_600_000);
}

/// Written `ms` ago.
fn is_old(file: &Path, ms: u64) {
    let file = std::fs::File::options().write(true).open(file).unwrap();
    let then = std::time::SystemTime::now() - std::time::Duration::from_millis(ms);
    file.set_modified(then).unwrap();
}

/// How long before the turn somebody saved a file, ms: within what the clock of a disk
/// can be behind, and before that.
const SAVED: [u64; 3] = [10, 1_000, 2_500];

const PRECIOUS: &str = "../precious.txt";

/// A file with this in its path has no birth, as on disks and systems that tell none.
pub(super) const NO_BIRTH: &str = "no-birth.txt";

/// A turn in a repository, and beside its folder a file somebody saved `ms` before it.
async fn beside(ms: u64) -> Turn {
    let turn = Turn::starts(0, |root| {
        repository(root);
        std::fs::write(root.join(PRECIOUS), "precious\n").unwrap();
    })
    .await;
    turn.saved(PRECIOUS, ms).await;
    turn
}

/// `rel` holds `old\n` before a turn in the folder that `prepare` makes. Changed by a
/// command it stays as it is, changed by a tool it gets its old text back.
async fn stays(rel: &str, prepare: impl Fn(&Path)) {
    for kind in ["modified", "created"] {
        let turn = Turn::starts(0, &prepare).await;
        let before = turn.log.load("s").await.unwrap().turns[0].snapshot.clone();
        assert!(before.unwrap().before.is_some(), "there is a snapshot");
        turn.command(rel, kind, "new\n").await;
        let action = turn.undo(rel).await;
        assert_eq!(turn.read(rel).as_deref(), Some("new\n"), "{rel}, {kind}");
        assert_eq!(action, "unavailable", "{rel}, {kind}");
    }
    let turn = Turn::starts(0, &prepare).await;
    turn.tool(rel, "new\n").await;
    let action = turn.undo(rel).await;
    assert_eq!(turn.read(rel).as_deref(), Some("old\n"), "{rel}, by a tool");
    assert_eq!(action, "restored", "{rel}, by a tool");
}

#[tokio::test]
async fn a_file_in_an_inner_repository_stays() {
    stays("inner/notes.md", |root| repository(&root.join("inner"))).await;
}

/// The project is a repository too, and the inner file was never committed.
#[tokio::test]
async fn a_file_nobody_committed_in_an_inner_repository_stays() {
    stays("deep/inner/own.md", |root| {
        repository(root);
        repository(&root.join("deep/inner"));
        std::fs::write(root.join("deep/inner/own.md"), "old\n").unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_file_in_a_submodule_stays() {
    stays("sub/notes.md", |root| {
        let from = root.parent().unwrap().join("from");
        if !from.exists() {
            repository(&from);
        }
        repository(root);
        let from = from.to_string_lossy().into_owned();
        git(root, &["submodule", "--quiet", "add", &from, "sub"]);
        git(root, &["commit", "-q", "-m", "two"]);
    })
    .await;
}

#[tokio::test]
async fn a_file_in_a_worktree_stays() {
    stays("trees/one/notes.md", |root| {
        repository(root);
        git(root, &["worktree", "add", "-q", "-b", "one", "trees/one"]);
    })
    .await;
}

/// The rules of today say nothing about what was left out then.
#[tokio::test]
async fn a_file_that_was_ignored_before_the_turn_stays() {
    for ignore in [".gitignore", "app/.gitignore"] {
        let prepare = |root: &Path| {
            std::fs::create_dir_all(root.join("app")).unwrap();
            std::fs::write(root.join(ignore), ".env\n").unwrap();
            std::fs::write(root.join("app/.env"), "old\n").unwrap();
        };
        for by_tool in [false, true] {
            let turn = Turn::starts(0, prepare).await;
            turn.command(ignore, "modified", "other\n").await;
            match by_tool {
                true => turn.tool("app/.env", "new\n").await,
                false => turn.command("app/.env", "modified", "new\n").await,
            }
            // Files go back one by one: the rules may be the old ones again by then.
            let action = turn.undo("app/.env").await;
            let (text, done) = match by_tool {
                true => ("old\n", "restored"),
                false => ("new\n", "unavailable"),
            };
            assert_eq!(turn.read("app/.env").as_deref(), Some(text), "{ignore}");
            assert_eq!(action, done, "{ignore}");
        }
    }
}

#[tokio::test]
async fn a_file_that_was_too_large_before_the_turn_stays() {
    let old = "old\n".repeat(CAP as usize);
    let prepare = |root: &Path| std::fs::write(root.join("big.log"), &old).unwrap();
    for kind in ["modified", "created"] {
        let turn = Turn::starts(0, prepare).await;
        turn.command("big.log", kind, "new\n").await;
        assert_eq!(turn.undo("big.log").await, "unavailable", "{kind}");
        assert_eq!(turn.read("big.log").as_deref(), Some("new\n"), "{kind}");
    }
    let turn = Turn::starts(0, prepare).await;
    turn.tool("big.log", "new\n").await;
    turn.undo("big.log").await;
    assert_eq!(turn.read("big.log"), Some(old.clone()), "by a tool");
}

/// What a tool saw doesn't say what was there before the turn: a command can have been
/// there first, and only the snapshot knows.
#[tokio::test]
async fn while_the_snapshot_cant_be_read_nothing_is_undone() {
    let turn = Turn::starts(0, |root| {
        std::fs::write(root.join("notes.md"), "old\n").unwrap();
    })
    .await;
    // The tool finds no file, as a command has deleted it and the watch is late.
    std::fs::remove_file(turn.root.join("notes.md")).unwrap();
    turn.tool("notes.md", "new\n").await;
    turn.log.on_post_turn(turn.hook(None)).await;
    turn.log.on_turn_completed("s", "t").await.unwrap();
    let undo = async || {
        let out = turn.log.revert("s", "t", None, &|_| Ok(())).await.unwrap();
        assert_eq!(out.results.len(), 1, "{:?}", out.results);
        out.results[0].action.clone()
    };

    // As after an update of the store's rules that can't be written.
    let mut repos = std::fs::read_dir(turn.log.repos_dir()).unwrap();
    let info = repos.next().unwrap().unwrap().path().join("info");
    std::fs::remove_file(info.join("exclude")).unwrap();
    std::fs::create_dir(info.join("exclude")).unwrap();
    assert_eq!(undo().await, "unavailable");
    assert_eq!(turn.read("notes.md").as_deref(), Some("new\n"));

    std::fs::remove_dir(info.join("exclude")).unwrap();
    assert_eq!(undo().await, "restored");
    assert_eq!(turn.read("notes.md").as_deref(), Some("old\n"));
}

/// A snapshot borrows the texts that the folder's own repository has. One that is gone
/// there is still named in the snapshot.
#[tokio::test]
async fn a_file_whose_old_text_is_gone_stays() {
    let turn = Turn::starts(0, repository).await;
    let blob = std::process::Command::new("git")
        .args(["rev-parse", "HEAD:notes.md"])
        .current_dir(&turn.root)
        .output()
        .unwrap();
    let blob = String::from_utf8(blob.stdout).unwrap();
    // A command deletes it, and a tool makes it again before the watch tells.
    std::fs::remove_file(turn.root.join("notes.md")).unwrap();
    turn.tool("notes.md", "new\n").await;
    let (folder, name) = blob.trim().split_at(2);
    let object = turn.root.join(".git/objects").join(folder).join(name);
    std::fs::remove_file(object).unwrap();
    assert_eq!(turn.undo("notes.md").await, "unavailable");
    assert_eq!(turn.read("notes.md").as_deref(), Some("new\n"));
}

/// Too little space on the disk for one.
#[tokio::test]
async fn without_a_snapshot_what_may_have_been_there_stays() {
    for kind in ["modified", "created"] {
        let turn = Turn::starts(u64::MAX, repository).await;
        let record = turn.log.load("s").await.unwrap();
        assert!(record.turns[0].snapshot.is_none(), "there is no snapshot");
        // `git checkout` deletes a file it changes and writes it again: "created".
        turn.command("notes.md", kind, "new\n").await;
        assert_eq!(turn.undo("notes.md").await, "unavailable", "{kind}");
        assert_eq!(turn.read("notes.md").as_deref(), Some("new\n"), "{kind}");
    }
    let turn = Turn::starts(u64::MAX, repository).await;
    turn.tool("notes.md", "new\n").await;
    assert_eq!(turn.undo("notes.md").await, "restored");
    assert_eq!(turn.read("notes.md").as_deref(), Some("old\n"));
}

/// Somebody else made the file during the turn, and the agent changed it with a tool:
/// the tool's look before counts, not the snapshot.
#[tokio::test]
async fn a_file_made_by_somebody_else_during_the_turn_stays() {
    let turn = Turn::starts(0, repository).await;
    std::fs::write(turn.root.join("theirs.md"), "old\n").unwrap();
    turn.tool("theirs.md", "new\n").await;
    assert_eq!(turn.undo("theirs.md").await, "restored");
    assert_eq!(turn.read("theirs.md").as_deref(), Some("old\n"));

    // `coder::create-file` with `overwrite` calls each file created.
    let turn = Turn::starts(0, repository).await;
    std::fs::write(turn.root.join("theirs.md"), "old\n").unwrap();
    turn.tool_named("coder::create-file", "theirs.md", "new\n")
        .await;
    assert_eq!(turn.undo("theirs.md").await, "restored");
    assert_eq!(turn.read("theirs.md").as_deref(), Some("old\n"));
}

/// A turn from before the worker noted what a snapshot lacks: undo can't tell, so it
/// removes nothing and says so.
#[tokio::test]
async fn in_a_turn_from_an_older_version_what_cant_be_told_stays() {
    let turn = Turn::starts(0, repository).await;
    turn.command("new.md", "created", "new\n").await;
    let file = turn.log.store.session_path("s");
    let mut record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let snapshot = record["turns"][0]["snapshot"].as_object_mut().unwrap();
    assert!(snapshot.remove("before_left_out").is_some());
    std::fs::write(&file, record.to_string()).unwrap();
    let out = turn.log.revert("s", "t", None, &|_| Ok(())).await.unwrap();
    assert_eq!(turn.read("new.md").as_deref(), Some("new\n"));
    let why = out.results[0].error.as_deref().unwrap();
    assert!(why.contains("isn't known"), "{why}");
}

/// Moved here by a command, from an ignored place or from outside: often the only copy.
#[tokio::test]
async fn a_file_that_was_only_moved_stays() {
    for kind in ["modified", "created"] {
        let turn = Turn::starts(0, |root| {
            repository(root);
            std::fs::write(root.join(".gitignore"), ".env\n").unwrap();
            for file in [".env", "../spec.md"] {
                std::fs::write(root.join(file), "old\n").unwrap();
                an_hour_old(&root.join(file));
            }
        })
        .await;
        for (from, to) in [(".env", "env.txt"), ("../spec.md", "spec.md")] {
            std::fs::rename(turn.root.join(from), turn.root.join(to)).unwrap();
            let seen = vec![(turn.path(to), kind)];
            let root = turn.root.to_string_lossy();
            turn.log.fold_observed("s", "t", &root, seen).await;
        }
        assert_eq!(turn.undo("env.txt").await, "unavailable", "{kind}");
        for to in ["env.txt", "spec.md"] {
            assert_eq!(turn.read(to).as_deref(), Some("old\n"), "{to}, {kind}");
        }
    }
}

/// Moved here and then changed: that it is older than the turn could only be seen in
/// between.
#[tokio::test]
async fn a_file_that_was_moved_and_then_changed_stays() {
    let moved = async || {
        let turn = Turn::starts(0, |root| {
            std::fs::write(root.join("../spec.md"), "old\n").unwrap();
            an_hour_old(&root.join("../spec.md"));
        })
        .await;
        std::fs::rename(turn.root.join("../spec.md"), turn.root.join("spec.md")).unwrap();
        turn
    };
    // By two commands.
    let turn = moved().await;
    turn.seen("spec.md", "created").await;
    turn.replace("spec.md", "new\n");
    turn.seen("spec.md", "modified").await;
    assert_eq!(turn.undo("spec.md").await, "unavailable");
    assert_eq!(turn.read("spec.md").as_deref(), Some("new\n"));
    // By one: nothing was seen in between, and a rename is no proof of a new file.
    let turn = moved().await;
    turn.replace("spec.md", "new\n");
    turn.seen("spec.md", "modified").await;
    assert_eq!(turn.undo("spec.md").await, "unavailable");
    assert_eq!(turn.read("spec.md").as_deref(), Some("new\n"));
    // By a tool, which had looked at the old text.
    let turn = moved().await;
    turn.seen("spec.md", "modified").await;
    turn.tool("spec.md", "new\n").await;
    assert_eq!(turn.undo("spec.md").await, "restored");
    assert_eq!(turn.read("spec.md").as_deref(), Some("old\n"));
}

/// A file of the project that was only moved goes back to its old name, and there is
/// one of it.
#[tokio::test]
async fn a_moved_file_goes_back_and_leaves_no_copy() {
    let turn = Turn::starts(0, |root| {
        repository(root);
        an_hour_old(&root.join("notes.md"));
    })
    .await;
    std::fs::rename(turn.root.join("notes.md"), turn.root.join("renamed.md")).unwrap();
    turn.seen("notes.md", "deleted").await;
    turn.seen("renamed.md", "modified").await;
    let new_only = vec![turn.path("renamed.md")];
    let out = turn
        .log
        .revert("s", "t", Some(&new_only), &|_| Ok(()))
        .await;
    assert_eq!(
        out.unwrap().results[0].action,
        "unavailable",
        "the only one"
    );
    assert_eq!(turn.read("renamed.md").as_deref(), Some("old\n"));
    assert_eq!(turn.undo("renamed.md").await, "removed");
    assert_eq!(turn.read("notes.md").as_deref(), Some("old\n"));
    assert_eq!(turn.read("renamed.md"), None);
}

/// Edited, then moved by a tool of this worker: it goes back first, and then gets its
/// old text.
#[tokio::test]
async fn a_file_that_a_tool_moved_after_an_edit_gets_its_old_text_back() {
    let turn = Turn::starts(0, |root| {
        repository(root);
        an_hour_old(&root.join("notes.md"));
    })
    .await;
    turn.tool("notes.md", "new\n").await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let call = || {
        turn.hook(Some(HookCall {
            id: "m".into(),
            function_id: "shell::fs::mv".into(),
            arguments: json!({ "src": turn.path("notes.md"), "dst": turn.path("moved.md") }),
        }))
    };
    turn.log.on_pre_call(call()).await;
    std::fs::rename(turn.root.join("notes.md"), turn.root.join("moved.md")).unwrap();
    turn.log.on_post_call(call()).await;
    assert_eq!(turn.undo("notes.md").await, "restored");
    assert_eq!(turn.read("notes.md").as_deref(), Some("old\n"));
    assert_eq!(turn.read("moved.md"), None);
}

/// Moved over a file of the project, or over one the turn had made: what is there now
/// is the only copy of another file.
#[tokio::test]
async fn a_file_that_was_moved_over_another_one_stays() {
    for made_before in [false, true] {
        let turn = Turn::starts(0, |root| {
            repository(root);
            std::fs::write(root.join("../theirs.md"), "theirs\n").unwrap();
            an_hour_old(&root.join("../theirs.md"));
        })
        .await;
        let rel = if made_before { "report.md" } else { "notes.md" };
        if made_before {
            turn.tool(rel, "new\n").await;
        }
        std::fs::rename(turn.root.join("../theirs.md"), turn.root.join(rel)).unwrap();
        turn.seen(rel, "modified").await;
        assert_eq!(turn.undo(rel).await, "unavailable", "{rel}");
        assert_eq!(turn.read(rel).as_deref(), Some("theirs\n"), "{rel}");
    }
    // Both of the project: each comes back.
    let turn = Turn::starts(0, |root| {
        repository(root);
        std::fs::write(root.join("other.md"), "other\n").unwrap();
        an_hour_old(&root.join("notes.md"));
        an_hour_old(&root.join("other.md"));
    })
    .await;
    std::fs::rename(turn.root.join("other.md"), turn.root.join("notes.md")).unwrap();
    turn.seen("other.md", "deleted").await;
    turn.seen("notes.md", "modified").await;
    assert_eq!(turn.undo("notes.md").await, "restored");
    assert_eq!(turn.read("notes.md").as_deref(), Some("old\n"));
    assert_eq!(turn.read("other.md").as_deref(), Some("other\n"));
}

/// `src//notes.md` is `src/notes.md`, also where a tool was told the first.
#[tokio::test]
async fn a_path_that_is_written_another_way_is_the_same_file() {
    for rel in ["src//notes.md", "src/./notes.md", "src/../src/notes.md"] {
        let turn = Turn::starts(0, |root| repository(&root.join("src"))).await;
        turn.tool(rel, "new\n").await;
        assert_eq!(turn.undo(rel).await, "restored", "{rel}");
        assert_eq!(turn.read(rel).as_deref(), Some("old\n"), "{rel}");
    }
    let turn = Turn::starts(0, |root| {
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/notes.md"), "old\n").unwrap();
    })
    .await;
    turn.tool("src//notes.md", "new\n").await;
    assert_eq!(turn.undo("src//notes.md").await, "restored");
    assert_eq!(turn.read("src/notes.md").as_deref(), Some("old\n"));
}

/// A command took the file away before a tool looked: that there was none then says
/// nothing about before the turn.
#[tokio::test]
async fn a_tools_look_after_a_command_is_not_from_before_the_turn() {
    let turn = Turn::starts(u64::MAX, repository).await;
    std::fs::remove_file(turn.root.join("notes.md")).unwrap();
    let root = turn.root.to_string_lossy();
    let seen = vec![(turn.path("notes.md"), "deleted")];
    turn.log.fold_observed("s", "t", &root, seen).await;
    // The look comes later than the change, as between two calls of an agent.
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    turn.tool("notes.md", "new\n").await;
    assert_eq!(turn.undo("notes.md").await, "unavailable");
    assert_eq!(turn.read("notes.md").as_deref(), Some("new\n"));
}

/// Nor does the second tool's look after it, which finds what the first one wrote.
#[tokio::test]
async fn a_later_look_is_not_taken_for_the_text_of_before() {
    let prepare = |root: &Path| repository(&root.join("inner"));
    let turn = Turn::starts(0, prepare).await;
    turn.command("inner/notes.md", "modified", "between\n")
        .await;
    turn.seen("inner/notes.md", "modified").await;
    turn.tool("inner/notes.md", "newer\n").await;
    turn.tool("inner/notes.md", "new\n").await;
    assert_eq!(turn.undo("inner/notes.md").await, "unavailable");
    assert_eq!(turn.read("inner/notes.md").as_deref(), Some("new\n"));
}

/// A tree has where a link leads, which is no text for a file.
#[cfg(unix)]
#[tokio::test]
async fn where_a_link_leads_is_not_written_into_a_file() {
    let turn = Turn::starts(0, |root| {
        std::fs::write(root.join("AGENTS.md"), "old\n").unwrap();
        std::os::unix::fs::symlink("AGENTS.md", root.join("CLAUDE.md")).unwrap();
    })
    .await;
    turn.command("CLAUDE.md", "modified", "new\n").await;
    assert_eq!(turn.undo("CLAUDE.md").await, "unavailable");
    assert_eq!(turn.read("CLAUDE.md").as_deref(), Some("new\n"));
}

/// With Git LFS a filter makes a pointer of a file. The snapshot has the file.
#[tokio::test]
async fn a_snapshot_holds_what_is_in_a_file_and_not_what_a_filter_makes_of_it() {
    let turn = Turn::starts(0, |root| {
        std::fs::write(root.join(".gitattributes"), "* text eol=lf ident\n").unwrap();
        std::fs::write(root.join("notes.md"), "old $Id: 1$\r\n").unwrap();
    })
    .await;
    turn.command("notes.md", "modified", "new\n").await;
    assert_eq!(turn.undo("notes.md").await, "restored");
    assert_eq!(turn.read("notes.md").as_deref(), Some("old $Id: 1$\r\n"));
}

/// A project is adopted by how its files look, and one that was moved there and then
/// replaced looks new. So they all stay, also one saved a moment before the turn.
#[tokio::test]
async fn the_files_of_an_adopted_project_stay() {
    let dir = tempfile::tempdir().unwrap();
    let app = std::fs::canonicalize(dir.path()).unwrap().join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("before.md"), "old\n").unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let turn = Turn::starts(0, |_| {}).await;
    std::fs::write(app.join("config.yml"), "new\n").unwrap();
    let root = app.to_string_lossy().into_owned();
    assert_eq!(turn.log.adopt_root("s", "t", &root).await.unwrap(), 2);
    let seen = vec![(
        app.join("before.md").to_string_lossy().into_owned(),
        "modified",
    )];
    turn.log.fold_observed("s", "t", &root, seen).await;
    let out = turn.log.revert("s", "t", None, &|_| Ok(())).await.unwrap();
    assert_eq!(out.failed, 2, "{:?}", out.results);
    assert_eq!(std::fs::read(app.join("before.md")).unwrap(), b"old\n");
    assert_eq!(std::fs::read(app.join("config.yml")).unwrap(), b"new\n");
}

/// An older version noted "there was none" of files that just seemed new. In its turns
/// nothing is removed, also not where one goes on after the update; texts go back.
#[tokio::test]
async fn in_a_turn_of_an_older_version_no_file_is_removed() {
    let turn = Turn::starts(0, |root| {
        std::fs::write(root.join("notes.md"), "old\n").unwrap();
    })
    .await;
    turn.tool("made.md", "new\n").await;
    let update = turn
        .log
        .update("s", |record| record.turns[0].knows_before = false);
    update.await.unwrap();
    turn.tool("later.md", "new\n").await;
    turn.tool("notes.md", "new\n").await;
    turn.log.on_turn_completed("s", "t").await.unwrap();
    let out = turn.log.revert("s", "t", None, &|_| Ok(())).await.unwrap();
    assert_eq!(turn.read("notes.md").as_deref(), Some("old\n"));
    for name in ["made.md", "later.md"] {
        assert_eq!(turn.read(name).as_deref(), Some("new\n"), "{name}");
        let path = turn.path(name);
        let result = out.results.iter().find(|result| result.path == path);
        let why = result.unwrap().error.as_deref().unwrap();
        assert!(why.contains("older version"), "{why}");
    }
}

/// What a file function did before its folder was adopted is still known after it.
#[tokio::test]
async fn adopting_a_folder_forgets_nothing_a_file_function_knew() {
    let turn = Turn::starts(0, |root| {
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join("app/notes.md"), "old\n").unwrap();
    })
    .await;
    turn.tool("app/notes.md", "between\n").await;
    turn.tool("app/made.md", "new\n").await;
    let app = turn.path("app");
    turn.log.adopt_root("s", "t", &app).await.unwrap();
    turn.tool("app/notes.md", "new\n").await;
    turn.log.on_post_turn(turn.hook(None)).await;
    turn.log.on_turn_completed("s", "t").await.unwrap();
    let out = turn.log.revert("s", "t", None, &|_| Ok(())).await.unwrap();
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(turn.read("app/notes.md").as_deref(), Some("old\n"));
    assert_eq!(turn.read("app/made.md"), None);
}

/// Moved into the folder and replaced there by one command. The watch says "modified",
/// and that the folder is adopted doesn't make it a new file.
#[tokio::test]
async fn adopting_a_folder_makes_no_moved_file_new() {
    let turn = Turn::starts(0, |root| {
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join("../theirs.md"), "old\n").unwrap();
    })
    .await;
    std::fs::rename(
        turn.root.join("../theirs.md"),
        turn.root.join("app/theirs.md"),
    )
    .unwrap();
    turn.replace("app/theirs.md", "new\n");
    turn.seen("app/theirs.md", "modified").await;
    let app = turn.path("app");
    turn.log.adopt_root("s", "t", &app).await.unwrap();
    assert_eq!(turn.undo("app/theirs.md").await, "unavailable");
    assert_eq!(turn.read("app/theirs.md").as_deref(), Some("new\n"));
}

/// Moved into the folder and replaced there without the watch seeing it. That a file
/// function edits it later doesn't make it a file of the turn.
#[tokio::test]
async fn editing_an_adopted_file_makes_it_no_new_one() {
    let turn = Turn::starts(0, |root| {
        std::fs::create_dir_all(root.join("app")).unwrap();
    })
    .await;
    std::fs::write(turn.root.join("app/theirs.md"), "theirs\n").unwrap();
    let app = turn.path("app");
    assert_eq!(turn.log.adopt_root("s", "t", &app).await.unwrap(), 1);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    turn.tool("app/theirs.md", "new\n").await;
    assert_eq!(turn.undo("app/theirs.md").await, "unavailable");
    assert_eq!(turn.read("app/theirs.md").as_deref(), Some("new\n"));
}

/// A new project brings its own ignore file. Everything goes, and what the rules of
/// before the turn left out stays.
#[tokio::test]
async fn new_ignore_rules_keep_nothing_the_turn_made() {
    let turn = Turn::starts(0, |root| {
        repository(root);
        std::fs::write(root.join(".gitignore"), "secret.txt\n").unwrap();
        std::fs::write(root.join("secret.txt"), "old\n").unwrap();
    })
    .await;
    std::fs::create_dir_all(turn.root.join("site")).unwrap();
    turn.command(".gitignore", "modified", "dist/\n").await;
    turn.command("site/.gitignore", "created", "*.log\n").await;
    turn.command("site/index.html", "created", "new\n").await;
    turn.command("secret.txt", "created", "new\n").await;
    turn.log.on_turn_completed("s", "t").await.unwrap();
    let out = turn.log.revert("s", "t", None, &|_| Ok(())).await.unwrap();
    assert_eq!(turn.read(".gitignore").as_deref(), Some("secret.txt\n"));
    assert_eq!(turn.read("site/index.html"), None, "{:?}", out.results);
    assert_eq!(turn.read("site/.gitignore"), None, "{:?}", out.results);
    assert_eq!(turn.read("secret.txt").as_deref(), Some("new\n"));
}

/// What the turn made goes, with inner repositories and a file over the cap beside it.
#[tokio::test]
async fn what_the_turn_made_goes() {
    let prepare = |root: &Path| {
        repository(root);
        repository(&root.join("inner"));
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join("app/.gitignore"), "*.tmp\n").unwrap();
        std::fs::write(root.join("big.log"), "old\n".repeat(CAP as usize)).unwrap();
    };
    for rel in ["app/new.md", "new.md"] {
        let turn = Turn::starts(0, prepare).await;
        turn.command(rel, "created", "new\n").await;
        assert_eq!(turn.undo(rel).await, "removed", "{rel}");
        assert_eq!(turn.read(rel), None, "{rel}");
    }
    // A tool looks before it writes, so it knows without a snapshot.
    for (rel, min_free) in [("new.md", 0), ("new.md", u64::MAX), ("inner/new.md", 0)] {
        let turn = Turn::starts(min_free, prepare).await;
        turn.tool(rel, "new\n").await;
        assert_eq!(turn.undo(rel).await, "removed", "{rel}");
        assert_eq!(turn.read(rel), None, "{rel}");
    }
}

/// The watch's word alone removes nothing.
#[test]
fn only_a_file_that_is_known_to_be_new_is_removed() {
    let mut record = SessionRecord::default();
    let turn = turn_mut(&mut record, "t", 1);
    record_observed(turn, "/w/a.rs".into(), "/w", "created", 2, None);
    assert!(matches!(
        revert_step(&turn.files[0]),
        RevertStep::Unavailable(_)
    ));
    let missing: PreImage = serde_json::from_value(json!({ "missing": true })).unwrap();
    turn.files[0].before = Some(missing);
    assert_eq!(revert_step(&turn.files[0]), RevertStep::Remove);
}

// Prevents: a file that somebody saved shortly before the turn removed as the turn's,
// because a command moved it to where a tool had made one: from outside, from an ignored
// place, or as a copy that kept the time, of which the original is gone.
#[tokio::test]
async fn a_file_from_shortly_before_the_turn_that_was_moved_here_stays() {
    const IGNORED: &str = "ignored/precious.txt";
    for (ms, from, is_copy) in SAVED.into_iter().flat_map(|ms| {
        [
            (ms, PRECIOUS, false),
            (ms, IGNORED, false),
            (ms, PRECIOUS, true),
        ]
    }) {
        let turn = Turn::starts(0, |root| {
            repository(root);
            std::fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
            std::fs::create_dir(root.join("ignored")).unwrap();
            std::fs::write(root.join(from), "precious\n").unwrap();
        })
        .await;
        turn.saved(from, ms).await;
        turn.tool("made.txt", "made\n").await;
        if is_copy {
            std::fs::copy(turn.root.join(from), turn.root.join("made.txt")).unwrap();
            turn.saved("made.txt", ms).await;
            std::fs::remove_file(turn.root.join(from)).unwrap();
        } else {
            turn.moves(from, "made.txt");
        }
        turn.seen("made.txt", "modified").await;
        let case = format!("{ms} ms, {from}, {is_copy}");
        turn.leaves("made.txt", "precious\n", &case).await;
    }
}

// Prevents: the same when something was written into it since, by the same command, a
// second one or a tool after it: its text is new, and only its birth is old. Where no
// birth is known, that it isn't as a tool left it.
#[tokio::test]
async fn a_file_from_before_the_turn_that_was_moved_here_and_added_to_stays() {
    for (ms, made) in [10, 3_600, 3_600_000]
        .into_iter()
        .flat_map(|ms| [(ms, "made.txt"), (ms, NO_BIRTH)])
    {
        for (is_seen, is_by_tool) in [(false, false), (true, false), (false, true)] {
            let turn = beside(ms).await;
            turn.tool(made, "made\n").await;
            turn.moves(PRECIOUS, made);
            if is_seen {
                turn.seen(made, "modified").await;
            }
            turn.adds(made);
            turn.seen(made, "modified").await;
            let mut text = "precious\nmore\n";
            if is_by_tool {
                text = "a tool's\n";
                turn.tool(made, text).await;
            }
            let case = format!("{ms} ms, {made}, {is_seen}, {is_by_tool}");
            turn.leaves(made, text, &case).await;
        }
    }
}

// Prevents: files that stay without need where no birth is known.
#[tokio::test]
async fn without_a_birth_what_only_tools_wrote_goes() {
    let turn = beside(3_600).await;
    turn.tool(NO_BIRTH, "made\n").await;
    turn.tool(NO_BIRTH, "again\n").await;
    turn.seen(NO_BIRTH, "modified").await;
    assert_eq!(turn.undo(NO_BIRTH).await, "removed");
    assert_eq!(turn.read(NO_BIRTH), None);
}

// Prevents: that such a file came forgotten once it is written again and has new times:
// by a command, and by a tool, which has the old text.
#[tokio::test]
async fn a_file_that_was_seen_here_from_before_the_turn_stays_whatever_came_later() {
    for (ms, is_made) in SAVED.into_iter().flat_map(|ms| [(ms, false), (ms, true)]) {
        let came = async || {
            let turn = beside(ms).await;
            if is_made {
                turn.tool("here.txt", "made\n").await;
            }
            turn.moves(PRECIOUS, "here.txt");
            turn
        };
        let case = format!("{ms} ms, {is_made}");
        let turn = came().await;
        turn.seen("here.txt", "created").await;
        turn.replace("here.txt", "new\n");
        turn.seen("here.txt", "modified").await;
        turn.leaves("here.txt", "new\n", &case).await;

        // The watch had not seen it yet, and the tool made the first one too.
        if !is_made {
            continue;
        }
        let turn = came().await;
        turn.tool("here.txt", "a tool's\n").await;
        if ms > 2_000 {
            assert_eq!(turn.undo("here.txt").await, "restored", "{case}");
            let text = turn.read("here.txt");
            assert_eq!(text.as_deref(), Some("precious\n"), "{case}");
        } else {
            turn.leaves("here.txt", "a tool's\n", &case).await;
        }
    }
}

// Prevents: what a tool's look found of such a file forgotten where a command had made
// one before; or taken for the text from before the turn when the time doesn't prove it.
#[tokio::test]
async fn a_tools_look_at_a_file_from_shortly_before_the_turn_counts() {
    for ms in SAVED {
        let turn = beside(ms).await;
        turn.command("here.txt", "created", "a command's\n").await;
        turn.seen("here.txt", "created").await;
        turn.moves(PRECIOUS, "here.txt");
        turn.tool("here.txt", "a tool's\n").await;
        if ms > 2_000 {
            assert_eq!(turn.undo("here.txt").await, "restored", "{ms} ms");
            let text = turn.read("here.txt");
            assert_eq!(text.as_deref(), Some("precious\n"), "{ms} ms");
        } else {
            turn.leaves("here.txt", "a tool's\n", &format!("{ms} ms"))
                .await;
        }
    }
}

// Prevents: the only copy of a file overwritten by the old text of the one that it was
// moved over, because something was added to it since.
#[tokio::test]
async fn a_file_that_was_moved_over_one_of_the_project_and_added_to_stays() {
    for ms in SAVED {
        let turn = beside(ms).await;
        turn.moves(PRECIOUS, "notes.md");
        turn.seen("notes.md", "modified").await;
        turn.adds("notes.md");
        turn.seen("notes.md", "modified").await;
        turn.leaves("notes.md", "precious\nmore\n", &format!("{ms} ms"))
            .await;
    }
    // Both of the project: the other one is back, so each has its text again.
    let turn = Turn::starts(0, |root| {
        repository(root);
        std::fs::write(root.join("other.md"), "other\n").unwrap();
        an_hour_old(&root.join("other.md"));
    })
    .await;
    turn.moves("other.md", "notes.md");
    turn.seen("other.md", "deleted").await;
    turn.seen("notes.md", "modified").await;
    turn.adds("notes.md");
    turn.seen("notes.md", "modified").await;
    assert_eq!(turn.undo("notes.md").await, "restored");
    assert_eq!(turn.read("notes.md").as_deref(), Some("old\n"));
    assert_eq!(turn.read("other.md").as_deref(), Some("other\n"));
}

// Prevents: a file of the project that stays changed because the watch told of it late,
// when it still was as before the turn.
#[tokio::test]
async fn a_file_that_was_seen_as_it_was_gets_its_text_back() {
    for ms in SAVED {
        let turn = beside(ms).await;
        turn.saved("notes.md", ms).await;
        turn.seen("notes.md", "modified").await;
        turn.adds("notes.md");
        turn.seen("notes.md", "modified").await;
        assert_eq!(turn.undo("notes.md").await, "restored", "{ms} ms");
        let text = turn.read("notes.md");
        assert_eq!(text.as_deref(), Some("old\n"), "{ms} ms");
    }
}

// Prevents: what somebody saves while the first snapshot is still being taken, which can
// be seconds in a large folder, removed as the turn's.
#[tokio::test]
async fn a_file_saved_before_the_agents_first_step_stays() {
    let turn = beside(0).await;
    let noted = turn.log.load("s").await.unwrap().turns[0].ready_at;
    assert!(noted.is_some_and(|at| at >= turn.start().await.begun));
    let took_long = |record: &mut SessionRecord| {
        let turn = &mut record.turns[0];
        turn.ready_at = Some(turn.start().begun + 60_000);
    };
    turn.log.update("s", took_long).await.unwrap();
    turn.tool("made.txt", "made\n").await;
    // It has the time of now, and is no older in any other way.
    turn.replace(PRECIOUS, "precious\n");
    turn.moves(PRECIOUS, "made.txt");
    turn.seen("made.txt", "modified").await;
    turn.leaves("made.txt", "precious\n", "").await;
}
