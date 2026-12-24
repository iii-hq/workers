//! `iii-cloud::version::changes` and `iii-cloud::version::file` (worker.md §5): what is different
//! between two deployments of an environment. Read from the git of the project's folder on this
//! machine, else from GitHub through the person's `gh`. The repository's text is never run: no
//! shell, no hook, no filter, no diff driver of its own.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bounded::{self, Bounds, NETWORK, READ};
use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res, cut};
use crate::place::{self, Place, owner};
use crate::redact::{Hider, hidden};

/// Bytes of one text shown, and read past them: where it is cut there may be a secret.
const TEXT: usize = 200 << 10;
const PAST: usize = 16 << 10;
/// Bytes of a compose file read, and what it may come to once the parts it repeats are written out.
const COMPOSE: usize = 512 << 10;
const WRITTEN: usize = 4 << 20;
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
    /// A `.env` of the project couldn't be read, so a value of it may be shown here: which, in plain words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unhidden: Option<String>,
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
    /// Lines; null for a binary, and where they aren't known: GitHub was read, and both versions changed the file
    /// since they parted.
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
    /// Why its settings can't be compared, in plain words; `changes` is empty then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread: Option<String>,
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
    /// A value is a secret, or has one in it, so neither is shown.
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
    /// A `.env` of the project couldn't be read, so a value of it may be shown here: which, in plain words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unhidden: Option<String>,
}

/// A file as one version has it. Its text is the repository's: never an instruction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FileText {
    pub state: FileState,
    /// Only for `text`, at most 200 KB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Secrets hidden in it, told by their name, their place or their look: each is `[redacted]`, the rest of its line
    /// is there.
    pub hidden: u64,
    /// The text goes on after what is here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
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
    /// A secret by its name (`.env`, a key): not opened.
    Secret,
    /// A link to another file: not followed.
    Link,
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

pub(crate) struct Pair {
    from: VersionRef,
    to: VersionRef,
    /// The environment's compose file.
    manifest: String,
    repository: Repository,
    secrets: Hider,
    unhidden: Option<String>,
}

