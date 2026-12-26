//! What an agent changed in its own copy of the code, before any of it is a version: what `version` tells of two
//! deployments, told of the commit the copy started from and the last one of its branch. It is read from the commits, as
//! `version` reads: a file that is a secret by its name is not opened, and a secret in any other is hidden.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::bounded::{self, READ};
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::place::{Here, Hidden, hidden};
use crate::types::Handoff;
use crate::version::{
    ComposeChanges, Pair, ReadFrom, VersionCommit, VersionFile, VersionFileTexts, changes_of,
    closed, file_of,
};

/// `iii-cloud::handoff::changes` input.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoffChangesRequest {
    /// The hand-off's id, or the 8 characters of its marker.
    pub handoff_id: String,
    /// Nobody asked for this, a page of the person's reads it by itself: an env file that is a pipe (1Password's, which
    /// may ask the person first) is not opened for it, and `unhidden` names it. From anybody else it changes nothing.
    #[serde(default)]
    pub unasked: Option<bool>,
}

/// `iii-cloud::handoff::file` input.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoffFileRequest {
    pub handoff_id: String,
    /// As `iii-cloud::handoff::changes` lists it: from the repository's root.
    pub path: String,
}

/// What the agent's copy has that the commit it started from has not. The lists are `iii-cloud::version::changes`'s.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct HandoffChanges {
    pub handoff_id: String,
    pub branch: String,
    /// The commit its copy started from.
    pub base: String,
    /// The last one of its branch.
    pub commit: String,
    /// Always `folder`: its copy is on this machine.
    pub read_from: ReadFrom,
    /// Newest first, at most 200.
    pub commits: Vec<VersionCommit>,
    /// What it started from and its branch has no more.
    pub undone: Vec<VersionCommit>,
    /// By path, at most 1,000.
    pub files: Vec<VersionFile>,
    /// What changed in the compose file, setting by setting; null when nothing did.
    pub compose: Option<ComposeChanges>,
    /// There were more commits, files or settings than are listed.
    pub cut: bool,
    /// Files it is still at: changed in its copy and in no commit, so in none of the lists. Null when git can't say.
    pub uncommitted: Option<usize>,
    /// A `.env` couldn't be read, so a value of it may be shown here: which, in plain words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unhidden: Option<String>,
}

/// The hand-off's copy, as it was last committed.
struct Copy {
    handoff: Handoff,
    folder: PathBuf,
    from: String,
    to: String,
}

fn gone() -> CloudError {
    CloudError::new(
        "NO_COPY",
        "This agent has no copy of the code on this computer.",
    )
}

async fn copy(ctx: &Ctx, id: &str) -> Res<Copy> {
    let handoff = crate::power::readable(ctx, id).await?;
    let folder = PathBuf::from(&handoff.workspace_path);
    let base = handoff.live.base.clone().ok_or_else(gone)?;
    if handoff.workspace_path.is_empty() || handoff.branch.is_empty() || !folder.is_dir() {
        return Err(gone());
    }
    let commit = async |name: String| {
        let asked = ["rev-parse", "--verify", "--quiet", "--end-of-options"];
        let name = format!("{name}^{{commit}}");
        let text = bounded::git_text(&folder, &[&asked[..], &[&name]].concat(), READ).await;
        text.map(|t| t.trim().to_string()).map_err(|_| gone())
    };
    // By its branch: the folder may be another hand-off's by now.
    let from = commit(base).await?;
    let to = commit(format!("refs/heads/{}", handoff.branch)).await?;
    Ok(Copy {
        handoff,
        folder,
        from,
        to,
    })
}

/// What is hidden in it: the values of the project's `.env`, and those of the copy's own.
fn values(ctx: &Ctx, copy: &Copy) -> Hidden {
    let home = copy.handoff.live.home.as_ref();
    let env = copy.handoff.env.as_ref();
    let here = Here {
        folder: home.and_then(|h| h.checkout.as_deref()).map(PathBuf::from),
        run: Some(copy.folder.clone()),
        manifest: env.and_then(|e| e.manifest.clone()),
    };
    hidden(ctx, &here, crate::pipe::Look::to_hide())
}

fn pair(ctx: &Ctx, copy: &Copy) -> Pair {
    let manifest = copy
        .handoff
        .env
        .as_ref()
        .and_then(|e| e.manifest.as_deref());
    let commits = [copy.from.clone(), copy.to.clone()];
    Pair::of_folder(copy.folder.clone(), commits, manifest, values(ctx, copy))
}

/// Files changed in the folder and in no commit.
async fn uncommitted(copy: &Copy) -> Option<usize> {
    let head = ["symbolic-ref", "--quiet", "HEAD"];
    let head = bounded::git_text(&copy.folder, &head, READ).await.ok()?;
    if head.trim() != format!("refs/heads/{}", copy.handoff.branch) {
        return None;
    }
    let args = [
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
        "--untracked-files=all",
    ];
    let text = bounded::git_text(&copy.folder, &args, READ).await.ok()?;
    Some(text.split('\0').filter(|l| !l.is_empty()).count())
}

/// `iii-cloud::handoff::changes`.
pub async fn changes(ctx: &Ctx, request: HandoffChangesRequest) -> Res<HandoffChanges> {
    let copy = copy(ctx, &request.handoff_id).await?;
    let pair = crate::pipe::for_page(ctx, request.unasked, async { pair(ctx, &copy) }).await;
    let (all, uncommitted) = tokio::join!(changes_of(pair), uncommitted(&copy));
    let all = all?;
    Ok(HandoffChanges {
        handoff_id: copy.handoff.id,
        branch: copy.handoff.branch,
        base: copy.from,
        commit: copy.to,
        read_from: all.read_from,
        commits: all.commits,
        undone: all.undone,
        files: all.files,
        compose: all.compose,
        cut: all.cut,
        uncommitted,
        unhidden: all.unhidden,
    })
}

/// `iii-cloud::handoff::file`: one file as the copy started with it, and as it is in the last commit.
pub async fn file(ctx: &Ctx, request: HandoffFileRequest) -> Res<VersionFileTexts> {
    let copy = copy(ctx, &request.handoff_id).await?;
    if let Some(closed) = closed(&request.path)? {
        return Ok(closed);
    }
    file_of(pair(ctx, &copy), &request.path).await
}
