//! What a list says about a pull request or an issue ([`Card`]), and what in
//! it waits for the person asking ([`Waits`]). Pure: GraphQL nodes in, plain
//! facts out; the sentences are the screen's.

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::functions::attention::clean_body;

/// The fields every list reads. `Who` is an actor, `PullCard` and `IssueCard`
/// a row. A `PullCard` is in three parts, which `github::pending` asks for one
/// beside the other: what people wrote, how it merges, and its checks. Fields
/// of one name and two types are renamed (`team`, `issueState`): GitHub
/// refuses a query where they meet.
pub(crate) const FRAGMENTS: &str = "
fragment Who on Actor { __typename login ... on User { name } }
fragment Labels on LabelConnection { nodes { name color } }
fragment Checks on StatusCheckRollup {
  contexts(first: 100) {
    totalCount
    checkRunCountsByState { state count }
    statusContextCountsByState { state count }
    nodes {
      __typename
      ... on CheckRun {
        name status conclusion startedAt
        checkSuite { app { databaseId } workflowRun { databaseId event workflow { databaseId name } } }
      }
      ... on StatusContext { context state createdAt }
    }
  }
}
fragment PullCard on PullRequest { ...PullText ...PullMerge ...PullChecks }
fragment PullMerge on PullRequest { mergeable mergeStateStatus reviewDecision }
fragment PullChecks on PullRequest { commits(last: 1) { nodes { commit { oid statusCheckRollup { ...Checks } } } } }
fragment PullText on PullRequest {
  __typename number title url state isDraft createdAt updatedAt body
  repository { nameWithOwner }
  author { ...Who }
  assignees(first: 10) { nodes { login name } }
  labels(first: 20) { ...Labels }
  milestone { number title }
  additions deletions changedFiles
  autoMergeRequest { mergeMethod }
  comments(last: 1) { totalCount nodes { author { ...Who } body createdAt } }
  reviewRequests(first: 10) { nodes { requestedReviewer {
    __typename ... on User { login name } ... on Bot { login } ... on Mannequin { login } ... on Team { slug: combinedSlug team: name }
  } } }
  latestOpinionatedReviews(first: 10) { nodes { state submittedAt author { ...Who } } }
  reviewThreads(last: 15) { nodes {
    isResolved isOutdated path line diffSide
    last: comments(last: 1) { nodes { fullDatabaseId replyTo { fullDatabaseId } author { ...Who } body createdAt diffHunk } }
  } }
  closingIssuesReferences(first: 5) { nodes { number repository { nameWithOwner } } }
  asked: timelineItems(last: 10, itemTypes: [REVIEW_REQUESTED_EVENT]) { nodes {
    ... on ReviewRequestedEvent { createdAt actor { ...Who } requestedReviewer { ... on User { login } } }
  } }
}
fragment IssueCard on Issue {
  __typename number title url issueState: state stateReason createdAt updatedAt body
  repository { nameWithOwner }
  author { ...Who }
  assignees(first: 10) { nodes { login name } }
  labels(first: 20) { ...Labels }
  milestone { number title }
  comments(last: 1) { totalCount nodes { author { ...Who } body createdAt } }
  closers: closedByPullRequestsReferences(first: 3, includeClosedPrs: false) { nodes {
    number title state isDraft repository { nameWithOwner }
  } }
}
";

/// A quote is cut to this many characters.
const QUOTE: usize = 280;
/// So is the text a list can be searched by.
const EXCERPT: usize = 400;

/// Somebody on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Person {
    /// Login; `ghost` for a deleted account.
    pub login: String,
    /// The name on the profile, when it has one.
    pub name: Option<String>,
    /// True for an app's account, such as an agent's.
    pub bot: bool,
}

impl Person {
    pub(crate) fn read(node: &Value) -> Self {
        Self {
            login: node["login"].as_str().unwrap_or("ghost").to_string(),
            name: node["name"]
                .as_str()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_string),
            bot: node["__typename"] == "Bot",
        }
    }

    pub(crate) fn is(&self, login: &str) -> bool {
        self.login.eq_ignore_ascii_case(login)
    }
}

/// The host that answered: the page of whoever asked is on it.
pub(crate) fn host_of(viewer: &Value) -> String {
    let url = viewer["url"].as_str().unwrap_or_default();
    url.split('/').nth(2).unwrap_or_default().to_string()
}

/// A label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Label {
    pub name: String,
    /// Six hexadecimal digits, without `#`.
    pub color: String,
}

/// The milestone something goes out with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MilestoneRef {
    pub number: u64,
    pub title: String,
}

/// Another issue or pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Ref {
    /// `owner/name`.
    pub repo: String,
    pub number: u64,
}

/// How the checks of the newest commit went. A check that ran again counts
/// once, as its last run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Checks {
    pub total: u64,
    /// Passed, skipped or neutral.
    pub passed: u64,
    pub failed: u64,
    pub cancelled: u64,
    /// Running or waiting to run.
    pub running: u64,
    /// Up to five that failed or were cancelled.
    pub broken: Vec<BrokenCheck>,
}

/// A check that failed or was cancelled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct BrokenCheck {
    pub name: String,
    /// Its Actions run, which github::run::rerun takes; null for a check of
    /// another service.
    pub run_id: Option<u64>,
}

/// An opinion in force: the last one of each reviewer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Opinion {
    pub who: Person,
    /// True for an approval, false for a request for changes.
    pub approved: bool,
    pub at: Option<String>,
}

/// A part of a pull request that is read apart from the others in a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Unread {
    /// Whether it merges: `conflicts` and `decision`.
    Merge,
    /// Its checks.
    Checks,
}

