//! What a permission level allows with no card, read from the agent's
//! `session/request_permission`: the tool call's kind and the paths it
//! declares, the same a card would show, with the paths the agent named for
//! that call before. This is no sandbox: the agent's own rules stay the
//! boundary, and this only decides whether a person is asked.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use crate::config::AutoAllow;
use crate::permission;

/// The option to answer with when `level` allows the request, else `None`:
/// at `All` the first `allow_once`, else the first `allow_always`; at
/// `Edits` only an `allow_once`.
pub(crate) fn answer(
    level: AutoAllow,
    params: &Value,
    folder: Option<&ChatFolder>,
    named: &Named,
) -> Option<String> {
    if !allows(level, params, folder, named) {
        return None;
    }
    match level {
        AutoAllow::All => permission::allow_option(params),
        // `allow_always` could end the agent's asking about a later change
        // outside the folder.
        AutoAllow::Edits => permission::allow_once_option(params),
        AutoAllow::Unread | AutoAllow::Off | AutoAllow::Chat => None,
    }
}

/// The folder a chat's agent started in: its path as it resolved then, and
/// which folder that was.
#[derive(PartialEq)]
pub(crate) struct ChatFolder {
    path: PathBuf,
    id: (u64, u64),
}

impl ChatFolder {
    /// The folder `cwd` leads to now. `None` when there is none.
    pub(crate) fn at(cwd: &Path) -> Option<Self> {
        let path = std::fs::canonicalize(cwd).ok()?;
        let id = identity(&path)?;
        Some(Self { path, id })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Its path, while that still names it. Renamed away, or with another
    /// folder under its name, the agent no longer runs where the path leads.
    fn still(&self) -> Option<&Path> {
        (identity(&self.path) == Some(self.id)).then_some(&self.path)
    }
}

/// Which folder is at `path`: its device and inode.
#[cfg(unix)]
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let folder = path.metadata().ok().filter(|at| at.is_dir())?;
    Some((folder.dev(), folder.ino()))
}

// shortcut: std tells no two folders apart off Unix, so only a missing one
// is seen there; compare its file index once std has one.
#[cfg(not(unix))]
fn identity(path: &Path) -> Option<(u64, u64)> {
    path.is_dir().then_some((0, 0))
}

/// The paths the running tool calls of an agent process named so far, by
/// session and call; `None` for a call that named one that cannot be read.
/// A request is an update of its call: what the call named before stands,
/// though the request may leave it out.
#[derive(Default)]
pub(crate) struct Named(HashMap<(String, String), Option<HashSet<String>>>);

impl Named {
    /// Notes the paths of a `tool_call`, a `tool_call_update` or a request's
    /// `toolCall` in `session`. A call that ended asks no more: it is
    /// forgotten.
    pub(crate) fn note(&mut self, session: Option<&str>, call: &Value) {
        let Some(key) = key(session, call) else {
            return;
        };
        if matches!(
            call["status"].as_str(),
            Some("completed" | "failed" | "cancelled")
        ) {
            self.0.remove(&key);
            return;
        }
        // An ACP v2 content chunk carries one item, not a list.
        let chunk = call["sessionUpdate"] == "tool_call_content_chunk";
        let chunk = chunk.then(|| json!({"content": [call["content"]]}));
        match declared(chunk.as_ref().unwrap_or(call)) {
            Some(paths) if paths.is_empty() => {}
            Some(paths) => {
                let named = self.0.entry(key).or_insert_with(|| Some(HashSet::new()));
                if let Some(named) = named {
                    named.extend(paths.into_iter().map(str::to_string));
                }
            }
            None => drop(self.0.insert(key, None)),
        }
    }

    /// Each path the call of this request named before is in `folder`,
    /// itself resolved.
    fn stay_in(&self, params: &Value, folder: &Path) -> bool {
        let session = params["sessionId"].as_str();
        match key(session, &params["toolCall"]).and_then(|key| self.0.get(&key)) {
            Some(Some(named)) => named.iter().all(|path| inside(folder, Path::new(path))),
            Some(None) => false,
            None => true,
        }
    }
}

/// A tool call's key in `Named`: an id is unique in its session only.
fn key(session: Option<&str>, call: &Value) -> Option<(String, String)> {
    let id = call["toolCallId"].as_str()?;
    Some((session.unwrap_or_default().to_string(), id.to_string()))
}

