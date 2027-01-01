//! `github::pending`: what waits for the person gh is signed in as, in every
//! repository at once, a page at a time from the last updated. And
//! `github::repo::recent`: the repositories they could follow.
//!
//! GitHub gives up on a query after ten seconds (`HTTP 502`), and thirty pull
//! requests with their checks took nine: each search is a query of its own,
//! all at once, for ten items, and one of pull requests is three ([`PARTS`]).
//! The five are one list, by when each item was updated, so a page ends where
//! the first of them may have more ([`end_of`]), and `next` is that moment.
//!
//! What one search answers does not always say where that is: ten items may
//! all be kept back, or all be of the second the page before ended in. Then it
//! is asked for more ([`find`]). And GitHub only works out whether a pull
//! request merges once somebody asks: until then nothing says whether it waits
//! for its author, so it is asked again ([`settle`]).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::facts::{self, Card, Kind, Person, Reason, Ref, nodes, some};
use super::gh::{Answer, Problem, Rate, Repo, failure, graphql};
use super::kept::{Kept, passing};
use super::who::answered_or;
use crate::config::Config;
use crate::repo;

pub const PENDING_ID: &str = "github::pending";
pub const PENDING_DESC: &str = "Read-only. What waits for the signed-in person on GitHub, by repository: their pull requests that can be merged, have a failed check, a conflict, a question or a request for changes, and their own drafts; reviews asked of them; issues assigned to them or naming them. The last updated come first, and only what the last 30 days touched: `next`, sent back as `before`, gives the ones before. Says how many it left out. Kept for 20 seconds, longer when the hour's GraphQL points run low; when GitHub does not answer, the last answer comes back with `late`.";

pub const RECENT_ID: &str = "github::repo::recent";
pub const RECENT_DESC: &str = "Read-only. The repositories the signed-in person works in, the last pushed to first, with how many pull requests and issues are open in each.";
pub const OPTIONS_ID: &str = "github::repo::options";
pub const OPTIONS_DESC: &str = "Read-only. The repositories of github::repo::recent as the choices of a widget's form: { options: [{ value, label, detail? }] }, value 'any' first, for whichever fits.";

/// What a list says when a part of its pull requests is missing.
const NOT_ANSWERED: &str = "Some checks, or whether a pull request merges, did not come in time.";
/// Found by each search, for one page.
const EACH: usize = 10;
/// How far back the first page goes.
const DAYS: i64 = 30;
/// Repositories asked for by name at once.
const REPOS: usize = 30;
const LIMIT: usize = 50;
const MAX_LIMIT: usize = 100;
const NEW_FOR: Duration = Duration::from_secs(20);
/// The same for a page that lacks what GitHub was still working out.
const UNSETTLED_FOR: Duration = Duration::from_secs(5);
/// How many times a search is asked for more when what it gave does not say
/// where the page ends.
const MORE: usize = 4;
/// Before GitHub is asked again whether pull requests merge: it mostly knows
/// within seconds of the first time.
const SETTLES: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];
/// The most ids that GitHub takes at once.
const IDS: usize = 100;

/// The searches, by the name of their field, with what makes each one.
const SEARCHES: [(&str, &str); 5] = [
    ("asked", "is:pr review-requested:@me"),
    ("mine", "is:pr author:@me"),
    ("given", "is:pr assignee:@me -author:@me"),
    ("issues", "is:issue assignee:@me"),
    ("named", "is:issue mentions:@me -assignee:@me"),
];

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PendingRequest {
    /// Only these repositories ("owner/name", 30 at most), listed even when
    /// nothing waits in them. Empty or omitted: every one where something
    /// waits, and the ones the person worked in last.
    pub repos: Option<Vec<repo::Repo>>,
    /// How many items at most, the last updated first (50 by default, 100 at
    /// most). `next` goes on from there.
    pub limit: Option<usize>,
    /// The page after another one: its `next`. Only what was last updated then
    /// or before is in it, however old. Omitted: the first page, of the last 30
    /// days.
    pub before: Option<DateTime<Utc>>,
    /// Read GitHub again instead of answering what was read in the last 20
    /// seconds.
    pub fresh: Option<bool>,
}

/// `github::pending` response.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PendingResponse {
    /// Who gh is signed in as.
    pub viewer: Person,
    /// The GitHub host that answered, where `viewer` is signed in.
    pub host: String,
    /// When GitHub was read (RFC 3339).
    pub read_at: String,
    /// Why this is an older answer, when GitHub did not give a new one:
    /// `offline`, `rate_limited`, `timeout` or `github_error`.
    pub late: Option<Problem>,
    /// Ask again after this many milliseconds: two minutes, more as the hour's
    /// points go.
    pub refresh_ms: u64,
    /// What is left of the hour's GraphQL points.
    pub rate: Option<Rate>,
    /// Send it back as `before` for the page after this one. Nothing when this
    /// is the last. A page can be empty and still have one after it: what
    /// GitHub found there waits for others.
    pub next: Option<String>,
    /// Open items GitHub's search found that are neither here nor in the pages
    /// before: not looked at, kept back, read only in part, or not worked out by
    /// GitHub yet, so some may not wait.
    pub left_out: u64,
    /// The repositories, the ones with something updated last first.
    pub repos: Vec<RepoPending>,
    /// The items of this page in the order that frees the most: what can be
    /// merged, what a failed check holds, who waits for an answer, small
    /// reviews before large ones, then their own drafts and assigned issues.
    pub order: Vec<Ref>,
    /// What GitHub kept back, such as an organization the token is not
    /// authorized for. Also `unsettled`: it has not worked out yet whether some
    /// pull requests can be merged, and asking again in a moment gives them;
    /// and `too_many`: more were updated in one second than one read takes.
    pub problems: Vec<Problem>,
}

