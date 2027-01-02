//! Which branch is checked out in a chat's folder, at which commit, and where
//! it is pushed.
//!
//! One key of the session's metadata ([`GIT_KEY`]), so `session::list` and
//! `session::on-meta-updated` carry it: a list of chats shows the branch, and a
//! chat is found by it, without a read per chat. A sub-agent has its own, since
//! it can work in a folder of its own.
//!
//! Read when a turn of the session begins and after it ended, since a turn can
//! run for hours and change the branch, with four `git` calls through the
//! shell worker. They read names only: opening a commit can make git fetch it,
//! and a repository's own config says with which program. Never read when
//! somebody only looks at the chat: in a folder that several chats share, the
//! branch may be another chat's by then.

use std::time::Instant;

use iii_sdk::protocol::CallRequest;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use url::Url;

use crate::clients::session::{MetaPatch, PATCH_META_FN};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::filesystem_scope::{FilesystemBoundary, inject};
use crate::linked_items::branch;

/// Session metadata: a [`ChatGit`]. Not there when the session's folder is in
/// no repository, or has no branch checked out.
pub const GIT_KEY: &str = "git";

const EXEC: &str = "shell::exec";
const GIT_TIMEOUT_MS: u64 = 10_000;
/// A branch's name, its commit and what it tracks, then where it pushes to and
/// what it tracks that of. The last two can be addresses, so a tab is before
/// them.
const BRANCH_FORMAT: &str = "--format=%(refname:lstrip=2)%0a%(objectname)%0a%(upstream:remoteref)\
                             %0apush%09%(push:remotename)%0atracks%09%(upstream:remotename)";