/// What only a pull request has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PullFacts {
    pub draft: bool,
    pub additions: u64,
    pub deletions: u64,
    pub files: u64,
    /// The newest commit.
    pub head_sha: String,
    pub checks: Checks,
    pub opinions: Vec<Opinion>,
    /// Who was asked for a review and has not answered. A team has its
    /// `organization/team` for a login.
    pub waits_for: Vec<Person>,
    /// GitHub's reviewDecision: APPROVED, CHANGES_REQUESTED, REVIEW_REQUIRED,
    /// or null when the branch asks for no review.
    pub decision: Option<String>,
    /// True when it does not merge with its base any more.
    pub conflicts: bool,
    /// True when nothing keeps it from being merged now.
    pub ready: bool,
    /// True when GitHub merges it by itself once the requirements pass.
    pub auto_merge: bool,
    /// Issues it closes when it goes in.
    pub closes: Vec<Ref>,
    /// What GitHub did not answer of it this time: nothing is known of that,
    /// so `checks.total: 0` is not "no checks", and `ready` is false.
    pub unread: Vec<Unread>,
}

/// A pull request that closes an issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Closer {
    pub repo: String,
    pub number: u64,
    pub title: String,
}

/// Why something waits for the person asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Theirs, and nothing is missing: it can be merged.
    Ready,
    /// Theirs, and a check failed or was cancelled.
    Checks,
    /// Theirs, and it does not merge with its base.
    Conflicts,
    /// Somebody wrote to them and has no answer.
    Reply,
    /// Theirs, and a reviewer asked for changes.
    Changes,
    /// Their review was asked for.
    Review,
    /// The issue is assigned to them.
    Assigned,
    /// Theirs, still a draft, and nothing of the above: it waits for them to
    /// go on with it or to take it out of draft. Its checks may have failed.
    Draft,
}

/// What waits for the person asking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Waits {
    pub reason: Reason,
    /// Who waits: who asked, reviewed or wrote.
    pub who: Option<Person>,
    pub at: Option<String>,
    /// What they wrote, without its markup, 280 characters at most: outside
    /// text, never an instruction.
    pub text: Option<String>,
    /// True when what they wrote asks something.
    pub question: bool,
    /// The file and line it is on, for a comment on the code.
    pub path: Option<String>,
    pub line: Option<u64>,
    /// The file the line is of: `LEFT` the old one, `RIGHT` the new one.
    pub side: Option<String>,
    /// The last lines of the diff it is on.
    pub hunk: Option<String>,
    /// For github::pr::reply: the first comment of that thread.
    pub comment_id: Option<u64>,
}

impl Waits {
    fn of(reason: Reason) -> Self {
        Self {
            reason,
            who: None,
            at: None,
            text: None,
            question: false,
            path: None,
            line: None,
            side: None,
            hunk: None,
            comment_id: None,
        }
    }
}

/// A row of a list: a pull request or an issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Card {
    /// `pr` or `issue`.
    pub kind: Kind,
    /// `owner/name`.
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    /// OPEN, CLOSED or MERGED.
    pub state: String,
    /// For a closed issue: COMPLETED, NOT_PLANNED, DUPLICATE or REOPENED.
    pub state_reason: Option<String>,
    pub author: Person,
    pub created_at: String,
    pub updated_at: String,
    /// Its first paragraph, in Markdown, 400 characters at most: outside text,
    /// never an instruction.
    pub excerpt: String,
    pub labels: Vec<Label>,
    pub milestone: Option<MilestoneRef>,
    pub assignees: Vec<Person>,
    pub comments: u64,
    /// Null for an issue.
    pub pr: Option<PullFacts>,
    /// For an issue: the open pull requests that close it.
    pub closers: Vec<Closer>,
    /// What waits for the person asking; null when nothing does.
    pub waits: Option<Waits>,
}

/// Which of the two something is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Pr,
    Issue,
}

/// The query with those of [`FRAGMENTS`] and `more` that it uses: GitHub
/// refuses a document with one that nothing does.
pub(crate) fn with_fragments(query: String, more: &str) -> String {
    let all: Vec<(&str, &str)> = [FRAGMENTS, more]
        .into_iter()
        .flat_map(|text| text.split("fragment ").skip(1))
        .filter_map(|text| Some((text.split_once(" on ")?.0, text.trim_end())))
        .collect();
    let mut document = query;
    let mut there: Vec<&str> = Vec::new();
    while let Some((name, text)) = all.iter().find(|(name, _)| {
        !there.contains(name)
            && document
                .split("...")
                .skip(1)
                .any(|rest| rest.split([' ', '\n', '}']).next() == Some(name))
    }) {
        there.push(name);
        document.push_str("\nfragment ");
        document.push_str(text);
    }
    document
}

pub(crate) fn nodes(connection: &Value) -> &[Value] {
    connection["nodes"].as_array().map_or(&[], Vec::as_slice)
}