/// Whether `level` allows this `session/request_permission` with no card.
/// `folder`: the one the chat's agent started in.
pub(crate) fn allows(
    level: AutoAllow,
    params: &Value,
    folder: Option<&ChatFolder>,
    named: &Named,
) -> bool {
    match level {
        AutoAllow::All => true,
        // `Chat` is read as another level before a request is judged.
        AutoAllow::Unread | AutoAllow::Off | AutoAllow::Chat => false,
        AutoAllow::Edits => match params.pointer("/toolCall/kind").and_then(Value::as_str) {
            Some("read" | "search") => true,
            Some("edit" | "delete" | "move") => {
                folder.and_then(ChatFolder::still).is_some_and(|folder| {
                    changes_stay_in(&params["toolCall"], folder) && named.stay_in(params, folder)
                })
            }
            _ => false,
        },
    }
}

/// The tool call declares a path, and each one it declares is in `folder`,
/// itself resolved.
fn changes_stay_in(call: &Value, folder: &Path) -> bool {
    declared(call).is_some_and(|paths| {
        !paths.is_empty() && paths.iter().all(|path| inside(folder, Path::new(path)))
    })
}

/// Each path the tool call declares: its `locations`, and the files of its
/// diffs. `None` when one of its lists cannot be read.
fn declared(call: &Value) -> Option<Vec<&str>> {
    let (locations, content) = (list(call, "locations")?, list(call, "content")?);
    let locations = locations.iter().map(|location| location["path"].as_str());
    let diffs = content
        .iter()
        .filter(|content| content["type"] == "diff")
        .flat_map(diff_paths);
    // `None` when one of them has no path: not all its files can be read.
    locations.chain(diffs).collect()
}

/// The list at `key`, empty when the key is absent or null. `None` when it
/// holds anything else: what that means cannot be read.
fn list<'a>(of: &'a Value, key: &str) -> Option<&'a [Value]> {
    match &of[key] {
        Value::Null => Some(&[]),
        Value::Array(items) => Some(items),
        _ => None,
    }
}

/// The files a diff names, `None` for one it does not name: its own `path`,
/// and on ACP v2 the `path` of each of its `changes`, with the `oldPath` of
/// a move.
fn diff_paths(diff: &Value) -> Vec<Option<&str>> {
    let Some(changes) = list(diff, "changes") else {
        return vec![None];
    };
    let mut paths: Vec<Option<&str>> = changes
        .iter()
        .flat_map(|change| {
            let old = &change["oldPath"];
            [
                Some(change["path"].as_str()),
                (!old.is_null()).then(|| old.as_str()),
            ]
        })
        .flatten()
        .collect();
    if changes.is_empty() || !diff["path"].is_null() {
        paths.push(diff["path"].as_str());
    }
    paths
}

/// `path` is below `folder`, itself resolved, once its links and `..` are
/// followed, in no `.git` and in no repository's own folder, and no file
/// with a second name.
fn inside(folder: &Path, path: &Path) -> bool {
    // In `.git`, a hook written there would run later, with nobody asked. By
    // the name asked for too: a `.git` can be a link to another name.
    let git = |name: Component| name.as_os_str().eq_ignore_ascii_case(".git");
    if path.components().any(git) {
        return false;
    }
    // What the path leads to, and its own name: a delete or a move acts on
    // the name, and a link outside the folder can lead into it.
    let (Some(real), Some(name)) = (resolved(path), named_at(path)) else {
        return false;
    };
    let kept = |at: &Path| {
        // The folder itself is not in it: deleting or moving it takes everything.
        let below = at.strip_prefix(folder).ok().map(Path::components);
        below.is_some_and(|mut below| below.next().is_some())
            && !at.components().any(git)
            && !in_repository(folder, at)
    };
    kept(&real) && kept(&name) && !shared(&real)
}

/// Whether a change of `path` is one a person expects of a chat in `folder`:
/// `inside`, and not in a folder that holds settings of tools. A card names a
/// file in one with its path.
pub(crate) fn is_ordinary(folder: &Path, path: &Path) -> bool {
    let is_settings = |name: Component| {
        let own = [".codex", ".agents", ".aws"];
        own.iter()
            .any(|own| name.as_os_str().eq_ignore_ascii_case(own))
    };
    // By the name asked for too: such a folder can be a link to another name.
    let asked = path.strip_prefix(folder).unwrap_or(path);
    let Some(folder) = resolved(folder).filter(|_| !asked.components().any(is_settings)) else {
        return false;
    };
    let kept = |at: &PathBuf| {
        let below = at.strip_prefix(&folder);
        below.is_ok_and(|below| !below.components().any(is_settings))
    };
    inside(&folder, path) && [resolved(path), named_at(path)].iter().flatten().all(kept)
}

