//! A branch and a commit without a checkout, through GitHub's GraphQL.
//!
//! A commit is one call with whole files, which GitHub takes only while the
//! branch still ends where the caller read it. So nothing here can take away
//! what somebody else pushed, and there is no way to force it. The branch that
//! is the default one when the worker looks, right before, is left alone: what
//! goes there goes through a pull request.

use std::collections::BTreeSet;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::steps::unsent;
use super::writes::{HEAD_MOVED, whole_commit};
use crate::config::Config;
use crate::events::{MAX_ARGS, truncate};
use crate::reads::gh::{Repo, failure, graphql};
use crate::repo;

pub const BRANCH_ID: &str = "github::branch::create";
pub const BRANCH_DESC: &str = "Create a branch in a repository, without a checkout. It starts at the newest commit of the default branch, or at `from`. Returns the commit it points to, the `head_sha` that github::commit::create takes.";

pub const COMMIT_ID: &str = "github::commit::create";
pub const COMMIT_DESC: &str = "Commit whole files to a branch, without a checkout: one commit that adds, replaces and deletes any number of them. Refused with `head_moved` when the branch no longer ends at `head_sha`, so it never overwrites what somebody pushed, and with `default_branch` on the repository's default branch: open a pull request instead (github::pr::create). A file that is replaced stays executable if it was; a new one never is. Returns the new commit, the `head_sha` of the next one.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BranchRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Name of the new branch.
    pub branch: repo::Branch,
    /// Where it starts: a branch, or the whole id of a commit (the newest
    /// commit of the default branch when omitted).
    pub from: Option<repo::Branch>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BranchResponse {
    /// The commit it points to, by its whole id.
    pub head_sha: String,
}

/// How the content of a file is written in the call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Encoding {
    #[default]
    Text,
    Base64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NewFile {
    /// Its path from the root of the repository.
    pub path: String,
    /// All of the file, not a patch.
    pub content: String,
    /// How `content` is written: as text (the default), or in base64 for a
    /// file that is not text.
    #[serde(default)]
    pub encoding: Option<Encoding>,
}

/// A list as the call gives it. What serde says of one that is none repeats all
/// that is there, a whole file maybe, and errors go into the traces.
fn listed<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Vec::deserialize(d).map_err(|_| {
        serde::de::Error::custom(
            "files must be a list of { path, content, encoding? }, all of them texts and \
             encoding text or base64, and delete a list of paths",
        )
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommitRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// The branch to commit to, which has to exist (github::branch::create).
    pub branch: repo::Branch,
    /// The commit the branch ended at when you read it, by its whole id. With
    /// another one there nothing is written.
    pub head_sha: String,
    /// The commit's message: its first line is the headline.
    pub message: String,
    /// The files to add or to replace.
    #[serde(default, deserialize_with = "listed")]
    pub files: Vec<NewFile>,
    /// Paths to delete. That of a folder takes all that is in it, but for what
    /// `files` writes there.
    #[serde(default, deserialize_with = "listed")]
    pub delete: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CommitResponse {
    /// The new commit, by its whole id: the branch ends there now.
    pub head_sha: String,
    /// Its address on GitHub.
    pub url: String,
}

pub(crate) const START_QUERY: &str = "query($owner: String!, $name: String!, $from: String!) {
  repository(owner: $owner, name: $name) {
    id
    start: object(expression: $from) { ... on Commit { oid } }
  }
}";

pub(crate) const BRANCH_MUTATION: &str = "mutation($input: CreateRefInput!) {
  createRef(input: $input) { ref { target { oid } } }
}";

pub(crate) const TIP_QUERY: &str = "query($owner: String!, $name: String!, $branch: String!) {
  repository(owner: $owner, name: $name) {
    defaultBranchRef { name }
    ref(qualifiedName: $branch) { id target { oid } }
  }
}";

pub(crate) const COMMIT_MUTATION: &str = "mutation($input: CreateCommitOnBranchInput!) {
  createCommitOnBranch(input: $input) { commit { oid url } }
}";

// What `github::on-called` hears of a call: no path and no content, and no more
// of a name than of any other call.
impl BranchRequest {
    pub(crate) fn about(&self) -> String {
        truncate(self.branch.as_str(), MAX_ARGS)
    }
}

