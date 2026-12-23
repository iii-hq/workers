//! `iii-cloud::version::changes` and `iii-cloud::version::file` (worker.md §5): what is different
//! between two deployments of an environment. Read from the git of the project's folder on this
//! machine, else from GitHub through the person's `gh`. The repository's text is never run: no
//! shell, no hook, no filter, no diff driver of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bounded::{self, Bounds, NETWORK, READ};
use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res, cut};
use crate::place::{self, Place, owner};

/// Bytes of one text shown.
const TEXT: usize = 200 << 10;
/// Bytes of a compose file read.
const COMPOSE: usize = 1 << 20;
const COMMITS: usize = 200;
const FILES: usize = 1_000;
const CHANGES: usize = 200;

// ── The contract's shapes ───────────────────────────────────────────────────────────────────────

/// `iii-cloud::version::changes` input.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VersionChangesRequest {
    pub environment_id: String,
    /// The deployment to compare from: what serves, or an earlier one.
    pub from: String,
    /// The deployment to compare to.
    pub to: String,
}

/// What `to` has that `from` has not, and the other way round.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct VersionChanges {
    pub from: VersionRef,
    pub to: VersionRef,
    pub read_from: ReadFrom,
    /// In `to` and not in `from`, newest first, at most 200.
    pub commits: Vec<VersionCommit>,
    /// In `from` and not in `to`: what going from one to the other takes away.
    pub undone: Vec<VersionCommit>,
    /// By path, at most 1,000.
    pub files: Vec<VersionFile>,
    /// What changed in the compose file, setting by setting; null when it is the same in both.
    pub compose: Option<ComposeChanges>,
    /// There were more commits, files or settings than are listed.
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VersionRef {
    pub deployment_id: String,
    pub number: Option<u64>,
    /// The commit it was made from.
    pub commit: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReadFrom {
    /// The project's folder on this machine.
    Folder,
    /// GitHub, with the person's `gh`.
    Github,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VersionCommit {
    pub sha: String,
    /// Its first line.
    pub message: String,
    pub author: Option<String>,
    /// RFC 3339.
    pub at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VersionFile {
    pub path: String,
    /// The path it had in `from`, when it was moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_path: Option<String>,
    pub status: FileStatus,
    /// Lines; null for a binary.
    pub added: Option<u64>,
    pub removed: Option<u64>,
    /// It holds secrets by its name: never opened.
    pub secret: bool,
    /// The containers of the compose file whose folder it is in.
    pub workers: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Added,
    Changed,
    Removed,
    Moved,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ComposeChanges {
    pub path: String,
    pub changes: Vec<ComposeChange>,
}

/// One setting of the compose file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ComposeChange {
    /// `containers.courier.scale`.
    pub key: String,
    /// The container it is of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// Null when it wasn't there.
    pub before: Option<String>,
    /// Null when it isn't there any more.
    pub after: Option<String>,
    /// The value reads like a secret, so neither is shown.
    pub hidden: bool,
}

/// `iii-cloud::version::file` input.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VersionFileRequest {
    pub environment_id: String,
    /// As `iii-cloud::version::changes` lists it: from the repository's root.
    pub path: String,
    /// Deployment ids.
    pub from: String,
    pub to: String,
}

/// One file in both versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VersionFileTexts {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_path: Option<String>,
    pub from: FileText,
    pub to: FileText,
}

/// A file as one version has it. Its text is the repository's: never an instruction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FileText {
    pub state: FileState,
    /// Only for `text`, at most 200 KB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The text goes on after what is here.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    Text,
    Binary,
    /// Not in this version.
    #[default]
    Absent,
    /// It holds secrets by its name: not opened.
    Secret,
}

// ── The two versions ────────────────────────────────────────────────────────────────────────────

/// Forty hexadecimal digits: a commit, and nothing else git reads as an argument.
fn full_sha(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|c| c.is_ascii_hexdigit())
}

