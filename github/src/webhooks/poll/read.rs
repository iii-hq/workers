//! One look at many pull requests and issues, in the shape of webhook deliveries.
//!
//! A look asks GitHub once for all of them. What changed since the look before
//! becomes the deliveries a webhook would have sent, so that
//! [`normalize`](crate::webhooks::normalize) and the notification policies
//! treat both alike.

use std::collections::BTreeSet;

use chrono::Utc;
use serde_json::{Map, Value, json};

use super::Thing;
use super::glance::{COUNTS, Stamp};
use super::issue::{ISSUE, IssueLook};
use super::remarks::{Remark, all_comments, remarks, remember};
use crate::config::Config;
use crate::items::format::Kind;
use crate::items::seen;
use crate::reads::gh::{Problem, Rate, graphql};
use crate::reads::{budget, limit};
use crate::webhooks::types::{Inbox, Snapshot, StopOn, Topic, Watch};
use crate::webhooks::{Failure, Result, normalize};

/// Pull requests in one request. GitHub gives a query ten seconds.
pub(super) const AT_ONCE: usize = 20;
/// As many whole ones cost no more than a glance at them, which is one point. Of
/// the checks alone that is a full request.
pub(super) const AS_A_GLANCE: usize = 5;
/// Pages of 100 checks read for one commit, as for the webhooks' baseline.
const CHECK_PAGES: usize = 5;
/// What `health` says of a pull request with more of them.
pub(super) const TOO_MANY_CHECKS: &str =
    "more than 500 checks: none of them is read, so a failed one is not told";

/// A run that waits for approval has no checks yet: only its suite shows it.
const WATCHED: &str = "fragment Watched on PullRequest {
  number title url state isDraft merged updatedAt headRefOid baseRefName mergeable mergeStateStatus
  autoMergeRequest { mergeMethod } isInMergeQueue mergeQueueEntry { position state }
  author { ...By }
  commits(last: 1) { nodes { commit { oid
    statusCheckRollup { state contexts(first: 100) { ...Counts ...Contexts } }
    checkSuites(last: 50) { nodes {
      status conclusion createdAt updatedAt workflowRun { databaseId runAttempt url event workflow { databaseId name } }
    } }
  } } }
}
fragment Contexts on StatusCheckRollupContextConnection {
  pageInfo { hasNextPage endCursor }
  nodes {
    __typename
    ... on CheckRun {
      databaseId name status conclusion startedAt completedAt url detailsUrl
      pendingDeploymentRequest { waitTimer currentUserCanApprove }
      checkSuite { app { databaseId } }
    }
    ... on StatusContext { context state targetUrl createdAt updatedAt }
  }
}";
const BY: &str = "fragment By on Actor { __typename login }";

/// The replies in a thread are reviews too, so the latest reviews hold every
/// new comment on the code.
const REMARKS: &str = "fragment Remarks on PullRequest {
  comments(last: 50, orderBy: { field: UPDATED_AT, direction: ASC }) { nodes {
    fullDatabaseId url body createdAt lastEditedAt author { ...By }
  } }
  reviews(last: 20) { nodes {
    fullDatabaseId url body state createdAt submittedAt lastEditedAt updatedAt author { ...By }
    comments(first: 50) { nodes {
      fullDatabaseId url body path line originalLine createdAt lastEditedAt author { ...By }
    } }
  } }
}";

/// The variables of a request for these things, and a field for each with these
/// parts of a pull request or an issue.
pub(super) fn fields(topics: &[Topic], pull_request: &str, issue: &str) -> (String, String) {
    let (mut vars, mut fields) = (Vec::new(), String::new());
    for (i, topic) in topics.iter().enumerate() {
        vars.push(format!("$o{i}: String!, $n{i}: String!, $p{i}: Int!"));
        let parts = match topic {
            Topic::PullRequest => pull_request,
            Topic::Issue => issue,
        };
        let field = field(*topic);
        fields.push_str(&format!(
            "  r{i}: repository(owner: $o{i}, name: $n{i}) {{ {field}(number: $p{i}) {{ {parts} }} }}\n"
        ));
    }
    (vars.join(", "), fields)
}

pub(super) fn field(topic: Topic) -> &'static str {
    match topic {
        Topic::PullRequest => "pullRequest",
        Topic::Issue => "issue",
    }
}

/// What those variables are.
pub(super) fn variables(things: &[Thing]) -> Value {
    let mut vars = Map::new();
    for (i, (_, repo, number)) in things.iter().enumerate() {
        let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
        vars.insert(format!("o{i}"), json!(owner));
        vars.insert(format!("n{i}"), json!(name));
        vars.insert(format!("p{i}"), json!(number));
    }
    Value::Object(vars)
}

