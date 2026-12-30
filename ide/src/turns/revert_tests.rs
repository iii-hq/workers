//! What an undo brings back besides contents: links, permissions, and files that only
//! the trees around the turn know of.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use super::tests::{git_in, log_in, turn_hook};
use super::*;

struct Work {
    dir: tempfile::TempDir,
    root: PathBuf,
    log: Arc<TurnLog>,
}

impl Work {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        fs::create_dir_all(root.join("deep")).unwrap();
        fs::create_dir_all(dir.path().join("outside")).unwrap();
        let root = fs::canonicalize(root).unwrap();
        assert!(git_in(&root, &["init", "-q"]).await.is_some(), "needs git");
        let log = log_in(dir.path());
        Self { dir, root, log }
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn outside(&self, rel: &str) -> PathBuf {
        self.dir.path().join("outside").join(rel)
    }

    fn write(&self, rel: &str, body: &str) {
        fs::write(self.at(rel), body).unwrap();
    }

    /// One call of a session's agent in `root`, which does `work`.
    async fn call(
        &self,
        session: &str,
        root: &str,
        function: &str,
        path: &Path,
        work: impl FnOnce(),
    ) {
        let input = || HookInput {
            call: Some(HookCall {
                id: "c".into(),
                function_id: function.into(),
                arguments: serde_json::json!({ "files": [{ "path": path }] }),
            }),
            ..turn_hook(session, "t", root)
        };
        self.log.on_pre_call(input()).await;
        work();
        self.log.on_post_call(input()).await;
    }

    fn root(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }

    async fn begin(&self, turn: &str) {
        undo_tests::links_settle(self.dir.path()).await;
        self.begin_at_once(turn).await;
    }

    async fn begin_at_once(&self, turn: &str) {
        self.log.on_turn_started("s", turn).await.unwrap();
        self.log
            .on_pre_turn(turn_hook("s", turn, &self.root()))
            .await;
        undo_tests::step_later().await;
    }

    async fn end(&self, turn: &str) {
        self.log
            .on_post_turn(turn_hook("s", turn, &self.root()))
            .await;
        self.log.on_turn_completed("s", turn).await.unwrap();
    }