/// One repository in `github::pending`.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RepoPending {
    /// `owner/name`.
    pub repo: String,
    /// Open pull requests in it, whoever they wait for.
    pub open_prs: u64,
    /// Open issues in it.
    pub open_issues: u64,
    /// What waits, the last updated first.
    pub items: Vec<Card>,
    /// Only for one that was asked for by name: why GitHub gives nothing of
    /// it. `not_found` is one that is not there, or that they cannot see.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct RecentRequest {
    /// How many at most (30 by default, 100 at most).
    pub limit: Option<u32>,
}

/// Takes nothing.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct OptionsRequest {}

/// `github::repo::options` response.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OptionsResponse {
    pub options: Vec<RepoOption>,
}

/// A choice of a widget's form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RepoOption {
    /// `owner/name`, or `any`.
    pub value: String,
    pub label: String,
    pub detail: Option<String>,
}

/// `github::repo::recent` response.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct RecentResponse {
    pub repos: Vec<RecentRepo>,
}

/// A repository of `github::repo::recent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RecentRepo {
    /// `owner/name`.
    pub repo: String,
    pub description: Option<String>,
    pub private: bool,
    pub pushed_at: Option<String>,
    pub open_prs: u64,
    pub open_issues: u64,
}

const COUNTS: &str = "
fragment Counts on Repository {
  nameWithOwner
  pullRequests(states: OPEN) { totalCount }
  issues(states: OPEN) { totalCount }
}";

/// The parts of a `PullCard`, each a query of its own beside the others.
/// Whether ten pull requests merge takes GitHub as long to work out as their
/// checks do, and in one query it does one after the other: the whole of
/// `github::pending` took 3.3 s, for 12 points, and takes 1.6 s this way, for
/// 15 (2026-12-25, ten pull requests of 35 with 90 KB of checks).
pub(crate) const PARTS: [&str; 3] = ["PullText", "PullMerge", "PullChecks"];

/// What one of the [`SEARCHES`] asks, of a fragment: `IssueCard`, `PullCard` or
/// one of its [`PARTS`], which says of which commit it is.
pub(crate) fn search_query(card: &str) -> String {
    let more = match card {
        "IssueCard" => "... on Issue { repository { ...Counts } }",
        "PullCard" => "... on PullRequest { id repository { ...Counts } }",
        "PullText" => "... on PullRequest { id headRefOid repository { ...Counts } }",
        _ => "... on PullRequest { number headRefOid repository { nameWithOwner } }",
    };
    facts::with_fragments(
        format!(
            "query($search: String!, $after: String) {{
  search(query: $search, type: ISSUE, first: {EACH}, after: $after) {{ issueCount pageInfo {{ endCursor }} nodes {{ ...{card} {more} }} }}
}}"
        ),
        COUNTS,
    )
}

/// When what a search goes on with was updated, and nothing else of it.
pub(crate) const DATES_QUERY: &str = "query($search: String!, $after: String) {
  search(query: $search, type: ISSUE, first: 100, after: $after) { pageInfo { endCursor } nodes { ... on PullRequest { updatedAt } ... on Issue { updatedAt } } }
}";

/// Whether pull requests merge, asked again.
pub(crate) const MERGES_QUERY: &str = "query($ids: [ID!]!) {
  nodes(ids: $ids) { ... on PullRequest { id mergeable mergeStateStatus } }
}";

/// What one of the searches gives at once, and the failure of a part that
/// GitHub did not give, when that passes by itself: the cards say what is not
/// known.
async fn found(
    cfg: &Config,
    host: Option<&str>,
    search: &str,
    vars: Value,
) -> Result<(Answer, Option<Error>), Error> {
    let ask = |card: &'static str| {
        let vars = vars.clone();
        async move { graphql(cfg, host, &search_query(card), vars).await }
    };
    if !search.starts_with("is:pr") {
        return Ok((ask("IssueCard").await?, None));
    }
    let (text, merge, checks) = tokio::join!(ask(PARTS[0]), ask(PARTS[1]), ask(PARTS[2]));
    let (mut whole, mut failed) = (text?, None);
    for part in [merge, checks] {
        match part {
            Ok(part) => {
                if !join(&mut whole.data["search"], &part.data["search"]) {
                    // Somebody pushed, or another one came, between the three.
                    return Ok((ask("PullCard").await?, None));
                }
                say(&mut whole.problems, part.problems);
            }
            Err(error) if passing(&error).is_some() => failed = Some(error),
            Err(error) => return Err(error),
        }
    }
    Ok((whole, failed))
}

/// Puts what a part says of each pull request with what is known of it. False
/// when one is not in it, or there with another commit.
fn join(whole: &mut Value, part: &Value) -> bool {
    let of = |n: &Value| {
        let at = &n["repository"]["nameWithOwner"];
        [at, &n["number"], &n["headRefOid"]].map(Value::to_string)
    };
    let mut all: HashMap<_, _> = nodes(part).iter().map(|n| (of(n), n)).collect();
    let known = whole["nodes"].as_array_mut().into_iter().flatten();
    // One that GitHub keeps back is null in each of them.
    known.filter(|n| n.is_object()).all(|node| {
        let Some(Value::Object(more)) = all.remove(&of(node)) else {
            return false;
        };
        for (field, value) in more {
            if node.get(field).is_none() {
                node[field] = value.clone();
            }
        }
        true
    })
}

/// Who asks, the `named` repositories, and with `recent` the ones they worked
/// in last.
pub(crate) fn about_query(named: usize, recent: bool) -> String {
    let (mut vars, mut fields) = (Vec::new(), String::new());
    for i in 0..named {
        vars.push(format!("$o{i}: String!, $n{i}: String!"));
        fields.push_str(&format!(
            "  r{i}: repository(owner: $o{i}, name: $n{i}) {{ ...Counts }}\n"
        ));
    }
    let vars = match vars.join(", ") {
        vars if vars.is_empty() => vars,
        vars => format!("({vars})"),
    };
    let recent = if recent {
        " repositoriesContributedTo(first: 8, includeUserRepositories: true, contributionTypes: [COMMIT, PULL_REQUEST, PULL_REQUEST_REVIEW], orderBy: { field: PUSHED_AT, direction: DESC }) { nodes { isArchived ...Counts } }"
    } else {
        ""
    };
    facts::with_fragments(
        format!(
            "query{vars} {{\n  viewer {{ ...Who url{recent} }}\n  rateLimit {{ limit remaining resetAt }}\n{fields}}}"
        ),
        COUNTS,
    )
}