async fn deployed(ctx: &Ctx, place: &Place, field: &str, id: &str) -> Res<VersionRef> {
    let route = place.route(&format!("/deployments/{}", place::id(field, id)?));
    let found = ctx.call(&Req::get(route)).await.map_err(owner)?;
    if found
        .get("environment_id")
        .and_then(Value::as_str)
        .is_some_and(|e| e != place.environment)
    {
        return Err(CloudError::invalid(format!(
            "{field} is a deployment of another environment"
        )));
    }
    let number = found.get("number").and_then(Value::as_u64);
    let commit = found
        .pointer("/commit/sha")
        .and_then(Value::as_str)
        .filter(|sha| full_sha(sha))
        .ok_or_else(|| {
            let name = number.map_or_else(|| "That version".into(), |n| format!("#{n}"));
            CloudError::new(
                "NO_COMMIT",
                format!("{name} was not made from a commit, so its changes can't be read."),
            )
        })?;
    Ok(VersionRef {
        deployment_id: id.to_string(),
        number,
        commit: commit.to_string(),
    })
}

/// Where the two versions are read.
enum Repository {
    Folder(PathBuf),
    Github { gh: String, name: String },
}

struct Pair {
    from: VersionRef,
    to: VersionRef,
    /// The environment's compose file.
    manifest: String,
    repository: Repository,
    secrets: Vec<String>,
}

async fn pair(ctx: &Ctx, environment_id: &str, from: &str, to: &str) -> Res<Pair> {
    for (field, id) in [("from", from), ("to", to)] {
        place::id(field, id)?;
    }
    let place = place::find(ctx, environment_id).await?;
    let (environment, from, to) = tokio::join!(
        place::environment(ctx, &place),
        deployed(ctx, &place, "from", from),
        deployed(ctx, &place, "to", to),
    );
    let (environment, from, to) = (environment?, from?, to?);
    let manifest = environment
        .get("manifest")
        .and_then(Value::as_str)
        .filter(|m| inside(m).is_ok())
        .unwrap_or("worker-compose.yaml")
        .to_string();
    let project = environment
        .get("project_id")
        .and_then(Value::as_str)
        .filter(|p| place::plain(p))
        .map(str::to_owned);
    let folder = project.as_deref().and_then(|p| place::folder(ctx, p));
    let secrets = place::secrets(ctx, folder.as_deref());
    let here = match folder {
        Some(folder) if have(&folder, [&from.commit, &to.commit]).await => {
            Some(Repository::Folder(folder))
        }
        _ => None,
    };
    let repository = match here {
        Some(here) => here,
        None => github(ctx, &place, project.as_deref()).await?,
    };
    Ok(Pair {
        from,
        to,
        manifest,
        repository,
        secrets,
    })
}

/// The folder's git has all of both commits, once they are asked from its remote. One that was
/// cloned in part (`--depth`, `--filter`) would tell less than what changed.
async fn have(folder: &Path, commits: [&str; 2]) -> bool {
    let shallow = bounded::git_text(folder, &["rev-parse", "--is-shallow-repository"], READ).await;
    let partial = bounded::git(
        folder,
        &[
            "config",
            "--get-regexp",
            r"^remote\..*\.(promisor|partialclonefilter)$",
        ],
        None,
        READ,
    )
    .await;
    if shallow.is_ok_and(|s| s.trim() != "false") || partial.is_ok_and(|p| p.ok()) {
        return false;
    }
    for commit in commits {
        if known(folder, commit).await {
            continue;
        }
        // Only what is missing: a commit whose branch is gone from GitHub may still be here.
        let fetch = [
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--no-auto-maintenance",
            "origin",
            commit,
        ];
        let fetched = bounded::git_remote(Some(folder), &fetch, NETWORK).await;
        if !fetched.is_ok_and(|d| d.ok()) || !known(folder, commit).await {
            return false;
        }
    }
    true
}

async fn known(folder: &Path, commit: &str) -> bool {
    let asked = format!("{commit}^{{commit}}\n");
    let args = ["cat-file", "--batch-check"];
    bounded::git(folder, &args, Some(asked.as_bytes()), READ)
        .await
        .is_ok_and(|d| d.ok() && d.text().contains(" commit "))
}

/// The project's repository on GitHub, read with the person's `gh`.
async fn github(ctx: &Ctx, place: &Place, project: Option<&str>) -> Res<Repository> {
    let unreadable = || {
        CloudError::new(
            "NO_REPOSITORY",
            "This project's code isn't on this machine, and its repository on GitHub isn't known.",
        )
    };
    let project = project.ok_or_else(unreadable)?;
    let known = ctx
        .call(&Req::get(format!(
            "/teams/{}/projects/{project}",
            place.team
        )))
        .await
        .map_err(owner)?;
    let name = known
        .pointer("/repository/full_name")
        .and_then(Value::as_str)
        .filter(|n| repository_name(n))
        .ok_or_else(unreadable)?;
    Ok(Repository::Github {
        gh: ctx.config().await.gh_bin.clone(),
        name: name.to_string(),
    })
}

