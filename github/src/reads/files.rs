//! `github::pr::files`: what a pull request changes, file by file, with each
//! patch, its threads and whether the person has read it. `github::items::files`
//! has the same read in the words of a page.

use std::sync::LazyLock;
use std::time::Duration;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::facts::{nodes, some, text};
use super::gh::{Problem, Repo, failure, graphql, rest};
use super::item::{ANSWER_CHARS, Ask, OPEN, Thread, asked, fit, threads, threads_of};
use super::kept::{FRESH_EVERY, Got, Kept};
use super::limit;
use super::part::{LAST_PAGE, Of, Start};
use super::who::{self, answered_within};
use crate::config::Config;
use crate::repo;

pub const FILES_ID: &str = "github::pr::files";
pub const FILES_DESC: &str = "Read-only. The files a pull request changes, with their lines added and removed, whether the signed-in person marked each as viewed, and how many open review threads it has. `path` adds that file's patch and threads, `patches` every one's.";

const PAGE: usize = 100;
/// One answer has 300 files.
const PAGES: usize = 3;
/// How long an answer is new.
const STANDS: Duration = Duration::from_secs(20);
/// Patches in one answer, together.
pub(crate) const PATCH_BYTES: usize = 600_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FilesRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
    /// Only this file, with its patch and its threads.
    pub path: Option<String>,
    /// Every file with its patch and its threads, for a small pull request:
    /// 600,000 bytes of patches at most, the rest without.
    pub patches: Option<bool>,
    /// For the files after these: the `next` of the answer. When a commit
    /// arrived since, the call fails with `head_moved`, and with `base_moved`
    /// when it goes into another branch: begin again.
    pub after: Option<String>,
    /// Read GitHub again instead of answering what was read in the last 20
    /// seconds.
    pub fresh: Option<bool>,
}

/// `github::pr::files` response.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FilesResponse {
    /// When GitHub was read (RFC 3339).
    pub read_at: String,
    /// Why this is an older answer, when GitHub did not give a new one.
    pub late: Option<Problem>,
    /// The newest commit, which the patches and a review's comments are for.
    pub head_sha: String,
    /// Files it changes in all; `files` has 300 at most.
    pub total: u64,
    pub files: Vec<FileRow>,
    /// Send it back as `after` for the files after these. GitHub lists the
    /// first 3,000.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// The review threads of `path`, or of every file with `patches`. The first
    /// part has those of all parts, also on files that are no longer changed;
    /// with `after`, only `path` gives some.
    pub threads: Vec<Thread>,
    /// How many more threads there are, neither here nor counted in
    /// `open_threads`: GitHub gave the first 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more_threads: Option<u64>,
}

/// A file of a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FileRow {
    pub path: String,
    /// Its name before, when it moved.
    pub was: Option<String>,
    /// added, removed, modified, renamed, copied or changed.
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
    /// The person marked it as viewed, and it did not change since.
    pub viewed: bool,
    /// They did, and it changed since.
    pub changed_since: bool,
    /// Review threads on it nobody resolved.
    pub open_threads: u64,
    /// Its unified diff, only when asked for.
    pub patch: Option<String>,
    /// Why a patch that was asked for is not here: `none` (GitHub gives none:
    /// a picture, a file only moved, or a diff too large for it) or `too_big`.
    pub no_patch: Option<String>,
    /// Where GitHub shows it.
    #[serde(skip)]
    pub url: Option<String>,
}

pub(crate) fn query(ask: Ask) -> String {
    let threads = threads_of(ask.comments);
    format!(
        "query($owner: String!, $name: String!, $number: Int!) {{
  rateLimit {{ limit remaining resetAt }}
  repository(owner: $owner, name: $name) {{ pullRequest(number: $number) {{
    state headRefOid baseRefName baseRefOid changedFiles
    mergeCommit {{ oid parents(first: 1) {{ nodes {{ oid }} }} }}
    locked repository {{ isArchived viewerPermission }} autoMergeRequest {{ mergeMethod }}
    unsent: reviews(states: [PENDING], first: 1) {{ totalCount }}
    files(first: 100) {{ nodes {{ path viewerViewedState }} pageInfo {{ hasNextPage endCursor }} }}
    reviewThreads(first: 100) {{ totalCount ...Threads }}
  }} }}
}}
fragment Who on Actor {{ __typename login ... on User {{ name }} }}{threads}"
    )
}

pub(crate) const VIEWED: &str = "query($owner: String!, $name: String!, $number: Int!, $after: String!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) {
    headRefOid baseRefName
    files(first: 100, after: $after) { nodes { path viewerViewedState } pageInfo { hasNextPage endCursor } }
  } }
}";