    async fn saw(&self, seen: &[(&str, &'static str)]) {
        let seen = seen
            .iter()
            .map(|(rel, kind)| (self.at(rel).to_string_lossy().into_owned(), *kind))
            .collect();
        self.log.fold_observed("s", "t", &self.root(), seen).await;
    }

    /// A turn whose one command does `work`, of which the watch tells `seen`.
    async fn turn(&self, work: impl FnOnce(), seen: &[(&str, &'static str)]) {
        self.begin("t").await;
        self.call("s", &self.root(), "shell::exec", Path::new(""), work)
            .await;
        self.saw(seen).await;
        self.end("t").await;
    }

    async fn undo(&self, only: Option<&[String]>) -> RevertOutput {
        // The gate it has in the worker.
        let config = crate::code::config::CoderConfig {
            base_paths: vec![self.root.clone()],
            ..Default::default()
        };
        let resolver = crate::code::path::PathResolver::new(&config).unwrap();
        let allow = |path: &str| match resolver.deny_entry(path) {
            Ok(_) => Ok(()),
            Err(error) => Err(crate::code::error::err_to_string(error)),
        };
        let undone = self.log.revert("s", "t", only, &allow, None);
        undone.await.unwrap()
    }

    /// The files the turn lists, by their path in the root.
    async fn listed(&self) -> Vec<(String, String)> {
        let record = self.log.load("s").await.unwrap();
        let files = record.turns[0].files.iter();
        let mut listed: Vec<_> = files
            .map(|file| {
                let rel = Path::new(&file.path).strip_prefix(&self.root).unwrap();
                (rel.to_string_lossy().into_owned(), file.kind.clone())
            })
            .collect();
        listed.sort();
        listed
    }
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn leads_to(link: &Path) -> String {
    let to = fs::read_link(link).expect("a link");
    to.to_string_lossy().into_owned()
}

/// Last written years ago, also a link itself.
fn make_old(path: &Path) {
    let done = std::process::Command::new("touch")
        .args(["-h", "-t", "202001010000"])
        .arg(path)
        .status();
    assert!(done.unwrap().success());
}

fn relink(to: &str, link: &Path) {
    fs::remove_file(link).unwrap();
    symlink(to, link).unwrap();
}

#[tokio::test]
async fn links_come_back_as_links() {
    let work = Work::new().await;
    work.write("a.txt", "a\n");
    work.write("b.txt", "b\n");
    for (to, link) in [("a.txt", "link"), ("a.txt", "gone"), ("deep", "folder")] {
        symlink(to, work.at(link)).unwrap();
    }
    let act = || {
        relink("b.txt", &work.at("link"));
        fs::remove_file(work.at("gone")).unwrap();
        // The watch says nothing of a link that leads to a folder.
        relink("nowhere", &work.at("folder"));
        symlink("nowhere", work.at("made")).unwrap();
    };
    let seen = [
        ("link", "modified"),
        ("gone", "deleted"),
        ("made", "created"),
    ];
    work.turn(act, &seen).await;

    let out = work.undo(None).await;
    assert_eq!(leads_to(&work.at("link")), "a.txt");
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(leads_to(&work.at("gone")), "a.txt");
    assert_eq!(leads_to(&work.at("folder")), "deep");
    // No tool made that one, so it stays.
    assert_eq!(out.left, [work.at("made").to_string_lossy()]);
    assert_eq!(leads_to(&work.at("made")), "nowhere");
    assert_eq!(fs::read_to_string(work.at("b.txt")).unwrap(), "b\n");
}

#[tokio::test]
async fn a_script_runs_again_and_a_text_does_not() {
    let work = Work::new().await;
    for (name, before) in [
        ("run.sh", 0o755),
        ("edited.sh", 0o750),
        ("gone.sh", 0o755),
        ("text", 0o640),
        ("untouched.sh", 0o755),
    ] {
        work.write(name, "#!/bin/sh\n");
        set_mode(&work.at(name), before);
    }
    let act = || {
        set_mode(&work.at("run.sh"), 0o644);
        work.write("edited.sh", "#!/bin/sh\necho\n");
        fs::remove_file(work.at("gone.sh")).unwrap();
        set_mode(&work.at("text"), 0o740);
    };
    work.turn(act, &[("edited.sh", "modified"), ("gone.sh", "deleted")])
        .await;
    // Nobody but the trees told of the two that only changed in this.
    let listed = work.listed().await;
    let modified = |rel: &str| (rel.to_string(), "modified".to_string());
    assert_eq!(listed.len(), 4, "{listed:?}");
    assert!(listed.contains(&modified("run.sh")) && listed.contains(&modified("text")));

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(mode(&work.at("run.sh")), 0o755);
    assert_eq!(mode(&work.at("edited.sh")), 0o750);
    assert_eq!(mode(&work.at("gone.sh")) & 0o100, 0o100);
    assert_eq!(mode(&work.at("text")), 0o640);
}

#[tokio::test]
async fn an_undo_never_writes_through_a_link() {
    let work = Work::new().await;
    work.write("same.txt", "same\n");
    work.write("plain.txt", "mine\n");
    work.write("deep/kept.txt", "kept\n");
    symlink("same.txt", work.at("link")).unwrap();
    fs::write(work.outside("theirs.txt"), "theirs\n").unwrap();
    let act = || {
        let theirs = work.outside("theirs.txt");
        relink(theirs.to_str().unwrap(), &work.at("link"));
        relink(theirs.to_str().unwrap(), &work.at("plain.txt"));
        // A folder, too.
        fs::remove_dir_all(work.at("deep")).unwrap();
        symlink(work.outside(""), work.at("deep")).unwrap();
    };
    let seen = [
        ("link", "modified"),
        ("plain.txt", "modified"),
        ("deep/kept.txt", "deleted"),
    ];
    work.turn(act, &seen).await;
    let outside = || {
        let names = fs::read_dir(work.outside("")).unwrap();
        let names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        let theirs = fs::read_to_string(work.outside("theirs.txt")).unwrap();
        (names, theirs)
    };
    let before = outside();

    // Asked for alone, its folder is still a link: it says so and leaves it.
    let kept = work.at("deep/kept.txt").to_string_lossy().into_owned();
    let out = work.undo(Some(&[kept])).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert!(out.results[0].error.as_ref().unwrap().contains("is a link"));
    assert_eq!(outside(), before);

    let out = work.undo(None).await;
    assert_eq!(out.failed, 1, "{:?}", out.results);
    assert_eq!(leads_to(&work.at("link")), "same.txt");
    assert!(
        !fs::symlink_metadata(work.at("plain.txt"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(work.at("plain.txt")).unwrap(), "mine\n");
    assert_eq!(outside(), before);
    // The link is in the way of what was in the folder. Without it, that comes back.
    fs::remove_file(work.at("deep")).unwrap();
    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(
        fs::read_to_string(work.at("deep/kept.txt")).unwrap(),
        "kept\n"
    );
    assert_eq!(outside(), before);
}

/// The same where nobody took photos, and where the folder is named by a link to it.
#[tokio::test]
async fn an_undo_without_trees_never_writes_through_a_new_link() {
    for trees in [false, true] {
        let work = Work::new().await;
        work.write("deep/f.txt", "old\n");
        let alias = work.dir.path().join("alias");
        symlink(&work.root, &alias).unwrap();
        undo_tests::links_settle(work.dir.path()).await;
        let root = alias.to_string_lossy().into_owned();
        work.log.on_turn_started("s", "t").await.unwrap();
        if trees {
            work.log.on_pre_turn(turn_hook("s", "t", &root)).await;
        }
        // A link's time comes from a clock that lags a little.
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let file = alias.join("deep/f.txt");
        let edit = || fs::write(&file, "new\n").unwrap();
        work.call("s", &root, "coder::update-file", &file, edit)
            .await;
        let aside = || {
            fs::rename(work.at("deep"), work.at("aside")).unwrap();
            symlink(work.outside(""), work.at("deep")).unwrap();
        };
        work.call("s", &root, "shell::exec", Path::new(""), aside)
            .await;
        if trees {
            work.log.on_post_turn(turn_hook("s", "t", &root)).await;
        }

        let out = work.undo(None).await;
        let error = out.results[0].error.clone().unwrap_or_default();
        assert!(
            error.contains("is a link now"),
            "{trees}: {:?}",
            out.results
        );
        assert!(!work.outside("f.txt").exists());

        fs::remove_file(work.at("deep")).unwrap();
        fs::rename(work.at("aside"), work.at("deep")).unwrap();
        let out = work.undo(None).await;
        assert_eq!(out.failed, 0, "{trees}: {:?}", out.results);
        assert_eq!(fs::read_to_string(work.at("deep/f.txt")).unwrap(), "old\n");
    }
}

/// A folder that was a link before the turn is the workspace's own arrangement. Where the
/// turn took that link away, it may have led elsewhere by then: what it led to stays.
#[tokio::test]
async fn a_file_behind_an_old_link_comes_back() {
    for removed in [false, true] {
        let work = Work::new().await;
        fs::write(work.outside("shared.txt"), "old\n").unwrap();
        symlink(work.outside(""), work.at("shared")).unwrap();
        work.begin("t").await;
        let file = work.at("shared/shared.txt");
        let edit = || fs::write(&file, "new\n").unwrap();
        let root = work.root();
        work.call("s", &root, "coder::update-file", &file, edit)
            .await;
        if removed {
            let unlink = || fs::remove_file(work.at("shared")).unwrap();
            work.call("s", &root, "shell::exec", Path::new(""), unlink)
                .await;
            work.saw(&[("shared", "deleted")]).await;
        }
        work.end("t").await;

        let out = work.undo(None).await;
        let (failed, text) = if removed { (1, "new\n") } else { (0, "old\n") };
        assert_eq!(out.failed, failed, "{removed}: {:?}", out.results);
        let shared = fs::read_to_string(work.outside("shared.txt")).unwrap();
        assert_eq!(shared, text, "{removed}");
        assert!(
            fs::symlink_metadata(work.at("shared"))
                .unwrap()
                .is_symlink()
        );
    }
}

/// The turn led a link elsewhere and wrote behind it. The link comes back, and what it
/// led to before was never the turn's.
#[tokio::test]
async fn an_undo_never_writes_where_a_link_led_before() {
    for (made, then) in [
        (false, "stays"),
        (true, "stays"),
        (false, "back"),
        (false, "gone"),
    ] {
        let case = format!("made: {made}, then {then}");
        let work = Work::new().await;
        for version in ["v1", "v2"] {
            fs::create_dir(work.at(version)).unwrap();
        }
        work.write("v1/config.txt", "one\n");
        if !made {
            work.write("v2/config.txt", "two\n");
        }
        symlink("v1", work.at("current")).unwrap();
        work.begin("t").await;
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let (root, nothing) = (work.root(), Path::new(""));
        let lead = |to: &'static str| {
            let link = work.at("current");
            move || relink(to, &link)
        };
        work.call("s", &root, "shell::exec", nothing, lead("v2"))
            .await;
        let file = work.at("current/config.txt");
        let edit = || fs::write(&file, "new\n").unwrap();
        work.call("s", &root, "coder::update-file", &file, edit)
            .await;
        match then {
            "back" => {
                work.call("s", &root, "shell::exec", nothing, lead("v1"))
                    .await
            }
            "gone" => {
                let unlink = || fs::remove_file(work.at("current")).unwrap();
                work.call("s", &root, "shell::exec", nothing, unlink).await;
                work.saw(&[("current", "deleted")]).await;
            }
            _ => {}
        }
        work.end("t").await;

        // A second undo finds the link that the first one brought back.
        for _ in 0..2 {
            let out = work.undo(None).await;
            assert_eq!(out.failed, 1, "{case}: {:?}", out.results);
            assert_eq!(leads_to(&work.at("current")), "v1", "{case}");
            let left = ["v1", "v2"].map(|version| {
                let file = work.at(version).join("config.txt");
                fs::read_to_string(file).unwrap()
            });
            assert_eq!(left, ["one\n", "new\n"], "{case}");
        }
    }
}

/// A file was edited, then its folder moved: the folder goes back first, and the file in
/// it after that.
#[tokio::test]
async fn a_moved_folder_goes_back_with_what_was_edited_in_it() {
    let work = Work::new().await;
    fs::create_dir(work.at("old")).unwrap();
    work.write("old/x.rs", "x\n");
    work.write("old/y.rs", "y\n");
    symlink("x.rs", work.at("old/link")).unwrap();
    work.begin("t").await;
    let root = work.root();
    let lead = || relink("y.rs", &work.at("old/link"));
    work.call("s", &root, "shell::exec", Path::new(""), lead)
        .await;
    work.saw(&[("old/link", "modified")]).await;
    let file = work.at("old/x.rs");
    let edit = || work.write("old/x.rs", "new\n");
    work.call("s", &root, "coder::update-file", &file, edit)
        .await;
    // The later change is undone first.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    for (from, to) in [("old", "between"), ("between", "new")] {
        let input = || HookInput {
            call: Some(HookCall {
                id: "c".into(),
                function_id: "coder::move".into(),
                arguments: serde_json::json!({
                    "files": [{ "from": work.at(from), "to": work.at(to) }]
                }),
            }),
            ..turn_hook("s", "t", &root)
        };
        work.log.on_pre_call(input()).await;
        fs::rename(work.at(from), work.at(to)).unwrap();
        work.log.on_post_call(input()).await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    // The watch tells of the old name too.
    work.saw(&[("old", "deleted")]).await;
    work.end("t").await;

    // Chosen alone, the old name isn't undone: what was in it stays where it was moved.
    let old = work.at("old").to_string_lossy().into_owned();
    let out = work.undo(Some(&[old])).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert!(work.at("new/y.rs").exists());

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(fs::read_to_string(work.at("old/x.rs")).unwrap(), "x\n");
    assert_eq!(fs::read_to_string(work.at("old/y.rs")).unwrap(), "y\n");
    assert_eq!(leads_to(&work.at("old/link")), "x.rs");
    assert!(!work.at("between").exists() && !work.at("new").exists());
}

/// The turn did nothing to the text, as git sees it: what is there now is somebody's.
#[tokio::test]
async fn a_text_the_turn_put_back_itself_stays() {
    let work = Work::new().await;
    work.write("a.txt", "a\n");
    let act = || {
        work.write("a.txt", "b\n");
        work.write("a.txt", "a\n");
    };
    work.turn(act, &[("a.txt", "modified")]).await;
    assert_eq!(work.undo(None).await.failed, 0);

    work.write("a.txt", "mine\n");
    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert_eq!(fs::read_to_string(work.at("a.txt")).unwrap(), "mine\n");
}

/// A tool wrote through a link of which no tree knows: the link stays one, and the
/// answer says that what it leads to was changed.
#[tokio::test]
async fn an_edit_through_a_link_no_tree_has_is_said_not_undone() {
    for photos in [false, true] {
        let work = Work::new().await;
        work.write(".gitignore", ".env\n");
        fs::write(work.outside("secret"), "old\n").unwrap();
        symlink(work.outside("secret"), work.at(".env")).unwrap();
        undo_tests::links_settle(work.dir.path()).await;
        match photos {
            true => work.begin_at_once("t").await,
            false => work.log.on_turn_started("s", "t").await.unwrap(),
        }
        let link = work.at(".env");
        let edit = || fs::write(&link, "new\n").unwrap();
        work.call("s", &work.root(), "coder::update-file", &link, edit)
            .await;
        work.log.on_turn_completed("s", "t").await.unwrap();

        let out = work.undo(None).await;
        assert_eq!(
            (out.reverted, out.failed),
            (0, 1),
            "{photos}: {:?}",
            out.results
        );
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&link).unwrap(), "new\n");
    }
}

/// The turn took a permission, and moved in an older file with the same text. The script
/// was edited since, so that file is the only one with it.
#[tokio::test]
async fn a_text_counts_as_back_only_where_it_is() {
    let work = Work::new().await;
    work.write("run.sh", "text\n");
    fs::write(work.outside("copy"), "text\n").unwrap();
    make_old(&work.outside("copy"));
    let act = || {
        set_mode(&work.at("run.sh"), 0o755);
        fs::rename(work.outside("copy"), work.at("copy.txt")).unwrap();
    };
    work.turn(act, &[("copy.txt", "created")]).await;
    work.write("run.sh", "mine\n");

    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (1, 0), "{:?}", out.results);
    assert_eq!(out.left.len(), 1);
    assert_eq!(fs::read_to_string(work.at("run.sh")).unwrap(), "mine\n");
    assert_eq!(fs::read_to_string(work.at("copy.txt")).unwrap(), "text\n");
}

/// Git keeps where a link leads as a text. A file that holds the same text isn't back
/// with the link, nor the link with the file: what the turn moved here may be the only one.
#[tokio::test]
async fn a_link_and_a_file_with_the_same_text_are_two_things() {
    for theirs_is_link in [false, true] {
        let work = Work::new().await;
        let make = |path: &Path, link: bool| match link {
            true => symlink("v1", path).unwrap(),
            false => fs::write(path, "v1").unwrap(),
        };
        make(&work.at("ours"), !theirs_is_link);
        make(&work.outside("theirs"), theirs_is_link);
        make_old(&work.outside("theirs"));
        let act = || {
            fs::remove_file(work.at("ours")).unwrap();
            fs::rename(work.outside("theirs"), work.at("theirs")).unwrap();
        };
        work.turn(act, &[("ours", "deleted"), ("theirs", "created")])
            .await;

        let out = work.undo(None).await;
        assert_eq!((out.reverted, out.failed), (1, 0), "{:?}", out.results);
        assert_eq!(out.left.len(), 1);
        let is_link = |rel: &str| fs::symlink_metadata(work.at(rel)).unwrap().is_symlink();
        assert_eq!(is_link("ours"), !theirs_is_link);
        assert_eq!(is_link("theirs"), theirs_is_link);
    }
}

/// Of a folder that a command moved the watch tells only the two names. It isn't put
/// back, and the answer says so.
#[tokio::test]
async fn a_folder_that_a_command_moved_is_said_not_undone() {
    let work = Work::new().await;
    fs::create_dir(work.at("src")).unwrap();
    work.write("src/a.txt", "a\n");
    let act = || fs::rename(work.at("src"), work.at("lib")).unwrap();
    work.turn(act, &[("src", "deleted"), ("lib", "created")])
        .await;

    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert_eq!(out.left, [work.at("lib").to_string_lossy()]);
    assert_eq!(fs::read_to_string(work.at("lib/a.txt")).unwrap(), "a\n");
}

/// The same after a tool edited a file in it: that one comes back, the others are
/// only where the command moved them.
#[tokio::test]
async fn a_moved_folder_with_an_edited_file_is_said_not_undone() {
    let work = Work::new().await;
    fs::create_dir(work.at("src")).unwrap();
    work.write("src/a.txt", "old\n");
    work.write("src/b.txt", "b\n");
    work.begin("t").await;
    let file = work.at("src/a.txt");
    let edit = || fs::write(&file, "new\n").unwrap();
    work.call("s", &work.root(), "coder::update-file", &file, edit)
        .await;
    let act = || fs::rename(work.at("src"), work.at("lib")).unwrap();
    work.call("s", &work.root(), "shell::exec", Path::new(""), act)
        .await;
    work.saw(&[("src", "deleted"), ("lib", "created")]).await;
    work.end("t").await;

    let out = work.undo(None).await;
    let failed = |rel: &str| {
        let path = work.at(rel).to_string_lossy().into_owned();
        let result = out.results.iter().find(|result| result.path == path);
        !result.expect(rel).success
    };
    assert!(!failed("src/a.txt"), "{:?}", out.results);
    assert!(failed("src") && failed("lib"), "{:?}", out.results);
    assert_eq!(fs::read_to_string(&file).unwrap(), "old\n");
    assert_eq!(fs::read_to_string(work.at("lib/b.txt")).unwrap(), "b\n");
}

/// A folder that is gone with files that are all on the list is back with them.
#[tokio::test]
async fn a_folder_whose_files_all_come_back_is_undone() {
    let work = Work::new().await;
    fs::create_dir(work.at("src")).unwrap();
    work.write("src/a.txt", "a\n");
    work.write("src/b.txt", "b\n");
    let act = || fs::remove_dir_all(work.at("src")).unwrap();
    let seen = [
        ("src", "deleted"),
        ("src/a.txt", "deleted"),
        ("src/b.txt", "deleted"),
    ];
    work.turn(act, &seen).await;

    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (3, 0), "{:?}", out.results);
    assert_eq!(fs::read_to_string(work.at("src/b.txt")).unwrap(), "b\n");
}

/// A link that a command moved into the place of another one may be the only one.
#[tokio::test]
async fn an_older_link_that_was_moved_here_stays() {
    let work = Work::new().await;
    work.write("a.txt", "a\n");
    symlink("a.txt", work.at("link")).unwrap();
    symlink("nowhere", work.outside("theirs")).unwrap();
    make_old(&work.outside("theirs"));
    let act = || fs::rename(work.outside("theirs"), work.at("link")).unwrap();
    work.turn(act, &[("link", "modified")]).await;

    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert_eq!(leads_to(&work.at("link")), "nowhere");
}

/// A link keeps its age when its folder moves: what was a plain file isn't behind it.
#[tokio::test]
async fn an_undo_never_writes_through_an_old_link_the_turn_moved() {
    let work = Work::new().await;
    fs::create_dir_all(work.at("deep/sub")).unwrap();
    work.write("deep/sub/f.txt", "old\n");
    fs::create_dir(work.at("other")).unwrap();
    symlink(work.outside(""), work.at("other/sub")).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let act = || {
        fs::remove_dir_all(work.at("deep")).unwrap();
        fs::rename(work.at("other"), work.at("deep")).unwrap();
    };
    work.turn(act, &[("deep/sub/f.txt", "deleted")]).await;

    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert!(!work.outside("f.txt").exists());
}

/// What an agent's undo says of `path`: that only a person changes it.
async fn is_refused(work: &Work, path: &Path) -> RevertOutput {
    let own = crate::filesystem_access::OwnFiles::at(&work.root);
    let allow = |_: &str| Ok(());
    let out = work.log.revert("s", "t", None, &allow, Some(&own)).await;
    let out = out.unwrap();
    let mut results = out.results.iter();
    let result = results.find(|result| Path::new(&result.path) == path);
    let error = result.unwrap().error.as_deref().unwrap_or("done");
    assert!(error.contains("only a person changes"), "{:?}", out.results);
    out
}

/// A folder with settings, and beside it an entry that only a person changes.
async fn work_with_settings() -> Work {
    use crate::filesystem_access::fixture::entry;
    let work = Work::new().await;
    fs::create_dir(work.at("config")).unwrap();
    work.write("deep/entry.yaml", &entry("default-approval-gate"));
    work.write("deep/plain.yaml", &entry("default-database"));
    work
}

/// A settings file can be a link. An agent's undo puts none back that leads to what only
/// a person changes. The person's own click does.
#[tokio::test]
async fn an_agents_undo_puts_no_link_to_own_files_back() {
    let work = work_with_settings().await;
    let (gate, plain) = (work.at("config/a.yaml"), work.at("config/b.yaml"));
    symlink("../deep/entry.yaml", &gate).unwrap();
    symlink("../deep/plain.yaml", &plain).unwrap();
    let act = || {
        fs::remove_file(&gate).unwrap();
        fs::remove_file(&plain).unwrap();
    };
    let seen = [("config/a.yaml", "deleted"), ("config/b.yaml", "deleted")];
    work.turn(act, &seen).await;

    let out = is_refused(&work, &gate).await;
    assert_eq!((out.reverted, out.failed), (1, 1), "{:?}", out.results);
    assert!(fs::symlink_metadata(&gate).is_err());
    assert_eq!(leads_to(&plain), "../deep/plain.yaml");

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(leads_to(&gate), "../deep/entry.yaml");
}

/// A link the turn made and a tool moved away: from another folder it leads nowhere, and
/// to one of iii's own files again once it is back.
#[tokio::test]
async fn an_agents_undo_moves_no_link_to_own_files_back() {
    let work = work_with_settings().await;
    fs::create_dir_all(work.at("far/away")).unwrap();
    let (link, away) = (work.at("config/a.yaml"), work.at("far/away/a.yaml"));
    symlink("../deep/plain.yaml", &link).unwrap();
    work.begin("t").await;
    let lead = || relink("../deep/entry.yaml", &link);
    work.call("s", &work.root(), "shell::exec", Path::new(""), lead)
        .await;
    let input = || HookInput {
        call: Some(HookCall {
            id: "m".into(),
            function_id: "coder::move".into(),
            arguments: serde_json::json!({ "files": [{ "from": link, "to": away }] }),
        }),
        ..turn_hook("s", "t", &work.root())
    };
    work.log.on_pre_call(input()).await;
    fs::rename(&link, &away).unwrap();
    work.log.on_post_call(input()).await;
    work.end("t").await;

    is_refused(&work, &away).await;
    assert!(fs::symlink_metadata(&link).is_err());
    assert_eq!(leads_to(&away), "../deep/entry.yaml");
}

/// Written through a link that was there: the link is as it was, and what it leads to
/// isn't the turn's file.
#[tokio::test]
async fn an_edit_through_an_old_link_is_said_not_undone() {
    // A turn that failed or was stopped has no snapshot from after it.
    for photo_after in [true, false] {
        let end = async |work: &Work| match photo_after {
            true => work.end("t").await,
            false => work.log.on_turn_completed("s", "t").await.unwrap(),
        };
        let work = Work::new().await;
        fs::write(work.outside("theirs.txt"), "old\n").unwrap();
        symlink(work.outside("theirs.txt"), work.at("link")).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        work.begin("t").await;
        let link = work.at("link");
        let edit = || fs::write(&link, "new\n").unwrap();
        work.call("s", &work.root(), "coder::update-file", &link, edit)
            .await;
        end(&work).await;

        let out = work.undo(None).await;
        assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());

        // Within the folder it is undone, as the watch told of it.
        let work = Work::new().await;
        work.write("AGENTS.md", "old\n");
        symlink("AGENTS.md", work.at("CLAUDE.md")).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        work.begin("t").await;
        let link = work.at("CLAUDE.md");
        let edit = || fs::write(&link, "new\n").unwrap();
        work.call("s", &work.root(), "coder::update-file", &link, edit)
            .await;
        work.saw(&[("AGENTS.md", "modified")]).await;
        end(&work).await;

        // Asked for alone, the link doesn't bring back the file it leads to.
        let alone = link.to_string_lossy().into_owned();
        let out = work.undo(Some(&[alone])).await;
        assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
        assert_eq!(fs::read_to_string(&link).unwrap(), "new\n");

        let out = work.undo(None).await;
        assert_eq!(out.failed, 0, "{:?}", out.results);
        assert_eq!(leads_to(&link), "AGENTS.md");
        assert_eq!(fs::read_to_string(&link).unwrap(), "old\n");
    }
}

/// The one folder in the store of snapshots.
fn store_of(work: &Work) -> PathBuf {
    let mut repos = fs::read_dir(work.log.repos_dir()).unwrap();
    repos.next().unwrap().unwrap().path()
}

/// Only the snapshot from after the turn says that a text wasn't the turn's.
#[tokio::test]
async fn while_the_later_snapshot_cant_be_read_an_edit_since_stays() {
    let work = Work::new().await;
    work.write("run.sh", "old\n");
    work.turn(|| set_mode(&work.at("run.sh"), 0o755), &[]).await;
    work.write("run.sh", "mine\n");
    let record = work.log.load("s").await.unwrap();
    let after = record.turns[0].snapshot.as_ref().unwrap().after.clone();
    let after = after.expect("a tree from after the turn");
    let (folder, name) = after.split_at(2);
    fs::remove_file(store_of(&work).join("objects").join(folder).join(name)).unwrap();

    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert_eq!(fs::read_to_string(work.at("run.sh")).unwrap(), "mine\n");
}

/// Of a file that isn't text only the snapshot has what a tool moved another one over.
#[tokio::test]
async fn while_the_snapshot_cant_be_read_a_moved_file_stays_where_it_is() {
    let work = Work::new().await;
    let logo = [0u8, 159, 146, 150, 0];
    fs::write(work.at("logo.png"), logo).unwrap();
    fs::write(work.at("new.png"), [0u8, 1, 2]).unwrap();
    work.begin("t").await;
    let input = || HookInput {
        call: Some(HookCall {
            id: "c".into(),
            function_id: "coder::move".into(),
            arguments: serde_json::json!({
                "files": [{ "from": work.at("new.png"), "to": work.at("logo.png") }]
            }),
        }),
        ..turn_hook("s", "t", &work.root())
    };
    work.log.on_pre_call(input()).await;
    fs::rename(work.at("new.png"), work.at("logo.png")).unwrap();
    work.log.on_post_call(input()).await;
    work.end("t").await;

    let exclude = store_of(&work).join("info/exclude");
    fs::remove_file(&exclude).unwrap();
    fs::create_dir(&exclude).unwrap();
    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert!(!work.at("new.png").exists());

    fs::remove_dir(&exclude).unwrap();
    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (1, 0), "{:?}", out.results);
    assert_eq!(fs::read(work.at("logo.png")).unwrap(), logo);
    assert_eq!(fs::read(work.at("new.png")).unwrap(), [0u8, 1, 2]);
}