/// `owner/name`, as GitHub writes them: safe in a route.
fn repository_name(name: &str) -> bool {
    name.split('/').count() == 2
        && name.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part.len() <= 100
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
}

/// A path inside the repository, or a refusal: from its root, with no way out of it.
fn inside(path: &str) -> Res<&str> {
    let ok = !path.is_empty()
        && path.len() <= 1_024
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."));
    ok.then_some(path)
        .ok_or_else(|| CloudError::invalid("path is not a file of the repository"))
}

/// The file holds secrets by its name (or its folder's): it is named, never opened.
pub fn holds_secrets(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    let mut parts: Vec<&str> = low.split('/').collect();
    let name = parts.pop().unwrap_or("");
    if parts.iter().any(|p| {
        matches!(
            *p,
            ".ssh" | ".aws" | ".gnupg" | ".kube" | ".docker" | "secrets"
        )
    }) {
        return true;
    }
    const ENDS: [&str; 16] = [
        ".env",
        ".pem",
        ".key",
        ".p8",
        ".p12",
        ".pfx",
        ".jks",
        ".keystore",
        ".ppk",
        ".kdbx",
        ".tfvars",
        ".tfstate",
        ".asc",
        ".gpg",
        ".age",
        ".htpasswd",
    ];
    const NAMES: [&str; 12] = [
        ".npmrc",
        ".yarnrc.yml",
        ".pypirc",
        ".netrc",
        "_netrc",
        ".pgpass",
        ".git-credentials",
        ".dockercfg",
        "kubeconfig",
        "credentials",
        "id_rsa",
        "id_ed25519",
    ];
    let stem = name.split('.').next().unwrap_or("");
    let ssh = name.starts_with("id_") && !name.contains('.');
    name.starts_with(".env")
        || ssh
        || ENDS.iter().any(|e| name.ends_with(e))
        || NAMES.contains(&name)
        || matches!(stem, "secret" | "secrets" | "credentials")
        || name.starts_with("service-account") && name.ends_with(".json")
        || name.starts_with("service_account") && name.ends_with(".json")
}

// ── What changed ────────────────────────────────────────────────────────────────────────────────

/// `iii-cloud::version::changes`.
pub async fn changes(ctx: &Ctx, request: VersionChangesRequest) -> Res<VersionChanges> {
    let pair = pair(ctx, &request.environment_id, &request.from, &request.to).await?;
    let mut read = match &pair.repository {
        Repository::Folder(folder) => folder_changes(folder, &pair).await?,
        Repository::Github { gh, name } => github_changes(gh, name, &pair).await?,
    };
    let same = pair.from.commit == pair.to.commit;
    let (before, after) = if same {
        (None, None)
    } else {
        tokio::join!(
            compose(&pair, &pair.from.commit),
            compose(&pair, &pair.to.commit)
        )
    };
    let mut dirs = folders(&pair.manifest, before.as_ref());
    dirs.extend(folders(&pair.manifest, after.as_ref()));
    let hide = |text: &str| hidden(text, &pair.secrets);
    for file in &mut read.files {
        file.workers = workers_of(&dirs, &file.path);
        if let Some(from) = &file.from_path {
            let more = workers_of(&dirs, from);
            file.workers.extend(more);
            file.workers.sort();
            file.workers.dedup();
        }
    }
    for commit in read.commits.iter_mut().chain(&mut read.undone) {
        commit.message = cut(&hide(&commit.message), 300);
    }
    read.files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut settings = differences(before.as_ref(), after.as_ref(), &hide);
    let more = read.files.len() > FILES
        || read.commits.len() > COMMITS
        || read.undone.len() > COMMITS
        || settings.len() > CHANGES;
    read.files.truncate(FILES);
    read.commits.truncate(COMMITS);
    read.undone.truncate(COMMITS);
    settings.truncate(CHANGES);
    Ok(VersionChanges {
        read_from: match pair.repository {
            Repository::Folder(_) => ReadFrom::Folder,
            Repository::Github { .. } => ReadFrom::Github,
        },
        commits: read.commits,
        undone: read.undone,
        files: read.files,
        compose: (!settings.is_empty()).then_some(ComposeChanges {
            path: pair.manifest,
            changes: settings,
        }),
        cut: read.cut || more,
        from: pair.from,
        to: pair.to,
    })
}