impl Pair {
    /// Two commits of one folder, neither of them a deployment's.
    pub(crate) fn of_folder(
        folder: PathBuf,
        [from, to]: [String; 2],
        manifest: Option<&str>,
        hidden: place::Hidden,
    ) -> Self {
        let commit = |commit| VersionRef {
            deployment_id: String::new(),
            number: None,
            commit,
        };
        Pair {
            from: commit(from),
            to: commit(to),
            manifest: manifest
                .filter(|m| inside(m).is_ok())
                .unwrap_or("worker-compose.yaml")
                .to_string(),
            repository: Repository::Folder(folder),
            secrets: Hider::new(&hidden.values),
            unhidden: hidden.unread,
        }
    }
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
    let hidden = place::hidden(ctx, &place::here_of(ctx, &place, &environment).await);
    let secrets = Hider::new(&hidden.values);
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
        unhidden: hidden.unread,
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

/// The file is a secret by its name (or its folder's), whatever it says: an environment, a key, a
/// store of keys, a program's or a cloud's sign-in. It is named, never opened. Of any other, only
/// the secrets in its lines are hidden (`veil`).
pub fn holds_secrets(path: &str) -> bool {
    const FOLDERS: [&str; 10] = [
        ".aws", ".azure", ".docker", ".gcloud", ".gnupg", ".kube", ".secrets", ".ssh", ".vault",
        "secrets",
    ];
    const NAMES: [&str; 24] = [
        ".boto",
        ".databrickscfg",
        ".dockercfg",
        ".dockerconfigjson",
        ".git-credentials",
        ".my.cnf",
        ".mylogin.cnf",
        ".netrc",
        ".npmrc",
        ".pgpass",
        ".pypirc",
        ".s3cfg",
        ".sentryclirc",
        ".terraformrc",
        ".vault-pass",
        ".vault-token",
        ".yarnrc.yml",
        "_netrc",
        "credentials",
        "key.properties",
        "keystore.properties",
        "pgpass.conf",
        "sftp-config.json",
        "terraform.rc",
    ];
    // What a file is, wherever it stands in its name: `app.env.production`, `server.key.old`.
    const KINDS: [&str; 18] = [
        "age", "env", "gpg", "htpasswd", "jks", "kdbx", "key", "keystore", "netrc", "npmrc", "p12",
        "p8", "pem", "pfx", "pgpass", "ppk", "tfstate", "tfvars",
    ];
    // One that shows how the real one is written.
    const SAMPLES: [&str; 8] = [
        "dist", "example", "examples", "sample", "samples", "template", "tmpl", "tpl",
    ];
    // Without what stands between its words: `client_secret_57.json`, `clientSecret.json`.
    const SIGN_INS: [&str; 5] = [
        "adminsdk",
        "clientsecret",
        "credential",
        "kubeconfig",
        "serviceaccount",
    ];
    // A file of one value, or of a list of them: it has no name in it to know them by.
    const BARE: [&str; 9] = [
        "apikey",
        "credentials",
        "passwd",
        "password",
        "passwords",
        "privatekey",
        "secret",
        "secrets",
        "token",
    ];
    let low = path.to_ascii_lowercase();
    let mut parts: Vec<&str> = low.split('/').collect();
    let name = parts.pop().unwrap_or("");
    let words: Vec<&str> = name.split('.').collect();
    let stem = words[0];
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let program = crate::veil::CODE.contains(&ext) && ext != "sql";
    if words.iter().any(|w| SAMPLES.contains(w)) || SAMPLES.contains(&stem) {
        return false;
    }
    if name.starts_with(".env") || NAMES.contains(&name) {
        return true;
    }
    // The rest of a program's own file is its text: `src/secrets/index.ts`, `next.env.d.ts`.
    if program {
        return false;
    }
    if parts.iter().any(|p| FOLDERS.contains(p))
        || matches!(stem, "secret" | "secrets" | "credentials")
    {
        return true;
    }
    let plain: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    let ssh = ["rsa", "dsa", "ecdsa", "ed25519"];
    let key = !name.ends_with(".pub")
        && (name.starts_with("id_") && !name.contains('.')
            || ssh.iter().any(|kind| {
                stem.strip_suffix(kind)
                    .is_some_and(|s| s.ends_with(['_', '-']))
            }));
    let alone = stem.replace(['-', '_'], "");
    key || words[1..].iter().any(|w| KINDS.contains(w))
        || matches!(ext, "json" | "txt" | "csv" | "ini" | "")
            && SIGN_INS.iter().any(|w| plain.contains(w))
        || matches!(ext, "txt" | "csv" | "") && BARE.iter().any(|w| alone.ends_with(w))
}

// ── What changed ────────────────────────────────────────────────────────────────────────────────

/// `iii-cloud::version::changes`.
pub async fn changes(ctx: &Ctx, request: VersionChangesRequest) -> Res<VersionChanges> {
    changes_of(pair(ctx, &request.environment_id, &request.from, &request.to).await?).await
}

pub(crate) async fn changes_of(pair: Pair) -> Res<VersionChanges> {
    let mut read = match &pair.repository {
        Repository::Folder(folder) => folder_changes(folder, &pair).await?,
        Repository::Github { gh, name } => github_changes(gh, name, &pair).await?,
    };
    let same = pair.from.commit == pair.to.commit;
    let (before, after) = if same {
        (Ok(None), Ok(None))
    } else {
        tokio::join!(
            compose(&pair, &pair.from.commit),
            compose(&pair, &pair.to.commit)
        )
    };
    // One of them can't be read: that isn't a file whose settings are all new, or all gone.
    let unread = [&before, &after]
        .into_iter()
        .find_map(|c| c.as_ref().err().cloned());
    let (before, after) = (before.unwrap_or_default(), after.unwrap_or_default());
    let hide = |text: &str| pair.secrets.hide(text);
    read.files.sort_by(|a, b| a.path.cmp(&b.path));
    let more = read.files.len() > FILES;
    read.files.truncate(FILES);
    let mut dirs = folders(&pair.manifest, before.as_ref());
    dirs.extend(folders(&pair.manifest, after.as_ref()));
    for file in &mut read.files {
        file.workers = workers_of(&dirs, &file.path);
        if let Some(from) = &file.from_path {
            let more = workers_of(&dirs, from);
            file.workers.extend(more);
            file.workers.sort();
            file.workers.dedup();
        }
    }
    // Somebody's words, as those of a page: a secret in them is told by its look too.
    let words = |text: &str| hide(&crate::veil::veil("commit.md", text));
    for commit in read.commits.iter_mut().chain(&mut read.undone) {
        commit.message = cut(&words(&commit.message), 300);
        commit.author = commit.author.take().map(|a| cut(&words(&a), 100));
    }
    let mut settings = match unread {
        Some(_) => Vec::new(),
        None => differences(before.as_ref(), after.as_ref(), &hide),
    };
    let more = more
        || read.commits.len() > COMMITS
        || read.undone.len() > COMMITS
        || settings.len() > CHANGES;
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
        compose: (!settings.is_empty() || unread.is_some()).then_some(ComposeChanges {
            path: pair.manifest,
            changes: settings,
            unread,
        }),
        cut: read.cut || more,
        unhidden: pair.unhidden,
        from: pair.from,
        to: pair.to,
    })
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
        // Neither a name nor a first line has a line break in it.
        "--format=%H%n%an%n%cI%n%s",
        &most,
        &range,
        "--",
    ];
    let text = bounded::git_text(folder, &args, READ).await?;
    Ok(text
        .split('\0')
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\n');
            Some(VersionCommit {
                sha: parts.next().filter(|s| full_sha(s))?.to_string(),
                author: parts.next().filter(|a| !a.is_empty()).map(str::to_owned),
                at: parts.next().filter(|a| !a.is_empty()).map(str::to_owned),
                message: parts.next().unwrap_or("").to_string(),
            })
        })
        .collect())
}

/// A diff that runs nothing of the repository's: neither a program that writes the diff nor one that
/// turns a file into text.
const PLAIN: [&str; 6] = [
    "--no-ext-diff",
    "--no-textconv",
    "--ignore-submodules=none",
    "-z",
    "-M",
    "-l2000",
];

