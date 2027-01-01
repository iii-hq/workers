//! Writes that take more than one gh argv, and the small ones the native UI
//! adds: a review with comments on lines, dismissing a review, taking
//! auto-merge back, reverting, marking a file as viewed.

use std::time::Duration;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::lines;
use super::merge_message;
use super::pr::{MergeRequest, ReviewEvent, ReviewRequest};
use super::steps::unsent;
use super::{TextResponse, argv, push_bool, push_opt};
use crate::config::Config;
use crate::events::{MAX_ARGS, truncate};
use crate::reads::facts::text;
use crate::reads::gh::{Problem, Repo, classify, failure, graphql, push_host, rest, run};
use crate::reads::who;
use crate::repo;

pub const DISMISS_ID: &str = "github::pr::dismiss-review";
pub const DISMISS_DESC: &str = "Dismiss a review of a pull request: its approval, or its request for changes, no longer counts, and GitHub writes it in the conversation with `message`. Needs write access. Returns the review's URL.";

pub const DISABLE_AUTO_ID: &str = "github::pr::disable-auto-merge";
pub const DISABLE_AUTO_DESC: &str = "Take back auto-merge: GitHub no longer merges the pull request by itself when its requirements pass.";

pub const REVERT_ID: &str = "github::pr::revert";
pub const REVERT_DESC: &str = "Open a pull request that undoes a merged one. Nothing changes in the base branch until that one is merged. Returns its URL.";

pub const VIEWED_ID: &str = "github::pr::viewed";
pub const VIEWED_DESC: &str =
    "Mark a file of a pull request as viewed, or as not viewed, for the signed-in person alone.";

pub const READY_ID: &str = "github::pr::ready";
pub const READY_DESC: &str = "Take a pull request out of draft, and ask `reviewers` for a review in the same call; or make it a draft again, with `undo`. One that is out of draft already stays so, and who is named is asked all the same. When asking fails, the pull request is out of draft and `not_asked` says why: call again with the same `reviewers`. With auto-merge on, this can be the last thing it waits for: GitHub merges it then.";

/// The error of a write that was meant for a commit that is no longer the
/// newest.
pub(crate) const HEAD_MOVED: &str = "head_moved";

/// The error of a merge that was meant for another branch.
pub(crate) const BASE_MOVED: &str = "base_moved";

/// The commit a write is meant for, by its whole id. gh takes an empty one
/// for none and merges whatever is there.
pub(crate) fn whole_commit(field: &str, sha: Option<&str>) -> Result<Option<String>, Error> {
    let Some(sha) = sha else {
        return Ok(None);
    };
    if ![40, 64].contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(failure(
            "invalid_commit",
            format!(
                "`{field}` takes the whole id of a commit, 40 or 64 hexadecimal characters. Nothing was sent."
            ),
        ));
    }
    Ok(Some(sha.to_ascii_lowercase()))
}

/// One field of a pull request, through REST, which costs no points.
pub(crate) async fn of_pull(
    cfg: &Config,
    repo: &Repo,
    number: u64,
    field: &str,
) -> Result<String, Error> {
    let mut args = argv(["api", &repo.path(&format!("pulls/{number}")), "--jq", field]);
    push_host(&mut args, repo.host.as_deref());
    printed(cfg, &args, None).await
}

/// What a merge without the commit it is for is told: also which one is there
/// now, for whoever called without one until now.
pub(crate) async fn head_needed(cfg: &Config, r: &MergeRequest) -> Error {
    let repo = Repo::from(&r.repo);
    let now = match of_pull(cfg, &repo, r.number, ".head.sha").await {
        Ok(sha) => format!(
            " The newest commit of {}#{} is {sha}: look at it, then call again with it.",
            repo.full(),
            r.number,
        ),
        // Whatever kept the look from it says the next call too.
        Err(_) => String::new(),
    };
    failure(
        "head_needed",
        format!(
            "`head_sha` is missing, so nothing was merged. It is the commit you have read, `card.pr.head_sha` of github::item.{now}"
        ),
    )
}

/// How long GitHub gets to work out whether a pull request can go in.
const WORKED_OUT_WITHIN: Duration = Duration::from_secs(2);