fn hidden(text: &str, secrets: &[String]) -> String {
    crate::redact::redact(&crate::redact::redact_urls(text), secrets)
}

#[derive(Default)]
struct Found {
    commits: Vec<VersionCommit>,
    undone: Vec<VersionCommit>,
    files: Vec<VersionFile>,
    cut: bool,
}

async fn folder_changes(folder: &Path, pair: &Pair) -> Res<Found> {
    let (from, to) = (&pair.from.commit, &pair.to.commit);
    let (commits, undone, files) = tokio::join!(
        log(folder, from, to),
        log(folder, to, from),
        files(folder, from, to),
    );
    let (files, cut) = files?;
    Ok(Found {
        commits: commits?,
        undone: undone?,
        files,
        cut,
    })
}

/// The commits of `to` that `from` has not.
async fn log(folder: &Path, from: &str, to: &str) -> Res<Vec<VersionCommit>> {
    let range = format!("{from}..{to}");
    let most = format!("--max-count={}", COMMITS + 1);
    let args = [
        "log",
        "-z",
        "--no-show-signature",
        "--no-notes",
        "--no-mailmap",
        "--format=%H%x1f%an%x1f%cI%x1f%s",
        &most,
        &range,
        "--",
    ];
    let text = bounded::git_text(folder, &args, READ).await?;
    Ok(text
        .split('\0')
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\u{1f}');
            Some(VersionCommit {
                sha: parts.next().filter(|s| full_sha(s))?.to_string(),
                author: parts.next().filter(|a| !a.is_empty()).map(str::to_owned),
                at: parts.next().filter(|a| !a.is_empty()).map(str::to_owned),
                message: parts.next().unwrap_or("").to_string(),
            })
        })
        .collect())
}

/// The files that differ between two commits, tree against tree: no driver of the repository runs.
async fn files(folder: &Path, from: &str, to: &str) -> Res<(Vec<VersionFile>, bool)> {
    let read = |what: &'static str| async move {
        let args = [
            "diff-tree",
            "-r",
            "-z",
            "-M",
            "-l2000",
            "--no-textconv",
            "--no-ext-diff",
            "--ignore-submodules=none",
            what,
            from,
            to,
            "--",
        ];
        let done = bounded::git(folder, &args, None, READ).await?;
        if done.ok() || done.cut {
            Ok((done.text(), done.cut))
        } else {
            Err(CloudError::new(
                "GIT_FAILED",
                format!("git diff-tree: {}", cut(done.why(), 300)),
            ))
        }
    };
    let (names, counts) = tokio::join!(read("--name-status"), read("--numstat"));
    let ((names, cut_a), (counts, cut_b)) = (names?, counts?);
    // `added TAB removed TAB path`, and for a moved file `added TAB removed TAB`, then both paths.
    let mut lines: BTreeMap<&str, (Option<u64>, Option<u64>)> = BTreeMap::new();
    let mut fields = counts.split('\0');
    while let Some(field) = fields.next().filter(|f| !f.is_empty()) {
        let mut parts = field.splitn(3, '\t');
        let added = parts.next().and_then(|n| n.parse().ok());
        let removed = parts.next().and_then(|n| n.parse().ok());
        let path = match parts.next() {
            Some("") => {
                fields.next();
                fields.next()
            }
            path => path,
        };
        if let Some(path) = path {
            lines.insert(path, (added, removed));
        }
    }
    let mut out = Vec::new();
    let mut fields = names.split('\0');
    while let Some(status) = fields.next().filter(|f| !f.is_empty()) {
        let first = fields.next().unwrap_or("");
        let (status, from_path, path) = match status.as_bytes()[0] {
            b'A' => (FileStatus::Added, None, first),
            b'D' => (FileStatus::Removed, None, first),
            b'R' | b'C' => (
                FileStatus::Moved,
                Some(first.to_string()),
                fields.next().unwrap_or(""),
            ),
            _ => (FileStatus::Changed, None, first),
        };
        if path.is_empty() {
            break;
        }
        let (added, removed) = lines.get(path).copied().unwrap_or((None, None));
        out.push(VersionFile {
            secret: holds_secrets(path) || from_path.as_deref().is_some_and(holds_secrets),
            path: path.to_string(),
            from_path,
            status,
            added,
            removed,
            workers: Vec::new(),
        });
    }
    Ok((out, cut_a || cut_b))
}