/// The turn made the link again as it was: that says nothing of the file behind it, which
/// it wrote too. Once an undo has brought a link back, there is nothing more to say.
#[tokio::test]
async fn a_link_that_the_turn_made_again_is_the_old_one() {
    let work = Work::new().await;
    fs::write(work.outside("theirs.txt"), "old\n").unwrap();
    symlink(work.outside("theirs.txt"), work.at("link")).unwrap();
    symlink("nowhere", work.at("led")).unwrap();
    work.begin("t").await;
    let link = work.at("link");
    let edit = || {
        fs::remove_file(&link).unwrap();
        symlink(work.outside("theirs.txt"), &link).unwrap();
        fs::write(&link, "new\n").unwrap();
        relink("elsewhere", &work.at("led"));
    };
    work.call("s", &work.root(), "coder::update-file", &link, edit)
        .await;
    work.saw(&[("led", "modified")]).await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    // It was stopped, so there is no snapshot from after it.
    work.log.on_turn_completed("s", "t").await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;

    for _ in 0..2 {
        let out = work.undo(None).await;
        assert_eq!((out.reverted, out.failed), (1, 1), "{:?}", out.results);
        let left = out.results.iter().find(|result| !result.success).unwrap();
        assert_eq!(left.path, link.to_string_lossy());
        assert_eq!(leads_to(&work.at("led")), "nowhere");
    }
}