impl CommitRequest {
    pub(crate) fn about(&self) -> String {
        let (new, gone) = (self.files.len(), self.delete.len());
        let changes = format!("{new} written, {gone} deleted: {}", self.branch.as_str());
        truncate(&changes, MAX_ARGS)
    }
}

/// Nothing was written, and why.
fn refused(code: &'static str, why: impl std::fmt::Display) -> Error {
    failure(code, format!("{why}. Nothing was written."))
}

/// One look or one write. When GitHub keeps a part of the answer back, that is
/// why there is none.
pub(crate) async fn ask(cfg: &Config, repo: &Repo, doc: &str, vars: Value) -> Result<Value, Error> {
    let got = graphql(cfg, repo.host.as_deref(), doc, vars).await?;
    let Some(problem) = got.problems.first() else {
        return Ok(got.data);
    };
    let code = match problem.code.as_str() {
        "saml" => "saml",
        "missing_scope" => "missing_scope",
        _ => "forbidden",
    };
    Err(failure(code, problem.message.clone()))
}

/// GitHub's own words for what only it can see in time get the code that
/// says what to do about it.
fn in_time(error: Error, words: &str, code: &'static str) -> Error {
    match error {
        Error::Remote { message, .. } if message.contains(words) => failure(code, message),
        other => other,
    }
}

fn text(value: &Value) -> Result<String, Error> {
    let found = value.as_str().map(str::to_string);
    found.ok_or_else(|| failure("github_error", "GitHub did not say what it wrote"))
}

pub(crate) async fn branch(cfg: &Config, r: &BranchRequest) -> Result<BranchResponse, Error> {
    let repo = Repo::from(&r.repo);
    let from = match r.from.as_ref().map(repo::Branch::as_str) {
        None => "HEAD".to_string(),
        Some(from) => match whole_commit("from", Some(from)) {
            Ok(Some(commit)) => commit,
            _ => format!("refs/heads/{from}"),
        },
    };
    let vars = json!({ "owner": repo.owner, "name": repo.name, "from": from });
    let found = ask(cfg, &repo, START_QUERY, vars).await.map_err(unsent)?;
    let found = &found["repository"];
    let Some(start) = found["start"]["oid"].as_str() else {
        let from = r.from.as_ref().map_or("commit", |f| f.as_str());
        return Err(refused(
            "not_found",
            format_args!("{} has no {from} to start from", repo.full()),
        ));
    };
    let name = format!("refs/heads/{}", r.branch.as_str());
    let input = json!({ "repositoryId": found["id"], "name": name, "oid": start });
    let done = ask(cfg, &repo, BRANCH_MUTATION, json!({ "input": input }))
        .await
        .map_err(|e| in_time(e, "already exists", "branch_exists"))?;
    Ok(BranchResponse {
        head_sha: text(&done["createRef"]["ref"]["target"]["oid"])?,
    })
}

/// A path as git keeps one. GitHub answers any other with words about a
/// deletion that nobody asked for.
pub(crate) fn is_path(path: &str) -> bool {
    !path.contains('\0')
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}

/// A path in a refusal, which goes into the traces.
fn short(path: &str) -> String {
    format!("{:?}", path.chars().take(200).collect::<String>())
}

/// The changes as GitHub takes them, each path once.
fn changes(r: &CommitRequest) -> Result<Value, Error> {
    let paths = r.files.iter().map(|f| &f.path).chain(&r.delete);
    let mut seen = BTreeSet::new();
    for path in paths {
        if !is_path(path) {
            let why = format_args!("{} is no path from the root of the repository", short(path));
            return Err(refused("invalid_path", why));
        }
        if !seen.insert(path) {
            let why = format_args!("{} is in the call more than once", short(path));
            return Err(refused("invalid_path", why));
        }
    }
    if seen.is_empty() {
        return Err(refused("no_changes", "There is no file to write or delete"));
    }
    let mut additions = Vec::new();
    for file in &r.files {
        let contents = match file.encoding.unwrap_or_default() {
            Encoding::Text => STANDARD.encode(&file.content),
            Encoding::Base64 => {
                // `base64` breaks its lines, which GitHub does not take.
                let mut text = file.content.clone();
                text.retain(|c| !c.is_ascii_whitespace());
                if STANDARD.decode(&text).is_err() {
                    let why = format_args!("The content of {} is not base64", short(&file.path));
                    return Err(refused("invalid_content", why));
                }
                text
            }
        };
        additions.push(json!({ "path": file.path, "contents": contents }));
    }
    let deletions: Vec<_> = r
        .delete
        .iter()
        .map(|path| json!({ "path": path }))
        .collect();
    Ok(json!({ "additions": additions, "deletions": deletions }))
}