/// The files that differ between two commits, tree against tree: no driver of the repository runs.
async fn files(folder: &Path, from: &str, to: &str) -> Res<(Vec<VersionFile>, bool)> {
    let read = |what: &'static str| async move {
        let args = [&["diff-tree", "-r"][..], &PLAIN, &[what, from, to, "--"]].concat();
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
    let forth = compare(gh, name, from, to).await?;
    let behind = forth.answer.get("behind_by").and_then(Value::as_u64);
    let back = match behind.unwrap_or(0) > 0 {
        true => compare(gh, name, to, from).await?,
        false => Compared::default(),
    };
    // GitHub lists 300 files at most.
    let many = |c: &Compared| list(&c.answer, "files").len() >= 300;
    Ok(Found {
        cut: forth.cut || back.cut || many(&forth) || many(&back),
        files: differ(list(&forth.answer, "files"), list(&back.answer, "files")),
        commits: forth.commits,
        undone: back.commits,
    })
}

/// What GitHub tells of a commit's own since it parted from another.
#[derive(Default)]
struct Compared {
    /// The first page, which has the files.
    answer: Value,
    /// The newest of them, that one first.
    commits: Vec<VersionCommit>,
    /// There are more.
    cut: bool,
}

/// GitHub lists the oldest commits first, `PAGE` at a time: the newest are on the last pages.
async fn compare(gh: &str, name: &str, from: &str, to: &str) -> Res<Compared> {
    const PAGE: usize = 100;
    let page = |n: usize| {
        let mut route = format!("repos/{name}/compare/{from}...{to}?per_page={PAGE}");
        if n > 1 {
            route.push_str(&format!("&page={n}"));
        }
        async move {
            let done = gh_api(gh, &route, "application/vnd.github+json", 16 << 20).await?;
            if !done.ok() {
                return Err(gh_failed(&done));
            }
            serde_json::from_slice::<Value>(&done.stdout).map_err(|_| gh_failed(&done))
        }
    };
    let answer = page(1).await?;
    let total = answer.get("total_commits").and_then(Value::as_u64);
    let total = usize::try_from(total.unwrap_or(0)).unwrap_or(usize::MAX);
    let first = total.saturating_sub(COMMITS) / PAGE + 1;
    let later = (first.max(2)..=total.div_ceil(PAGE)).map(page);
    let mut commits = match first {
        1 => github_commits(&answer),
        _ => Vec::new(),
    };
    for page in futures_util::future::try_join_all(later).await? {
        commits.extend(github_commits(&page));
    }
    commits.reverse();
    commits.truncate(COMMITS);
    Ok(Compared {
        cut: total > commits.len(),
        commits,
        answer,
    })
}

fn github_commits(answer: &Value) -> Vec<VersionCommit> {
    let commit = |c: &Value| {
        let text = |p: &str| c.pointer(p).and_then(Value::as_str).map(str::to_owned);
        let message = text("/commit/message").unwrap_or_default();
        Some(VersionCommit {
            sha: text("/sha").filter(|s| full_sha(s))?,
            message: message.lines().next().unwrap_or("").to_string(),
            author: text("/commit/author/name"),
            at: text("/commit/committer/date"),
        })
    };
    list(answer, "commits").iter().filter_map(commit).collect()
}

/// What was done to a path since the two parted.
#[derive(Default)]
struct Touched<'v> {
    /// It was there then.
    was: bool,
    /// The blob it has now, none when it is gone.
    now: Option<&'v str>,
}

fn touched(files: &[Value]) -> HashMap<&str, Touched<'_>> {
    let mut all: HashMap<&str, Touched> = HashMap::new();
    for file in files {
        let text = |k: &str| file.get(k).and_then(Value::as_str);
        let Some(path) = text("filename") else {
            continue;
        };
        let status = text("status").unwrap_or("");
        let here = all.entry(path).or_default();
        here.was |= !matches!(status, "added" | "renamed" | "copied");
        if status != "removed" {
            here.now = Some(text("sha").unwrap_or(""));
        }
        if let Some(old) = text("previous_filename").filter(|_| status == "renamed") {
            all.entry(old).or_default().was = true;
        }
    }
    all
}

/// The files that differ between two commits, from what each changed since they parted: `forth` is of the one gone
/// to, `back` of the other. A file only one of them touched differs by that. One that both did is told by what each
/// has now, and isn't where that is the same; how many of its lines differ isn't known.
fn differ(forth: &[Value], back: &[Value]) -> Vec<VersionFile> {
    let (ours, theirs) = (touched(forth), touched(back));
    let mut files: BTreeMap<String, VersionFile> = BTreeMap::new();
    for (listed, undo, other) in [(forth, false, &theirs), (back, true, &ours)] {
        for file in listed {
            let paths = ["filename", "previous_filename"].map(|k| file.get(k)?.as_str());
            let paths: Vec<&str> = paths.into_iter().flatten().collect();
            if !paths.iter().any(|p| other.contains_key(p)) {
                files.extend(github_file(file, undo).map(|f| (f.path.clone(), f)));
                continue;
            }
            for path in paths {
                let (to, from) = (ours.get(path), theirs.get(path));
                // Untouched, it is as it was.
                let has = |this: Option<&Touched>, that: Option<&Touched>| match this {
                    Some(this) => this.now.map(str::to_owned),
                    None => that.is_some_and(|that| that.was).then(String::new),
                };
                let status = match (has(from, to), has(to, from)) {
                    (None, None) => continue,
                    (Some(a), Some(b)) if a == b && !a.is_empty() => continue,
                    (None, _) => FileStatus::Added,
                    (_, None) => FileStatus::Removed,
                    _ => FileStatus::Changed,
                };
                let file = VersionFile {
                    path: path.to_string(),
                    from_path: None,
                    status,
                    added: None,
                    removed: None,
                    secret: holds_secrets(path),
                    workers: Vec::new(),
                };
                files.insert(file.path.clone(), file);
            }
        }
    }
    files.into_values().collect()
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
        Some("added" | "copied") => FileStatus::Added,
        Some("removed") => FileStatus::Removed,
        Some("renamed") => FileStatus::Moved,
        _ => FileStatus::Changed,
    };
    from_path = from_path.filter(|_| status == FileStatus::Moved);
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