/// The request for these things; without `remarks`, only the state of the pull
/// requests and their checks.
pub(crate) fn query(topics: &[Topic], remarks: bool) -> String {
    let also = if remarks { " ...Remarks" } else { "" };
    let (vars, fields) = fields(topics, &format!("...Watched{also}"), "...WatchedIssue");
    // GitHub refuses a fragment that nothing uses.
    let mut parts = Vec::new();
    if topics.contains(&Topic::PullRequest) {
        parts.extend([WATCHED, COUNTS]);
        if remarks {
            parts.push(REMARKS);
        }
    }
    let mut viewer = "";
    if topics.contains(&Topic::Issue) {
        parts.push(ISSUE);
        viewer = " viewer { login }";
    }
    parts.push(BY);
    format!(
        "query({vars}) {{\n  rateLimit {{ cost limit remaining resetAt }}{viewer}\n{fields}}}\n{}",
        parts.join("\n")
    )
}

/// A later page of one commit's checks.
pub(crate) fn more_checks_query() -> String {
    let contexts = WATCHED
        .split_once("fragment Contexts")
        .map_or("", |(_, rest)| rest);
    format!(
        "query($owner: String!, $name: String!, $oid: GitObjectID!, $after: String!) {{
  repository(owner: $owner, name: $name) {{ object(oid: $oid) {{ ... on Commit {{
    statusCheckRollup {{ contexts(first: 100, after: $after) {{ ...Contexts }} }}
  }} }} }}
}}
fragment Contexts{contexts}"
    )
}