/// The first line, and what comes after it.
fn message(text: &str) -> Result<Value, Error> {
    let text = text.trim();
    if text.is_empty() {
        return Err(refused("no_message", "A commit needs a message"));
    }
    let (headline, body) = text.split_once('\n').unwrap_or((text, ""));
    Ok(json!({ "headline": headline.trim_end(), "body": body.trim() }))
}

pub(crate) async fn commit(cfg: &Config, r: &CommitRequest) -> Result<CommitResponse, Error> {
    let repo = Repo::from(&r.repo);
    let branch = r.branch.as_str();
    let read = whole_commit("head_sha", Some(&r.head_sha))?;
    let (changes, message) = (changes(r)?, message(&r.message)?);

    let name = format!("refs/heads/{branch}");
    let vars = json!({ "owner": repo.owner, "name": repo.name, "branch": name });
    let found = ask(cfg, &repo, TIP_QUERY, vars).await.map_err(unsent)?;
    let found = &found["repository"];
    let Some(tip) = found["ref"]["target"]["oid"].as_str() else {
        let why = format_args!("{} has no branch {branch}", repo.full());
        return Err(refused("not_found", why));
    };
    let Some(default) = found["defaultBranchRef"]["name"].as_str() else {
        let why = format_args!(
            "GitHub did not say which branch of {} is the default one, so it may be {branch}",
            repo.full()
        );
        return Err(refused("default_branch", why));
    };
    if default == branch {
        let why = format_args!(
            "{branch} is the default branch of {}: commit to another one and open a pull request",
            repo.full()
        );
        return Err(refused("default_branch", why));
    }
    if Some(tip) != read.as_deref() {
        let why = format_args!("{branch} of {} ends at {tip} now", repo.full());
        return Err(refused(HEAD_MOVED, why));
    }
    // The branch by its id: under a name that somebody gave another branch
    // since, GitHub finds nothing.
    let input = json!({
        "branch": { "id": found["ref"]["id"] },
        "expectedHeadOid": tip,
        "message": message,
        "fileChanges": changes,
    });
    let done = ask(cfg, &repo, COMMIT_MUTATION, json!({ "input": input }))
        .await
        .map_err(|e| in_time(e, "Expected branch to point to", HEAD_MOVED))?;
    let commit = &done["createCommitOnBranch"]["commit"];
    Ok(CommitResponse {
        head_sha: text(&commit["oid"])?,
        url: text(&commit["url"])?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(more: Value) -> CommitRequest {
        let mut call = json!({
            "repo": "acme/shop", "branch": "feat/x", "head_sha": "0".repeat(40), "message": "m"
        });
        let more = more.as_object().unwrap().clone();
        call.as_object_mut().unwrap().extend(more);
        serde_json::from_value(call).unwrap()
    }

    fn code(error: Error) -> String {
        match error {
            Error::Remote { code, message, .. } => {
                assert!(message.ends_with("Nothing was written."), "{message}");
                code
            }
            other => panic!("{other}"),
        }
    }

    #[test]
    fn files_go_out_whole_and_in_base64() {
        let got = changes(&asked(json!({
            "files": [
                { "path": "a/ü.txt", "content": "Grüezi\n" },
                { "path": "b.png", "content": "iVBO\nRw==\n", "encoding": "base64" },
                { "path": ".github/x", "content": "" }
            ],
            "delete": ["old.txt"]
        })));
        assert_eq!(
            got.unwrap(),
            json!({
                "additions": [
                    { "path": "a/ü.txt", "contents": "R3LDvGV6aQo=" },
                    { "path": "b.png", "contents": "iVBORw==" },
                    { "path": ".github/x", "contents": "" }
                ],
                "deletions": [{ "path": "old.txt" }]
            })
        );
    }

    #[test]
    fn a_path_is_one_that_git_keeps() {
        for path in [
            "",
            "/",
            "/a",
            "a/",
            "a//b",
            ".",
            "..",
            "../a",
            "a/../b",
            "./a",
            "a/.",
            ".git",
            ".git/config",
            "a/.GIT/hooks/x",
            "a\0b",
        ] {
            let file = json!({ "files": [{ "path": path, "content": "" }] });
            assert_eq!(code(changes(&asked(file)).unwrap_err()), "invalid_path");
            let delete = json!({ "delete": [path] });
            assert_eq!(code(changes(&asked(delete)).unwrap_err()), "invalid_path");
        }
        for path in [
            ".gitignore",
            "a b/c",
            "...",
            ".github/workflows/ci.yml",
            "-x",
        ] {
            assert!(is_path(path), "{path}");
        }
    }

    #[test]
    fn a_call_that_says_too_little_or_too_much_is_refused() {
        let file = json!({ "path": "a", "content": "x" });
        for (more, wants) in [
            (json!({}), "no_changes"),
            (json!({ "files": [file, file] }), "invalid_path"),
            (json!({ "files": [file], "delete": ["a"] }), "invalid_path"),
            (json!({ "delete": ["a", "a"] }), "invalid_path"),
            (
                json!({ "files": [{ "path": "a", "content": "no base64!", "encoding": "base64" }] }),
                "invalid_content",
            ),
        ] {
            assert_eq!(code(changes(&asked(more)).unwrap_err()), wants);
        }
        for empty in ["", " \n"] {
            assert_eq!(code(message(empty).unwrap_err()), "no_message");
        }
    }

    #[test]
    fn a_call_that_is_read_wrong_repeats_nothing() {
        let long = "U0VDUkVU".repeat(200);
        for (name, given) in [
            ("files", json!(long)),
            ("files", json!([long])),
            (
                "files",
                json!([{ "path": "a", "content": "", "encoding": long }]),
            ),
            ("files", json!([{ "path": "a", "content": [long] }])),
            ("delete", json!(long)),
        ] {
            let mut call = json!({ "repo": "o/r", "branch": "b", "head_sha": "x", "message": "m" });
            call[name] = given;
            let refusal = serde_json::from_value::<CommitRequest>(call).unwrap_err();
            let refusal = refusal.to_string();
            assert!(!refusal.contains("U0VDUkVU"), "{refusal}");
            assert!(refusal.contains("files must be a list"), "{refusal}");
        }
        let path = json!({ "delete": [format!("/{long}")] });
        let Err(Error::Remote { message, .. }) = changes(&asked(path)) else {
            panic!("it was taken");
        };
        assert!(message.len() < 300, "{message}");
    }

    #[test]
    fn what_is_heard_of_a_call_is_short_and_has_no_content() {
        let file = json!({ "path": "U0VDUkVU", "content": "U0VDUkVU" });
        let call = asked(json!({ "files": [file], "delete": ["U0VDUkVU", "b"] }));
        assert_eq!(call.about(), "1 written, 2 deleted: feat/x");
        let long = json!({ "repo": "o/r", "branch": "b".repeat(5000) });
        let branch: BranchRequest = serde_json::from_value(long.clone()).unwrap();
        for about in [branch.about(), asked(long).about()] {
            assert_eq!(about.chars().count(), MAX_ARGS);
        }
    }

    #[test]
    fn the_first_line_is_the_headline() {
        for (text, headline, body) in [
            ("One", "One", ""),
            ("One\n\nTwo\nThree\n", "One", "Two\nThree"),
            ("One\r\n\r\nTwo", "One", "Two"),
        ] {
            let wants = json!({ "headline": headline, "body": body });
            assert_eq!(message(text).unwrap(), wants);
        }
    }

    /// As GitHub said them on 23 December 2026.
    #[test]
    fn what_only_github_sees_in_time_has_a_code() {
        let moved = "Expected branch to point to \"c5c9\" but it did not.  Pull and try again.";
        for (said, words, code) in [
            (moved, "Expected branch to point to", HEAD_MOVED),
            (
                "A ref named \"refs/heads/x\" already exists in the repository.",
                "already exists",
                "branch_exists",
            ),
        ] {
            let error = in_time(failure("github_error", said), words, code);
            assert!(matches!(error, Error::Remote { code: c, .. } if c == code));
            let other = in_time(failure("offline", "no such host"), words, code);
            assert!(matches!(other, Error::Remote { code: c, .. } if c == "offline"));
        }
    }
}