/// Looks right before a merge, returning the pull request when the message
/// was read too. Stops the merge in two cases.
///
/// It goes into another branch than the one that was read: GitHub ties a merge
/// to a commit and has nothing like it for the branch, so what changes in
/// between, a moment, still goes in.
///
/// GitHub is still working out whether it can go in: asking again later helps.
pub(crate) async fn may_go_in(
    cfg: &Config,
    r: &MergeRequest,
    clean: bool,
) -> Result<Option<Value>, Error> {
    let waits = r.auto == Some(true);
    let repo = Repo::from(&r.repo);
    let path = repo.path(&format!("pulls/{}", r.number));
    let name = format!("{}#{}", repo.full(), r.number);
    let look = || async {
        if clean && let Some(pull) = merge_message::read(cfg, &repo, r).await {
            let unknown = pull["state"] == "OPEN" && pull["mergeStateStatus"] == "UNKNOWN";
            return Ok((text(&pull["baseRefName"]), unknown, Some(pull)));
        }
        if waits && r.base.is_none() {
            return Ok((String::new(), false, None));
        }
        let now = rest(cfg, repo.host.as_deref(), &path)
            .await
            .map_err(unsent)?;
        let unknown = now["state"] == "open" && now["mergeable_state"] == "unknown";
        Ok::<_, Error>((text(&now["base"]["ref"]), unknown, None))
    };
    let (mut base, mut unknown, mut pull) = look().await?;
    if !waits && unknown {
        tokio::time::sleep(WORKED_OUT_WITHIN).await;
        (base, unknown, pull) = look().await?;
    }
    if let Some(read) = r.base.as_deref().filter(|read| *read != base) {
        let why = format!("{name} goes into {base} now, not into {read}. Nothing was merged.");
        return Err(failure(BASE_MOVED, why));
    }
    if !waits && unknown {
        let why = format!(
            "GitHub is still working out whether {name} can go in. Nothing was merged: try again in a moment."
        );
        return Err(failure("merge_unknown", why));
    }
    Ok(pull)
}

/// A review of the commit that was read. GitHub takes an approval of an older
/// one and counts it as one of the pull request: here it stops instead. So does
/// one with lines that were read at an older commit, or before it went into
/// another branch.
pub(crate) async fn review(cfg: &Config, r: &ReviewRequest) -> Result<String, Error> {
    let repo = Repo::from(&r.repo);
    let comments = r.comments.as_deref().unwrap_or_default();
    let sent = lines::sent(comments)?;
    let mut read = lines::read_at(comments)?;
    let by_line = !read.is_empty();
    read.extend(whole_commit("commit_sha", r.commit_sha.as_deref())?);
    if !read.is_empty() && (by_line || !matches!(r.event, ReviewEvent::Comment)) {
        let pull = repo.path(&format!("pulls/{}", r.number));
        let now = rest(cfg, repo.host.as_deref(), &pull)
            .await
            .map_err(unsent)?;
        let (newest, base) = (text(&now["head"]["sha"]), text(&now["base"]["ref"]));
        if let Some(read) = read.iter().find(|read| **read != newest) {
            return Err(failure(
                HEAD_MOVED,
                format!(
                    "{}#{}: the newest commit is {}, not {read}. Nothing was sent.",
                    repo.full(),
                    r.number,
                    newest.get(..7).unwrap_or(&newest),
                ),
            ));
        }
        if lines::is_of_another(comments, &base) {
            let pull = format!("{}#{}", repo.full(), r.number);
            let why = format!(
                "{pull} goes into {base} now, and a line was read when it went into another branch. Nothing was sent."
            );
            return Err(failure(BASE_MOVED, why));
        }
    }
    let (args, stdin) = review_with_comments(
        &repo,
        r.number,
        r.event.as_event(),
        r.body.as_deref(),
        read.first().map(String::as_str),
        &sent,
    );
    printed(cfg, &args, Some(stdin)).await
}

/// A review with a commit or line comments, through REST: `gh pr review` has none. The
/// argv, and the JSON for its stdin. `comments`: as [`lines::sent`] gives them.
pub(crate) fn review_with_comments(
    repo: &Repo,
    number: u64,
    event: &str,
    body: Option<&str>,
    commit: Option<&str>,
    comments: &[Value],
) -> (Vec<String>, String) {
    let mut a = argv([
        "api",
        "-X",
        "POST",
        &repo.path(&format!("pulls/{number}/reviews")),
        "--input",
        "-",
        "--jq",
        ".html_url",
    ]);
    push_host(&mut a, repo.host.as_deref());
    let mut review = json!({ "event": event, "comments": comments });
    if let Some(body) = body {
        review["body"] = json!(body);
    }
    if let Some(commit) = commit {
        review["commit_id"] = json!(commit);
    }
    (a, review.to_string())
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DismissRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
    /// The review's id, as github::item gives it.
    pub review_id: u64,
    /// Why, for everybody to read.
    pub message: String,
}