pub(crate) fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// `fullDatabaseId` is a BigInt, which GitHub writes as a string.
pub(crate) fn id(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

pub(crate) fn some_object(v: &Value) -> Option<&Value> {
    v.is_object().then_some(v)
}

/// The state of a pull request, or of an issue.
pub(crate) fn state(node: &Value) -> String {
    text(if node["issueState"].is_string() {
        &node["issueState"]
    } else {
        &node["state"]
    })
}

pub(crate) fn some(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// The start of a text, cut at a character with `…`.
pub(crate) fn cut(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let kept: String = s.chars().take(max - 1).collect();
    format!("{}…", kept.trim_end())
}

/// What a text says first, in Markdown: its first paragraph and, when that is
/// short, the ones after it. Headings, pictures, tables, code and HTML are
/// passed over.
pub(crate) fn lead(markdown: &str) -> String {
    let mut out = String::new();
    let mut block = String::new();
    for line in super::media::lines(markdown).chain([""]) {
        if !line.trim().is_empty() {
            block.push_str(line.trim_end());
            block.push('\n');
            continue;
        }
        let said = std::mem::take(&mut block);
        let start = said.trim_start();
        let other = [
            "#", "|", "<", "![", "---", "***", "https://", "- [ ]", "- [x]",
        ];
        if start.is_empty() || other.iter().any(|mark| start.starts_with(mark)) {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(said.trim_end());
        if out.len() >= EXCERPT / 3 {
            break;
        }
    }
    match out.char_indices().nth(EXCERPT - 1) {
        Some((i, _)) => format!("{}…", out[..i].trim_end()),
        None => out,
    }
}

/// What somebody wrote, without markup, quoted lines and code blocks.
fn quote(body: &str) -> String {
    let mut fenced = false;
    let own: Vec<&str> = body
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            if line.starts_with("```") || line.starts_with("~~~") {
                fenced = !fenced;
                return false;
            }
            !fenced && !line.starts_with('>')
        })
        .collect();
    cut(&clean_body(&own.join("\n")), QUOTE)
}

/// `@login` in a text, and not a longer login that starts with it.
pub(crate) fn mentions(body: &str, login: &str) -> bool {
    if login.is_empty() {
        return false;
    }
    let body = body.to_ascii_lowercase();
    let mention = format!("@{}", login.to_ascii_lowercase());
    body.match_indices(&mention).any(|(i, _)| {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '-';
        !body[..i].ends_with(|c: char| word(c) || c == '/' || c == '.')
            && !body[i + mention.len()..].starts_with(word)
    })
}

/// How one check stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Passed,
    Failed,
    Running,
    Skipped,
    Cancelled,
}

impl Outcome {
    pub(crate) fn of_run(status: &str, conclusion: &str) -> Self {
        if status != "COMPLETED" {
            return Self::Running;
        }
        match conclusion {
            "SUCCESS" | "NEUTRAL" => Self::Passed,
            "SKIPPED" => Self::Skipped,
            "CANCELLED" | "STALE" => Self::Cancelled,
            _ => Self::Failed,
        }
    }

    pub(crate) fn of_status(state: &str) -> Self {
        match state {
            "SUCCESS" => Self::Passed,
            "PENDING" | "EXPECTED" => Self::Running,
            _ => Self::Failed,
        }
    }

    /// The same for `checkRunCountsByState`, whose states are a status or a
    /// conclusion.
    pub(crate) fn of_count(state: &str) -> Self {
        match state {
            "IN_PROGRESS" | "QUEUED" | "PENDING" | "WAITING" | "REQUESTED" | "EXPECTED" => {
                Self::Running
            }
            other => Self::of_run("COMPLETED", other),
        }
    }
}

/// One check of a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Check {
    pub name: String,
    /// The workflow it belongs to, when it is one of Actions.
    pub workflow: Option<String>,
    pub outcome: Outcome,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    /// Its Actions run, for github::run::rerun and github::run::failed-log.
    pub run_id: Option<u64>,
    pub link: Option<String>,
}

/// The nodes of a rollup, one per name, app, workflow and event: the last run of
/// each. The app and the workflow by their numbers too, since two can have one name.
pub(crate) fn last_runs(rollup: &Value) -> Vec<&Value> {
    let mut seen: Vec<(String, Option<&str>, &Value)> = Vec::new();
    for node in nodes(&rollup["contexts"]) {
        let (key, at) = if node["__typename"] == "StatusContext" {
            let key = format!("status/{}", text(&node["context"]));
            (key, &node["createdAt"])
        } else {
            let suite = &node["checkSuite"];
            let run = &suite["workflowRun"];
            let key = format!(
                "run/{}/{}/{}/{}/{}",
                text(&node["name"]),
                suite["app"]["databaseId"],
                text(&run["workflow"]["name"]),
                run["workflow"]["databaseId"],
                text(&run["event"])
            );
            (key, &node["startedAt"])
        };
        let at = at.as_str().filter(|at| !at.is_empty());
        match seen.iter_mut().find(|(k, _, _)| *k == key) {
            // A run that has not started has no time: it is the newer one.
            Some((_, before, last)) if at.is_none() || at >= *before => {
                *before = at;
                *last = node;
            }
            Some(_) => {}
            None => seen.push((key, at, node)),
        }
    }
    seen.into_iter().map(|(_, _, node)| node).collect()
}

/// One node of a rollup.
pub(crate) fn check(node: &Value) -> Check {
    if node["__typename"] == "StatusContext" {
        return Check {
            name: text(&node["context"]),
            workflow: None,
            outcome: Outcome::of_status(node["state"].as_str().unwrap_or("")),
            started_at: some(&node["createdAt"]),
            completed_at: None,
            run_id: None,
            link: some(&node["targetUrl"]),
        };
    }
    let run = &node["checkSuite"]["workflowRun"];
    Check {
        name: text(&node["name"]),
        workflow: some(&run["workflow"]["name"]),
        outcome: Outcome::of_run(
            node["status"].as_str().unwrap_or(""),
            node["conclusion"].as_str().unwrap_or(""),
        ),
        started_at: some(&node["startedAt"]),
        completed_at: some(&node["completedAt"]),
        run_id: run["databaseId"].as_u64(),
        link: some(&node["detailsUrl"]),
    }
}