/// The compose file as a version has it, None when it has none; or why it can't be read.
async fn compose(pair: &Pair, commit: &str) -> Result<Option<Value>, String> {
    let told = |why: &str| Err(format!("{} {why}", pair.manifest));
    let Ok(read) = read(pair, commit, &pair.manifest, COMPOSE).await else {
        return told("couldn't be read.");
    };
    let bytes = match read {
        Blob::Absent => return Ok(None),
        Blob::Link => return told("is a link to another file, which is not followed."),
        Blob::Bytes(_, true) => return told("is too large to compare."),
        Blob::Bytes(bytes, false) => bytes,
    };
    // A program's own thread: the largest takes a while.
    match tokio::task::spawn_blocking(move || settings(&bytes)).await {
        Ok(Ok(settings)) => Ok(Some(settings)),
        Ok(Err(why)) => told(why),
        Err(_) => told("couldn't be read."),
    }
}

/// How deep a compose file goes, at most, and for how long it is read.
const DEEP: usize = 100;
const READING: std::time::Duration = std::time::Duration::from_secs(2);

/// Its parts stand one in the other more than `DEEP` times. The reader takes a time that grows with
/// the square of that, so it is asked first. Brackets in a text count too: no compose file has as many.
fn deep(bytes: &[u8]) -> bool {
    let mut brackets = 0usize;
    let mut above: Vec<usize> = Vec::new();
    for line in bytes.split(|b| *b == b'\n') {
        let blank = line.iter().take_while(|b| **b == b' ').count();
        let rest = &line[blank..];
        if rest.is_empty() || rest[0] == b'#' {
            continue;
        }
        while above.last().is_some_and(|a| *a >= blank) {
            above.pop();
        }
        above.push(blank);
        // `- - - x` is a list in a list in a list; so is `? ? x` a name of names.
        let marks = rest
            .chunks(2)
            .take_while(|m| matches!(m, [b'-' | b'?' | b':', b' ' | b'\t']))
            .count();
        for b in rest {
            match b {
                b'[' | b'{' => brackets += 1,
                b']' | b'}' => brackets = brackets.saturating_sub(1),
                _ => {}
            }
            if brackets > DEEP {
                return true;
            }
        }
        if above.len() + marks + brackets > DEEP {
            return true;
        }
    }
    false
}

/// A compose file as a value. A part that it names again and again (`*anchor`) is written out each
/// time, so a small file may stand for a huge one: what is written out has a limit of its own.
fn settings(bytes: &[u8]) -> Result<Value, &'static str> {
    if deep(bytes) {
        return Err("has too many parts one inside the other to be compared.");
    }
    // Nothing yet, or only comments.
    let says = |line: &[u8]| {
        let line = line.trim_ascii();
        !line.is_empty() && !line.starts_with(b"#") && line != b"---"
    };
    if !bytes.split(|b| *b == b'\n').any(says) {
        return Ok(Value::Null);
    }
    let left = Cell::new(WRITTEN);
    let part = Part {
        left: &left,
        above: 0,
        until: std::time::Instant::now() + READING,
    };
    part.deserialize(serde_yaml_ng::Deserializer::from_slice(bytes))
        .map_err(|e| {
            // The reader has a limit of its own, on how often parts are named.
            if left.get() == 0 || e.to_string().contains("repetition limit") {
                "is too large to compare."
            } else {
                "is not a file this worker can read."
            }
        })
}

/// A value of the file, while there is something `left` of the limit. `above`: how long the names it
/// stands under are, which are written again for each of its settings.
#[derive(Clone, Copy)]
struct Part<'a> {
    left: &'a Cell<usize>,
    above: usize,
    until: std::time::Instant,
}

impl Part<'_> {
    fn take<E: Error>(&self, bytes: usize) -> Result<(), E> {
        match self.left.get().checked_sub(bytes + self.above + 16) {
            Some(left) if left > 0 && std::time::Instant::now() < self.until => {
                self.left.set(left);
                Ok(())
            }
            _ => {
                self.left.set(0);
                Err(E::custom("too large"))
            }
        }
    }
}