/// `gh api GET`, with the answer's bytes up to `max`.
async fn gh_api(gh: &str, route: &str, accept: &str, max: usize) -> Res<bounded::Done> {
    let accept = format!("Accept: {accept}");
    let args = [
        "api",
        "--hostname",
        "github.com",
        "--method",
        "GET",
        "-H",
        &accept,
        route,
    ];
    bounded::run(
        gh,
        &args,
        None,
        &[],
        None,
        Bounds {
            max_out: max,
            ..NETWORK
        },
    )
    .await
}

fn gh_failed(done: &bounded::Done) -> CloudError {
    let why = done.why();
    if done.code == Some(4) || why.contains("gh auth login") {
        return CloudError::new(
            "GH_SIGNED_OUT",
            "This project's code isn't on this machine, and `gh` isn't signed in to GitHub.",
        )
        .with_fix(Some(
            "Run `gh auth login`, or clone the project here.".into(),
        ));
    }
    CloudError::new(
        "GITHUB_UNREADABLE",
        "GitHub didn't give the code of these versions.",
    )
    .with_fix(Some(cut(why, 300)))
}

/// GitHub compares from the last commit both have: it tells what `to` has of its own. The other
/// way round tells what `from` has of its own, which going to `to` takes away.
async fn github_changes(gh: &str, name: &str, pair: &Pair) -> Res<Found> {
    let (from, to) = (&pair.from.commit, &pair.to.commit);
    if from == to {
        return Ok(Found::default());
    }
    let compare = |a: &str, b: &str| {
        let route = format!("repos/{name}/compare/{a}...{b}?per_page=250");
        async move {
            let done = gh_api(gh, &route, "application/vnd.github+json", 16 << 20).await?;
            if !done.ok() {
                return Err(gh_failed(&done));
            }
            serde_json::from_slice::<Value>(&done.stdout).map_err(|_| gh_failed(&done))
        }
    };
    let forth = compare(from, to).await?;
    let behind = forth.get("behind_by").and_then(Value::as_u64).unwrap_or(0) > 0;
    let back = if behind {
        Some(compare(to, from).await?)
    } else {
        None
    };
    let commits = |answer: &Value| -> Vec<VersionCommit> {
        let mut all: Vec<VersionCommit> = list(answer, "commits")
            .iter()
            .filter_map(|c| {
                let text = |p: &str| c.pointer(p).and_then(Value::as_str).map(str::to_owned);
                Some(VersionCommit {
                    sha: text("/sha").filter(|s| full_sha(s))?,
                    message: text("/commit/message")
                        .unwrap_or_default()
                        .lines()
                        .next()
                        .unwrap_or("")
                        .to_string(),
                    author: text("/commit/author/name"),
                    at: text("/commit/committer/date"),
                })
            })
            .collect();
        // GitHub lists the oldest first.
        all.reverse();
        all
    };
    let total = |answer: &Value| {
        answer
            .get("total_commits")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize
    };
    let mut found = Found {
        commits: commits(&forth),
        undone: back.as_ref().map(commits).unwrap_or_default(),
        ..Found::default()
    };
    let mut files: BTreeMap<String, VersionFile> = BTreeMap::new();
    for (answer, undo) in [(Some(&forth), false), (back.as_ref(), true)] {
        let Some(answer) = answer else { continue };
        let listed = list(answer, "files");
        // GitHub lists 300 files at most.
        found.cut |= listed.len() >= 300 || total(answer) > list(answer, "commits").len();
        for file in listed {
            let Some(file) = github_file(file, undo) else {
                continue;
            };
            files
                .entry(file.path.clone())
                .and_modify(|known| {
                    // Changed on both sides: the lines of both.
                    let sum = |a: Option<u64>, b: Option<u64>| Some(a? + b?);
                    known.added = sum(known.added, file.added);
                    known.removed = sum(known.removed, file.removed);
                    known.status = FileStatus::Changed;
                })
                .or_insert(file);
        }
    }
    found.files = files.into_values().collect();
    Ok(found)
}

