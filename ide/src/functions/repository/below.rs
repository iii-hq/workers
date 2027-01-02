//! The console looks for .git files and directories at most three levels down.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::Serialize;
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout_at};

use super::{CODE_GIT_FAILED, Remote, ShellConfig, fail, listed_remotes, workspace};

const MAX_CHECKOUTS: usize = 40;
const AT_ONCE: usize = 4;

#[derive(Debug, Default, Serialize, JsonSchema, PartialEq, Eq)]
pub struct Below {
    pub remotes: Vec<Remote>,
    /// More than 40 checkouts, or one could not be read.
    pub more: bool,
}

#[derive(Default)]
struct Checkouts {
    paths: Vec<PathBuf>,
    more: bool,
}

impl Checkouts {
    fn walk(&mut self, dir: &Path, depth: usize, cfg: &ShellConfig, deadline: Instant) {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) => {
                self.more |= error.kind() != ErrorKind::PermissionDenied;
                return;
            }
        };
        for entry in entries {
            // A timed-out blocking task otherwise keeps walking.
            if Instant::now() >= deadline || self.paths.len() > MAX_CHECKOUTS {
                self.more = true;
                return;
            }
            let Ok(entry) = entry else {
                self.more = true;
                continue;
            };
            if entry.file_name() == "node_modules" || entry.file_name() == ".git" {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                self.more = true;
                continue;
            };
            if !kind.is_dir() {
                continue;
            }
            let path = entry.path();
            if workspace::is_denylisted(&path, cfg) {
                continue;
            }
            // Check before descending, regardless of directory entry order.
            match fs::symlink_metadata(path.join(".git")) {
                Ok(marker) if marker.is_dir() || marker.is_file() => {
                    self.paths.push(path);
                }
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    if depth < 2 {
                        self.walk(&path, depth + 1, cfg, deadline);
                    }
                }
                Err(error) => self.more |= error.kind() != ErrorKind::PermissionDenied,
            }
        }
    }
}