/// The words of a search, up to `before`.
fn words(search: &str, repos: &[Repo], before: Option<DateTime<Utc>>) -> String {
    let until = before.map_or_else(String::new, |at| format!(" updated:<={}", moment(at)));
    let only: String = repos
        .iter()
        .map(|r| format!(" repo:{}/{}", r.owner, r.name))
        .collect();
    format!("is:open archived:false {search} sort:updated-desc{until}{only}")
}

fn names(repos: &[Repo]) -> Value {
    let mut vars = Map::new();
    for (i, repo) in repos.iter().enumerate() {
        vars.insert(format!("o{i}"), json!(repo.owner));
        vars.insert(format!("n{i}"), json!(repo.name));
    }
    Value::Object(vars)
}

/// As GitHub writes a moment: to the second.
fn moment(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// When each item that a search gave was updated; not of the ones GitHub kept
/// back.
fn dates(search: &Value) -> impl Iterator<Item = &str> {
    nodes(search).iter().filter_map(|n| n["updatedAt"].as_str())
}

/// Adds the problems that are not there yet.
fn say(problems: &mut Vec<Problem>, more: Vec<Problem>) {
    for problem in more {
        if !problems.iter().any(|p| p.message == problem.message) {
            problems.push(problem);
        }
    }
}

/// What a search finds, for one page. Mostly its first ten say where the page
/// ends. It goes on when they don't: past the ones that were all updated in
/// the second the page starts at, and past the ones GitHub kept back, which
/// have no date. Of what comes after those only the first date is taken, as
/// `upTo`: the next page starts there.
async fn find(
    cfg: &Config,
    host: Option<&str>,
    search: &str,
    words: &str,
    before: Option<&str>,
) -> Result<(Answer, Option<Error>), Error> {
    let (mut all, mut failed) = found(cfg, host, search, json!({ "search": words })).await?;
    let mut after = all.data["search"]["pageInfo"]["endCursor"].take();
    let mut blank = dates(&all.data["search"]).next().is_none();
    for _ in 0..MORE {
        let page = &all.data["search"];
        let there = page["issueCount"].as_u64().unwrap_or(0) > nodes(page).len() as u64;
        let ends = dates(page).min().is_some_and(|at| Some(at) != before);
        if !there || ends || !after.is_string() {
            break;
        }
        let vars = json!({ "search": words, "after": after });
        let mut more = if blank {
            graphql(cfg, host, DATES_QUERY, vars).await?
        } else {
            let (more, part) = found(cfg, host, search, vars).await?;
            failed = failed.or(part);
            more
        };
        say(&mut all.problems, more.problems);
        let more = &mut more.data["search"];
        after = more["pageInfo"]["endCursor"].take();
        let first = dates(more).next().map(str::to_string);
        if blank && first.is_some() {
            all.data["search"]["upTo"] = json!(first);
            break;
        }
        blank = first.is_none();
        let Some(given) = more["nodes"].as_array_mut().filter(|n| !n.is_empty()) else {
            break;
        };
        if let Some(nodes) = all.data["search"]["nodes"].as_array_mut() {
            nodes.append(given);
        }
    }
    Ok((all, failed))
}

/// Asks again for the pull requests, theirs or given to them, that GitHub was
/// still working out whether they merge. What it does not say in time stays
/// unknown, and [`assess`] says so.
async fn settle(cfg: &Config, host: Option<&str>, data: &mut Value) {
    for wait in SETTLES {
        let mut ids: Vec<Value> = ["mine", "given"]
            .iter()
            .flat_map(|name| nodes(&data[*name]))
            .filter(|n| facts::unsettled(n) && n["id"].is_string())
            .map(|n| n["id"].clone())
            .collect();
        ids.truncate(IDS);
        if ids.is_empty() {
            return;
        }
        tokio::time::sleep(wait).await;
        let Ok(now) = graphql(cfg, host, MERGES_QUERY, json!({ "ids": ids })).await else {
            // The page itself is here: it goes without them.
            return;
        };
        for (name, _) in SEARCHES {
            for node in data[name]["nodes"].as_array_mut().into_iter().flatten() {
                let same = |n: &&Value| n["id"].is_string() && n["id"] == node["id"];
                if let Some(new) = nodes(&now.data).iter().find(same) {
                    for field in ["mergeable", "mergeStateStatus"] {
                        node[field] = new[field].clone();
                    }
                }
            }
        }
    }
}

/// The whole of a page: who asks and their repositories, and beside them what
/// each search found, under its name. What GitHub kept back of any of them is
/// said once, and so is the failure of a part of them.
async fn read(
    cfg: &Config,
    host: Option<&str>,
    repos: &[Repo],
    before: Option<DateTime<Utc>>,
) -> Result<(Answer, Option<Error>), Error> {
    let about = about_query(repos.len(), repos.is_empty() && before.is_none());
    let until = before.map(moment);
    let find = |n: usize| {
        let (_, search) = SEARCHES[n];
        let (words, until) = (words(search, repos, before), until.as_deref());
        async move { find(cfg, host, search, &words, until).await }
    };
    // One that fails lets the others end: gh is not stopped halfway.
    let (about, a, b, c, d, e) = tokio::join!(
        graphql(cfg, host, &about, names(repos)),
        find(0),
        find(1),
        find(2),
        find(3),
        find(4),
    );
    let (mut answer, mut failed) = (about?, None);
    for ((name, _), one) in SEARCHES.into_iter().zip([a, b, c, d, e]) {
        let (mut one, part) = one?;
        failed = failed.or(part);
        answer.data[name] = one.data["search"].take();
        say(&mut answer.problems, one.problems);
    }
    settle(cfg, host, &mut answer.data).await;
    Ok((answer, failed))
}

/// What a read is new for: 20 seconds, or until shortly before it should be
/// asked for again when the points run low.
pub(crate) fn new_for(rate: Option<&Rate>) -> Duration {
    match Rate::list_refresh_ms(rate, chrono::Utc::now()) {
        ms if ms <= 120_000 => NEW_FOR,
        ms => Duration::from_millis(ms - 5_000),
    }
}

/// The order that frees the most.
fn rank(card: &Card) -> (u8, u64, std::cmp::Reverse<String>) {
    let Some(waits) = &card.waits else {
        return (9, 0, std::cmp::Reverse(card.updated_at.clone()));
    };
    let place = match waits.reason {
        Reason::Ready => 0,
        Reason::Checks => 1,
        Reason::Reply | Reason::Changes if card.kind == Kind::Pr => 2,
        Reason::Conflicts => 3,
        Reason::Review => 4,
        Reason::Reply | Reason::Changes => 5,
        // Nobody waits for a draft but its author.
        Reason::Draft => 6,
        Reason::Assigned if !card.closers.is_empty() => 7,
        Reason::Assigned => 8,
    };
    let size = card
        .pr
        .as_ref()
        .filter(|_| waits.reason == Reason::Review)
        .map_or(0, |pr| pr.additions + pr.deletions);
    (place, size, std::cmp::Reverse(card.updated_at.clone()))
}

fn counts(node: &Value) -> Option<RepoPending> {
    Some(RepoPending {
        repo: some(&node["nameWithOwner"])?,
        open_prs: node["pullRequests"]["totalCount"].as_u64().unwrap_or(0),
        open_issues: node["issues"]["totalCount"].as_u64().unwrap_or(0),
        items: Vec::new(),
        problem: None,
    })
}

/// Where a page ends, when there is something after it: only what was updated
/// later than that is in it. A search with more than it gave has all of its own
/// down to its last one and nothing is known of the rest, so the page goes no
/// further than the latest of those; and the first page not past `since`. One
/// that gave only what GitHub kept back goes to where it can be read again.
fn end_of(data: &Value, since: Option<&str>) -> Option<String> {
    let mut end = None;
    for (name, _) in SEARCHES {
        let page = &data[name];
        let given = page["nodes"].as_array().map_or(0, Vec::len) as u64;
        let updated = || dates(page).chain(page["upTo"].as_str());
        let more = page["issueCount"].as_u64().unwrap_or(0) > given;
        let last = updated().min().filter(|_| more);
        let old = since.filter(|since| updated().any(|at| at <= *since));
        end = end.max(last.max(old).map(str::to_string));
    }
    end
}

#[cfg(not(test))]
fn today() -> DateTime<Utc> {
    Utc::now()
}

/// The demo's day, whose dates stay where they are while the calendar goes on.
#[cfg(test)]
fn today() -> DateTime<Utc> {
    "2026-12-18T17:26:00Z".parse().unwrap()
}

/// How far back the first page goes: to the start of a day, so that `next` is
/// the same from one reading to the next.
fn since(now: DateTime<Utc>) -> DateTime<Utc> {
    let day = (now - chrono::Duration::days(DAYS)).date_naive();
    day.and_time(chrono::NaiveTime::MIN).and_utc()
}

/// Which page is read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Page {
    pub limit: usize,
    /// Of the first one: how far back it goes.
    pub since: Option<DateTime<Utc>>,
    /// Of the others: where the one before ended.
    pub before: Option<DateTime<Utc>>,
}