/// Where the last name of `path` is: `path` resolved, but for a link at its
/// end, which is not followed.
fn named_at(path: &Path) -> Option<PathBuf> {
    let path: PathBuf = path.components().collect();
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => Some(resolved(folder)?.join(name)),
        // It ends in `..`, or is the root: no name of its own.
        _ => resolved(&path),
    }
}

/// True when `real`, or a folder above it up to `folder`, is a repository's
/// own folder under any name: one a `.git` links to, a bare one, one that
/// `git init --separate-git-dir` made. Told as Git tells it: a `HEAD` file
/// beside `objects` and `refs`.
fn in_repository(folder: &Path, real: &Path) -> bool {
    let mut above = real.ancestors().take_while(|at| at.starts_with(folder));
    above.any(|at| {
        at.join("HEAD").is_file() && at.join("objects").is_dir() && at.join("refs").is_dir()
    })
}

/// True when `real` is a file with a second name (a hard link): a write to
/// it changes that one too, which can be outside the folder.
#[cfg(unix)]
fn shared(real: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    real.metadata()
        .is_ok_and(|file| file.is_file() && file.nlink() > 1)
}

// shortcut: std has no link count off Unix, so a hard link passes there; read it once std has one.
#[cfg(not(unix))]
fn shared(_: &Path) -> bool {
    false
}

