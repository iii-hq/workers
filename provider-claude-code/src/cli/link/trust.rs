//! Whether the person trusts a folder, as Claude Code itself keeps it: in
//! `.claude.json`, under the folder, its Git project, or the project a
//! worktree belongs to, and for a folder in no Git project under any folder
//! above it (seen on 2.1.357). Anything that cannot be read is a no.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// `state` is the `.claude.json` of the account the conversation runs on.
pub fn trusted(state: &Path, folder: &Path) -> bool {
    let Some(projects) = std::fs::read(state)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|mut state| state.get_mut("projects").map(Value::take))
    else {
        return false;
    };
    let Ok(folder) = folder.canonicalize() else {
        return false;
    };
    let project = folder.ancestors().find(|dir| dir.join(".git").exists());
    let main = project.and_then(main_project);
    let above = folder.ancestors().skip(1).filter(|_| project.is_none());
    [Some(folder.as_path()), project, main.as_deref()]
        .into_iter()
        .flatten()
        .chain(above)
        .filter_map(Path::to_str)
        .any(|dir| projects[dir]["hasTrustDialogAccepted"] == true)
}

/// The project whose worktree `tree` is. Only when that project's own records
/// name `tree` as well.
fn main_project(tree: &Path) -> Option<PathBuf> {
    let link = tree.join(".git");
    let text = std::fs::read_to_string(&link).ok()?;
    let record = tree.join(text.strip_prefix("gitdir:")?.trim());
    let back = std::fs::read_to_string(record.join("gitdir")).ok()?;
    if record.join(back.trim()).canonicalize().ok()? != link.canonicalize().ok()? {
        return None;
    }
    let common = std::fs::read_to_string(record.join("commondir")).ok()?;
    let git = record.join(common.trim()).canonicalize().ok()?;
    (git.file_name()? == ".git").then(|| git.parent().map(Path::to_path_buf))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    /// A home with `.claude.json` that trusts `trusted`, given below its root.
    fn home(trusted: &[&str]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut projects = serde_json::Map::new();
        for name in trusted {
            let path = root.join(name);
            fs::create_dir_all(&path).unwrap();
            projects.insert(
                path.to_str().unwrap().into(),
                json!({ "hasTrustDialogAccepted": true }),
            );
        }
        let state = root.join(".claude.json");
        fs::write(&state, json!({ "projects": projects }).to_string()).unwrap();
        (dir, root, state)
    }

    #[test]
    fn a_folder_counts_by_itself_by_its_git_project_or_else_by_one_above() {
        let (_dir, root, state) = home(&["plain", "repo"]);
        fs::create_dir_all(root.join("repo/.git")).unwrap();
        for sub in ["plain/below", "repo/a/b", "other"] {
            fs::create_dir_all(root.join(sub)).unwrap();
        }
        assert!(trusted(&state, &root.join("plain")));
        assert!(trusted(&state, &root.join("repo/a/b")));
        // As Claude Code, which asks nothing in a plain folder below one.
        assert!(trusted(&state, &root.join("plain/below")));
        assert!(!trusted(&state, &root.join("other")));
        // Nor does a project of its own inside a trusted one.
        for (project, folder) in [("repo/a", "repo/a/b"), ("plain/below", "plain/below")] {
            fs::create_dir_all(root.join(project).join(".git")).unwrap();
            assert!(!trusted(&state, &root.join(folder)), "{folder}");
        }
    }

    // Prevents: a start in a folder the person does not trust.
    #[test]
    fn a_worktree_counts_only_when_its_project_names_it_too() {
        let (_dir, root, state) = home(&["main"]);
        let record = root.join("main/.git/worktrees/tree");
        fs::create_dir_all(&record).unwrap();
        fs::write(record.join("commondir"), "../..\n").unwrap();
        fs::write(
            record.join("gitdir"),
            format!("{}\n", root.join("tree/.git").display()),
        )
        .unwrap();
        for name in ["tree", "stranger"] {
            fs::create_dir_all(root.join(name)).unwrap();
            let link = format!("gitdir: {}\n", record.display());
            fs::write(root.join(name).join(".git"), link).unwrap();
        }
        assert!(trusted(&state, &root.join("tree")));
        assert!(!trusted(&state, &root.join("stranger")));
    }

    #[test]
    fn what_cannot_be_read_is_a_no() {
        let (_dir, root, state) = home(&["plain"]);
        assert!(!trusted(&root.join("missing.json"), &root.join("plain")));
        assert!(!trusted(&state, &root.join("gone")));
        fs::write(&state, "{ half").unwrap();
        assert!(!trusted(&state, &root.join("plain")));
        let path = root.join("plain");
        let no =
            json!({ "projects": { path.to_str().unwrap(): { "hasTrustDialogAccepted": "yes" } } });
        fs::write(&state, no.to_string()).unwrap();
        assert!(!trusted(&state, &path));
    }
}