/// Everything read about the files, with every patch.
#[derive(Debug, Clone)]
pub(crate) struct Whole {
    pub head_sha: String,
    pub total: u64,
    pub files: Vec<FileRow>,
    pub next: Option<String>,
    /// The first 100 of the pull request, in every part.
    pub threads: Vec<Thread>,
    pub more_threads: Option<u64>,
    /// GitHub's own node, without the lists.
    pub node: Value,
    /// What GitHub kept back.
    pub problems: Vec<Problem>,
}

/// A patch while there is room for it, or why it is left out.
pub(crate) fn fitting(patch: Option<&str>, left: &mut usize) -> (Option<String>, Option<String>) {
    match patch {
        None => (None, Some("none".into())),
        Some(patch) if patch.len() > *left => (None, Some("too_big".into())),
        Some(patch) => {
            *left -= patch.len();
            (Some(patch.to_string()), None)
        }
    }
}

pub(crate) fn assess(pull: &Value, viewed: &[Value], rows: &[Value]) -> Whole {
    let given = nodes(&pull["reviewThreads"]).len() as u64;
    let all = pull["reviewThreads"]["totalCount"].as_u64().unwrap_or(0);
    let mut threads: Vec<Thread> = threads(&pull["reviewThreads"])
        .into_iter()
        .map(|(_, t)| t)
        .collect();
    fit(&mut threads, ANSWER_CHARS);
    let files = rows
        .iter()
        .filter_map(|f| {
            let path = some(&f["filename"])?;
            let state = viewed
                .iter()
                .find(|v| v["path"] == path.as_str())
                .and_then(|v| v["viewerViewedState"].as_str());
            Some(FileRow {
                was: some(&f["previous_filename"]),
                status: text(&f["status"]),
                additions: f["additions"].as_u64().unwrap_or(0),
                deletions: f["deletions"].as_u64().unwrap_or(0),
                viewed: state == Some("VIEWED"),
                changed_since: state == Some("DISMISSED"),
                open_threads: threads
                    .iter()
                    .filter(|t| t.path == path && !t.resolved)
                    .count() as u64,
                patch: some(&f["patch"]),
                no_patch: None,
                url: some(&f["blob_url"]),
                path,
            })
        })
        .collect::<Vec<_>>();
    let mut node = pull.clone();
    if let Some(fields) = node.as_object_mut() {
        fields.remove("files");
        fields.remove("reviewThreads");
    }
    Whole {
        node,
        problems: Vec::new(),
        head_sha: text(&pull["headRefOid"]),
        total: pull["changedFiles"].as_u64().unwrap_or(files.len() as u64),
        files,
        next: None,
        threads,
        more_threads: Some(all.saturating_sub(given)).filter(|n| *n > 0),
    }
}

/// The rows, with patches only of what was asked for.
pub(crate) fn rows(whole: &Whole, path: Option<&str>, patches: bool) -> Vec<FileRow> {
    let mut left = PATCH_BYTES;
    let rows = whole.files.iter();
    rows.filter(|f| path.is_none_or(|p| f.path == p))
        .map(|f| {
            let mut f = f.clone();
            if path.is_none() && !patches {
                f.patch = None;
                return f;
            }
            (f.patch, f.no_patch) = fitting(f.patch.as_deref(), &mut left);
            f
        })
        .collect()
}

/// The answer: patches and threads only of what was asked for.
fn answer(whole: &Whole, path: Option<&str>, patches: bool) -> FilesResponse {
    let threads = whole
        .threads
        .iter()
        .filter(|t| path.map_or(patches, |p| t.path == p))
        .cloned()
        .collect();
    FilesResponse {
        read_at: String::new(),
        late: None,
        head_sha: whole.head_sha.clone(),
        total: whole.total,
        files: rows(whole, path, patches),
        next: whole.next.clone(),
        threads,
        more_threads: whole.more_threads,
    }
}

pub(crate) static KEPT: LazyLock<Kept<Whole>> = LazyLock::new(Kept::new);