/// The real path of an absolute `path` that may not exist yet: its nearest
/// existing ancestor, resolved, and the names below it.
fn resolved(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    // Without a trailing `/` or `.`, which would follow a link the check
    // below must see.
    let path: PathBuf = path.components().collect();
    let mut below = Vec::new();
    let mut at = path.as_path();
    loop {
        if let Ok(real) = std::fs::canonicalize(at) {
            return Some(below.iter().rev().fold(real, |real, name| real.join(name)));
        }
        // It is there and does not resolve: a link to nothing, which a write
        // would follow out of the folder.
        if at.symlink_metadata().is_ok() {
            return None;
        }
        // No name: it ends in `..`, which resolves only once its folder exists.
        below.push(at.file_name()?);
        at = at.parent()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    const E: AutoAllow = AutoAllow::Edits;

    /// As `super::allows`, for a call the agent gave no list for before, with
    /// `folder` resolved as the worker does when the agent starts.
    fn allows(level: AutoAllow, params: &Value, folder: Option<&Path>) -> bool {
        let folder = folder.and_then(ChatFolder::at);
        super::allows(level, params, folder.as_ref(), &Named::default())
    }

    /// The chat's folder `proj`, with `a.txt` and `sub`, and `proj-other` beside it.
    struct Disk {
        root: tempfile::TempDir,
        proj: PathBuf,
        other: PathBuf,
    }

    fn disk() -> Disk {
        let root = tempfile::tempdir().unwrap();
        // Resolved, as the worker gives the folder: a temporary folder can be behind a link.
        let at = fs::canonicalize(root.path()).unwrap();
        let (proj, other) = (at.join("proj"), at.join("proj-other"));
        fs::create_dir_all(proj.join("sub")).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(proj.join("a.txt"), "").unwrap();
        Disk { root, proj, other }
    }

    fn ask(kind: &str, paths: &[&Path]) -> Value {
        let locations: Vec<Value> = paths.iter().map(|p| json!({"path": p})).collect();
        json!({"toolCall": {"toolCallId": "t", "kind": kind, "locations": locations}, "options": []})
    }

    /// An `edit` whose tool call is `call` plus its id and kind.
    fn edit_of(mut call: Value) -> Value {
        call["toolCallId"] = json!("t");
        call["kind"] = json!("edit");
        json!({"toolCall": call, "options": []})
    }

    impl Disk {
        /// Whether the level allows an `edit` of `path` under `proj`'s parent.
        fn edits(&self, path: &str) -> bool {
            let path = self.root.path().join(path);
            allows(E, &ask("edit", &[&path]), Some(&self.proj))
        }
    }

    #[test]
    fn all_allows_and_off_does_not() {
        let d = disk();
        assert!(allows(AutoAllow::All, &json!({}), None));
        assert!(!allows(AutoAllow::Off, &ask("read", &[]), Some(&d.proj)));
    }

    #[test]
    fn reads_and_searches_pass_anywhere() {
        for kind in ["read", "search"] {
            assert!(allows(E, &ask(kind, &[]), None), "{kind}");
        }
    }

    #[test]
    fn other_kinds_get_a_card() {
        let d = disk();
        let file = d.proj.join("a.txt");
        let kinds = [
            "execute",
            "fetch",
            "switch_mode",
            "think",
            "other",
            "Edit",
            "",
        ];
        for kind in kinds {
            assert!(!allows(E, &ask(kind, &[&file]), Some(&d.proj)), "{kind}");
        }
        let mut no_kind = ask("edit", &[&file]);
        no_kind["toolCall"].as_object_mut().unwrap().remove("kind");
        assert!(!allows(E, &no_kind, Some(&d.proj)));
    }

    #[test]
    fn a_change_in_the_folder_passes() {
        let d = disk();
        let file = d.proj.join("a.txt");
        for kind in ["edit", "delete", "move"] {
            assert!(allows(E, &ask(kind, &[&file]), Some(&d.proj)), "{kind}");
        }
        let new = [
            "proj/new.txt",
            "proj/new/dir/a.rs",
            "proj/sub/../a.txt",
            "proj/sub/",
        ];
        for path in new {
            assert!(d.edits(path), "{path}");
        }
    }

    #[test]
    fn a_change_outside_the_folder_gets_a_card() {
        let d = disk();
        let out = [
            "proj-other/a.txt",
            "x.txt",
            "proj/../x.txt",
            "proj/new/../../x.txt",
            "proj/new/..",
        ];
        for path in out {
            assert!(!d.edits(path), "{path}");
        }
    }

    #[test]
    fn one_path_outside_is_enough() {
        let d = disk();
        let (file, out) = (d.proj.join("a.txt"), d.other.join("a.txt"));
        assert!(!allows(E, &ask("edit", &[&file, &out]), Some(&d.proj)));
        let diff = |path: &Path| json!({"type": "diff", "path": path, "newText": ""});
        let both = edit_of(json!({"locations": [{"path": file}], "content": [diff(&out)]}));
        assert!(!allows(E, &both, Some(&d.proj)));
        let only_a_diff = edit_of(json!({"content": [diff(&file)]}));
        assert!(allows(E, &only_a_diff, Some(&d.proj)));
        // Not a diff, so it names no file.
        let text = json!({"type": "content", "content": {"type": "text", "text": "x"}});
        let with_text = edit_of(json!({"content": [diff(&file), text]}));
        assert!(allows(E, &with_text, Some(&d.proj)));
    }

    #[test]
    fn a_request_with_no_readable_path_gets_a_card() {
        let d = disk();
        let file = d.proj.join("a.txt");
        let calls = [
            json!({}),
            json!({"locations": null}),
            json!({"locations": []}),
            json!({"locations": [{}]}),
            json!({"locations": [{"path": 3}]}),
            json!({"locations": [{"path": d.proj.join("a.txt")}, {"line": 3}]}),
            json!({"content": [{"type": "diff", "newText": ""}]}),
            json!({"locations": [{"path": "a.txt"}]}),
            json!({"locations": [{"path": ""}]}),
            // Not a list: what it holds cannot be read.
            json!({"locations": {"path": file}, "content": [{"type": "diff", "path": file}]}),
            json!({"locations": [{"path": file}], "content": {"type": "diff", "path": file}}),
            json!({"locations": [{"path": file}], "content": [{"type": "diff", "changes": {}}]}),
        ];
        for call in calls {
            assert!(!allows(E, &edit_of(call.clone()), Some(&d.proj)), "{call}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_folder_gets_a_card() {
        use std::os::unix::fs::symlink;
        let d = disk();
        fs::write(d.other.join("a.txt"), "").unwrap();
        symlink("../proj-other", d.proj.join("out")).unwrap();
        symlink("../proj-other/a.txt", d.proj.join("file")).unwrap();
        symlink("../proj-other/missing.txt", d.proj.join("gone")).unwrap();
        symlink("sub", d.proj.join("in")).unwrap();
        let out = [
            "proj/out/a.txt",
            "proj/out/new.txt",
            "proj/file",
            "proj/gone",
            "proj/gone/x",
        ];
        for path in out {
            assert!(!d.edits(path), "{path}");
        }
        assert!(d.edits("proj/in/b.txt"));
    }

    #[test]
    fn the_folder_itself_gets_a_card() {
        let d = disk();
        for kind in ["edit", "delete", "move"] {
            for path in ["proj", "proj/", "proj/.", "proj/sub/.."] {
                let path = d.root.path().join(path);
                let asked = ask(kind, &[&path]);
                assert!(!allows(E, &asked, Some(&d.proj)), "{kind} {path:?}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_nothing_gets_a_card_however_it_is_written() {
        let d = disk();
        std::os::unix::fs::symlink("../proj-other/missing", d.proj.join("gone")).unwrap();
        for path in ["proj/gone", "proj/gone/", "proj/gone/."] {
            assert!(!d.edits(path), "{path}");
        }
    }

    #[test]
    fn a_diff_of_several_changes_names_each_path() {
        let d = disk();
        let (file, new, out) = (
            d.proj.join("a.txt"),
            d.proj.join("b.txt"),
            d.other.join("a.txt"),
        );
        let allowed = |changes: Value| {
            let patch = json!({"format": "git_patch", "text": ""});
            let diff = json!({"type": "diff", "changes": changes, "patch": patch});
            allows(E, &edit_of(json!({"content": [diff]})), Some(&d.proj))
        };
        assert!(allowed(json!([{"path": file, "operation": "update"}])));
        assert!(allowed(json!([
            {"path": file, "operation": "update"},
            {"oldPath": file, "path": new, "operation": "move"},
        ])));
        let cards = [
            json!([{"path": file, "operation": "update"}, {"path": out, "operation": "add"}]),
            json!([{"oldPath": out, "path": new, "operation": "move"}]),
            json!([{"oldPath": file, "path": out, "operation": "move"}]),
            json!([{"oldPath": 3, "path": new, "operation": "move"}]),
            json!([{"operation": "update"}]),
            json!([]),
        ];
        for changes in cards {
            assert!(!allowed(changes.clone()), "{changes}");
        }
    }

    #[test]
    fn the_git_folder_gets_a_card() {
        let d = disk();
        let hook = "proj/.git/hooks/pre-commit";
        assert!(!d.edits(hook), "no .git yet");
        fs::create_dir_all(d.proj.join(".git/hooks")).unwrap();
        for path in [hook, "proj/.git", "proj/.GIT/config", "proj/sub/.git/x"] {
            assert!(!d.edits(path), "{path}");
        }
        for path in ["proj/.github/x.yml", "proj/.gitignore"] {
            assert!(d.edits(path), "{path}");
        }
    }

    /// A repository's own folder at `at`: its `HEAD`, `objects` and `refs`.
    fn git_dir(at: &Path) {
        for name in ["objects", "refs", "hooks"] {
            fs::create_dir_all(at.join(name)).unwrap();
        }
        fs::write(at.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_git_folder_that_is_a_link_gets_a_card_under_both_names() {
        use std::os::unix::fs::symlink;
        let d = disk();
        git_dir(&d.proj.join("meta"));
        symlink("meta", d.proj.join(".git")).unwrap();
        // Kept beside the tree it belongs to, not above it.
        git_dir(&d.proj.join("gitdirs/app"));
        fs::create_dir(d.proj.join("app")).unwrap();
        symlink("../gitdirs/app", d.proj.join("app/.git")).unwrap();
        // A link to a folder that is no repository yet: its `.git` name still asks.
        fs::create_dir_all(d.proj.join("plain")).unwrap();
        fs::create_dir(d.proj.join("new")).unwrap();
        symlink("../plain", d.proj.join("new/.git")).unwrap();
        for path in [
            "proj/.git/hooks/pre-commit",
            "proj/.git/config",
            "proj/meta/hooks/pre-commit",
            "proj/meta",
            "proj/app/.git/hooks/pre-commit",
            "proj/gitdirs/app/hooks/pre-commit",
            "proj/gitdirs/app/config",
            "proj/new/.git/hooks/pre-commit",
        ] {
            assert!(!d.edits(path), "{path}");
        }
        for path in [
            "proj/sub/meta/hooks/pre-commit",
            "proj/app/main.rs",
            "proj/gitdirs/notes.txt",
            "proj/plain/hooks/pre-commit",
        ] {
            assert!(d.edits(path), "{path}");
        }
        // The chat's folder is itself in a `.git`, under a link's name.
        fs::create_dir_all(d.proj.join("sub/.git/hooks")).unwrap();
        let hooks = d.root.path().join("hooks");
        symlink(d.proj.join("sub/.git/hooks"), &hooks).unwrap();
        let hook = hooks.join("pre-commit");
        assert!(!allows(E, &ask("edit", &[&hook]), Some(&hooks)));
    }

    #[cfg(unix)]
    #[test]
    fn a_name_outside_the_folder_gets_a_card_whatever_it_leads_to() {
        use std::os::unix::fs::symlink;
        let d = disk();
        // A delete or a move acts on the name, not on what it leads to.
        let link = d.other.join("link");
        symlink(d.proj.join("a.txt"), &link).unwrap();
        for kind in ["edit", "delete", "move"] {
            assert!(!allows(E, &ask(kind, &[&link]), Some(&d.proj)), "{kind}");
        }
        // A folder link named itself, and a name reached out of the folder and back.
        symlink(d.proj.join("sub"), d.other.join("sub")).unwrap();
        symlink("../proj-other", d.proj.join("out")).unwrap();
        // A name in a kept-back place, reached by a link and leading out of it.
        fs::create_dir_all(d.proj.join(".git/hooks")).unwrap();
        symlink(d.proj.join(".git/hooks"), d.proj.join("hooks")).unwrap();
        symlink(d.proj.join("a.txt"), d.proj.join(".git/hooks/pre-commit")).unwrap();
        git_dir(&d.proj.join("store"));
        symlink(d.proj.join("a.txt"), d.proj.join("store/hooks/pre-commit")).unwrap();
        for path in [
            "proj-other/link/",
            "proj-other/sub",
            "proj/out/link",
            "proj/hooks/pre-commit",
            "proj/store/hooks/pre-commit",
        ] {
            assert!(!d.edits(path), "{path}");
        }
        // A name in the folder is in it, through a folder link from outside too.
        symlink("a.txt", d.proj.join("b.txt")).unwrap();
        symlink("sub", d.proj.join("in")).unwrap();
        for path in [
            "proj-other/sub/new.txt",
            "proj/b.txt",
            "proj/in",
            "proj/sub/new/b.txt",
        ] {
            assert!(d.edits(path), "{path}");
        }
    }

    /// The folder is taken as given: resolving it again at each request would
    /// follow a link put in its place after the agent started.
    #[cfg(unix)]
    #[test]
    fn the_folder_is_not_resolved_again() {
        use std::os::unix::fs::symlink;
        let d = disk();
        let folder = ChatFolder::at(&d.proj);
        fs::rename(&d.proj, d.root.path().join("moved")).unwrap();
        symlink(&d.other, &d.proj).unwrap();
        let asks = ask("edit", &[&d.proj.join("a.txt")]);
        assert!(!super::allows(E, &asks, folder.as_ref(), &Named::default()));
    }

    /// The folder is the one the agent started in, not what its path names
    /// later.
    #[test]
    fn a_folder_renamed_away_or_replaced_gets_a_card() {
        let d = disk();
        let folder = ChatFolder::at(&d.proj);
        let asks = ask("edit", &[&d.proj.join("a.txt")]);
        let allows = || super::allows(E, &asks, folder.as_ref(), &Named::default());
        assert!(allows());
        let moved = d.root.path().join("moved");
        fs::rename(&d.proj, &moved).unwrap();
        assert!(!allows());
        // Another folder under its name. Off Unix the two cannot be told apart.
        fs::create_dir(&d.proj).unwrap();
        assert_eq!(allows(), !cfg!(unix));
        fs::remove_dir(&d.proj).unwrap();
        fs::rename(&moved, &d.proj).unwrap();
        assert!(allows());
    }

    #[test]
    fn a_repositorys_folder_gets_a_card_whatever_its_name() {
        let d = disk();
        // `git init --separate-git-dir`, and a bare repository.
        for name in ["store", "mirror.git"] {
            git_dir(&d.proj.join(name));
            for path in ["/hooks/pre-commit", "/config", "/objects/pack/x", ""] {
                assert!(!d.edits(&format!("proj/{name}{path}")), "{name}{path}");
            }
        }
        // A folder with only some of its marks is not one.
        fs::create_dir_all(d.proj.join("docs/refs")).unwrap();
        fs::write(d.proj.join("docs/HEAD"), "").unwrap();
        assert!(d.edits("proj/docs/HEAD"));
        assert!(d.edits("proj/docs/refs/a.md"));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_another_name_gets_a_card() {
        let d = disk();
        fs::write(d.other.join("shared.js"), "").unwrap();
        fs::hard_link(d.other.join("shared.js"), d.proj.join("shared.js")).unwrap();
        assert!(!d.edits("proj/shared.js"));
        assert!(d.edits("proj/a.txt"));
        assert!(d.edits("proj/sub"), "a folder has several links by itself");
    }

    #[test]
    fn a_path_the_call_named_before_counts() {
        let d = disk();
        let (file, out) = (d.proj.join("a.txt"), d.other.join("b.txt"));
        // A request of the call `t` with its places alone, in `session`.
        let allows = |session: &str, named: &Named| {
            let mut asks = edit_of(json!({"locations": [{"path": file}]}));
            asks["sessionId"] = json!(session);
            super::allows(E, &asks, ChatFolder::at(&d.proj).as_ref(), named)
        };
        let diff =
            |path: &Path| json!({"toolCallId": "t", "content": [{"type": "diff", "path": path}]});

        let mut named = Named::default();
        named.note(Some("s"), &diff(&file));
        assert!(allows("s", &named));
        named.note(Some("s"), &diff(&out));
        assert!(!allows("s", &named));
        // The call `t` of another session is another call, and its end too.
        assert!(allows("other", &named));
        named.note(
            Some("other"),
            &json!({"toolCallId": "t", "status": "completed"}),
        );
        assert!(!allows("s", &named));
        // Empty lists take nothing back; the call's end forgets it.
        named.note(
            Some("s"),
            &json!({"toolCallId": "t", "locations": [], "content": []}),
        );
        assert!(!allows("s", &named));
        named.note(Some("s"), &json!({"toolCallId": "t", "status": "failed"}));
        assert!(allows("s", &named));
        // A content chunk carries one item, not a list: text names nothing, a diff its file.
        let chunk = |content: Value| json!({"sessionUpdate": "tool_call_content_chunk", "toolCallId": "t", "content": content});
        named.note(
            Some("s"),
            &chunk(json!({"type": "content", "content": {"type": "text", "text": "x"}})),
        );
        assert!(allows("s", &named));
        named.note(Some("s"), &chunk(json!({"type": "diff", "path": out})));
        assert!(!allows("s", &named));
        named.note(
            Some("s"),
            &json!({"toolCallId": "t", "status": "cancelled"}),
        );
        assert!(allows("s", &named));
        // A path it named cannot be read: a card.
        named.note(Some("s"), &json!({"toolCallId": "t", "locations": [{}]}));
        assert!(!allows("s", &named));
    }

    #[test]
    fn no_folder_gets_a_card() {
        let d = disk();
        let file = d.proj.join("a.txt");
        assert!(!allows(E, &ask("edit", &[&file]), None));
        let missing = d.root.path().join("missing");
        assert!(!allows(E, &ask("edit", &[&file]), Some(&missing)));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_given_through_a_link_holds_its_files() {
        let d = disk();
        let alias = d.root.path().join("alias");
        std::os::unix::fs::symlink("proj", &alias).unwrap();
        for file in [d.proj.join("a.txt"), alias.join("a.txt")] {
            assert!(allows(E, &ask("edit", &[&file]), Some(&alias)), "{file:?}");
        }
    }

    #[test]
    fn the_answer_follows_the_level() {
        let d = disk();
        let file = d.proj.join("a.txt");
        let folder = ChatFolder::at(&d.proj);
        let answer = |level, asks: &Value| answer(level, asks, folder.as_ref(), &Named::default());
        let mut edit = ask("edit", &[&file]);
        edit["options"] = json!([
            {"optionId": "always", "kind": "allow_always"},
            {"optionId": "no", "kind": "reject_once"},
        ]);
        assert_eq!(answer(AutoAllow::All, &edit).as_deref(), Some("always"));
        assert_eq!(answer(E, &edit), None);

        let once = json!({"optionId": "once", "kind": "allow_once"});
        edit["options"].as_array_mut().unwrap().push(once);
        assert_eq!(answer(AutoAllow::All, &edit).as_deref(), Some("once"));
        assert_eq!(answer(E, &edit).as_deref(), Some("once"));
        assert_eq!(answer(AutoAllow::Off, &edit), None);

        edit["toolCall"]["kind"] = json!("execute");
        assert_eq!(answer(E, &edit), None);
    }
}