/// One pull request, as this look found it.
pub(crate) struct Look {
    /// In the shape of `GET /repos/{owner}/{repo}/pulls/{number}`.
    pub pr: Value,
    pub draft: bool,
    /// The checks of the head commit by snapshot key, each with the event a
    /// webhook brings it in. `None`: this look could not tell.
    checks: Option<Vec<(String, &'static str, Value)>>,
    /// There are more of them than a look reads.
    pub too_many_checks: bool,
    /// Some of them were kept back from the login: GitHub has null in their place.
    pub unread_checks: bool,
    /// What the login may not read of it, as `health` says it.
    pub kept_back: Option<String>,
    /// Statuses that GitHub lists because they are required, and that have not
    /// reported.
    pub expected: Vec<String>,
    /// The checks its base branch requires. `None`: not asked for, or GitHub could
    /// not answer.
    pub required: Option<Vec<String>>,
    /// GitHub failed to say which are required this time: the next look asks again.
    pub asks_again: bool,
    /// `None`: not asked for.
    remarks: Option<Vec<Remark>>,
    /// The ids of all its comments, when this look can say so.
    comments: Option<BTreeSet<String>>,
    stamp: Stamp,
}

pub(crate) enum Found {
    PullRequest(Look),
    Issue(IssueLook),
}

impl Found {
    /// The ids of all comments there are, when this look can say so.
    pub fn comments(&self) -> Option<&BTreeSet<String>> {
        match self {
            Self::PullRequest(look) => look.comments.as_ref(),
            Self::Issue(look) => look.comments.as_ref(),
        }
    }
    /// How the thing of the ended watch `w` is now, when it is done: then the
    /// watch does not start again. `stop_on`: what the call asks for.
    pub fn done(&self, w: &mut Watch, stop_on: StopOn) -> Result<Option<Snapshot>> {
        match self {
            Self::PullRequest(look) => {
                let now = normalize::snapshot(&look.pr, &w.snapshot)?;
                Ok(normalize::done(&now, stop_on).then_some(now))
            }
            Self::Issue(look) => Ok(look.done(w, stop_on)),
        }
    }
}

impl Found {
    /// How it was, unless the next look has to read all of it again: as long as
    /// checks are kept back, nobody knows how they stand.
    pub(super) fn stamp(&self) -> Option<&Stamp> {
        match self {
            Self::PullRequest(look) => {
                let all = !look.asks_again && !look.unread_checks;
                all.then_some(&look.stamp)
            }
            Self::Issue(look) => Some(&look.stamp),
        }
    }
}

/// The code of one that is not read to its end, since the looks may ask for
/// nothing more now. It is looked at again as if this look had not been.
const LEFT: &str = "left_for_later";

pub(super) fn left_for_later() -> Problem {
    Problem {
        code: LEFT.into(),
        message: "The looks at GitHub wait".into(),
    }
}
pub(super) fn is_left(found: &std::result::Result<Found, Problem>) -> bool {
    matches!(found, Err(problem) if problem.code == LEFT)
}

/// The answer for each thing asked for, in order.
pub(crate) struct Looks {
    pub found: Vec<std::result::Result<Found, Problem>>,
    pub rate: Option<Rate>,
}

pub(super) async fn look(cfg: &Config, things: &[Thing], remarks: bool) -> Result<Looks> {
    let topics: Vec<_> = things.iter().map(|(topic, ..)| *topic).collect();
    let asked_at = Utc::now();
    let answer = graphql(cfg, None, &query(&topics, remarks), variables(things)).await;
    // Whoever used up the hour: until when is known afterwards.
    let answer = limit::noted(cfg, None, answer)
        .await
        .map_err(Failure::read)?;
    let mut found = Vec::new();
    for (i, (topic, repo, number)) in things.iter().enumerate() {
        let node = &answer.data[format!("r{i}")][field(*topic)];
        // One without a place can be about each of them.
        let about = |(at, _): &&(Option<usize>, Problem)| at.is_none_or(|at| at == i);
        let kept = answer.kept_back.iter().filter(about);
        let mut kept: Vec<Problem> = kept.map(|(_, problem)| problem.clone()).collect();
        if node.is_null() {
            let missing = answer.missing.iter().find(|(n, _)| *n == i);
            let problem = missing.map(|(_, problem)| problem.clone());
            found.push(Err(problem.or_else(|| kept.pop()).unwrap_or_else(|| {
                Problem {
                    code: "not_found".into(),
                    message: "GitHub shows no such pull request or issue".into(),
                }
            })));
            continue;
        }
        let kind = match topic {
            Topic::PullRequest => Kind::PullRequest,
            Topic::Issue => Kind::Issue,
        };
        seen::looked(repo, kind, *number, node, asked_at);
        found.push(match topic {
            Topic::PullRequest => match later_checks(cfg, repo, node, &mut kept).await? {
                Later::Left => Err(left_for_later()),
                Later::TooMany => Ok(Found::PullRequest(Look::read(node, None, &kept))),
                Later::All(rest) => Ok(Found::PullRequest(Look::read(node, Some(rest), &kept))),
            },
            Topic::Issue => {
                let me = &answer.data["viewer"]["login"];
                Ok(Found::Issue(IssueLook::read(node, me, &kept)))
            }
        });
    }
    Ok(Looks {
        found,
        rate: Rate::read(&answer.data),
    })
}

/// The checks after the first hundred.
enum Later {
    All(Vec<Value>),
    /// There are more than we read.
    TooMany,
    /// The looks may not ask for them now.
    Left,
}

/// What was kept back of them goes to `kept`.
async fn later_checks(
    cfg: &Config,
    repo: &str,
    node: &Value,
    kept: &mut Vec<Problem>,
) -> Result<Later> {
    let commit = &node["commits"]["nodes"][0]["commit"];
    let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
    let mut page = commit["statusCheckRollup"]["contexts"]["pageInfo"].clone();
    let mut rest = Vec::new();
    for _ in 1..CHECK_PAGES {
        if page["hasNextPage"] != true {
            break;
        }
        if !budget::may_ask(cfg, None).await {
            return Ok(Later::Left);
        }
        let vars = json!({ "owner": owner, "name": name, "oid": commit["oid"], "after": page["endCursor"] });
        let answer = graphql(cfg, None, &more_checks_query(), vars).await;
        let answer = limit::noted(cfg, None, answer)
            .await
            .map_err(Failure::read)?;
        let contexts = &answer.data["repository"]["object"]["statusCheckRollup"]["contexts"];
        rest.extend(nodes(contexts).cloned());
        page = contexts["pageInfo"].clone();
        kept.extend(answer.problems);
    }
    Ok(if page["hasNextPage"] == true {
        Later::TooMany
    } else {
        Later::All(rest)
    })
}

/// A part that GitHub kept back is silence otherwise: a token that may read
/// pull requests but not their checks sees none, and none that failed.
pub(super) fn said(kept: &[Problem]) -> Option<String> {
    let mut messages: Vec<&str> = kept.iter().map(|p| p.message.as_str()).collect();
    messages.sort_unstable();
    messages.dedup();
    let messages = messages.join("; ");
    (!messages.is_empty())
        .then(|| format!("GitHub kept a part back, which is not told: {messages}"))
}

pub(super) fn nodes(connection: &Value) -> impl Iterator<Item = &Value> {
    connection["nodes"].as_array().into_iter().flatten()
}
pub(super) fn lower(value: &Value) -> Option<String> {
    value.as_str().map(str::to_ascii_lowercase)
}
pub(super) fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}
/// GraphQL writes a large id as text.
pub(super) fn id(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}
/// The login as webhooks write it: GraphQL leaves out a bot's `[bot]`.
pub(super) fn user(author: &Value) -> Value {
    let login = author["login"].as_str().unwrap_or("ghost");
    if author["__typename"] == "Bot" && !login.ends_with("[bot]") {
        json!({ "login": format!("{login}[bot]") })
    } else {
        json!({ "login": login })
    }
}