pub(super) async fn read(
    root: PathBuf,
    cfg: Arc<ShellConfig>,
    deadline: Instant,
) -> Result<Below, Error> {
    let checkouts = tokio::task::spawn_blocking(move || {
        // A broken checkout can give rev-parse the same exit code as no repository.
        if root.ancestors().any(|dir| {
            !matches!(fs::symlink_metadata(dir.join(".git")), Err(e) if e.kind() == ErrorKind::NotFound)
        }) {
            return Err(fail(CODE_GIT_FAILED, "could not open the repository"));
        }
        let mut checkouts = Checkouts::default();
        checkouts.walk(&root, 1, &cfg, deadline);
        Ok(checkouts)
    })
    .await
    .map_err(|_| fail(CODE_GIT_FAILED, "folder search failed"))??;

    let mut more = checkouts.more || checkouts.paths.len() > MAX_CHECKOUTS;
    let mut paths = checkouts.paths.into_iter().take(MAX_CHECKOUTS);
    let mut reads = JoinSet::new();
    let mut remotes = Vec::new();
    loop {
        while reads.len() < AT_ONCE {
            let Some(path) = paths.next() else { break };
            reads.spawn(async move { listed_remotes(&path).await });
        }
        match timeout_at(deadline, reads.join_next()).await {
            Ok(Some(Ok(Ok(found)))) => remotes.extend(found),
            Ok(Some(_)) => more = true,
            Ok(None) => break,
            Err(_) => {
                more = true;
                break;
            }
        }
    }
    remotes.sort_unstable();
    remotes.dedup();
    Ok(Below { remotes, more })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::repository::repository;
    use crate::functions::repository::tests::{git_in, read, request};
    use serde_json::json;

    fn checkout(dir: &Path, repo: &str) {
        fs::create_dir_all(dir).unwrap();
        git_in(dir, &["init", "-q"]);
        let url = format!("https://ada:made-up-password@github.com/team/{repo}.git");
        git_in(dir, &["remote", "add", "origin", &url]);
    }

    #[tokio::test]
    async fn only_the_outer_checkouts_within_three_levels_count() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let api = root.join("api");
        checkout(&api, "api");
        checkout(&api.join("inner"), "inner");
        checkout(&root.join("node_modules/library"), "library");
        checkout(&root.join("one/two/three"), "too-deep");
        let web = root.join("apps/web");
        checkout(&web, "web");
        // A checkout whose .git is a file, as in a linked worktree.
        fs::rename(web.join(".git"), web.join("metadata")).unwrap();
        fs::write(web.join(".git"), "gitdir: metadata\n").unwrap();
        git_in(
            &api,
            &[
                "config",
                "remote.odd/name.url",
                "git@github.com:team/hidden",
            ],
        );
        for dir in [&web, &api] {
            git_in(
                dir,
                &["remote", "add", "upstream", "git@github.com:team/main"],
            );
        }

        let direct = json!({"host":null, "repository":null, "remotes":[]});
        assert_eq!(read(root, false).await, direct);
        let answer = read(root, true).await;
        assert!(!answer.to_string().contains("password"));
        assert_eq!(
            answer["below"],
            json!({
                "more":false,
                "remotes":[
                    {"name":"origin", "host":"github.com", "repository":"team/api"},
                    {"name":"origin", "host":"github.com", "repository":"team/web"},
                    {"name":"upstream", "host":"github.com", "repository":"team/main"}
                ]
            })
        );
        let inside = json!({"remotes":[], "more":false});
        assert_eq!(read(&api, true).await["below"], inside);

        // No remote on the containing repository does not make its children ours.
        git_in(root, &["init", "-q"]);
        assert_eq!(read(root, true).await["below"], inside);
        assert_eq!(read(&root.join("apps"), true).await["below"], inside);
    }

    #[tokio::test]
    async fn a_failed_checkout_leaves_the_others_in_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        checkout(&dir.path().join("api"), "api");
        fs::create_dir(dir.path().join("broken")).unwrap();
        fs::write(dir.path().join("broken/.git"), "gitdir: missing\n").unwrap();
        let answer = read(dir.path(), true).await;
        assert_eq!(answer["below"]["more"], true);
        assert_eq!(answer["below"]["remotes"][0]["repository"], "team/api");
        let broken = request(&dir.path().join("broken"), true);
        let err = repository(broken, Arc::default()).await.unwrap_err();
        assert!(matches!(err, Error::Remote { code, .. } if code == CODE_GIT_FAILED));
    }

    #[tokio::test]
    async fn the_forty_first_checkout_sets_more() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let api = root.join("api");
        checkout(&api, "api");
        // Share the repository so the fixture needs only one git init.
        for n in 0..MAX_CHECKOUTS {
            let copy = root.join(n.to_string());
            fs::create_dir(&copy).unwrap();
            fs::write(copy.join(".git"), "gitdir: ../api/.git\n").unwrap();
        }
        let answer = read(root, true).await;
        assert_eq!(answer["below"]["more"], true);
        assert_eq!(answer["below"]["remotes"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_walk_skips_protected_folders_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let protected = root.join("protected");
        checkout(&protected, "secret");
        let mut cfg = ShellConfig::default();
        cfg.fs.denylist_paths = vec![protected.clone()];
        #[cfg(unix)]
        {
            let elsewhere = root.join("node_modules/elsewhere");
            checkout(&elsewhere, "outside");
            std::os::unix::fs::symlink(elsewhere, root.join("link")).unwrap();
        }
        let cfg = Arc::new(cfg);
        let answer = repository(request(root, true), cfg.clone()).await.unwrap();
        let below = answer.below.unwrap();
        assert!(below.remotes.is_empty() && !below.more);
        for path in [protected.clone(), protected.join("missing")] {
            let err = repository(request(&path, true), cfg.clone())
                .await
                .unwrap_err();
            // What is in there and what isn't read the same.
            assert!(
                matches!(&err, Error::Remote { code, message, .. }
                    if code == "S211" && message.contains("not found or not accessible")),
                "{err:?}"
            );
        }
    }
}