/// What git runs instead of a command that prints addresses: the same, and
/// `sed`. So a sign-in in one (`https://mira:token@host/…`) is never in the
/// shell worker's answer. An alias on the command line goes before one that a
/// repository names, and git has a shell for it on every system.
///
/// `name<tab>address (push)` becomes `name<tab>address<tab>`, and the lines of
/// `(fetch)` are left out, like a name that is an address. An address loses
/// its user and password. One that then still has a character no plain one has
/// becomes `?`.
const WITHOUT_SIGN_IN: &str = concat!(
    "alias.iii-without-sign-in=!f() { said=$(git \"$@\" 2>/dev/null) && ",
    "printf '%s\\n' \"$said\" | sed '",
    "/^[^\t]*:[^\t]*\t/d\n",
    "/ (fetch)/d\n",
    "s, (push)$,\t,\n",
    "/\t.*\t./d\n",
    "s,^\\([^\t]*\t[A-Za-z0-9+.-]*://\\)[^/?#]*@,\\1,\n",
    "s,^\\([^\t]*\t\\)[^/:@]*@\\([^/:@]*:\\),\\1\\2,\n",
    "s,\t[^\t]*[^A-Za-z0-9._~+/:%\t-][^\t]*,\t?,",
    "'; }; f",
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatGit {
    /// The folder this was read in.
    pub folder: String,
    /// The top of its checkout: folders below one have one branch.
    pub root: String,
    pub branch: String,
    /// The commit it was at.
    pub head: String,
    /// The host and the repository that the branch is pushed to: of a fork, the
    /// fork. Not there without a remote that has an address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// `owner/name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

impl ChatGit {
    /// What was read of the folder a session is in: nothing of the one it was
    /// in before, or that it was forked from.
    pub fn of(metadata: &Map<String, Value>) -> Option<Self> {
        let git = Self::deserialize(metadata.get(GIT_KEY)?).ok()?;
        (folder_of(metadata) == Some(git.folder.as_str())).then_some(git)
    }
}

/// Read the branch of `session_id` in the background: a turn of it begins.
pub fn at_start(deps: &Deps, session_id: &str) {
    let deps = deps.clone();
    let session_id = session_id.to_string();
    tokio::spawn(async move { read(&deps, &session_id).await });
}

/// The same, and look for the branch's pull requests: a turn of the session
/// ended.
pub fn after_turn(deps: &Deps, session_id: &str) {
    let ended = Instant::now();
    let deps = deps.clone();
    let session_id = session_id.to_string();
    tokio::spawn(async move {
        read(&deps, &session_id).await;
        branch::find(&deps, &session_id, ended, branch::AFTER_TURN).await;
    });
}

async fn read(deps: &Deps, session_id: &str) {
    if let Err(error) = renew(deps, session_id).await {
        tracing::debug!(%session_id, %error, "could not read the chat's branch");
    }
}

/// Read the branch and store it when it changed.
pub(crate) async fn renew(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    if !crate::discovery::known_present(&*deps.functions().await, EXEC) {
        return Ok(());
    }
    // An older session worker can't store it: git isn't asked for nothing.
    if deps.function_known_absent(PATCH_META_FN).await {
        return Ok(());
    }
    let session = deps.session().await;
    let _one = deps.locks.guard(&format!("chat-git:{session_id}")).await;
    let Some(before) = session.metadata_of(session_id).await? else {
        return Ok(());
    };
    // No answer says nothing: what is stored stays.
    let folder = folder_of(&before);
    let seen = match folder {
        Some(folder) => match look(deps, folder).await {
            Some(seen) => seen,
            None => return Ok(()),
        },
        None => None,
    };
    let Some(metadata) = session.metadata_of(session_id).await? else {
        return Ok(());
    };
    // It moved meanwhile, and its next turn reads the other folder.
    if folder_of(&metadata) != folder {
        return Ok(());
    }
    let stored = metadata.get(GIT_KEY);
    let patch = match seen.map(|seen| json!(seen)) {
        now if now.as_ref() == stored => return Ok(()),
        Some(now) => MetaPatch::set(GIT_KEY, now),
        None => MetaPatch::unset(GIT_KEY),
    };
    // As for the links: an older session worker gets none.
    session.merge_meta(session_id, &patch.quiet()).await?;
    Ok(())
}

/// The folder a session works in.
pub(crate) fn folder_of(metadata: &Map<String, Value>) -> Option<&str> {
    let root = metadata.get("fs_scope")?.get("root")?.as_str()?;
    (!root.is_empty()).then_some(root)
}

// ── what git says ──

/// What is checked out in `folder`; `Some(None)` when that is no branch, and
/// `None` when nobody could say.
async fn look(deps: &Deps, folder: &str) -> Option<Option<ChatGit>> {
    let head = match git(deps, folder, &["symbolic-ref", "--quiet", "HEAD"]).await? {
        Git::Printed(head) => head,
        Git::Refused(none) => return none.then_some(None),
    };
    let head = head.trim_end();
    let of_branch = without_sign_in(&["for-each-ref", BRANCH_FORMAT, head]);
    let of_remotes = without_sign_in(&["remote", "-v"]);
    let (root, branch, remotes) = tokio::join!(
        git(deps, folder, &["rev-parse", "--show-toplevel"]),
        git(deps, folder, &of_branch),
        git(deps, folder, &of_remotes),
    );
    let root = root?.printed()?.trim_end_matches(['\r', '\n']).to_string();
    let seen = seen(head, &branch?.printed()?, &remotes?.printed()?);
    Some(seen.map(|(branch, head, at)| {
        let (host, scope) = at.unzip();
        ChatGit {
            folder: folder.to_string(),
            root,
            branch,
            head,
            host,
            scope,
        }
    }))
}

enum Git {
    Printed(String),
    /// Whether that says for certain that there is no branch: a commit without
    /// one is checked out, or no repository is there. A folder that belongs to
    /// somebody else, or a broken configuration, says nothing.
    Refused(bool),
}

impl Git {
    fn printed(self) -> Option<String> {
        match self {
            Self::Printed(text) => Some(text),
            Self::Refused(_) => None,
        }
    }
}

/// A command of git's, through [`WITHOUT_SIGN_IN`].
fn without_sign_in<'a>(command: &[&'a str]) -> Vec<&'a str> {
    let through = ["-c", WITHOUT_SIGN_IN, "iii-without-sign-in"];
    [&through, command].concat()
}