pub fn dismiss_args(r: &DismissRequest) -> Vec<String> {
    let (host, owner, name) = r.repo.parts();
    let mut a = argv([
        "api",
        "-X",
        "PUT",
        &format!(
            "repos/{owner}/{name}/pulls/{}/reviews/{}/dismissals",
            r.number, r.review_id
        ),
        "-f",
        &format!("message={}", r.message),
        "--jq",
        ".html_url",
    ]);
    push_opt(&mut a, "--hostname", host);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DisableAutoRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
}

pub fn disable_auto_args(r: &DisableAutoRequest) -> Vec<String> {
    argv([
        "pr",
        "merge",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
        "--disable-auto",
    ])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RevertRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Number of the merged pull request.
    pub number: u64,
    /// Title of the new pull request (GitHub's default: Revert "…").
    pub title: Option<String>,
    /// Its body (markdown).
    pub body: Option<String>,
    /// Open it as a draft.
    pub draft: Option<bool>,
}

pub fn revert_args(r: &RevertRequest) -> Vec<String> {
    let mut a = argv([
        "pr",
        "revert",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
    ]);
    push_opt(&mut a, "--title", r.title.as_deref());
    push_opt(&mut a, "--body", r.body.as_deref());
    push_bool(&mut a, "--draft", r.draft);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ViewedRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
    /// The file, as github::pr::files names it.
    pub path: String,
    /// True for viewed, false for not viewed.
    pub viewed: bool,
}

pub(crate) const PULL_ID_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { id } }
}";

pub(crate) fn viewed_mutation(viewed: bool) -> String {
    let what = if viewed {
        "markFileAsViewed"
    } else {
        "unmarkFileAsViewed"
    };
    format!(
        "mutation($id: ID!, $path: String!) {{
  {what}(input: {{ pullRequestId: $id, path: $path }}) {{ clientMutationId }}
}}"
    )
}

/// Answers the path it marked.
pub(crate) async fn viewed(cfg: &Config, r: &ViewedRequest) -> Result<String, Error> {
    let repo = Repo::from(&r.repo);
    let host = repo.host.as_deref();
    let vars = json!({ "owner": repo.owner, "name": repo.name, "number": r.number });
    let found = graphql(cfg, host, PULL_ID_QUERY, vars)
        .await
        .map_err(unsent)?;
    let id = found.data["repository"]["pullRequest"]["id"]
        .as_str()
        .ok_or_else(|| {
            failure(
                "not_found",
                format!("{} has no pull request #{}", repo.full(), r.number),
            )
        })?;
    let vars = json!({ "id": id, "path": r.path });
    let done = graphql(cfg, host, &viewed_mutation(r.viewed), vars).await?;
    match done.problems.first() {
        Some(problem) => Err(failure("forbidden", problem.message.clone())),
        None => Ok(r.path.clone()),
    }
}

/// `gh api -X <method> <path>` with a JSON body, and the field it answers.
pub(crate) async fn send(
    cfg: &Config,
    repo: &Repo,
    (method, path): (&str, &str),
    body: &Value,
    field: &str,
) -> Result<String, Error> {
    let path = repo.path(path);
    let mut args = argv(["api", "-X", method, &path, "--input", "-", "--jq", field]);
    push_host(&mut args, repo.host.as_deref());
    printed(cfg, &args, Some(body.to_string())).await
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadyRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
    /// Make it a draft again instead. Nobody is asked then.
    pub undo: Option<bool>,
    /// Who to ask for a review once it is out of draft: logins, or
    /// `organization/team` for a team of the organization the repository is of.
    pub reviewers: Option<Vec<String>>,
}

/// `github::pr::ready` response.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReadyResponse {
    /// Whether it is a draft now.
    pub draft: bool,
    /// True when it was so before this call.
    pub unchanged: bool,
    /// Who was asked for a review.
    pub asked: Vec<String>,
    /// Why nobody was, when asking failed: the pull request is out of draft all
    /// the same.
    pub not_asked: Option<Problem>,
}