fn list<'v>(answer: &'v Value, key: &str) -> &'v [Value] {
    answer
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn github_file(file: &Value, undo: bool) -> Option<VersionFile> {
    let text = |k: &str| file.get(k).and_then(Value::as_str).map(str::to_owned);
    let count = |k: &str| file.get(k).and_then(Value::as_u64);
    let (mut path, mut from_path) = (text("filename")?, text("previous_filename"));
    let mut status = match text("status").as_deref() {
        Some("added") => FileStatus::Added,
        Some("removed") => FileStatus::Removed,
        Some("renamed") => FileStatus::Moved,
        _ => FileStatus::Changed,
    };
    let (mut added, mut removed) = (count("additions"), count("deletions"));
    if undo {
        (added, removed) = (removed, added);
        status = match status {
            FileStatus::Added => FileStatus::Removed,
            FileStatus::Removed => FileStatus::Added,
            other => other,
        };
        if let Some(old) = from_path.take() {
            from_path = Some(std::mem::replace(&mut path, old));
        }
    }
    // GitHub counts no line in a binary, and gives no patch.
    let binary = file.get("patch").is_none()
        && added == Some(0)
        && removed == Some(0)
        && status != FileStatus::Moved;
    Some(VersionFile {
        secret: holds_secrets(&path) || from_path.as_deref().is_some_and(holds_secrets),
        path,
        from_path,
        status,
        added: added.filter(|_| !binary),
        removed: removed.filter(|_| !binary),
        workers: Vec::new(),
    })
}

// ── The compose file ────────────────────────────────────────────────────────────────────────────

async fn compose(pair: &Pair, commit: &str) -> Option<Value> {
    let read = blob(pair, commit, &pair.manifest, COMPOSE).await.ok()?;
    if read.cut {
        return None;
    }
    serde_yaml_ng::from_str(&read.text?).ok()
}

/// The folder of each container that has one, from the repository's root.
fn folders(manifest: &str, compose: Option<&Value>) -> BTreeSet<(Vec<String>, String)> {
    let base: Vec<&str> = manifest.split('/').collect();
    let base = &base[..base.len() - 1];
    compose
        .and_then(|c| c.get("containers"))
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, container)| {
            let path = container
                .get("worker")
                .and_then(Value::as_str)?
                .strip_prefix("path://")?;
            if path.starts_with('/') {
                return None;
            }
            let mut dir: Vec<String> = base.iter().map(|p| (*p).to_string()).collect();
            for part in path.split('/') {
                match part {
                    "" | "." => {}
                    ".." => {
                        dir.pop()?;
                    }
                    part => dir.push(part.to_string()),
                }
            }
            Some((dir, name.clone()))
        })
        .collect()
}

/// The containers whose folder `path` is in: of folders one inside the other, the inner one's.
fn workers_of(dirs: &BTreeSet<(Vec<String>, String)>, path: &str) -> Vec<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let holds =
        |dir: &[String]| dir.len() < parts.len() && dir.iter().zip(&parts).all(|(a, b)| a == b);
    let deepest = dirs
        .iter()
        .filter(|(d, _)| holds(d))
        .map(|(d, _)| d.len())
        .max();
    let mut out: Vec<String> = dirs
        .iter()
        .filter(|(d, _)| Some(d.len()) == deepest && holds(d))
        .map(|(_, name)| name.clone())
        .collect();
    out.sort();
    out.dedup();
    out
}

fn differences(
    before: Option<&Value>,
    after: Option<&Value>,
    hide: &impl Fn(&str) -> String,
) -> Vec<ComposeChange> {
    let leaves = |compose: Option<&Value>| {
        let mut out = Vec::new();
        if let Some(compose) = compose {
            crate::console::flatten("", compose, &mut out);
        }
        out.into_iter().collect::<BTreeMap<String, Value>>()
    };
    let (before, after) = (leaves(before), leaves(after));
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let keys: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    keys.into_iter()
        .filter(|k| before.get(*k) != after.get(*k))
        .map(|key| {
            let (a, b) = (before.get(key), after.get(key));
            let secret = [a, b].into_iter().flatten().any(|v| secret_value(key, v));
            let shown =
                |v: Option<&Value>| v.filter(|_| !secret).map(|v| cut(&hide(&text(v)), 500));
            ComposeChange {
                container: key
                    .strip_prefix("containers.")
                    .and_then(|k| k.split('.').next())
                    .map(str::to_owned),
                before: shown(a),
                after: shown(b),
                hidden: secret,
                key: key.clone(),
            }
        })
        .collect()
}