/// The problem of a page that lacks what GitHub was still working out.
const UNSETTLED: &str = "unsettled";

/// Everything but when it was read, from the answers for the repositories
/// `named`.
pub(crate) fn assess(answer: &Answer, named: &[String], page: Page) -> PendingResponse {
    let data = &answer.data;
    let viewer = Person::read(&data["viewer"]);
    let mut repos: Vec<RepoPending> = Vec::new();
    let add = |repos: &mut Vec<RepoPending>, node: &Value| {
        if let Some(repo) = counts(node)
            && !repos.iter().any(|r| r.repo == repo.repo)
        {
            repos.push(repo);
        }
    };
    for (i, name) in named.iter().enumerate() {
        let node = &data[format!("r{i}")];
        if node.is_object() {
            add(&mut repos, node);
            continue;
        }
        let why = answer.missing.iter().find(|(n, _)| *n == i);
        repos.push(RepoPending {
            repo: name.clone(),
            open_prs: 0,
            open_issues: 0,
            items: Vec::new(),
            problem: Some(why.map_or_else(
                || Problem {
                    code: "not_found".into(),
                    message: format!("GitHub says nothing of {name}"),
                },
                |(_, problem)| problem.clone(),
            )),
        });
    }
    let mut found: HashMap<(String, u64), (Card, &Value, bool)> = HashMap::new();
    let mut total = 0;
    for (name, _) in SEARCHES {
        let page = &data[name];
        total += page["issueCount"].as_u64().unwrap_or(0);
        for node in nodes(page) {
            // A node GitHub kept back is null: it counts as left out.
            if let Some(card) = facts::card(node) {
                let key = (card.repo.clone(), card.number);
                let asked = name == "asked";
                found
                    .entry(key)
                    .and_modify(|(_, _, a)| {
                        *a |= asked;
                        // Two searches found it: it is one.
                        total = total.saturating_sub(1);
                    })
                    .or_insert((card, node, asked));
            }
        }
    }
    let since = page.since.map(moment);
    let mut end = end_of(data, since.as_deref());
    let mut next = end.clone();
    let mut problems = answer.problems.clone();
    let before = page.before.map(moment);
    if end.is_some() && end >= before && before.is_some() {
        // More was updated in that one second than a read takes: all that came
        // is in this one, and the next goes on from the second before.
        let at = before.as_deref().unwrap_or_default();
        problems.push(Problem {
            code: "too_many".into(),
            message: format!(
                "More was updated in one second ({at}) than one read takes: the rest of it is not here."
            ),
        });
        end = None;
        next = page
            .before
            .map(|at| moment(at - chrono::Duration::seconds(1)));
    }
    let mut waiting: Vec<(Card, &Value)> = Vec::new();
    let mut unsettled = 0;
    for (mut card, node, asked) in found.into_values() {
        if end.as_ref().is_some_and(|end| card.updated_at <= *end) {
            continue;
        }
        card.waits = match card.kind {
            Kind::Pr => facts::pull_waits(node, &card, &viewer.login, asked),
            Kind::Issue => facts::issue_waits(node, &card, &viewer.login),
        };
        if card.waits.is_none() && facts::may_wait(node, &viewer.login) {
            // It counts as left out.
            unsettled += 1;
            continue;
        }
        if card.waits.is_none() && facts::half_read(&card, &viewer.login) {
            // So does this one: `not_answered` says why.
            continue;
        }
        total = total.saturating_sub(1);
        if card.waits.is_some() {
            waiting.push((card, node));
        }
    }
    if unsettled > 0 {
        let (these, they) = match unsettled {
            1 => ("a pull request".into(), "it is"),
            n => (format!("{n} pull requests"), "they are"),
        };
        problems.push(Problem {
            code: UNSETTLED.into(),
            message: format!(
                "It has not said yet whether {these} can be merged: {they} not here until it does."
            ),
        });
    }
    waiting.sort_by_cached_key(|(card, _)| {
        (
            std::cmp::Reverse(card.updated_at.clone()),
            card.repo.clone(),
            card.number,
        )
    });
    if let Some((first_out, _)) = waiting.get(page.limit) {
        // The ones of that same second go with it, unless nothing is left then.
        let at = first_out.updated_at.clone();
        let kept = waiting.iter().filter(|(c, _)| c.updated_at > at).count();
        if kept > 0 {
            total += (waiting.len() - kept) as u64;
            waiting.truncate(kept);
            next = Some(at);
        }
    }
    let left_out = total;
    for (card, node) in &waiting {
        add(&mut repos, &node["repository"]);
        if let Some(repo) = repos.iter_mut().find(|r| r.repo == card.repo) {
            repo.items.push(card.clone());
        }
    }
    // The ones where nothing waits keep the order they came in, at the end.
    repos.sort_by_key(|r| {
        waiting
            .iter()
            .position(|(card, _)| card.repo == r.repo)
            .unwrap_or(usize::MAX)
    });
    waiting.sort_by_cached_key(|(card, _)| (rank(card), card.repo.clone(), card.number));
    let order = waiting
        .iter()
        .map(|(card, _)| Ref {
            repo: card.repo.clone(),
            number: card.number,
        })
        .collect();
    for node in nodes(&data["viewer"]["repositoriesContributedTo"]) {
        if node["isArchived"] != true {
            add(&mut repos, node);
        }
    }
    let rate = Rate::read(data);
    PendingResponse {
        viewer,
        host: facts::host_of(&data["viewer"]),
        read_at: String::new(),
        late: None,
        refresh_ms: Rate::list_refresh_ms(rate.as_ref(), chrono::Utc::now()),
        rate,
        next,
        left_out,
        repos,
        order,
        problems,
    }
}