impl ReadyRequest {
    fn undoes(&self) -> bool {
        self.undo == Some(true)
    }

    pub(crate) fn about(&self) -> String {
        let mut said = format!("pr ready {}", self.number);
        if self.undoes() {
            said.push_str(" --undo");
        }
        for who in self.reviewers.iter().flatten() {
            said.push_str(&format!(" --add-reviewer {who}"));
        }
        truncate(&said, MAX_ARGS)
    }
}

pub(crate) fn ready_args(r: &ReadyRequest) -> Vec<String> {
    let mut a = argv([
        "pr",
        "ready",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
    ]);
    push_bool(&mut a, "--undo", r.undo);
    a
}

/// The argv that asks for reviews, and the JSON for its stdin. Through REST:
/// `gh pr edit` reads the whole pull request first, with its projects, which
/// takes a scope that nothing here needs.
pub(crate) fn ask_reviewers(
    repo: &Repo,
    number: u64,
    reviewers: &[String],
) -> (Vec<String>, String) {
    let path = repo.path(&format!("pulls/{number}/requested_reviewers"));
    let mut a = argv(["api", "-X", "POST", &path, "--input", "-"]);
    push_host(&mut a, repo.host.as_deref());
    let (teams, people): (Vec<&str>, Vec<&str>) = reviewers
        .iter()
        .map(String::as_str)
        .partition(|who| who.contains('/'));
    let teams: Vec<&str> = teams.iter().filter_map(|t| t.rsplit('/').next()).collect();
    let body = json!({ "reviewers": people, "team_reviewers": teams });
    (a, body.to_string())
}

/// Two writes, of one person: what became of each is said apart, never one
/// error for both.
pub(crate) async fn ready(cfg: &Config, r: &ReadyRequest) -> Result<ReadyResponse, Error> {
    let repo = Repo::from(&r.repo);
    let host = repo.host.as_deref();
    let reviewers = r.reviewers.as_deref().unwrap_or_default();
    let name = |who: &str| {
        let parts: Vec<&str> = who.split('/').collect();
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
        parts.len() <= 2
            && parts
                .iter()
                .all(|p| !p.is_empty() && !p.starts_with('.') && p.bytes().all(plain))
    };
    if let Some(who) = reviewers.iter().find(|who| !name(who)) {
        return Err(failure(
            "invalid_reviewer",
            format!("{who:?} is no login and no organization/team. Nothing was sent."),
        ));
    }
    // GitHub takes a team by its own name alone: another organization's would be
    // asked as the one here that is called the same.
    let far = |who: &str| {
        let of = who.split_once('/').map(|(of, _)| of);
        of.is_some_and(|of| !of.eq_ignore_ascii_case(&repo.owner))
    };
    if let Some(who) = reviewers.iter().find(|who| far(who)) {
        return Err(failure(
            "invalid_reviewer",
            format!(
                "{who:?} is no team of {}, whose repository it is. Nothing was sent.",
                repo.owner
            ),
        ));
    }
    if r.undoes() && !reviewers.is_empty() {
        return Err(failure(
            "invalid_reviewer",
            "Nobody is asked to review a draft: `undo` goes without `reviewers`. Nothing was sent.",
        ));
    }
    let account = who::account_now(cfg, host).await.map_err(unsent)?;
    let alone = account.alone(cfg);
    let out = run(&alone, &ready_args(r), None).await?;
    if out.exit_code != Some(0) {
        return Err(classify(&out));
    }
    let mut done = ReadyResponse {
        draft: r.undoes(),
        unchanged: TextResponse::of(&out).unchanged,
        asked: Vec::new(),
        not_asked: None,
    };
    if !reviewers.is_empty() {
        let (args, stdin) = ask_reviewers(&repo, r.number, reviewers);
        let asked = async {
            // Who signed in meanwhile asked for nothing.
            if who::account_now(cfg, host).await? != account {
                return Err(who::changed());
            }
            printed(&alone, &args, Some(stdin)).await
        };
        match asked.await {
            Ok(_) => done.asked = reviewers.to_vec(),
            Err(error) => done.not_asked = Some(Problem::of(&error)),
        }
    }
    Ok(done)
}

