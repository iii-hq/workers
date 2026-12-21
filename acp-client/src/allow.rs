//! What a permission level allows with no card, read from the agent's
//! `session/request_permission` alone: the tool call's kind and the paths it
//! declares, the same a card would show. This is no sandbox: the agent's own
//! rules stay the boundary, and this only decides whether a person is asked.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::config::AutoAllow;
use crate::permission;

/// The option to answer with when `level` allows the request, else `None`:
/// at `All` the first `allow_once`, else the first `allow_always`; at
/// `Edits` only an `allow_once`.
pub(crate) fn answer(level: AutoAllow, params: &Value, folder: Option<&Path>) -> Option<String> {
    if !allows(level, params, folder) {
        return None;
    }
    match level {
        AutoAllow::All => permission::allow_option(params),
        // `allow_always` could end the agent's asking about a later change
        // outside the folder.
        AutoAllow::Edits => permission::allow_once_option(params),
        AutoAllow::Off => None,
    }
}

/// Whether `level` allows this `session/request_permission` with no card.
/// `folder`: where the chat's agent session runs.
pub(crate) fn allows(level: AutoAllow, params: &Value, folder: Option<&Path>) -> bool {
    match level {
        AutoAllow::All => true,
        AutoAllow::Off => false,
        AutoAllow::Edits => match params.pointer("/toolCall/kind").and_then(Value::as_str) {
            Some("read" | "search") => true,
            Some("edit" | "delete" | "move") => {
                folder.is_some_and(|folder| changes_stay_in(&params["toolCall"], folder))
            }
            _ => false,
        },
    }
}

/// The tool call declares a path, and each one it declares is in `folder`:
/// its `locations`, and the files of its diffs.
fn changes_stay_in(call: &Value, folder: &Path) -> bool {
    let Ok(folder) = std::fs::canonicalize(folder) else {
        return false;
    };
    let (Some(locations), Some(content)) = (list(call, "locations"), list(call, "content")) else {
        return false;
    };
    let locations = locations.iter().map(|location| location["path"].as_str());
    let diffs = content
        .iter()
        .filter(|content| content["type"] == "diff")
        .flat_map(diff_paths);
    // `None` when one of them has no path: not all its files can be read.
    let paths: Option<Vec<&str>> = locations.chain(diffs).collect();
    paths.is_some_and(|paths| {
        !paths.is_empty() && paths.iter().all(|path| inside(&folder, Path::new(path)))
    })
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
/// followed, and in no `.git`.
fn inside(folder: &Path, path: &Path) -> bool {
    let Some(real) = resolved(path) else {
        return false;
    };
    let Ok(below) = real.strip_prefix(folder) else {
        return false;
    };
    let mut names = below.components().peekable();
    // The folder itself is not in it: deleting or moving it takes everything.
    // In `.git`, a hook written there would run later, with nobody asked.
    names.peek().is_some() && !names.any(|name| name.as_os_str().eq_ignore_ascii_case(".git"))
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

    /// The chat's folder `proj`, with `a.txt` and `sub`, and `proj-other` beside it.
    struct Disk {
        root: tempfile::TempDir,
        proj: PathBuf,
        other: PathBuf,
    }

    fn disk() -> Disk {
        let root = tempfile::tempdir().unwrap();
        let (proj, other) = (root.path().join("proj"), root.path().join("proj-other"));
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
        let folder = Some(d.proj.as_path());
        let mut edit = ask("edit", &[&file]);
        edit["options"] = json!([
            {"optionId": "always", "kind": "allow_always"},
            {"optionId": "no", "kind": "reject_once"},
        ]);
        assert_eq!(
            answer(AutoAllow::All, &edit, folder).as_deref(),
            Some("always")
        );
        assert_eq!(answer(E, &edit, folder), None);

        let once = json!({"optionId": "once", "kind": "allow_once"});
        edit["options"].as_array_mut().unwrap().push(once);
        assert_eq!(
            answer(AutoAllow::All, &edit, folder).as_deref(),
            Some("once")
        );
        assert_eq!(answer(E, &edit, folder).as_deref(), Some("once"));
        assert_eq!(answer(AutoAllow::Off, &edit, folder), None);

        edit["toolCall"]["kind"] = json!("execute");
        assert_eq!(answer(E, &edit, folder), None);
    }
}