impl Look {
    /// `later`: the checks after the first page, `None` when some are unread.
    fn read(node: &Value, later: Option<Vec<Value>>, kept: &[Problem]) -> Self {
        let state = if node["state"] == "OPEN" {
            "open"
        } else {
            "closed"
        };
        let head = &node["headRefOid"];
        let commit = &node["commits"]["nodes"][0]["commit"];
        let contexts = &commit["statusCheckRollup"]["contexts"];
        let too_many_checks = later.is_none();
        // All of them can be kept back too: no checks at all, and why.
        let no_rollup = commit["statusCheckRollup"].is_null() && !kept.is_empty();
        let unread_checks = no_rollup
            || nodes(contexts).any(Value::is_null)
            || later.iter().flatten().any(Value::is_null);
        let expected = nodes(contexts)
            .chain(later.iter().flatten())
            .filter(|c| c["state"] == "EXPECTED")
            .filter_map(|c| c["context"].as_str().map(str::to_owned))
            .collect();
        // Right after a push the newest commit can still be the one before.
        let checks = later.filter(|_| commit["oid"] == *head).map(|later| {
            nodes(contexts)
                .chain(&later)
                .filter_map(|c| check(c, head))
                .chain(nodes(&commit["checkSuites"]).filter_map(|s| workflow_run(s, head)))
                .collect()
        });
        Self {
            pr: json!({
                "number": node["number"],
                "title": node["title"],
                "html_url": node["url"],
                "state": state,
                "merged": node["merged"],
                "updated_at": node["updatedAt"],
                "mergeable": match node["mergeable"].as_str() {
                    Some("MERGEABLE") => Some(true),
                    Some("CONFLICTING") => Some(false),
                    _ => None,
                },
                "mergeable_state": lower(&node["mergeStateStatus"]),
                "head": { "sha": head },
                "base": { "ref": node["baseRefName"] },
                "user": user(&node["author"]),
            }),
            draft: node["isDraft"] == true,
            checks,
            too_many_checks,
            unread_checks,
            kept_back: said(kept),
            expected,
            required: None,
            asks_again: false,
            remarks: node.get("comments").map(|_| remarks(node)),
            comments: all_comments(node),
            stamp: Stamp::of(node),
        }
    }

    /// Whether a required check can be missing: GitHub blocks the merge, has not
    /// worked it out yet, or names another reason first.
    pub(super) fn may_lack_checks(&self) -> bool {
        let state = self.pr["mergeable_state"].as_str();
        matches!(
            state,
            Some("blocked" | "unknown" | "behind" | "draft" | "dirty")
        )
    }

    /// Whether it has every check of the newest commit that has reported.
    pub(super) fn has_all_checks(&self) -> bool {
        self.checks.is_some() && !self.unread_checks
    }

    /// The deliveries of the checks as they are. A check the snapshot already
    /// has this way is dropped by `normalize`.
    fn check_deliveries(&self, repo: &str) -> Vec<Inbox> {
        let checks = self.checks.iter().flatten();
        checks
            .map(|(key, event, body)| delivery(repo, event, key, body.clone()))
            .collect()
    }