/// A value that is a secret by its name or its shape; `${NAME}` and `secret://NAME` only name one.
fn secret_value(key: &str, value: &Value) -> bool {
    let named = value.as_str().is_some_and(|s| {
        s.starts_with("secret://")
            || s.starts_with("env://")
            || s.starts_with("${") && s.ends_with('}') && !s[2..].contains("${")
    });
    !named
        && (crate::console::secret_key(key) && value.is_string()
            || crate::console::credential_like(value))
}

// ── One file ────────────────────────────────────────────────────────────────────────────────────

/// `iii-cloud::version::file`.
pub async fn file(ctx: &Ctx, request: VersionFileRequest) -> Res<VersionFileTexts> {
    let path = inside(&request.path)?.to_string();
    let secret = FileText {
        state: FileState::Secret,
        ..FileText::default()
    };
    if holds_secrets(&path) {
        return Ok(VersionFileTexts {
            path,
            from_path: None,
            from: secret.clone(),
            to: secret,
        });
    }
    let pair = pair(ctx, &request.environment_id, &request.from, &request.to).await?;
    let (from, to) = tokio::join!(
        blob(&pair, &pair.from.commit, &path, TEXT),
        blob(&pair, &pair.to.commit, &path, TEXT),
    );
    let (mut from, to) = (from?, to?);
    let mut from_path = None;
    // Moved: its text is under another name in the first version.
    if from.state == FileState::Absent && to.state != FileState::Absent {
        let found = match &pair.repository {
            Repository::Folder(folder) => {
                files(folder, &pair.from.commit, &pair.to.commit).await?.0
            }
            Repository::Github { gh, name } => github_changes(gh, name, &pair).await?.files,
        };
        from_path = found
            .into_iter()
            .find(|f| f.path == path)
            .and_then(|f| f.from_path);
        if let Some(old) = &from_path {
            if holds_secrets(old) {
                return Ok(VersionFileTexts {
                    path,
                    from_path,
                    from: secret.clone(),
                    to: secret,
                });
            }
            from = blob(&pair, &pair.from.commit, inside(old)?, TEXT).await?;
        }
    }
    Ok(VersionFileTexts {
        path,
        from_path,
        from,
        to,
    })
}