/// What git answers; nothing when it can't be asked. Its words for an error
/// can quote a file of the repository's, so they go no further than this.
async fn git(deps: &Deps, folder: &str, args: &[&str]) -> Option<Git> {
    // In English, for the one error that is told apart.
    let call = json!({ "command": "git", "args": args, "cwd": folder,
                       "env": { "LC_ALL": "C" }, "timeout_ms": GIT_TIMEOUT_MS });
    let request = CallRequest {
        function_id: EXEC.into(),
        payload: inject(EXEC, call, Some(folder), &[], FilesystemBoundary::Workspace),
        action: None,
        timeout_ms: Some(GIT_TIMEOUT_MS + 5_000),
    };
    let answer = deps.iii.call(request).await.ok()?;
    match answer["exit_code"].as_i64()? {
        0 if answer["stdout_truncated"] == true => None,
        0 => Some(Git::Printed(answer["stdout"].as_str()?.to_string())),
        1 => Some(Git::Refused(true)),
        _ => {
            let said = answer["stderr"].as_str().unwrap_or_default();
            Some(Git::Refused(said.contains("not a git repository")))
        }
    }
}

/// A branch's name, its commit, and the host and repository it is pushed to.
type Seen = (String, String, Option<(String, String)>);

/// `head` is the branch's full name, `listed` what [`BRANCH_FORMAT`] prints of
/// it, and `remotes` what `git remote -v` does, both [`WITHOUT_SIGN_IN`]. A
/// branch without a commit has no line.
fn seen(head: &str, listed: &str, remotes: &str) -> Option<Seen> {
    let branch = head.strip_prefix("refs/heads/")?;
    let mut lines = listed.lines();
    let mut line = || lines.next().unwrap_or_default();
    let (name, commit, tracked) = (line(), line(), line());
    let push = line().strip_prefix("push\t").unwrap_or_default();
    let tracks = line().strip_prefix("tracks\t").unwrap_or_default();
    if name != branch || commit.is_empty() {
        return None;
    }
    let pushes: Vec<(&str, &str)> = remotes
        .lines()
        .filter_map(|line| line.strip_suffix('\t')?.split_once('\t'))
        .collect();
    let address = |name: &str| pushes.iter().find(|(remote, _)| *remote == name);
    // A branch cut from `upstream/main` tracks that, and git calls upstream
    // its push remote too. It only is when the branch has its own name there.
    let own = tracked.strip_prefix("refs/heads/") == Some(branch);
    let remote = if !push.is_empty() && (push != tracks || own) {
        // `gh pr checkout` writes an address there instead of a name.
        address(push).map_or(push, |(_, url)| *url)
    } else {
        address("origin")
            .or_else(|| pushes.first().filter(|_| pushes.len() == 1))
            .map_or("", |(_, url)| *url)
    };
    Some((branch.into(), commit.into(), repository_of(remote)))
}

/// The host and `owner/name` of a remote's address, as a page of it has them.
fn repository_of(remote: &str) -> Option<(String, String)> {
    let (host, path) = if remote.contains("://") {
        let url = Url::parse(remote).ok()?;
        let host = url.host_str()?;
        // The port of ssh is not the one of its pages.
        let host = match url.port() {
            Some(port) if matches!(url.scheme(), "http" | "https") => format!("{host}:{port}"),
            _ => host.to_string(),
        };
        (host, url.path().to_string())
    } else {
        // `git@github.com:acme/shop.git`; before a slash a colon is a path's.
        let (host, path) = remote.split_once(':')?;
        let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
        // One letter is a drive of Windows.
        if host.contains('/') || host.len() < 2 {
            return None;
        }
        (host.to_string(), path.to_string())
    };
    let host = match host.to_ascii_lowercase() {
        // GitHub's and GitLab's ssh for networks that only let https out.
        host if host == "ssh.github.com" => "github.com".into(),
        host if host == "altssh.gitlab.com" => "gitlab.com".into(),
        host => host,
    };
    let scope = path.trim_matches('/');
    let scope = scope.strip_suffix(".git").unwrap_or(scope);
    // What reads as neither can be anything, a password too: it stays here.
    let named = |text: &str, more: &str| {
        let plain = |c: char| c.is_alphanumeric() || more.contains(c);
        !text.is_empty() && text.chars().all(plain)
    };
    let known = named(&host, ".-:") && named(scope, "._-/~+") && scope.contains('/');
    known.then(|| (host, scope.to_string()))
}

#[cfg(test)]
mod tests;