impl<'de> DeserializeSeed<'de> for Part<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<Value, D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Part<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a setting")
    }

    fn visit_bool<E: Error>(self, v: bool) -> Result<Value, E> {
        self.take(0).map(|()| v.into())
    }

    fn visit_i64<E: Error>(self, v: i64) -> Result<Value, E> {
        self.take(0).map(|()| v.into())
    }

    fn visit_u64<E: Error>(self, v: u64) -> Result<Value, E> {
        self.take(0).map(|()| v.into())
    }

    fn visit_f64<E: Error>(self, v: f64) -> Result<Value, E> {
        self.take(0).map(|()| v.into())
    }

    fn visit_str<E: Error>(self, v: &str) -> Result<Value, E> {
        self.take(v.len()).map(|()| v.into())
    }

    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        self.take(0).map(|()| Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
        self.take(0)?;
        let mut out = Vec::new();
        while let Some(item) = items.next_element_seed(self)? {
            out.push(item);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Value, A::Error> {
        self.take(0)?;
        let mut out = serde_json::Map::new();
        while let Some(key) = fields.next_key::<String>()? {
            self.take(key.len())?;
            let inner = Part {
                above: self.above + key.len() + 1,
                ..self
            };
            out.insert(key, fields.next_value_seed(inner)?);
        }
        Ok(Value::Object(out))
    }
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
        .take(1_000)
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
            let secret = [a, b]
                .into_iter()
                .flatten()
                .any(|v| secret_value(key, v) || hide(&text(v)) != text(v));
            let shown = |v: Option<&Value>| v.filter(|_| !secret).map(|v| cut(&text(v), 500));
            ComposeChange {
                container: key
                    .strip_prefix("containers.")
                    .and_then(|k| k.split('.').next())
                    .map(str::to_owned),
                before: shown(a),
                after: shown(b),
                hidden: secret,
                key: cut(&hide(key), 500),
            }
        })
        .collect()
}

/// A value that is a secret by its name or its shape; `${NAME}` and `secret://NAME` only name one, and
/// `${NAME:-natal57}` says one too.
fn secret_value(key: &str, value: &Value) -> bool {
    let fallback = value.as_str().and_then(crate::veil::fallback);
    if let Some((name, given)) = fallback {
        return [key, name]
            .iter()
            .any(|name| secret_value(name, &Value::from(given)));
    }
    let named = |s: &str| {
        s.starts_with("secret://")
            || s.starts_with("env://")
            || s.starts_with("${")
                && s.ends_with('}')
                && !s[2..].contains("${")
                && crate::veil::fallback(s).is_none()
    };
    if value.as_str().is_some_and(named) {
        return false;
    }
    let last = key.rsplit('.').next().unwrap_or(key);
    let ordinary = |name: &str, value: &str| {
        place::ordinary(name, value) && !crate::veil::numbered(name, value)
    };
    let given = value.is_string() || value.is_number() && key.contains(".environment.");
    // `['API_KEY=…']`, `['--db-password', '…']`, and the same as one text.
    let words = |text: &str| {
        let mut asked = false;
        text.split_whitespace().any(|word| {
            let (flag, rest) = match word.strip_prefix("--") {
                Some(rest) => (true, rest),
                None => (false, word),
            };
            let secret = asked && !flag && !named(word);
            let name = |n: &str| n.replace('-', "_");
            asked = flag && !rest.contains('=') && place::secret_name(&name(rest));
            let pair = rest.split_once('=').is_some_and(|(n, v)| {
                let v = v.trim_matches(['"', '\'']);
                !v.is_empty() && !named(v) && !ordinary(&name(n), v)
            });
            secret || pair
        })
    };
    let listed = match value {
        Value::String(s) => words(s),
        Value::Array(items) => {
            let all: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
            words(&all.join(" "))
        }
        _ => false,
    };
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let all: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
            all.join(" ")
        }
        other => other.to_string(),
    };
    // In an environment a value that looks like a secret is one, whatever its name.
    let known = place::secret_name(last) || key.contains(".environment.");
    listed
        || given && known && !ordinary(last, &text)
        || crate::console::credential_like(value)
        || crate::veil::tells(&text)
}

// ── One file ────────────────────────────────────────────────────────────────────────────────────

/// `iii-cloud::version::file`.
pub async fn file(ctx: &Ctx, request: VersionFileRequest) -> Res<VersionFileTexts> {
    if let Some(closed) = closed(&request.path)? {
        return Ok(closed);
    }
    let pair = pair(ctx, &request.environment_id, &request.from, &request.to).await?;
    file_of(pair, &request.path).await
}

/// What is told of a file that is a secret by its name, without asking anybody.
pub(crate) fn closed(path: &str) -> Res<Option<VersionFileTexts>> {
    let path = inside(path)?;
    Ok(holds_secrets(path).then(|| unopened(path, None)))
}

fn unopened(path: &str, from_path: Option<String>) -> VersionFileTexts {
    let secret = FileText {
        state: FileState::Secret,
        ..FileText::default()
    };
    VersionFileTexts {
        path: path.to_string(),
        from_path,
        from: secret.clone(),
        to: secret,
        unhidden: None,
    }
}

pub(crate) async fn file_of(pair: Pair, path: &str) -> Res<VersionFileTexts> {
    let path = inside(path)?.to_string();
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
                return Ok(unopened(&path, from_path));
            }
            from = blob(&pair, &pair.from.commit, inside(old)?, TEXT).await?;
        }
    }
    Ok(VersionFileTexts {
        path,
        from_path,
        from,
        to,
        unhidden: pair.unhidden,
    })
}

/// What a commit has at a path.
enum Blob {
    /// Nothing, a folder, or another repository.
    Absent,
    Link,
    /// The first bytes of a file, and whether there are more.
    Bytes(Vec<u8>, bool),
}

/// The file at `path` in a commit, at most `max` bytes of it. Its kind is asked first: a link is not
/// followed.
async fn read(pair: &Pair, commit: &str, path: &str, max: usize) -> Res<Blob> {
    match &pair.repository {
        Repository::Folder(folder) => folder_blob(folder, commit, path, max).await,
        Repository::Github { gh, name } => github_blob(gh, name, commit, path, max).await,
    }
}