/// Run an argv with its stdin and answer what it printed.
pub(crate) async fn printed(
    cfg: &Config,
    args: &[String],
    stdin: Option<String>,
) -> Result<String, Error> {
    let out = run(cfg, args, stdin).await?;
    if out.exit_code != Some(0) {
        return Err(classify(&out));
    }
    Ok(out.stdout.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_is_named_whole() {
        assert_eq!(whole_commit("head_sha", None).unwrap(), None);
        for whole in ["9F2c1ab000".repeat(4), "0a".repeat(32)] {
            let read = whole_commit("head_sha", Some(&whole)).unwrap();
            assert_eq!(read, Some(whole.to_lowercase()));
        }
        let long = "a".repeat(41);
        let other = "g".repeat(40);
        for part in ["", " ", "9f2c1ab", "HEAD", &long, &other] {
            let Err(Error::Remote { code, message, .. }) = whole_commit("head_sha", Some(part))
            else {
                panic!("{part} was taken");
            };
            assert_eq!(code, "invalid_commit");
            assert!(message.contains("head_sha"), "{message}");
        }
    }

    #[test]
    fn a_review_with_comments_is_one_rest_call() {
        let comments: Vec<lines::LineComment> = serde_json::from_value(json!([
            { "path": "a.ts", "line": 14, "body": "Why?" },
            { "path": "b.ts", "line": 9, "start_line": 7, "side": "LEFT", "body": "Gone?" }
        ]))
        .unwrap();
        let comments = lines::sent(&comments).unwrap();
        let repo = Repo::from(&"acme/shop".parse().unwrap());
        let (args, stdin) =
            review_with_comments(&repo, 482, "COMMENT", None, Some("9f2c1ab"), &comments);
        assert_eq!(
            args[..4],
            ["api", "-X", "POST", "repos/acme/shop/pulls/482/reviews"]
        );
        let body: Value = serde_json::from_str(&stdin).unwrap();
        assert_eq!(
            body,
            json!({
                "event": "COMMENT", "commit_id": "9f2c1ab",
                "comments": [
                    { "path": "a.ts", "line": 14, "body": "Why?" },
                    { "path": "b.ts", "line": 9, "start_line": 7, "side": "LEFT", "body": "Gone?" }
                ]
            })
        );
    }

    #[test]
    fn dismiss_keeps_its_message_out_of_the_path() {
        let request = |repo: &str| {
            serde_json::from_value::<DismissRequest>(json!({
                "repo": repo, "number": 482, "review_id": 7, "message": "@me: not yet"
            }))
        };
        let a = dismiss_args(&request("acme/shop").unwrap());
        assert_eq!(a[3], "repos/acme/shop/pulls/482/reviews/7/dismissals");
        assert_eq!(a[4..6], ["-f", "message=@me: not yet"]);
        assert!(request("acme/shop/../x").is_err());
    }

    #[test]
    fn auto_merge_and_revert() {
        let r: DisableAutoRequest =
            serde_json::from_value(json!({ "repo": "o/r", "number": 7 })).unwrap();
        assert_eq!(
            disable_auto_args(&r),
            ["pr", "merge", "7", "-R", "o/r", "--disable-auto"]
        );
        let r: RevertRequest =
            serde_json::from_value(json!({ "repo": "o/r", "number": 7, "draft": true })).unwrap();
        assert_eq!(
            revert_args(&r),
            ["pr", "revert", "7", "-R", "o/r", "--draft"]
        );
        let mut r: ReadyRequest =
            serde_json::from_value(json!({ "repo": "o/r", "number": 7 })).unwrap();
        assert_eq!(ready_args(&r), ["pr", "ready", "7", "-R", "o/r"]);
        r.undo = Some(true);
        assert_eq!(ready_args(&r)[5..], ["--undo"]);
        assert_eq!(r.about(), "pr ready 7 --undo");
        let asked = ["mira", "o/web"].map(String::from);
        let (args, stdin) = ask_reviewers(&Repo::from(&r.repo), 7, &asked);
        assert_eq!(args[3], "repos/o/r/pulls/7/requested_reviewers");
        assert_eq!(
            serde_json::from_str::<Value>(&stdin).unwrap(),
            json!({ "reviewers": ["mira"], "team_reviewers": ["web"] })
        );
        assert!(viewed_mutation(true).contains(" markFileAsViewed"));
        assert!(viewed_mutation(false).contains("unmarkFileAsViewed"));
    }
}