pub(crate) static KEPT: LazyLock<Kept<PendingResponse>> = LazyLock::new(Kept::new);

pub(crate) async fn pending(cfg: &Config, r: &PendingRequest) -> Result<PendingResponse, Error> {
    let mut repos: Vec<_> = r.repos.iter().flatten().map(Repo::from).collect();
    repos.sort_by_key(Repo::full);
    repos.dedup();
    if repos.len() > REPOS {
        return Err(failure(
            "too_many",
            format!("{REPOS} repositories at most, got {}", repos.len()),
        ));
    }
    // One host at a time: gh signs in to each on its own.
    let host = repos.first().and_then(|r| r.host.clone());
    if repos.iter().any(|r| r.host != host) {
        return Err(failure(
            "too_many",
            "the repositories of one call live on one host",
        ));
    }
    let limit = r.limit.unwrap_or(LIMIT).clamp(1, MAX_LIMIT);
    let names: Vec<String> = repos.iter().map(Repo::full).collect();
    let host = host.as_deref();
    let before = r.before;
    let of = json!([names, limit, before.map(moment)]);
    // The whole list of a moment ago says more than a new one with a part
    // missing: that one is only for when there is no other.
    let partial = Mutex::new(None);
    let fresh = r.fresh == Some(true);
    let got = answered_or(&partial, &KEPT, cfg, host, &of, fresh, || async {
        let read_at = moment(Utc::now());
        let (mut answer, failed) = read(cfg, host, &repos, before).await?;
        if failed.is_some() {
            answer.problems.push(Problem {
                code: "not_answered".into(),
                message: NOT_ANSWERED.into(),
            });
        }
        let page = Page {
            limit,
            since: before.is_none().then(|| since(today())),
            before,
        };
        let mut found = assess(&answer, &names, page);
        if let Some(error) = failed {
            found.read_at = read_at;
            *partial.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
            return Err(error);
        }
        let mut new_for = new_for(found.rate.as_ref());
        if new_for == NEW_FOR && found.problems.iter().any(|p| p.code == UNSETTLED) {
            new_for = UNSETTLED_FOR;
        }
        Ok((found, new_for))
    })
    .await;
    let partial = partial.into_inner().unwrap_or_else(|e| e.into_inner());
    let got = match (got, partial) {
        (Err(_), Some(partial)) => return Ok(partial),
        (got, _) => got?,
    };
    Ok(PendingResponse {
        read_at: got.read_at(),
        late: got.late,
        ..(*got.value).clone()
    })
}