async fn folder_blob(folder: &Path, commit: &str, path: &str, max: usize) -> Res<Blob> {
    // The name is a name, whatever is in it: `:(glob)*`, `-rf`.
    let args = [
        "--literal-pathspecs",
        "ls-tree",
        "-z",
        "--full-tree",
        commit,
        "--",
        path,
    ];
    let entry = bounded::git_text(folder, &args, READ).await?;
    // `100644 blob <sha> TAB path`.
    let entry = entry
        .split('\0')
        .find_map(|e| e.split_once('\t').filter(|(_, name)| *name == path));
    let mut words = entry.map_or("", |e| e.0).split(' ');
    let (mode, kind, sha) = (words.next(), words.next(), words.next().unwrap_or(""));
    if mode == Some("120000") {
        return Ok(Blob::Link);
    }
    if kind != Some("blob") {
        return Ok(Blob::Absent);
    }
    let bounds = Bounds {
        max_out: max + 200,
        ..READ
    };
    let asked = format!("{sha}\n");
    let args = ["cat-file", "--batch"];
    let done = bounded::git(folder, &args, Some(asked.as_bytes()), bounds).await?;
    let end = done.stdout.iter().position(|b| *b == b'\n').unwrap_or(0);
    let head = String::from_utf8_lossy(&done.stdout[..end]).into_owned();
    let mut words = head.rsplit(' ');
    let size: Option<usize> = words.next().and_then(|n| n.parse().ok());
    let (Some(size), Some("blob")) = (size, words.next()) else {
        return Err(CloudError::new(
            "GIT_FAILED",
            format!("git cat-file: {}", cut(done.why(), 300)),
        ));
    };
    let text = &done.stdout[end + 1..];
    // Its first line says how long it is before the file is read: git may have stopped there, or found at the end that
    // the file isn't what it was.
    let whole = text.get(..size.min(max)).filter(|_| done.ok() || done.cut);
    let Some(text) = whole else {
        return Err(CloudError::new(
            "GIT_FAILED",
            format!(
                "git couldn't read {}: {}",
                cut(path, 300),
                cut(done.why(), 300)
            ),
        ));
    };
    Ok(Blob::Bytes(text.to_vec(), size > max))
}

/// GitHub answers a link with the text of the file it names, and a repository `gh` may not read as
/// if it weren't there: so what the path is, is asked for first.
async fn github_blob(gh: &str, name: &str, commit: &str, path: &str, max: usize) -> Res<Blob> {
    const ASKED: &str = "query=query($owner:String!,$name:String!,$oid:GitObjectID!,$path:String!){repository(owner:$owner,name:$name){object(oid:$oid){... on Commit{file(path:$path){mode type oid}}}}}";
    let (owner, name_only) = name.split_once('/').unwrap_or((name, ""));
    let fields = [
        ASKED.to_string(),
        format!("owner={owner}"),
        format!("name={name_only}"),
        format!("oid={commit}"),
        format!("path={path}"),
    ];
    let mut args = vec!["api", "graphql", "--hostname", "github.com"];
    // `-f`: a text, where `-F` reads the file that `@name` names.
    args.extend(fields.iter().flat_map(|f| ["-f", f]));
    let bounds = Bounds {
        max_out: 1 << 20,
        ..NETWORK
    };
    let done = bounded::run(gh, &args, None, &[], None, bounds).await?;
    let answer: Value = serde_json::from_slice(&done.stdout).unwrap_or_default();
    // A path that isn't in the commit is an error to GitHub, beside the null: `gh` fails with it.
    let errors = list(&answer, "errors");
    let absent = |e: &Value| {
        e.get("type").and_then(Value::as_str) == Some("NOT_FOUND")
            && e.get("path") == Some(&serde_json::json!(["repository", "object", "file"]))
    };
    let answered = done.ok() || !errors.is_empty() && errors.iter().all(absent);
    // Null higher up, or not there: `gh` may not read the repository, or it has no such commit.
    let Some(found) = answer
        .pointer("/data/repository/object/file")
        .filter(|_| answered)
    else {
        return Err(gh_failed(&done));
    };
    if found.is_null() {
        return Ok(Blob::Absent);
    }
    let text = |key: &str| found.get(key).and_then(Value::as_str);
    // The entry's mode in decimal: 0o120000, 0o100644 and 0o100755.
    match found.get("mode").and_then(Value::as_u64) {
        Some(40_960) => return Ok(Blob::Link),
        _ if text("type") != Some("blob") => return Ok(Blob::Absent),
        Some(33_188 | 33_261 | 33_204) => {}
        _ => return Err(gh_failed(&done)),
    }
    let sha = text("oid")
        .filter(|sha| full_sha(sha))
        .ok_or_else(|| gh_failed(&done))?;
    let route = format!("repos/{name}/git/blobs/{sha}");
    let done = gh_api(gh, &route, "application/vnd.github.raw+json", max).await?;
    if !done.ok() && !done.cut {
        return Err(gh_failed(&done));
    }
    Ok(Blob::Bytes(done.stdout, done.cut))
}