/// Which of the files after `after` the person marked as viewed, of the list
/// that is being read.
async fn marks(
    cfg: &Config,
    repo: &Repo,
    (number, of): (u64, Of<'_>),
    after: &Value,
) -> Result<Value, Error> {
    let vars = json!({ "owner": repo.owner, "name": repo.name, "number": number, "after": after });
    let mut found = graphql(cfg, repo.host.as_deref(), VIEWED, vars).await?;
    let pull = &mut found.data["repository"]["pullRequest"];
    if !pull.is_object() {
        let why = format!("GitHub did not give all the files of #{number}");
        return Err(failure("github_error", why));
    }
    of.still(Of::read(pull), number)?;
    Ok(pull["files"].take())
}

async fn read(
    cfg: &Config,
    repo: &Repo,
    number: u64,
    start: Option<Start<'_>>,
) -> Result<Whole, Error> {
    let host = repo.host.as_deref();
    let vars = json!({ "owner": repo.owner, "name": repo.name, "number": number });
    let found = asked(|ask| {
        let vars = vars.clone();
        async move { graphql(cfg, host, &query(ask), vars).await }
    })
    .await?;
    let pull = found.data["repository"]["pullRequest"].clone();
    if !pull.is_object() {
        return Err(failure(
            "not_found",
            format!("{} has no pull request #{number}", repo.full()),
        ));
    }
    let of = Of::read(&pull);
    let mut files = pull["files"].clone();
    if let Some(start) = &start {
        start.of.still(of, number)?;
        files = marks(cfg, repo, (number, of), &json!(start.cursor)).await?;
    }
    let mut viewed = nodes(&files).to_vec();
    let mut rows: Vec<Value> = Vec::new();
    let first = start.map_or(1, |start| start.page);
    let last = (first + PAGES - 1).min(LAST_PAGE);
    let mut next = None;
    let mut several = first > 1;
    for n in first..=last {
        several |= n > first;
        let path = repo.path(&format!("pulls/{number}/files?per_page={PAGE}&page={n}"));
        let some = rest(cfg, host, &path).await?;
        let some = some.as_array().cloned().unwrap_or_default();
        let full = some.len() == PAGE;
        rows.extend(some);
        if !full {
            break;
        }
        let page = &files["pageInfo"];
        let more = page["hasNextPage"] == true;
        if n == last {
            let start = Start {
                of,
                page: n + 1,
                cursor: page["endCursor"].as_str().unwrap_or_default(),
            };
            next = (more && n < LAST_PAGE).then(|| start.write());
            break;
        }
        if more {
            files = marks(cfg, repo, (number, of), &page["endCursor"]).await?;
            viewed.extend(nodes(&files).iter().cloned());
        }
    }
    if several {
        // Each request can meet another list. The one before this look was the
        // last that nobody compared.
        let path = repo.path(&format!("pulls/{number}"));
        let now = rest(cfg, host, &path).await?;
        let now = Of {
            head: now["head"]["sha"].as_str().unwrap_or_default(),
            base: now["base"]["ref"].as_str().unwrap_or_default(),
        };
        of.still(now, number)?;
    }
    let mut whole = assess(&pull, &viewed, &rows);
    whole.next = next;
    whole.problems = found.problems;
    Ok(whole)
}

/// How old a kept answer may be.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Within {
    pub age: Duration,
    /// For a page that has it open: asking again leaves the last of the hour's
    /// points alone. Whoever opens one gets a new answer.
    pub keeps_up: bool,
}

/// One read however many ask in that time.
pub(crate) async fn part(
    cfg: &Config,
    repo: &Repo,
    number: u64,
    after: Option<&str>,
    within: Within,
) -> Result<Got<Whole>, Error> {
    let host = repo.host.as_deref();
    if after.is_some_and(|after| Start::read(after).is_none()) {
        let why = "after takes the `next` of an answer, as it is";
        return Err(failure("invalid_cursor", why));
    }
    // GitHub takes a name in any letter case.
    let of = json!([repo.lower().full(), number, after]);
    if within.keeps_up {
        let account = who::account(cfg, host).await?;
        if let Some((old, age)) = KEPT.last(&who::question(&account, &of)).await
            && (within.age..OPEN).contains(&age)
            && let Err(e) = limit::spare(cfg, host, &account.key)
            && let Some(late) = old.instead_of(&e)
        {
            return Ok(late);
        }
    }
    answered_within(&KEPT, cfg, host, &of, Some(within.age), || async {
        let read = read(cfg, repo, number, after.and_then(Start::read)).await;
        Ok((limit::noted(cfg, host, read).await?, STANDS))
    })
    .await
}

pub(crate) async fn files(cfg: &Config, r: &FilesRequest) -> Result<FilesResponse, Error> {
    let repo = Repo::from(&r.repo);
    let after = r.after.as_deref();
    let fresh = r.fresh == Some(true);
    let within = Within {
        age: if fresh { FRESH_EVERY } else { STANDS },
        keeps_up: false,
    };
    let got = part(cfg, &repo, r.number, after, within).await?;
    let path = r.path.as_deref().filter(|p| !p.is_empty());
    let mut found = answer(&got.value, path, r.patches == Some(true));
    if after.is_some() && path.is_none() {
        // The first part had them: whoever joins the parts has each once, and
        // one on a file that is no longer changed isn't lost between them.
        found.threads.clear();
    }
    if let (Some(path), true) = (path, found.files.is_empty()) {
        let mut why = format!("#{} does not change {path}", r.number);
        if found.next.is_some() {
            why.push_str(" in this part of its files: send `next` back as `after`");
        }
        return Err(failure("not_found", why));
    }
    found.read_at = got.read_at();
    found.late = got.late;
    Ok(found)
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