#[tokio::test]
async fn a_link_does_not_come_back_over_a_new_file() {
    let work = Work::new().await;
    symlink("deep", work.at("folder")).unwrap();
    let act = || {
        fs::remove_file(work.at("folder")).unwrap();
        fs::create_dir(work.at("folder")).unwrap();
        work.write("folder/new.txt", "new\n");
    };
    let seen = [("folder", "deleted"), ("folder/new.txt", "created")];
    work.turn(act, &seen).await;

    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    let new = work.at("folder/new.txt");
    assert_eq!(out.left, [new.to_string_lossy()]);
    assert_eq!(fs::read_to_string(&new).unwrap(), "new\n");

    // Once somebody has deleted it, there is room.
    fs::remove_file(&new).unwrap();
    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(leads_to(&work.at("folder")), "deep");
}

/// Made by a command, then edited by a tool, which saw it there: no tool made it.
#[tokio::test]
async fn a_file_that_a_command_made_and_a_tool_edited_stays() {
    let work = Work::new().await;
    work.begin("t").await;
    let (root, file) = (work.root(), work.at("made.py"));
    let make = || work.write("made.py", "1\n");
    work.call("s", &root, "shell::exec", Path::new(""), make)
        .await;
    work.saw(&[("made.py", "created")]).await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let edit = || work.write("made.py", "2\n");
    work.call("s", &root, "coder::update-file", &file, edit)
        .await;
    work.end("t").await;

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(out.left, [file.to_string_lossy()]);
    assert_eq!(fs::read_to_string(&file).unwrap(), "2\n");
}