/// A file as a commit has it, at most `max` bytes of it: neither one that holds secrets, nor one of
/// the project's in it.
async fn blob(pair: &Pair, commit: &str, path: &str, max: usize) -> Res<FileText> {
    let only = |state| FileText {
        state,
        ..FileText::default()
    };
    let past = PAST.max(pair.secrets.longest);
    let (bytes, more) = match read(pair, commit, path, max + past).await? {
        Blob::Absent => return Ok(only(FileState::Absent)),
        Blob::Link => return Ok(only(FileState::Link)),
        Blob::Bytes(bytes, more) => (bytes, more),
    };
    if bytes[..bytes.len().min(8_000)].contains(&0) {
        return Ok(only(FileState::Binary));
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut told = pair.secrets.hide(&crate::veil::veil(path, &text));
    if more {
        // Its end may be the beginning of a secret, or the half of a character.
        let end = told.len().saturating_sub(past);
        told.truncate(told.floor_char_boundary(end));
    }
    let cut = more || told.len() > max;
    told.truncate(told.floor_char_boundary(max));
    Ok(FileText {
        state: FileState::Text,
        hidden: hidden(&text, &told) as u64,
        text: Some(told),
        cut,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            "infra/terraform.tfstate.backup",
            "app.env.production",
            "server.key.old",
            "config/client_secret_57.json",
            "clientSecret.json",
            "firebase-adminsdk-x1.json",
            ".docker/config.json",
            ".dockerconfigjson",
            "deploy_rsa",
            "android/key.properties",
            "shop-serviceAccount.json",
            "db-passwords.txt",
            "db_password",
            "release.keystore",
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
            "src/password.ts",
            "docs/credentials-form.md",
            "next.env.d.ts",
            "id_rsa.pub",
            "package.json",
            "keyboard.json",
            "monkey.txt",
            ".env.example",
            "courier/.env.local.sample",
            "example.env",
            "charts/courier/templates/serviceaccount.yaml",
            "locales/en/auth.json",
            "docker/auth.json",
            "migrations/0057_add_password_hash.sql",
            "templates/password-reset.txt",
            "templates/password_reset.hbs",
            "src/secrets/index.ts",
            "src/api/credentials.ts",
            "internal/secret.go",
            "theme/color.token.json",
            "config/apikey-limits.yaml",
            "docs/serviceaccount.adoc",
            "schema/credential.graphql",
            "config/production.yaml",
            "wp-config.php",
        ] {
            assert!(!holds_secrets(plain), "{plain}");
        }
    }

    /// A program of the repository that git would run to write a diff, or to turn a file into text.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_flags_of_a_diff_keep_the_programs_of_the_repository_from_running() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let ran = root.join("ran");
        let trap = format!("touch {}; cat", ran.display());
        let git = async |args: &[&str]| bounded::git(root, args, None, READ).await.unwrap();
        git(&["init", "-q"]).await;
        for (key, value) in [
            ("user.name", "Ana"),
            ("user.email", "ana@acme.test"),
            ("diff.trap.textconv", trap.as_str()),
            ("diff.external", trap.as_str()),
        ] {
            git(&["config", key, value]).await;
        }
        std::fs::write(root.join(".gitattributes"), "*.txt diff=trap\n").unwrap();
        for text in ["one", "two"] {
            std::fs::write(root.join("a.txt"), text).unwrap();
            git(&["add", "-A"]).await;
            git(&["commit", "-q", "-m", text]).await;
        }
        // `git diff` runs both where `diff-tree` may not: the flags are what stops them.
        let diff = |flags: &[&'static str]| {
            [&["diff", "-p"][..], flags, &["HEAD~1", "HEAD", "--"]].concat()
        };
        assert!(git(&diff(&PLAIN)).await.ok());
        assert!(!ran.exists(), "a program of the repository ran");
        for left in ["--no-ext-diff", "--no-textconv"] {
            let flags: Vec<_> = PLAIN.into_iter().filter(|f| *f != left).collect();
            git(&diff(&flags)).await;
            assert!(ran.exists(), "nothing to stop without {left}");
            std::fs::remove_file(&ran).unwrap();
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

    /// The reader takes a time that grows with the square of the depth: it isn't asked.
    #[test]
    fn a_compose_file_made_to_be_deep_is_refused_before_it_is_read() {
        let started = std::time::Instant::now();
        let steps = |n: usize, text: &dyn Fn(usize) -> String| (0..n).map(text).collect::<String>();
        for (what, text) in [
            (
                "lists",
                format!("a: {}{}", "[".repeat(200_000), "]".repeat(200_000)),
            ),
            ("open lists", format!("a: {}", "[".repeat(400_000))),
            (
                "names",
                format!("a: {}{}", "{a: ".repeat(90_000), "}".repeat(90_000)),
            ),
            ("one line", format!("a:\n{}x", "- ".repeat(200_000))),
            ("names of names", format!("{}x", "? ".repeat(200_000))),
            ("tabs", format!("a:\n{}x", "-\t".repeat(200_000))),
            ("lines", steps(700, &|n| format!("{}k:\n", " ".repeat(n)))),
            (
                "lines of lists",
                steps(700, &|n| format!("{}-\n", " ".repeat(n))),
            ),
            (
                "lists in lines",
                steps(60, &|n| format!("{}k: [\n", " ".repeat(n))),
            ),
        ] {
            let told = settings(text.as_bytes());
            assert!(
                told.is_err_and(|why| why.contains("one inside the other")),
                "{what}"
            );
        }
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
        // What a large project writes is read: many lines, few levels.
        let container = |n: usize| {
            let settings = steps(60, &|k| format!("      SETTING_{k}: \"[{k}\"\n"));
            format!("  worker{n}:\n    ports: [80, {{a: [1]}}]\n    environment:\n{settings}")
        };
        let text = format!(
            "containers:\n{}",
            steps(1, &container).replace("\"[", "\"")
                + &steps(150, &container)
                    .replace("\"[", "\"")
                    .replace("worker", "w")
        );
        assert!(settings(text.as_bytes()).is_ok());
        // Nothing in it yet is a file without settings.
        for text in ["", "\n\n", "# nothing yet\n", "---\n# later\n"] {
            assert_eq!(settings(text.as_bytes()), Ok(Value::Null), "{text:?}");
        }
    }

    #[test]
    fn a_secret_is_known_by_the_name_beside_it() {
        let env = |name: &str| format!("containers.courier.environment.{name}");
        for (key, value) in [
            (env("SMTP_PASS"), json!("natal")),
            (env("BASIC_AUTH"), json!("ana")),
            (env("SENTRY_DSN"), json!("https://57natal@o1.test/2")),
            (env("GH_PAT"), json!("natal57")),
            (env("SENTRY"), json!("https://8f14e45fceea167a@o1.test/5")),
            (env("STRIPE"), json!("Zx81qmLeRcPa57Vb")),
            (
                env("ALERTS"),
                json!("https://hooks.acme.test/T0/B0/Zx81qmLeRcPa57Vb"),
            ),
            (env("CACHE"), json!("redis://:natal@cache")),
            (
                "containers.shop.healthcheck.test".into(),
                json!("curl -u ana:natal http://localhost"),
            ),
            (
                "containers.shop.healthcheck.test".into(),
                json!(["CMD", "curl", "--user", "ana:natal", "http://localhost"]),
            ),
            (env("VAULT_PIN"), json!(482913)),
            (env("DOOR_PIN"), json!(4829)),
            (env("DB_PASSWORD"), json!("4829")),
            (env("DB_PASSWORD"), json!("${DB_PASSWORD:-natal57}")),
            (env("DB_PASSWORD"), json!("${DB_PASSWORD-natal}")),
            (env("COURIER"), json!("${DB_PASSWORD:-natal57}")),
            // A signed link, whatever it is the link of.
            (
                "containers.shop.image".into(),
                json!("https://files.acme.example/a.png?se=2027-01-01&sig=plainwords"),
            ),
            (
                env("QUEUE"),
                json!("https://acme.example/jobs?X-Amz-Signature=plainwords"),
            ),
            (
                env("BUCKET"),
                json!("https://acme.example/#access_token=plainwords"),
            ),
            (env("STRIPE"), json!("${STRIPE:-Zx81qmLeRcPa57Vb}")),
            (
                "containers.db.config_override.password".into(),
                json!("${DB_PASSWORD:natal57}"),
            ),
            (
                "containers.db.command".into(),
                json!("serve --token=${TOKEN:-natal}"),
            ),
            (
                "containers.db.environment".into(),
                json!(["PORT=5432", "DOOR_PIN=4829"]),
            ),
            (
                "containers.db.environment".into(),
                json!(["CITY=Natal", "API_KEY=natal"]),
            ),
            (
                "containers.db.command".into(),
                json!(["serve", "--db-password", "natal"]),
            ),
            (
                "containers.db.command".into(),
                json!("serve --db-password natal"),
            ),
            (
                "containers.db.command".into(),
                json!("serve --token=natal --port 80"),
            ),
        ] {
            assert!(secret_value(&key, &value), "{key}: {value}");
        }
        for (key, value) in [
            (env("CITY"), json!("Natal")),
            (env("CITY"), json!("${CITY:-Natal}")),
            (
                "containers.shop.image".into(),
                json!("https://acme.example/sig=1/a.png?design=flat&sig=&signatures=on"),
            ),
            (env("DB_PASSWORD"), json!("${DB_PASSWORD}")),
            (env("DB_PASSWORD"), json!("${DB_PASSWORD:-}")),
            (env("DB_PASSWORD"), json!("${DB_PASSWORD:?give it one}")),
            (env("DB_PASSWORD"), json!("${DB_PASSWORD:-${OTHER}}")),
            (env("AUTHOR"), json!("ana")),
            (env("AUTH_ENABLED"), json!(true)),
            (env("SESSION_DRIVER"), json!("redis")),
            (env("TOKEN_TTL"), json!(3600)),
            (env("AUTH_URL"), json!("http://auth:3000/login")),
            (env("STAGE"), json!("dev2")),
            (env("IMAGE"), json!("acme/courier:1.2")),
            (env("API_KEY"), json!("${API_KEY}")),
            (
                "containers.db.environment".into(),
                json!(["CITY=Natal", "API_KEY=${API_KEY}"]),
            ),
            (
                "containers.db.command".into(),
                json!("serve --db-password ${PW} --port 80"),
            ),
            (
                "containers.db.command".into(),
                json!(["serve", "--no-password", "--port", "80"]),
            ),
            (
                "containers.db.environment".into(),
                json!([
                    "PORT=5432",
                    "TOKEN_TTL=3600",
                    "DOOR_PIN_PORT=8080",
                    "MAX_TOKENS=8000"
                ]),
            ),
            ("containers.db.scale".into(), json!(2)),
        ] {
            assert!(!secret_value(&key, &value), "{key}: {value}");
        }
    }
}