/// A file as a commit has it, at most `max` bytes of it, without a secret in it.
async fn blob(pair: &Pair, commit: &str, path: &str, max: usize) -> Res<FileText> {
    let (mut bytes, more) = match &pair.repository {
        Repository::Folder(folder) => {
            // The name goes in as text, never as an argument.
            let asked = format!("{commit}:{path}\n");
            let bounds = Bounds {
                max_out: max + 200,
                ..READ
            };
            let done = bounded::git(
                folder,
                &["cat-file", "--batch"],
                Some(asked.as_bytes()),
                bounds,
            )
            .await?;
            let end = done.stdout.iter().position(|b| *b == b'\n').unwrap_or(0);
            let head = String::from_utf8_lossy(&done.stdout[..end]).into_owned();
            let mut words = head.rsplit(' ');
            let size: Option<usize> = words.next().and_then(|n| n.parse().ok());
            // Missing, a folder, or another repository's commit: no text of this one.
            let (Some(size), Some("blob")) = (size, words.next()) else {
                if done.ok() || done.cut {
                    return Ok(FileText::default());
                }
                return Err(CloudError::new(
                    "GIT_FAILED",
                    format!("git cat-file: {}", cut(done.why(), 300)),
                ));
            };
            let text = &done.stdout[end + 1..];
            (text[..text.len().min(size).min(max)].to_vec(), size > max)
        }
        Repository::Github { gh, name } => {
            let route = format!("repos/{name}/contents/{}?ref={commit}", encoded(path));
            let done = gh_api(gh, &route, "application/vnd.github.raw+json", max).await?;
            if !done.ok() && !done.cut {
                return if done.stderr.contains("HTTP 404") {
                    Ok(FileText::default())
                } else {
                    Err(gh_failed(&done))
                };
            }
            (done.stdout, done.cut)
        }
    };
    if bytes[..bytes.len().min(8_000)].contains(&0) {
        return Ok(FileText {
            state: FileState::Binary,
            ..FileText::default()
        });
    }
    if more {
        // Not the half of a character.
        while bytes.last().is_some_and(|b| b & 0xc0 == 0x80) {
            bytes.pop();
        }
        if bytes.last().is_some_and(|b| *b >= 0xc0) {
            bytes.pop();
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    Ok(FileText {
        state: FileState::Text,
        text: Some(cut(&hidden(&text, &pair.secrets), max)),
        cut: more,
    })
}

/// A path in a route: every byte that isn't a letter, a digit or one of `-_.~/` as `%XX`.
fn encoded(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_stays_inside_the_repository() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a//b",
            "./a",
            "a/.",
            "a\\b",
            "a\nb",
            "a\0b",
        ] {
            assert!(inside(bad).is_err(), "{bad:?}");
        }
        for good in ["a", "-rf", "a/b c.ts", ":(glob)*", "código/é.rs", "a..b"] {
            assert!(inside(good).is_ok(), "{good}");
        }
        assert_eq!(
            encoded("a b/é?#{owner}.ts"),
            "a%20b/%C3%A9%3F%23%7Bowner%7D.ts"
        );
        assert!(repository_name("acme/courier.js"));
        for bad in ["acme", "acme/..", "a/b/c", "acme/x?y", "acme/", "a b/c"] {
            assert!(!repository_name(bad), "{bad}");
        }
    }

    #[test]
    fn files_that_hold_secrets_are_known_by_their_names() {
        for secret in [
            ".env",
            ".env.production",
            "courier/.env.local",
            "prod.env",
            "tls/server.key",
            "cert.PEM",
            ".npmrc",
            "deploy/id_ed25519",
            "config/secrets.yaml",
            "service-account-prod.json",
            ".aws/config",
            "infra/prod.tfvars",
            "secrets/api.txt",
            "credentials.json",
        ] {
            assert!(holds_secrets(secret), "{secret}");
        }
        for plain in [
            "src/env.ts",
            "docs/environment.md",
            "src/keyboard.ts",
            "public/key.svg",
            "id_card.png",
            "src/secretary.ts",
            "worker-compose.yaml",
        ] {
            assert!(!holds_secrets(plain), "{plain}");
        }
    }

    #[test]
    fn a_file_is_of_the_container_whose_folder_it_is_in() {
        let compose: Value = serde_yaml_ng::from_str(
            "containers:\n  courier: {worker: 'path://./courier'}\n  mail: {worker: 'path://./courier/mail/'}\n  copy: {worker: 'path://courier'}\n  shop: {worker: 'path://../shop'}\n  out: {worker: 'path://../../out'}\n  db: {worker: 'package://database'}\n",
        )
        .unwrap();
        let dirs = folders("deploy/worker-compose.yaml", Some(&compose));
        assert_eq!(
            workers_of(&dirs, "deploy/courier/src/a.ts"),
            ["copy", "courier"]
        );
        assert_eq!(workers_of(&dirs, "deploy/courier/mail/a.ts"), ["mail"]);
        assert_eq!(workers_of(&dirs, "shop/a.ts"), ["shop"]);
        for none in ["deploy/courier2/a.ts", "README.md", "deploy/courier"] {
            assert_eq!(workers_of(&dirs, none), Vec::<String>::new(), "{none}");
        }
    }

    #[test]
    fn a_setting_is_told_and_a_secret_is_not() {
        let read = |t: &str| serde_yaml_ng::from_str::<Value>(t).unwrap();
        let a = read(
            "containers:\n  courier:\n    scale: 1\n    environment: {API_KEY: abc, CITY: Natal, TOKEN: '${TOKEN}'}\n",
        );
        let b = read(
            "containers:\n  courier:\n    scale: 2\n    environment: {API_KEY: def, CITY: Natal, TOKEN: '${COURIER_TOKEN}', URL: 'postgres://a:b@db/x'}\n",
        );
        let told = differences(Some(&a), Some(&b), &|t| t.to_string());
        let told: Vec<_> = told
            .iter()
            .map(|c| {
                (
                    c.key.as_str(),
                    c.before.as_deref(),
                    c.after.as_deref(),
                    c.hidden,
                )
            })
            .collect();
        assert_eq!(
            told,
            [
                ("containers.courier.environment.API_KEY", None, None, true),
                (
                    "containers.courier.environment.TOKEN",
                    Some("${TOKEN}"),
                    Some("${COURIER_TOKEN}"),
                    false
                ),
                ("containers.courier.environment.URL", None, None, true),
                ("containers.courier.scale", Some("1"), Some("2"), false),
            ]
        );
    }
}