/// The turn changed the permission and nothing else: what is written there later stays.
#[tokio::test]
async fn undoing_a_permission_leaves_the_text_alone() {
    let work = Work::new().await;
    work.write("run.sh", "old\n");
    work.turn(|| set_mode(&work.at("run.sh"), 0o755), &[]).await;
    work.write("run.sh", "mine\n");

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(fs::read_to_string(work.at("run.sh")).unwrap(), "mine\n");
    assert_eq!(mode(&work.at("run.sh")) & 0o111, 0);

    fs::remove_file(work.at("run.sh")).unwrap();
    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert!(!work.at("run.sh").exists());
}

/// The other way round: the script runs again, with what was written into it since.
#[tokio::test]
async fn a_script_runs_again_with_what_was_written_since() {
    let work = Work::new().await;
    work.write("run.sh", "old\n");
    set_mode(&work.at("run.sh"), 0o755);
    work.turn(|| set_mode(&work.at("run.sh"), 0o644), &[]).await;
    work.write("run.sh", "mine\n");

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(fs::read_to_string(work.at("run.sh")).unwrap(), "mine\n");
    assert_ne!(mode(&work.at("run.sh")) & 0o111, 0);
}

/// The turn wrote a script again as it was. Who took its permission away since wants it so.
#[tokio::test]
async fn an_undo_leaves_a_permission_the_turn_did_not_change() {
    let work = Work::new().await;
    work.write("run.sh", "same\n");
    set_mode(&work.at("run.sh"), 0o755);
    let again = || work.write("run.sh", "same\n");
    work.turn(again, &[("run.sh", "modified")]).await;
    assert_eq!(work.listed().await.len(), 1);
    set_mode(&work.at("run.sh"), 0o644);

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(mode(&work.at("run.sh")) & 0o111, 0);
}