pub(crate) const RECENT_QUERY: &str = "query($first: Int!) {
  viewer { repositoriesContributedTo(first: $first, includeUserRepositories: true, contributionTypes: [COMMIT, PULL_REQUEST, PULL_REQUEST_REVIEW, ISSUE], orderBy: { field: PUSHED_AT, direction: DESC }) {
    nodes { isArchived isPrivate description pushedAt nameWithOwner pullRequests(states: OPEN) { totalCount } issues(states: OPEN) { totalCount } }
  } }
}";

pub(crate) async fn recent(cfg: &Config, r: &RecentRequest) -> Result<RecentResponse, Error> {
    let first = r.limit.unwrap_or(30).clamp(1, 100);
    let answer = graphql(cfg, None, RECENT_QUERY, json!({ "first": first })).await?;
    Ok(RecentResponse {
        repos: nodes(&answer.data["viewer"]["repositoriesContributedTo"])
            .iter()
            .filter(|n| n["isArchived"] != true)
            .filter_map(|n| {
                let counts = counts(n)?;
                Some(RecentRepo {
                    repo: counts.repo,
                    description: some(&n["description"]),
                    private: n["isPrivate"] == true,
                    pushed_at: some(&n["pushedAt"]),
                    open_prs: counts.open_prs,
                    open_issues: counts.open_issues,
                })
            })
            .collect(),
    })
}