    /// Everything that is news to `w`, as deliveries. On its first look only
    /// the checks, for the snapshot: what was there before is not news.
    pub(super) fn deliveries(&self, w: &Watch) -> Vec<Inbox> {
        let repo = &w.spec.repo;
        if w.progress.remarks_through.is_none() {
            return self.check_deliveries(repo);
        }
        let mut news = Vec::new();
        let (was, updated) = (&w.snapshot, string(&self.pr["updated_at"]));
        let mut changed = |action: &str| {
            let body =
                json!({ "action": action, "number": self.pr["number"], "pull_request": self.pr });
            let source = format!("pull_request:{action}:{updated}");
            news.push(delivery(repo, "pull_request", &source, body));
        };
        if was.head_sha.as_deref() != self.pr["head"]["sha"].as_str() {
            changed("synchronize");
        }
        if w.progress.draft != self.draft {
            changed(if self.draft {
                "converted_to_draft"
            } else {
                "ready_for_review"
            });
        }
        if was.state.as_deref() != self.pr["state"].as_str()
            || (self.pr["merged"] == true && !was.merged)
        {
            changed(if self.pr["state"] == "open" {
                "reopened"
            } else {
                "closed"
            });
        }
        news.extend(self.check_deliveries(repo));
        for r in self.remarks.iter().flatten() {
            if let Some(action) = r.news(&w.progress) {
                news.push(delivery(repo, r.event, &r.source(), r.body(action)));
            }
        }
        news
    }

    /// Keeps in `w` how far this look got, so that the next one, also after a
    /// restart, brings only what came later.
    pub(super) fn remember(&self, w: &mut Watch) {
        w.progress.draft = self.draft;
        // A check that ran again has a new id; the old one's result is over.
        if let Some(checks) = &self.checks
            && w.snapshot.head_sha.as_deref() == self.pr["head"]["sha"].as_str()
        {
            w.snapshot
                .ci
                .retain(|key, _| checks.iter().any(|(now, _, _)| now == key));
        }
        if let Some(remarks) = &self.remarks {
            remember(&mut w.progress, remarks);
        }
    }
}

pub(super) fn delivery(repo: &str, event: &str, source: &str, body: Value) -> Inbox {
    Inbox {
        repo: repo.into(),
        event: event.into(),
        delivery: format!("poll:{source}"),
        body,
    }
}

/// A check, as its key in the snapshot, its webhook event and that one's body.
fn check(context: &Value, head: &Value) -> Option<(String, &'static str, Value)> {
    if context["__typename"] == "StatusContext" {
        let name = context["context"].as_str()?;
        let state = match context["state"].as_str()? {
            "EXPECTED" => "pending".into(),
            state => state.to_ascii_lowercase(),
        };
        let at = context["updatedAt"]
            .as_str()
            .or_else(|| context["createdAt"].as_str());
        let body = json!({
            "sha": head, "context": name, "state": state,
            "target_url": context["targetUrl"], "updated_at": at,
        });
        return Some((format!("status:{name}"), "status", body));
    }
    let id = id(&context["databaseId"])?;
    let mut status = lower(&context["status"])?;
    // One that waits for a timer goes on by itself.
    let held = &context["pendingDeploymentRequest"];
    if status == "waiting" && held["currentUserCanApprove"] != true && held["waitTimer"] != 0 {
        status = "pending".into();
    }
    let action = if status == "completed" {
        "completed"
    } else {
        "created"
    };
    // A webhook has the address of the job, which names its run. Here `url`
    // leaves the run out, and two jobs of one name would be one.
    let details = &context["detailsUrl"];
    let of_a_job = details.as_str().is_some_and(|url| url.contains("/job/"));
    let url = if of_a_job { details } else { &context["url"] };
    let body = json!({ "action": action, "check_run": {
        "id": id, "name": context["name"], "head_sha": head, "status": status,
        "conclusion": lower(&context["conclusion"]), "html_url": url,
        "started_at": context["startedAt"], "completed_at": context["completedAt"],
        "app": { "id": context["checkSuite"]["app"]["databaseId"] },
    } });
    Some((format!("check_run:{id}"), "check_run", body))
}

/// The workflow run of a check suite. The suites of other apps have none, and
/// can stay queued for good.
fn workflow_run(suite: &Value, head: &Value) -> Option<(String, &'static str, Value)> {
    let run = &suite["workflowRun"];
    let id = id(&run["databaseId"])?;
    let status = lower(&suite["status"])?;
    let (action, at) = match status.as_str() {
        "completed" => ("completed", &suite["updatedAt"]),
        // It changes with every step of a running one, which is no news.
        "in_progress" => ("in_progress", &suite["createdAt"]),
        _ => ("requested", &suite["createdAt"]),
    };
    let body = json!({ "action": action, "workflow_run": {
        "id": id, "workflow_id": run["workflow"]["databaseId"], "name": run["workflow"]["name"],
        "head_sha": head, "status": status,
        "conclusion": lower(&suite["conclusion"]), "run_attempt": run["runAttempt"],
        "html_url": run["url"], "updated_at": at, "event": run["event"],
    } });
    Some((format!("workflow_run:{id}"), "workflow_run", body))
}