/// Saved right after the turn: the watch still counts that to it, and the snapshot from
/// after the turn doesn't have it.
#[tokio::test]
async fn a_text_saved_right_after_the_turn_stays() {
    let new = async || {
        let work = Work::new().await;
        work.write("run.sh", "old\n");
        work.turn(|| set_mode(&work.at("run.sh"), 0o755), &[]).await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        work
    };
    let work = new().await;
    work.write("run.sh", "mine\n");
    work.saw(&[("run.sh", "modified")]).await;
    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert_eq!(fs::read_to_string(work.at("run.sh")).unwrap(), "mine\n");

    // A sub-agent still at work then: what its file function wrote is the turn's.
    // Where it doesn't say what it wrote, somebody else can have written there since.
    for (says, left) in [(true, "old\n"), (false, "the agent's\n")] {
        let work = new().await;
        let file = work.at("run.sh");
        let (read, wrote) = (
            content_revision(b"old\n"),
            content_revision(b"the agent's\n"),
        );
        let result = match says {
            true => {
                serde_json::json!({ "success": true, "read_revision": read, "revision": wrote })
            }
            false => serde_json::json!({ "success": true }),
        };
        let input = |details| HookInput {
            call: Some(HookCall {
                id: "c".into(),
                function_id: "coder::update-file".into(),
                arguments: serde_json::json!({ "files": [{ "path": file }] }),
            }),
            result: Some(HookResult {
                is_error: false,
                details,
            }),
            ..turn_hook("s", "t", &work.root())
        };
        work.log.on_pre_call(input(serde_json::Value::Null)).await;
        work.write("run.sh", "the agent's\n");
        let answer = serde_json::json!({ "results": [result] });
        work.log.on_post_call(input(answer)).await;
        let out = work.undo(None).await;
        assert_eq!(out.failed, usize::from(!says), "{:?}", out.results);
        assert_eq!(fs::read_to_string(&file).unwrap(), left, "says: {says}");
    }
}