pub(crate) async fn options(cfg: &Config) -> Result<OptionsResponse, Error> {
    let known = recent(cfg, &RecentRequest::default()).await?;
    let any = RepoOption {
        value: "any".into(),
        label: "Any repository".into(),
        detail: None,
    };
    let each = known.repos.into_iter().map(|r| RepoOption {
        label: r.repo.clone(),
        detail: r.description,
        value: r.repo,
    });
    Ok(OptionsResponse {
        options: std::iter::once(any).chain(each).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::super::facts::Unread;
    use super::super::facts::tests::{merge, pull_node, user};
    use super::*;

    fn repository(name: &str, prs: u64, issues: u64) -> Value {
        json!({ "nameWithOwner": name, "pullRequests": { "totalCount": prs }, "issues": { "totalCount": issues } })
    }

    fn found(count: u64, nodes: Vec<Value>) -> Value {
        json!({ "issueCount": count, "nodes": nodes })
    }

    fn review(number: u64, repo: &str, additions: u64) -> Value {
        pull_node(json!({
            "number": number, "repository": repository(repo, 3, 5), "additions": additions, "deletions": 0,
            "assignees": { "nodes": [] }, "reviewRequests": { "nodes": [{ "requestedReviewer": { "login": "ana" } }] }
        }))
    }

    fn answered(data: Value) -> Answer {
        Answer {
            data,
            problems: Vec::new(),
            missing: Vec::new(),
        }
    }

    fn day() -> Value {
        json!({
            "viewer": { "__typename": "User", "login": "ana", "name": "Ana", "repositoriesContributedTo": { "nodes": [
                repository("acme/docs", 1, 3),
                { "isArchived": true, "nameWithOwner": "acme/old", "pullRequests": { "totalCount": 0 }, "issues": { "totalCount": 0 } },
                repository("acme/shop", 6, 12)
            ] } },
            "rateLimit": { "limit": 5000, "remaining": 4980, "resetAt": "2026-12-18T18:00:00Z" },
            "asked": found(2, vec![review(477, "acme/shop", 312), review(212, "acme/billing", 2)]),
            // One of these waits for others: nothing in it is the viewer's to do.
            "mine": found(41, vec![pull_node(json!({
                "number": 481, "author": user("ana"), "assignees": { "nodes": [] }, "repository": repository("acme/shop", 6, 12),
                "mergeStateStatus": "BLOCKED", "reviewDecision": "REVIEW_REQUIRED", "latestOpinionatedReviews": { "nodes": [] }
            }))]),
            "given": found(1, vec![pull_node(json!({ "repository": repository("acme/shop", 6, 12) }))]),
            "issues": found(0, vec![]),
            "named": found(1, vec![Value::Null])
        })
    }

    /// The first page of the day, as it is on 2026-12-18.
    fn page(limit: usize) -> Page {
        Page {
            limit,
            since: Some(at("2026-11-18T00:00:00Z")),
            before: None,
        }
    }

    fn at(moment: &str) -> DateTime<Utc> {
        moment.parse().unwrap()
    }

    /// Reviews asked of the viewer, by their number and when they were updated.
    fn asked_at(count: u64, items: &[(u64, &str)]) -> Value {
        let node = |(number, updated): &(u64, &str)| {
            let mut node = review(*number, "acme/shop", 9);
            node["updatedAt"] = json!(updated);
            node
        };
        found(count, items.iter().map(node).collect())
    }

    fn only(name: &str, page: Value) -> Answer {
        let mut data = json!({ "viewer": { "__typename": "User", "login": "ana" } });
        for (search, _) in SEARCHES {
            data[search] = found(0, vec![]);
        }
        data[name] = page;
        answered(data)
    }

    fn numbers(r: &PendingResponse) -> Vec<u64> {
        let items = r.repos.iter().flat_map(|r| &r.items);
        items.map(|c| c.number).collect()
    }

    #[test]
    fn the_last_updated_first_and_apart_from_it_the_order_that_frees_the_most() {
        let mut data = day();
        data["asked"]["nodes"][0]["updatedAt"] = json!("2026-12-18T12:00:00Z");
        data["asked"]["nodes"][1]["updatedAt"] = json!("2026-12-18T13:00:00Z");
        data["given"]["nodes"][0]["updatedAt"] = json!("2026-12-18T11:00:00Z");
        data["mine"]["issueCount"] = json!(1);
        data["named"] = found(0, vec![]);
        let r = assess(&answered(data), &[], page(50));
        assert_eq!(r.viewer.login, "ana");
        let order: Vec<u64> = r.order.iter().map(|o| o.number).collect();
        assert_eq!(order, [482, 212, 477]);
        let repos: Vec<_> = r
            .repos
            .iter()
            .map(|r| (r.repo.as_str(), r.open_prs, r.items.len()))
            .collect();
        assert_eq!(
            repos,
            [
                ("acme/billing", 3, 1),
                ("acme/shop", 3, 2),
                ("acme/docs", 1, 0)
            ]
        );
        assert_eq!(numbers(&r), [212, 477, 482]);
        assert_eq!((r.left_out, r.next), (0, None));
        assert_eq!(r.refresh_ms, 120_000);
    }

    /// The reviews go back to the 10th, and past that nothing is known of them:
    /// an issue of the 9th waits for the next page.
    #[test]
    fn a_page_ends_where_a_search_may_have_more() {
        let mut answer = only(
            "asked",
            asked_at(
                5,
                &[
                    (3, "2026-12-17T10:00:00Z"),
                    (2, "2026-12-15T10:00:00Z"),
                    (1, "2026-12-10T10:00:00Z"),
                ],
            ),
        );
        answer.data["given"] = asked_at(
            2,
            &[(9, "2026-12-16T10:00:00Z"), (8, "2026-12-09T10:00:00Z")],
        );
        let r = assess(&answer, &[], page(50));
        assert_eq!(numbers(&r), [3, 9, 2]);
        assert_eq!(r.next.as_deref(), Some("2026-12-10T10:00:00Z"));
        // #1, #8 and the two that no page has shown.
        assert_eq!(r.left_out, 4);
    }

    #[test]
    fn the_first_page_has_the_last_thirty_days_and_the_next_what_is_older() {
        let old = [(2, "2026-12-15T10:00:00Z"), (1, "2026-03-02T10:00:00Z")];
        let answer = only("asked", asked_at(2, &old));
        let r = assess(&answer, &[], page(50));
        assert_eq!((numbers(&r), r.left_out), (vec![2], 1));
        assert_eq!(r.next.as_deref(), Some("2026-11-18T00:00:00Z"));
        let after = Page {
            limit: 50,
            since: None,
            before: Some(at("2026-11-18T00:00:00Z")),
        };
        let r = assess(&only("asked", asked_at(1, &old[1..])), &[], after);
        assert_eq!((numbers(&r), r.left_out, r.next), (vec![1], 0, None));
        assert_eq!(since(at("2026-12-18T17:26:00Z")), page(50).since.unwrap());
    }

    /// A robot touched them all in one second.
    #[test]
    fn more_in_one_second_than_a_page_takes_does_not_stop_it() {
        let same = "2026-12-10T10:00:00Z";
        let answer = only("asked", asked_at(9, &[(2, same), (1, same)]));
        let after = Page {
            limit: 50,
            since: None,
            before: Some(at(same)),
        };
        let r = assess(&answer, &[], after);
        assert_eq!((numbers(&r), r.left_out), (vec![1, 2], 7));
        assert_eq!(r.next.as_deref(), Some("2026-12-10T09:59:59Z"));
        // The next page doesn't have the other seven: this one says so.
        assert_eq!(r.problems[0].code, "too_many");
    }

    /// GitHub starts to work out whether one merges when it is asked.
    #[test]
    fn a_pull_request_it_is_still_working_out_is_not_passed_over_in_silence() {
        let theirs = |number: u64, over: Value| {
            let mut node = pull_node(json!({
                "number": number, "author": user("ana"), "assignees": { "nodes": [] },
                "mergeable": "UNKNOWN", "mergeStateStatus": "UNKNOWN", "repository": repository("acme/shop", 6, 12)
            }));
            merge(&mut node, over);
            node
        };
        // Two could be merged or have a conflict. The drafts are in the list
        // either way: they wait for their author.
        let items = vec![
            theirs(1, json!({})),
            theirs(2, json!({ "reviewDecision": "REVIEW_REQUIRED" })),
            theirs(3, json!({ "isDraft": true })),
            theirs(
                4,
                json!({ "isDraft": true, "mergeable": "MERGEABLE", "mergeStateStatus": "DRAFT" }),
            ),
        ];
        let r = assess(&only("mine", found(4, items)), &[], page(50));
        let mut drafts = numbers(&r);
        drafts.sort_unstable();
        assert_eq!((drafts, r.left_out), (vec![3, 4], 2));
        assert_eq!(r.problems.len(), 1);
        assert_eq!(r.problems[0].code, "unsettled");
        assert!(r.problems[0].message.contains("2 pull requests"));
    }

    /// GitHub left out how some merge or went: nobody can say that nothing in
    /// them waits, and they are not here.
    #[test]
    fn one_that_was_read_in_part_is_left_out_when_the_rest_may_wait() {
        let without = |number: u64, field: &str, over: Value| {
            let mut node = pull_node(json!({
                "number": number, "author": user("ana"), "assignees": { "nodes": [] },
                "mergeStateStatus": "BLOCKED", "reviewDecision": "REVIEW_REQUIRED",
                "latestOpinionatedReviews": { "nodes": [] }, "repository": repository("acme/shop", 6, 12)
            }));
            merge(&mut node, over);
            node.as_object_mut().unwrap().remove(field);
            node
        };
        let given =
            json!({ "author": user("leo"), "assignees": { "nodes": [{ "login": "ana" }] } });
        let draft = json!({ "isDraft": true });
        let mut others = draft.clone();
        merge(&mut others, given.clone());
        let items = vec![
            without(1, "commits", json!({})),
            without(2, "mergeable", json!({})),
            without(3, "commits", given),
            // All of this one was read: it waits for others.
            without(4, "id", json!({})),
            // Hers waits for her whatever its checks say, and that of another
            // does not until it is out.
            without(5, "commits", draft),
            without(6, "commits", others),
        ];
        let r = assess(&only("mine", found(6, items)), &[], page(50));
        assert_eq!((numbers(&r), r.left_out), (vec![5], 3));
    }

    /// The first ten are all of an organization the token is not authorized
    /// for: the page goes to the first one after them.
    #[test]
    fn a_search_that_gave_only_what_was_kept_back_has_a_page_after_it() {
        let mut kept = found(30, vec![Value::Null; 10]);
        kept["upTo"] = json!("2026-12-12T10:00:00Z");
        let mut answer = only("issues", kept);
        answer.data["asked"] = asked_at(
            2,
            &[(2, "2026-12-15T10:00:00Z"), (1, "2026-12-11T10:00:00Z")],
        );
        let r = assess(&answer, &[], page(50));
        assert_eq!((numbers(&r), r.left_out), (vec![2], 31));
        assert_eq!(r.next.as_deref(), Some("2026-12-12T10:00:00Z"));
    }

    #[test]
    fn past_the_limit_the_next_page_goes_on() {
        let items = [
            (3, "2026-12-17T10:00:00Z"),
            (2, "2026-12-15T10:00:00Z"),
            (1, "2026-12-10T10:00:00Z"),
        ];
        let r = assess(&only("asked", asked_at(3, &items)), &[], page(1));
        assert_eq!((numbers(&r), r.left_out), (vec![3], 2));
        assert_eq!(r.next.as_deref(), Some("2026-12-15T10:00:00Z"));
    }

    /// One that is there and has nothing, one GitHub does not find, and one an
    /// organization keeps, as GitHub answers for them.
    #[test]
    fn a_chosen_repository_stays_when_nothing_waits() {
        let mut data = day();
        merge(
            &mut data,
            json!({ "r0": repository("acme/docs", 1, 3), "r1": null, "r2": null, "asked": found(0, vec![]), "given": found(0, vec![]) }),
        );
        data["viewer"]["repositoriesContributedTo"] = Value::Null;
        let body = json!({ "data": data, "errors": [
            { "type": "NOT_FOUND", "path": ["r1"], "message": "Could not resolve to a Repository with the name 'acme/gone'." },
            { "type": "FORBIDDEN", "path": ["r2"], "message": "Resource protected by organization SAML enforcement." }
        ] });
        let answer = super::super::gh::read_answer(body).unwrap();
        let named = ["acme/docs", "acme/gone", "norte/routes"].map(String::from);
        let r = assess(&answer, &named, page(50));
        let rows: Vec<_> = r
            .repos
            .iter()
            .map(|r| {
                (
                    r.repo.as_str(),
                    r.open_issues,
                    r.problem.as_ref().map(|p| p.code.as_str()),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("acme/docs", 3, None),
                ("acme/gone", 0, Some("not_found")),
                ("norte/routes", 0, Some("saml"))
            ]
        );
        assert!(r.problems.is_empty());
    }

    #[test]
    fn the_query_names_its_repositories_in_variables() {
        let repos = [
            Repo::from(&"acme/shop".parse().unwrap()),
            Repo::from(&"acme/docs".parse().unwrap()),
        ];
        let q = about_query(2, false);
        assert!(q.contains("r1: repository(owner: $o1, name: $n1)"));
        assert!(!q.contains("repositoriesContributedTo"));
        assert_eq!(names(&repos)["n1"], "docs");
        assert_eq!(
            words(SEARCHES[0].1, &repos, Some(at("2026-11-18T00:00:00.5Z"))),
            "is:open archived:false is:pr review-requested:@me sort:updated-desc updated:<=2026-11-18T00:00:00Z repo:acme/shop repo:acme/docs"
        );
        assert!(about_query(0, true).contains("repositoriesContributedTo"));
        // Only the fragments it uses: GitHub refuses the others.
        let q = search_query("IssueCard");
        assert!(q.contains("fragment IssueCard ") && q.contains("fragment Counts "));
        assert!(!q.contains("fragment PullCard "));
    }

    /// The parts of one search, as GitHub answers them at the same moment.
    #[test]
    fn the_parts_of_a_search_are_of_one_commit() {
        let part = |number: u64, head: &str, more: Value| {
            let mut node = json!({ "number": number, "headRefOid": head, "repository": repository("acme/shop", 3, 5) });
            merge(&mut node, more);
            node
        };
        let text = found(
            2,
            vec![
                part(482, "9f2c1ab", json!({ "title": "Retry" })),
                Value::Null,
            ],
        );
        let ways = |head: &str| {
            let other = part(1, "x", json!({ "mergeable": "UNKNOWN" }));
            let own = part(
                482,
                head,
                json!({ "mergeable": "CONFLICTING", "number": 482 }),
            );
            found(2, vec![other, own, Value::Null])
        };
        let mut whole = text.clone();
        assert!(join(&mut whole, &ways("9f2c1ab")));
        assert_eq!(whole["nodes"][0]["mergeable"], "CONFLICTING");
        assert_eq!(whole["nodes"][0]["title"], "Retry");
        assert_eq!(
            whole["nodes"][0]["repository"],
            repository("acme/shop", 3, 5)
        );
        // A push came between them, and one is not in the other.
        assert!(!join(&mut text.clone(), &ways("a7733e1")));
        assert!(!join(&mut text.clone(), &found(0, vec![])));
        // One that did not come leaves the cards saying so.
        let half = facts::card(&pull_node(json!({ "mergeStateStatus": "CLEAN" }))).unwrap();
        assert!(half.pr.unwrap().unread.is_empty());
        let mut node = pull_node(json!({ "headRefOid": "9f2c1ab" }));
        node.as_object_mut().unwrap().remove("commits");
        let card = facts::card(&node).unwrap();
        let pr = card.pr.as_ref().unwrap();
        assert_eq!((&pr.unread, pr.ready), (&vec![Unread::Checks], false));
        assert_eq!(pr.head_sha, "9f2c1ab");
        assert_eq!(facts::pull_waits(&node, &card, "ana", false), None);
        // Together they ask for all that a card has.
        let asked: String = PARTS.map(search_query).concat();
        for line in search_query("PullCard").lines().skip(2) {
            let own = line.starts_with("fragment PullCard ");
            assert!(own || asked.contains(line.trim()), "{line}");
        }
    }
}