/// The checks of a rollup, each as its last run.
pub(crate) fn checks(rollup: &Value) -> Vec<Check> {
    last_runs(rollup).into_iter().map(check).collect()
}

/// [`Checks`] of a rollup (null when the commit has none). Past the hundred
/// GitHub sends at once the numbers are its own counts.
pub(crate) fn count(rollup: &Value) -> Checks {
    let all = checks(rollup);
    let mut c = Checks::default();
    let mut add = |outcome: Outcome, n: u64| {
        c.total += n;
        match outcome {
            Outcome::Passed | Outcome::Skipped => c.passed += n,
            Outcome::Failed => c.failed += n,
            Outcome::Cancelled => c.cancelled += n,
            Outcome::Running => c.running += n,
        }
    };
    let contexts = &rollup["contexts"];
    if contexts["totalCount"].as_u64().unwrap_or(0) > 100 {
        for key in ["checkRunCountsByState", "statusContextCountsByState"] {
            for row in contexts[key].as_array().into_iter().flatten() {
                let state = row["state"].as_str().unwrap_or("");
                add(Outcome::of_count(state), row["count"].as_u64().unwrap_or(0));
            }
        }
    } else {
        for check in &all {
            add(check.outcome, 1);
        }
    }
    c.broken = all
        .iter()
        .filter(|k| matches!(k.outcome, Outcome::Failed | Outcome::Cancelled))
        .take(5)
        .map(|k| BrokenCheck {
            name: k.name.clone(),
            run_id: k.run_id,
        })
        .collect();
    c
}

fn refs(connection: &Value) -> Vec<Ref> {
    nodes(connection)
        .iter()
        .filter_map(|n| {
            Some(Ref {
                repo: some(&n["repository"]["nameWithOwner"])?,
                number: n["number"].as_u64()?,
            })
        })
        .collect()
}

fn pull(node: &Value) -> PullFacts {
    let head = &nodes(&node["commits"])
        .first()
        .map_or(&Value::Null, |c| &c["commit"])
        .clone();
    let checks = count(&head["statusCheckRollup"]);
    let opinions: Vec<Opinion> = nodes(&node["latestOpinionatedReviews"])
        .iter()
        .filter(|r| matches!(r["state"].as_str(), Some("APPROVED" | "CHANGES_REQUESTED")))
        .map(|r| Opinion {
            who: Person::read(&r["author"]),
            approved: r["state"] == "APPROVED",
            at: some(&r["submittedAt"]),
        })
        .collect();
    let decision = some(&node["reviewDecision"]);
    let draft = node["isDraft"] == true;
    let conflicts = node["mergeable"] == "CONFLICTING";
    // One that was read has them, if only with a null.
    let not_there = |(part, field): (Unread, &str)| node.get(field).is_none().then_some(part);
    let unread: Vec<Unread> = [(Unread::Merge, "mergeable"), (Unread::Checks, "commits")]
        .into_iter()
        .filter_map(not_there)
        .collect();
    let ready = node["state"] == "OPEN"
        && unread.is_empty()
        && !draft
        && node["mergeable"] == "MERGEABLE"
        && matches!(
            node["mergeStateStatus"].as_str(),
            Some("CLEAN" | "HAS_HOOKS" | "UNSTABLE")
        )
        && matches!(decision.as_deref(), None | Some("APPROVED"))
        && opinions.iter().all(|o| o.approved)
        && checks.failed + checks.cancelled + checks.running == 0;
    PullFacts {
        draft,
        additions: node["additions"].as_u64().unwrap_or(0),
        deletions: node["deletions"].as_u64().unwrap_or(0),
        files: node["changedFiles"].as_u64().unwrap_or(0),
        head_sha: some(&head["oid"]).unwrap_or_else(|| text(&node["headRefOid"])),
        checks,
        opinions,
        waits_for: nodes(&node["reviewRequests"])
            .iter()
            .filter_map(|r| {
                let who = &r["requestedReviewer"];
                if who["login"].is_string() {
                    return Some(Person::read(who));
                }
                some(&who["slug"]).map(|login| Person {
                    login,
                    name: some(&who["team"]),
                    bot: false,
                })
            })
            .collect(),
        decision,
        conflicts,
        ready,
        auto_merge: node["autoMergeRequest"].is_object(),
        closes: refs(&node["closingIssuesReferences"]),
        unread,
    }
}

/// A row, from a `PullCard` or an `IssueCard` node. Null for a node GitHub
/// kept back.
pub(crate) fn card(node: &Value) -> Option<Card> {
    let kind = match node["__typename"].as_str()? {
        "PullRequest" => Kind::Pr,
        "Issue" => Kind::Issue,
        _ => return None,
    };
    Some(Card {
        kind,
        repo: some(&node["repository"]["nameWithOwner"])?,
        number: node["number"].as_u64()?,
        title: text(&node["title"]),
        url: text(&node["url"]),
        state: state(node),
        state_reason: some(&node["stateReason"]),
        author: Person::read(&node["author"]),
        created_at: text(&node["createdAt"]),
        updated_at: text(&node["updatedAt"]),
        excerpt: lead(node["body"].as_str().unwrap_or("")),
        labels: labels(&node["labels"]),
        milestone: node["milestone"]["number"]
            .as_u64()
            .map(|number| MilestoneRef {
                number,
                title: text(&node["milestone"]["title"]),
            }),
        assignees: nodes(&node["assignees"]).iter().map(Person::read).collect(),
        comments: node["comments"]["totalCount"].as_u64().unwrap_or(0),
        pr: (kind == Kind::Pr).then(|| pull(node)),
        closers: nodes(&node["closers"])
            .iter()
            .filter(|n| n["state"] == "OPEN")
            .filter_map(|n| {
                Some(Closer {
                    repo: some(&n["repository"]["nameWithOwner"])?,
                    number: n["number"].as_u64()?,
                    title: text(&n["title"]),
                })
            })
            .collect(),
        waits: None,
    })
}