/// The turn changed the text alone. Who took the permission away since wants it so.
#[tokio::test]
async fn undoing_a_text_leaves_the_permission_alone() {
    let work = Work::new().await;
    for name in ["kept.sh", "gone.sh"] {
        work.write(name, "old\n");
        set_mode(&work.at(name), 0o755);
    }
    let act = || {
        work.write("kept.sh", "new\n");
        work.write("gone.sh", "new\n");
    };
    work.turn(act, &[("kept.sh", "modified"), ("gone.sh", "modified")])
        .await;
    // Saved once more right after the turn, which the watch still counts to it.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    work.saw(&[("kept.sh", "modified")]).await;
    set_mode(&work.at("kept.sh"), 0o644);
    fs::remove_file(work.at("gone.sh")).unwrap();

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    for name in ["kept.sh", "gone.sh"] {
        assert_eq!(
            fs::read_to_string(work.at(name)).unwrap(),
            "old\n",
            "{name}"
        );
    }
    assert_eq!(mode(&work.at("kept.sh")) & 0o111, 0);
    // Nothing is there to go by, so it is as before the turn.
    assert_ne!(mode(&work.at("gone.sh")) & 0o111, 0);
}

/// Git keeps a link and a file with the same text under one name.
#[tokio::test]
async fn a_link_comes_back_where_a_file_holds_what_it_led_to() {
    let work = Work::new().await;
    work.write("a.txt", "a\n");
    symlink("a.txt", work.at("link")).unwrap();
    let act = || {
        fs::remove_file(work.at("link")).unwrap();
        work.write("link", "a.txt");
    };
    work.turn(act, &[("link", "modified")]).await;

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(leads_to(&work.at("link")), "a.txt");
}

/// Without a snapshot nothing says that it was a link: it doesn't come back as a file.
#[tokio::test]
async fn without_a_snapshot_a_deleted_link_is_said_not_undone() {
    let work = Work::new().await;
    work.write("a.txt", "a\n");
    let link = work.at("link");
    symlink("a.txt", &link).unwrap();
    work.log.on_turn_started("s", "t").await.unwrap();
    let input = || HookInput {
        call: Some(HookCall {
            id: "c".into(),
            function_id: "coder::delete-file".into(),
            arguments: serde_json::json!({ "paths": [link] }),
        }),
        ..turn_hook("s", "t", &work.root())
    };
    work.log.on_pre_call(input()).await;
    fs::remove_file(&link).unwrap();
    work.log.on_post_call(input()).await;
    work.log.on_turn_completed("s", "t").await.unwrap();

    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (0, 1), "{:?}", out.results);
    assert!(fs::symlink_metadata(&link).is_err());
}

/// Another chat's command that still runs in the folder can have changed the permission,
/// whatever else that chat began elsewhere since.
#[tokio::test]
async fn a_call_that_still_runs_counts_in_its_own_folder() {
    let work = Work::new().await;
    work.write("run.sh", "#!/bin/sh\n");
    let call = |session: &str, root: &str| HookInput {
        call: Some(HookCall {
            id: "c".into(),
            function_id: "shell::exec".into(),
            arguments: serde_json::json!({}),
        }),
        ..turn_hook(session, "t", root)
    };
    work.log.on_pre_call(call("other", &work.root())).await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    work.begin("t").await;
    let elsewhere = work.outside("").to_string_lossy().into_owned();
    work.call("other", &elsewhere, "shell::exec", Path::new(""), || {})
        .await;
    let act = || set_mode(&work.at("run.sh"), 0o755);
    work.call("s", &work.root(), "shell::exec", Path::new(""), act)
        .await;
    work.end("t").await;

    assert!(work.listed().await.is_empty());
    let why = work.undo(None).await.unlisted;
    assert_eq!(why.as_deref(), Some(NOT_ALONE));
}

/// A name can be as long as the disk takes: what an undo writes first is shorter.
#[tokio::test]
async fn a_file_with_a_long_name_comes_back() {
    let work = Work::new().await;
    let name = "n".repeat(250);
    work.write(&name, "old\n");
    let act = || work.write(&name, "new\n");
    work.turn(act, &[(&name, "modified")]).await;

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(fs::read_to_string(work.at(&name)).unwrap(), "old\n");
}

/// What an undo writes first has a name of its own.
#[tokio::test]
async fn an_undo_leaves_a_file_with_its_old_temporary_name() {
    let work = Work::new().await;
    work.write("a.txt", "old\n");
    work.write("a.txt.iii-revert.tmp", "mine\n");
    let act = || work.write("a.txt", "new\n");
    work.turn(act, &[("a.txt", "modified")]).await;

    let out = work.undo(None).await;
    assert_eq!(out.failed, 0, "{:?}", out.results);
    assert_eq!(fs::read_to_string(work.at("a.txt")).unwrap(), "old\n");
    let theirs = work.at("a.txt.iii-revert.tmp");
    assert_eq!(fs::read_to_string(theirs).unwrap(), "mine\n");
    let names = fs::read_dir(&work.root).unwrap();
    let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    assert_eq!(names.filter(|name| name.contains("iii-revert")).count(), 1);
}

#[tokio::test]
async fn a_file_the_turn_only_changed_is_never_deleted() {
    let work = Work::new().await;
    // Two that hold the same, and one in a repository of its own, with and
    // without a commit: a tree holds none of its files.
    work.write("one.txt", "same\n");
    work.write("two.txt", "same\n");
    let mut inner = Vec::new();
    for (repo, commits) in [("inner", true), ("fresh", false)] {
        fs::create_dir(work.at(repo)).unwrap();
        fs::write(work.at(repo).join("f.txt"), "old\n").unwrap();
        let at = work.at(repo);
        assert!(git_in(&at, &["init", "-q"]).await.is_some());
        if commits {
            assert!(git_in(&at, &["add", "-A"]).await.is_some());
            let commit = ["-c", "commit.gpgsign=false", "commit", "-q", "-m", "x"];
            assert!(git_in(&at, &commit).await.is_some());
        }
        inner.push(at.join("f.txt"));
    }
    let act = || {
        work.write("one.txt", "1\n");
        work.write("two.txt", "2\n");
        for file in &inner {
            fs::write(file, "new\n").unwrap();
        }
    };
    let seen = ["one.txt", "two.txt", "inner/f.txt", "fresh/f.txt"].map(|rel| (rel, "modified"));
    work.turn(act, &seen).await;

    let out = work.undo(None).await;
    assert_eq!((out.reverted, out.failed), (2, 2), "{:?}", out.results);
    for rel in ["one.txt", "two.txt"] {
        assert_eq!(fs::read_to_string(work.at(rel)).unwrap(), "same\n", "{rel}");
    }
    for file in &inner {
        assert_eq!(fs::read_to_string(file).unwrap(), "new\n", "{file:?}");
    }
}

/// The trees show the whole folder: what somebody else did there isn't the turn's.
#[tokio::test]
async fn a_permission_somebody_else_changed_is_not_the_turns() {
    let change = |work: &Work| set_mode(&work.at("run.sh"), 0o755);
    let new = async || {
        let work = Work::new().await;
        work.write("run.sh", "#!/bin/sh\n");
        work.begin("t").await;
        work
    };

    // A turn that only wrote an answer.
    let work = new().await;
    change(&work);
    work.end("t").await;
    assert!(work.listed().await.is_empty());
    assert_eq!(work.undo(None).await.unlisted, None);

    // Another chat worked in the folder too, or in one of its own.
    for (elsewhere, listed) in [(false, 0), (true, 1)] {
        let work = new().await;
        let theirs = match elsewhere {
            false => work.root(),
            true => work.outside("").to_string_lossy().into_owned(),
        };
        let nothing = Path::new("");
        work.call("other", &theirs, "shell::exec", nothing, || {})
            .await;
        let act = || change(&work);
        work.call("s", &work.root(), "shell::exec", nothing, act)
            .await;
        work.end("t").await;
        assert_eq!(work.listed().await.len(), listed, "elsewhere: {elsewhere}");
        // What isn't listed is said, as it can be this turn's all the same.
        let why = work.undo(None).await.unlisted;
        let said = (!elsewhere).then_some(NOT_ALONE);
        assert_eq!(why.as_deref(), said, "elsewhere: {elsewhere}");
    }

    // A sub-agent that ends after the turn takes the photo again.
    let work = new().await;
    let nothing = Path::new("");
    work.call("s", &work.root(), "shell::exec", nothing, || {})
        .await;
    work.end("t").await;
    change(&work);
    work.end("t").await;
    assert!(work.listed().await.is_empty());

    // Two chats in one folder, and nothing changed that nobody told of.
    let work = new().await;
    for session in ["other", "s"] {
        work.call(session, &work.root(), "shell::exec", nothing, || {})
            .await;
    }
    work.end("t").await;
    assert_eq!(work.undo(None).await.unlisted, None);
}

#[tokio::test]
async fn an_undo_says_when_the_list_had_no_room_for_all_permissions() {
    let work = Work::new().await;
    let names: Vec<String> = (0..MAX_FILES_PER_TURN / 2 + 5)
        .map(|n| format!("{n:03}.sh"))
        .collect();
    for name in &names {
        work.write(name, name);
        set_mode(&work.at(name), 0o755);
    }
    let all_stop_running = || {
        for name in &names {
            set_mode(&work.at(name), 0o644);
        }
    };
    work.turn(all_stop_running, &[]).await;

    let one = work.at(&names[0]).to_string_lossy().into_owned();
    let undone = work.undo(Some(&[one])).await;
    assert_eq!((undone.reverted, undone.unlisted), (1, None));

    let undone = work.undo(None).await;
    assert_eq!(undone.failed, 0);
    assert_eq!(undone.unlisted.as_deref(), Some(NO_ROOM_FOR_MODES));
    let still = names.iter().filter(|name| mode(&work.at(name)) == 0o644);
    assert_eq!(still.count(), 5);
}

#[tokio::test]
async fn an_undo_says_when_the_snapshots_could_not_be_compared() {
    let work = Work::new().await;
    work.write("run.sh", "one");
    work.begin("t").await;
    let change = || set_mode(&work.at("run.sh"), 0o755);
    work.call("s", &work.root(), "shell::exec", Path::new(""), change)
        .await;
    let forget = |record: &mut SessionRecord| {
        let snapshot = record.turns[0].snapshot.as_mut().expect("a snapshot");
        snapshot.before = Some("1".repeat(40));
    };
    work.log.update("s", forget).await.unwrap();
    work.end("t").await;

    assert_eq!(
        work.undo(None).await.unlisted.as_deref(),
        Some(NOT_COMPARED)
    );
}

#[tokio::test]
async fn an_undo_says_when_the_turn_changed_more_files_than_its_list_holds() {
    let work = Work::new().await;
    work.begin("t").await;
    let names: Vec<String> = (0..=MAX_FILES_PER_TURN).map(|n| format!("{n}")).collect();
    let seen: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), "created"))
        .collect();
    let listed = async || {
        let record = work.log.load("s").await.unwrap();
        let turn = TurnSummary::from(&record.turns[0]);
        (turn.file_count, turn.files.len(), turn.unlisted)
    };
    work.saw(&seen[1..]).await;
    assert_eq!(
        listed().await,
        (MAX_FILES_PER_TURN, MAX_FILES_PER_TURN, None)
    );
    assert_eq!(work.undo(None).await.unlisted, None);
    // What is on the list already takes no more room.
    work.saw(&seen[1..2]).await;
    assert_eq!(work.undo(None).await.unlisted, None);
    work.saw(&seen[..1]).await;
    // Said before an undo, and with it.
    let (count, files, unlisted) = listed().await;
    assert_eq!((count, files), (MAX_FILES_PER_TURN, MAX_FILES_PER_TURN));
    assert_eq!(unlisted.as_deref(), Some(LIST_IS_FULL));
    assert_eq!(
        work.undo(None).await.unlisted.as_deref(),
        Some(LIST_IS_FULL)
    );
}

// Prevents: files written or removed behind a link of which the time doesn't tell whether
// the turn made it.
#[tokio::test]
async fn behind_a_link_from_about_the_start_nothing_is_touched() {
    let work = Work::new().await;
    fs::write(work.outside("theirs.txt"), "theirs\n").unwrap();
    symlink(work.outside(""), work.at("shared")).unwrap();
    work.begin_at_once("t").await;
    let through = work.at("shared/theirs.txt");
    let write = || fs::write(work.outside("theirs.txt"), "changed\n").unwrap();
    let function = "coder::update-file";
    work.call("s", &work.root(), function, &through, write)
        .await;
    work.end("t").await;

    let undone = work.undo(None).await;
    assert_eq!(undone.failed, 1, "{undone:?}");
    let why = undone.results[0].error.as_deref().unwrap();
    assert!(why.contains("shared was a link before"), "{why}");
    let text = fs::read_to_string(work.outside("theirs.txt")).unwrap();
    assert_eq!(text, "changed\n");
}