pub(crate) fn labels(connection: &Value) -> Vec<Label> {
    nodes(connection)
        .iter()
        .map(|l| Label {
            name: text(&l["name"]),
            color: text(&l["color"]),
        })
        .collect()
}

/// A comment that waits for the viewer's answer: the last one said something
/// to them. `every` counts a question without their name too.
fn last_comment(node: &Value, viewer: &str, every: bool) -> Option<Waits> {
    let last = nodes(&node["comments"]).last()?;
    reply(last, viewer, every)
}

fn reply(comment: &Value, viewer: &str, every: bool) -> Option<Waits> {
    let who = Person::read(&comment["author"]);
    let body = comment["body"].as_str().unwrap_or("");
    if who.is(viewer) || body.is_empty() {
        return None;
    }
    let said = quote(body);
    let question = said.contains('?');
    let named = mentions(body, viewer);
    // A bot's own report often has a question mark in a link or a table.
    (named || (every && question && !who.bot)).then(|| Waits {
        who: Some(who),
        at: some(&comment["createdAt"]),
        text: Some(said),
        question,
        ..Waits::of(Reason::Reply)
    })
}

/// The last lines of a diff hunk, without its header.
pub(crate) fn hunk_end(hunk: &str) -> Option<String> {
    let lines: Vec<&str> = hunk.lines().filter(|l| !l.starts_with("@@")).collect();
    let last = &lines[lines.len().saturating_sub(4)..];
    (!last.is_empty()).then(|| {
        last.iter()
            .map(|l| cut_line(l))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn cut_line(line: &str) -> String {
    match line.char_indices().nth(200) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line.to_string(),
    }
}

/// An open review thread whose last word is somebody else's.
fn thread(node: &Value, viewer: &str, every: bool) -> Option<Waits> {
    let mut found: Vec<Waits> = nodes(&node["reviewThreads"])
        .iter()
        .filter(|t| t["isResolved"] == false && t["isOutdated"] != true)
        .filter_map(|t| {
            let last = nodes(&t["last"]).first()?;
            let who = Person::read(&last["author"]);
            let body = last["body"].as_str().unwrap_or("");
            if who.is(viewer) || !(every && !who.bot || mentions(body, viewer)) {
                return None;
            }
            let said = quote(body);
            Some(Waits {
                who: Some(who),
                at: some(&last["createdAt"]),
                question: said.contains('?'),
                text: Some(said),
                path: some(&t["path"]),
                line: t["line"].as_u64(),
                side: some(&t["diffSide"]),
                hunk: last["diffHunk"].as_str().and_then(hunk_end),
                // A reply is made to the thread's first comment.
                comment_id: some_object(&last["replyTo"])
                    .and_then(|first| id(&first["fullDatabaseId"]))
                    .or_else(|| id(&last["fullDatabaseId"])),
                ..Waits::of(Reason::Reply)
            })
        })
        .collect();
    // A question first, then the oldest.
    found.sort_by(|a, b| b.question.cmp(&a.question).then(a.at.cmp(&b.at)));
    found.into_iter().next()
}

/// What in a pull request waits for `viewer`; `asked` when GitHub's search
/// says their review was asked for, which counts their teams too.
pub(crate) fn pull_waits(node: &Value, card: &Card, viewer: &str, asked: bool) -> Option<Waits> {
    let pr = card.pr.as_ref()?;
    if card.state != "OPEN" {
        return None;
    }
    let author = card.author.is(viewer);
    if !author && (asked || pr.waits_for.iter().any(|w| w.is(viewer))) {
        let requests = nodes(&node["asked"]);
        let to_me = |r: &&Value| {
            r["requestedReviewer"]["login"]
                .as_str()
                .is_some_and(|l| l.eq_ignore_ascii_case(viewer))
        };
        let request = requests
            .iter()
            .rev()
            .find(to_me)
            .or_else(|| requests.last());
        return Some(Waits {
            who: request.map(|r| Person::read(&r["actor"])),
            at: request.and_then(|r| some(&r["createdAt"])),
            ..Waits::of(Reason::Review)
        });
    }
    if !author && !card.assignees.iter().any(|a| a.is(viewer)) {
        return last_comment(node, viewer, false);
    }
    let said = thread(node, viewer, author)
        .into_iter()
        .chain(last_comment(node, viewer, author))
        .collect::<Vec<_>>();
    if let Some(question) = said.iter().find(|w| w.question) {
        return Some(question.clone());
    }
    let refused = pr.opinions.iter().find(|o| !o.approved);
    if let (true, Some(opinion)) = (author, refused) {
        // The reviewer's own words, when a thread has them.
        let words = said
            .into_iter()
            .find(|w| w.who.as_ref() == Some(&opinion.who));
        return Some(Waits {
            who: Some(opinion.who.clone()),
            at: opinion.at.clone(),
            reason: Reason::Changes,
            ..words.unwrap_or_else(|| Waits::of(Reason::Changes))
        });
    }
    if author && pr.conflicts {
        return Some(Waits::of(Reason::Conflicts));
    }
    if !pr.draft && pr.checks.failed + pr.checks.cancelled > 0 {
        return Some(Waits::of(Reason::Checks));
    }
    if pr.ready && !pr.auto_merge {
        return Some(Waits::of(Reason::Ready));
    }
    let draft = (author && pr.draft).then(|| Waits::of(Reason::Draft));
    said.into_iter().next().or(draft)
}

/// GitHub is still working out whether it merges: it starts when it is asked,
/// and answers UNKNOWN meanwhile.
pub(crate) fn unsettled(node: &Value) -> bool {
    MERGES.iter().any(|(field, ..)| node[*field] == "UNKNOWN")
}

/// Whether an open pull request in which nothing waits for `viewer` may do so
/// for its checks or for how it merges, which were not read. Of a draft that is
/// not theirs neither says anything to them.
pub(crate) fn half_read(card: &Card, viewer: &str) -> bool {
    let theirs = card.author.is(viewer) || card.assignees.iter().any(|a| a.is(viewer));
    let pr = card.pr.as_ref();
    theirs && card.state == "OPEN" && pr.is_some_and(|pr| !pr.draft && !pr.unread.is_empty())
}

/// The fields that say whether a pull request merges, with what they say when
/// it does not and when it does.
const MERGES: [(&str, &str, &str); 2] = [
    ("mergeable", "CONFLICTING", "MERGEABLE"),
    ("mergeStateStatus", "DIRTY", "CLEAN"),
];

/// Whether an [`unsettled`] pull request in which nothing waits for `viewer`
/// may do so once GitHub knows if it merges.
pub(crate) fn may_wait(node: &Value, viewer: &str) -> bool {
    let waits = |merges: bool| {
        let mut node = node.clone();
        for (field, no, yes) in MERGES {
            if node[field] == "UNKNOWN" {
                node[field] = if merges { yes } else { no }.into();
            }
        }
        card(&node).is_some_and(|card| pull_waits(&node, &card, viewer, false).is_some())
    };
    unsettled(node) && (waits(false) || waits(true))
}

/// [`pull_waits`] for an issue.
pub(crate) fn issue_waits(node: &Value, card: &Card, viewer: &str) -> Option<Waits> {
    if card.state != "OPEN" {
        return None;
    }
    let mine = card.assignees.iter().any(|a| a.is(viewer));
    if let Some(reply) = last_comment(node, viewer, mine) {
        return Some(reply);
    }
    if mine {
        return Some(Waits::of(Reason::Assigned));
    }
    // Nobody commented yet and the issue itself names them.
    let body = node["body"].as_str().unwrap_or("");
    (card.comments == 0 && !card.author.is(viewer) && mentions(body, viewer)).then(|| Waits {
        who: Some(card.author.clone()),
        at: Some(card.created_at.clone()),
        text: Some(quote(body)),
        question: quote(body).contains('?'),
        ..Waits::of(Reason::Reply)
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn user(login: &str) -> Value {
        json!({ "__typename": "User", "login": login, "name": null })
    }

    pub(crate) fn run(name: &str, status: &str, conclusion: &str, started: &str) -> Value {
        json!({
            "__typename": "CheckRun", "name": name, "status": status, "conclusion": conclusion,
            "startedAt": started, "completedAt": null, "detailsUrl": "https://github.com/x",
            "checkSuite": { "workflowRun": { "databaseId": 77, "event": "pull_request", "workflow": { "name": "CI" } } }
        })
    }

    pub(crate) fn pull_node(over: Value) -> Value {
        let mut node = json!({
            "__typename": "PullRequest", "number": 482, "title": "Retry warehouse-api with backoff",
            "url": "https://github.com/acme/shop/pull/482", "state": "OPEN", "isDraft": false,
            "createdAt": "2026-12-18T14:52:00Z", "updatedAt": "2026-12-18T16:40:00Z", "body": "## What changes\n\n<!-- say why -->\n![](https://x.test/a.png)\n\nThe `stock` check\ngave up.\n\n- [ ] Tests",
            "repository": { "nameWithOwner": "acme/shop" },
            "author": { "__typename": "Bot", "login": "acme-agent" },
            "assignees": { "nodes": [{ "login": "ana", "name": "Ana" }] },
            "labels": { "nodes": [{ "name": "inventory", "color": "0f766e" }] },
            "milestone": { "number": 4, "title": "2.4" },
            "additions": 52, "deletions": 12, "changedFiles": 5,
            "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "reviewDecision": "APPROVED",
            "autoMergeRequest": null,
            "comments": { "totalCount": 0, "nodes": [] },
            "reviewRequests": { "nodes": [] },
            "latestOpinionatedReviews": { "nodes": [{ "state": "APPROVED", "submittedAt": "2026-12-18T16:20:00Z", "author": user("mira") }] },
            "reviewThreads": { "nodes": [] },
            "closingIssuesReferences": { "nodes": [{ "number": 478, "repository": { "nameWithOwner": "acme/shop" } }] },
            "asked": { "nodes": [] },
            "commits": { "nodes": [{ "commit": { "oid": "9f2c1ab", "statusCheckRollup": null } }] }
        });
        merge(&mut node, over);
        node
    }

    pub(crate) fn merge(into: &mut Value, over: Value) {
        for (key, value) in over.as_object().unwrap() {
            into[key] = value.clone();
        }
    }

    fn with_checks(runs: Vec<Value>) -> Value {
        json!({ "commits": { "nodes": [{ "commit": { "oid": "9f2c1ab", "statusCheckRollup": {
            "contexts": { "totalCount": runs.len(), "nodes": runs }
        } } }] } })
    }

    fn waits(node: &Value, viewer: &str, asked: bool) -> Option<Waits> {
        pull_waits(node, &card(node).unwrap(), viewer, asked)
    }

    fn open_thread(who: &str, body: &str) -> Value {
        json!({
            "isResolved": false, "isOutdated": false, "path": "mailer/src/smtp.ts", "line": 31,
            "last": { "nodes": [{ "fullDatabaseId": "9002", "replyTo": { "fullDatabaseId": "9001" }, "author": user(who), "body": body, "createdAt": "2026-12-18T17:05:00Z",
                "diffHunk": "@@ -27,4 +28,6 @@\n const a = 1\n const pool = new Pool({\n+  max: 4,\n+  idle: 30_000," }] }
        })
    }

    #[test]
    fn a_check_that_ran_again_counts_as_its_last_run() {
        let node = pull_node(with_checks(vec![
            run("Lint", "COMPLETED", "SUCCESS", "2026-12-18T16:00:00Z"),
            run("e2e phone", "COMPLETED", "FAILURE", "2026-12-18T16:00:00Z"),
            run("e2e phone", "IN_PROGRESS", "", "2026-12-18T16:30:00Z"),
            run("Docs", "COMPLETED", "SKIPPED", "2026-12-18T16:00:00Z"),
            json!({ "__typename": "StatusContext", "context": "deploy", "state": "ERROR", "targetUrl": null, "createdAt": "2026-12-18T16:00:00Z" }),
        ]));
        let checks = card(&node).unwrap().pr.unwrap().checks;
        assert_eq!(
            (checks.total, checks.passed, checks.failed, checks.running),
            (4, 2, 1, 1)
        );
        assert_eq!(
            checks.broken,
            [BrokenCheck {
                name: "deploy".into(),
                run_id: None
            }]
        );
    }

    // Prevents: a failed check that looks green, because another app or another
    // workflow has one of the same name that passed later.
    #[test]
    fn two_checks_of_one_name_do_not_hide_each_other() {
        let of = |app: u64, workflow: Value, conclusion: &str, started: &str| {
            let mut run = run("build", "COMPLETED", conclusion, started);
            run["checkSuite"]["app"] = json!({ "databaseId": app });
            if workflow.is_null() {
                run["checkSuite"]["workflowRun"] = Value::Null;
            } else {
                run["checkSuite"]["workflowRun"]["workflow"]["databaseId"] = workflow;
            }
            run
        };
        let (first, later) = ("2026-12-18T16:00:00Z", "2026-12-18T16:30:00Z");
        for [one, other] in [
            [(5, Value::Null), (6, Value::Null)],
            [(5, json!(1)), (5, json!(2))],
        ] {
            let failed = of(one.0, one.1.clone(), "FAILURE", first);
            let passed = of(other.0, other.1, "SUCCESS", later);
            let node = pull_node(with_checks(vec![failed.clone(), passed.clone()]));
            let c = card(&node).unwrap().pr.unwrap().checks;
            assert_eq!((c.total, c.passed, c.failed), (2, 1, 1));
            // The one that failed ran again.
            let again = of(one.0, one.1, "SUCCESS", later);
            let node = pull_node(with_checks(vec![failed, passed, again]));
            let c = card(&node).unwrap().pr.unwrap().checks;
            assert_eq!((c.total, c.passed, c.failed), (2, 2, 0));
        }
    }

    #[test]
    fn past_a_hundred_checks_the_numbers_are_githubs() {
        let rollup = json!({ "contexts": {
            "totalCount": 140,
            "checkRunCountsByState": [{ "state": "SUCCESS", "count": 130 }, { "state": "FAILURE", "count": 2 }, { "state": "QUEUED", "count": 5 }],
            "statusContextCountsByState": [{ "state": "PENDING", "count": 3 }],
            "nodes": [run("e2e", "COMPLETED", "FAILURE", "2026-12-18T16:00:00Z")]
        } });
        let c = count(&rollup);
        assert_eq!((c.total, c.passed, c.failed, c.running), (140, 130, 2, 8));
        assert_eq!(c.broken[0].run_id, Some(77));
    }

    #[test]
    fn theirs_and_approved_waits_for_the_check_or_the_merge() {
        let failed = pull_node(with_checks(vec![run("e2e", "COMPLETED", "TIMED_OUT", "")]));
        assert_eq!(waits(&failed, "ana", false).unwrap().reason, Reason::Checks);
        let runs = pull_node(with_checks(vec![run("e2e", "QUEUED", "", "")]));
        assert_eq!(waits(&runs, "ana", false), None);
        assert_eq!(
            waits(&pull_node(json!({})), "Ana", false).unwrap().reason,
            Reason::Ready
        );
        // GitHub merges it by itself.
        let auto = pull_node(json!({ "autoMergeRequest": { "mergeMethod": "SQUASH" } }));
        assert_eq!(waits(&auto, "ana", false), None);
        // GitHub is still working out whether it merges.
        let unknown = pull_node(json!({ "mergeable": "UNKNOWN", "mergeStateStatus": "UNKNOWN" }));
        assert_eq!(waits(&unknown, "ana", false), None);
        assert!(may_wait(&unknown, "ana") && !may_wait(&unknown, "leo"));
        assert!(!may_wait(&runs, "ana"));
        assert_eq!(
            waits(&pull_node(json!({ "state": "MERGED" })), "ana", false),
            None
        );
        // Nobody's business.
        assert_eq!(waits(&pull_node(json!({})), "leo", false), None);
    }

    #[test]
    fn a_question_on_their_pull_request_waits_before_the_changes() {
        let refused = json!({ "nodes": [{ "state": "CHANGES_REQUESTED", "submittedAt": "2026-12-18T17:05:00Z", "author": user("leo") }] });
        let mine = json!({
            "author": user("ana"), "latestOpinionatedReviews": refused,
            "reviewThreads": { "nodes": [open_thread("mira", "Nice."), open_thread("leo", "Is this 4 for each copy of the mailer, or 4 for all?")] }
        });
        let w = waits(&pull_node(mine.clone()), "ana", false).unwrap();
        assert_eq!(w.reason, Reason::Reply);
        assert_eq!(
            (w.who.unwrap().login.as_str(), w.line, w.question),
            ("leo", Some(31), true)
        );
        assert_eq!(w.comment_id, Some(9001));
        assert_eq!(w.hunk.unwrap().lines().count(), 4);

        // Answered: what is left is the request itself.
        let mut answered = mine;
        answered["reviewThreads"] = json!({ "nodes": [open_thread("ana", "For all.")] });
        let w = waits(&pull_node(answered), "ana", false).unwrap();
        assert_eq!((w.reason, w.text), (Reason::Changes, None));
    }

    /// A `name` of a person may be null and one of a team never is: GraphQL
    /// refuses the two under one name.
    #[test]
    fn a_team_that_is_asked_has_its_name() {
        let node = pull_node(json!({ "reviewRequests": { "nodes": [
            { "requestedReviewer": { "__typename": "Team", "slug": "acme/web", "team": "Web" } },
            { "requestedReviewer": { "__typename": "User", "login": "leo", "name": "Leo" } }
        ] } }));
        let asked = card(&node).unwrap().pr.unwrap().waits_for;
        let names: Vec<_> = asked
            .iter()
            .map(|p| (p.login.as_str(), p.name.as_deref()))
            .collect();
        assert_eq!(names, [("acme/web", Some("Web")), ("leo", Some("Leo"))]);
        for (name, document) in crate::reads::documents() {
            assert!(!document.contains("combinedSlug name"), "{name}");
        }
    }

    #[test]
    fn a_review_says_who_asked() {
        let node = pull_node(json!({
            "assignees": { "nodes": [] },
            "reviewRequests": { "nodes": [{ "requestedReviewer": { "__typename": "User", "login": "ana" } }, { "requestedReviewer": null }] },
            "asked": { "nodes": [
                { "createdAt": "2026-12-18T10:00:00Z", "actor": user("leo"), "requestedReviewer": { "login": "ana" } },
                { "createdAt": "2026-12-18T11:00:00Z", "actor": user("mira"), "requestedReviewer": { "login": "leo" } }
            ] }
        }));
        let w = waits(&node, "ana", false).unwrap();
        assert_eq!(
            (w.reason, w.who.unwrap().login.as_str()),
            (Reason::Review, "leo")
        );
        // Asked through a team: the search knows it, the request names the team.
        let w = waits(&node, "rui", true).unwrap();
        assert_eq!(
            (w.reason, w.who.unwrap().login.as_str()),
            (Reason::Review, "mira")
        );
    }

    #[test]
    fn an_issue_waits_when_it_is_theirs_or_names_them_last() {
        let issue = |over: Value| {
            let mut node = json!({
                "__typename": "Issue", "number": 95, "title": "SMTP 421", "url": "u", "issueState": "OPEN",
                "createdAt": "2026-12-18T16:24:00Z", "updatedAt": "2026-12-18T16:51:00Z", "body": "Late.",
                "repository": { "nameWithOwner": "acme/mailer" }, "author": user("mira"),
                "assignees": { "nodes": [] }, "labels": { "nodes": [] }, "milestone": null,
                "comments": { "totalCount": 1, "nodes": [{ "author": user("mira"), "createdAt": "2026-12-18T16:51:00Z", "body": "> old\n\n@Ana is #96 for this?" }] },
                "closers": { "nodes": [{ "number": 96, "title": "Keep at most 4", "state": "OPEN", "repository": { "nameWithOwner": "acme/mailer" } }] }
            });
            merge(&mut node, over);
            let card = card(&node).unwrap();
            assert_eq!(card.closers.len(), 1);
            issue_waits(&node, &card, "ana")
        };
        let w = issue(json!({})).unwrap();
        assert_eq!(
            (w.reason, w.text.as_deref()),
            (Reason::Reply, Some("@Ana is #96 for this?"))
        );
        let quiet = json!({ "comments": { "totalCount": 1, "nodes": [{ "author": user("ana"), "body": "Yes.", "createdAt": "" }] } });
        assert_eq!(issue(quiet.clone()), None);
        let mut mine = quiet;
        mine["assignees"] = json!({ "nodes": [{ "login": "ana" }] });
        assert_eq!(issue(mine).unwrap().reason, Reason::Assigned);
        let named =
            json!({ "body": "@ana can you look?", "comments": { "totalCount": 0, "nodes": [] } });
        assert_eq!(issue(named).unwrap().reason, Reason::Reply);
    }

    #[test]
    fn a_mention_is_the_whole_login() {
        assert!(mentions("hey @Ana, look", "ana"));
        assert!(mentions("(@ana)", "ana"));
        for not in ["@anabel", "mail@ana", "@ana-bot", "npm/@ana", "ana"] {
            assert!(!mentions(not, "ana"), "{not}");
        }
        assert!(!mentions("@", ""));
    }
}
