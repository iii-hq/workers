//! What a row says, from GitHub's nodes.
//!
//! GitHub counts what a query asks of each connection, not of a plain field. So
//! the search asks for plain fields alone, one request for a page however many
//! repositories it is over, and `labels`, people and checks are read by the
//! rows' ids, only for those that changed ([`super::parts`]).

use serde_json::Value;

use super::format::*;
use super::me::Me;
use crate::reads::facts::{self, Outcome, last_runs, nodes, some, text};

/// The plain fields. Fields of one name and two types are renamed
/// (`issueState`), so that one query can ask for either kind.
pub(crate) const FIELDS: &str = "
fragment Somebody on Actor { __typename login avatarUrl ... on User { name } }
fragment PullRow on PullRequest {
  __typename id number title url state isDraft createdAt updatedAt
  headRefName baseRefName headRefOid baseRefOid isCrossRepository
  mergeable mergeStateStatus isInMergeQueue reviewDecision
  autoMergeRequest { mergeMethod } mergeQueueEntry { position state }
  repository { nameWithOwner isPrivate }
  author { ...Somebody }
  milestone { number title }
}
fragment IssueRow on Issue {
  __typename id number title url issueState: state stateReason createdAt updatedAt
  repository { nameWithOwner isPrivate }
  author { ...Somebody }
  milestone { number title }
}";

/// What only a connection has. `said` counts the comments: a query that also
/// reads some of them asks for `comments` in another way.
pub(crate) const PARTS: &str = "
fragment PullParts on PullRequest {
  additions deletions changedFiles
  assignees(first: 10) { nodes { ...Somebody } }
  labels(first: 20) { totalCount nodes { name color } }
  said: comments { totalCount }
  reviewRequests(first: 10) { totalCount nodes { requestedReviewer { __typename ... on User { login } } } }
  latestOpinionatedReviews(first: 10) { totalCount nodes { state } }
  commits(last: 1) { nodes { commit { oid statusCheckRollup { contexts(first: 100) {
    totalCount
    checkRunCountsByState { state count }
    statusContextCountsByState { state count }
    nodes {
      __typename
      ... on CheckRun { name status conclusion startedAt checkSuite { app { databaseId } workflowRun { event workflow { databaseId name } } } }
      ... on StatusContext { context state createdAt }
    }
  } } } } }
}
fragment IssueParts on Issue {
  assignees(first: 10) { nodes { ...Somebody } }
  labels(first: 20) { totalCount nodes { name color } }
  said: comments { totalCount }
}";

/// How the checks stand in one word. github.com has it on the pull request,
/// which costs nothing; an Enterprise Server may not.
pub(crate) fn rollup_of(host: &str) -> &'static str {
    if host == "github.com" {
        "statusCheckRollup { state }"
    } else {
        "commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }"
    }
}

pub(super) fn newest_commit(node: &Value) -> &Value {
    let first = nodes(&node["commits"]).first();
    first.map_or(&Value::Null, |c| &c["commit"])
}

fn rollup(node: &Value) -> &str {
    let own = &node["statusCheckRollup"]["state"];
    let state = own
        .as_str()
        .or_else(|| newest_commit(node)["statusCheckRollup"]["state"].as_str());
    state.unwrap_or_default()
}

/// What moves when something of a row does: GitHub sets `updatedAt` for a
/// comment, a label, a person or a commit, and not for a check.
pub(super) fn stamp(node: &Value) -> String {
    let of = |field: &str| node[field].as_str().unwrap_or_default();
    [of("updatedAt"), of("headRefOid"), rollup(node)].join(" ")
}

/// All that a row shows of its plain fields, but for [`merges`]. GitHub moves no
/// `updatedAt` when the merge queue goes on, or it is to go in by itself.
pub(super) fn shown(node: &Value) -> String {
    let more = [
        "state",
        "issueState",
        "stateReason",
        "title",
        "isDraft",
        "isInMergeQueue",
        "reviewDecision",
        "autoMergeRequest",
        "mergeQueueEntry",
    ];
    let more = more.iter().map(|field| node[field].to_string());
    let all: Vec<String> = std::iter::once(stamp(node)).chain(more).collect();
    all.join(" ")
}

/// Whether it can go in, in GitHub's words. Nothing while it works that out,
/// which it does anew each time that the base branch moves.
pub(super) fn merges(node: &Value) -> Option<String> {
    let words = [&node["mergeable"], &node["mergeStateStatus"]];
    let known = words.iter().all(|word| *word != "UNKNOWN");
    known.then(|| format!("{} {}", words[0], words[1]))
}

pub(super) fn person(node: &Value) -> Person {
    let login = node["login"].as_str().unwrap_or("ghost");
    let app = node["__typename"] == "Bot";
    let name = node["name"].as_str().map(str::trim);
    Person {
        id: if app {
            format!("app/{login}")
        } else {
            login.to_string()
        },
        name: name.filter(|n| !n.is_empty()).unwrap_or(login).to_string(),
        avatar_url: some(&node["avatarUrl"]),
    }
}

/// The checks of a commit, each as its last run. Nothing for a commit without
/// any, and when some were kept back. Past a hundred they are GitHub's own
/// counts.
pub(super) fn checks(rollup: &Value) -> Option<Checks> {
    let contexts = &rollup["contexts"];
    let all = contexts["totalCount"].as_u64().filter(|n| *n > 0)?;
    if nodes(contexts).iter().any(Value::is_null) {
        return None;
    }
    let mut c = Checks::default();
    let mut waiting = 0;
    let mut add = |state: &str, n: u64| {
        if matches!(state, "WAITING" | "EXPECTED") {
            waiting += n;
        }
        match state {
            "NEUTRAL" => {}
            state => match Outcome::of_count(state) {
                Outcome::Passed => c.passed += n,
                Outcome::Failed | Outcome::Cancelled => c.failed += n,
                Outcome::Running => c.running += n,
                Outcome::Skipped => {}
            },
        }
    };
    if all > 100 {
        for key in ["checkRunCountsByState", "statusContextCountsByState"] {
            for row in contexts[key].as_array().into_iter().flatten() {
                let state = row["state"].as_str().unwrap_or_default();
                add(state, row["count"].as_u64().unwrap_or(0));
            }
        }
    } else {
        for node in last_runs(rollup) {
            add(state_of(node), 1);
        }
    }
    c.total = c.passed + c.failed + c.running;
    c.waiting = Some(waiting).filter(|n| *n > 0);
    Some(c)
}

/// The checks in these [`PARTS`].
pub(super) fn checks_in(parts: &Value) -> Checks {
    checks(&newest_commit(parts)["statusCheckRollup"]).unwrap_or_default()
}

/// How a check stands. One that is not done has no conclusion yet.
pub(super) fn state_of(check: &Value) -> &str {
    let state = if check["__typename"] == "StatusContext" {
        &check["state"]
    } else if check["status"] == "COMPLETED" {
        &check["conclusion"]
    } else {
        &check["status"]
    };
    state.as_str().unwrap_or_default()
}

fn state(node: &Value) -> State {
    let category = match facts::state(node).as_str() {
        "MERGED" => Category::Merged,
        "CLOSED" => Category::Closed,
        _ if node["isDraft"] == true => Category::Draft,
        _ => Category::Open,
    };
    let name = match node["stateReason"].as_str() {
        Some("NOT_PLANNED") => Some("Not planned"),
        Some("DUPLICATE") => Some("Duplicate"),
        _ => None,
    };
    State {
        category,
        name: name.map(str::to_string),
    }
}

fn review(node: &Value, parts: Option<&Value>, me: &Me, wants_me: bool) -> Review {
    let none = Value::Null;
    let parts = parts.unwrap_or(&none);
    let asked = nodes(&parts["reviewRequests"]);
    let wants_me = wants_me
        || asked.iter().any(|r| {
            let login = r["requestedReviewer"]["login"].as_str();
            login.is_some_and(|login| login.eq_ignore_ascii_case(&me.login))
        });
    // Without a rule of the branch GitHub decides nothing: the reviews do.
    let said = |state: &str| {
        let all = nodes(&parts["latestOpinionatedReviews"]);
        all.iter().any(|r| r["state"] == state)
    };
    let state = match node["reviewDecision"].as_str() {
        Some("APPROVED") => ReviewState::Approved,
        Some("CHANGES_REQUESTED") => ReviewState::ChangesRequested,
        Some("REVIEW_REQUIRED") => ReviewState::Waiting,
        _ if said("CHANGES_REQUESTED") => ReviewState::ChangesRequested,
        _ if said("APPROVED") => ReviewState::Approved,
        _ if !asked.is_empty() || wants_me => ReviewState::Waiting,
        _ => ReviewState::None,
    };
    Review {
        state,
        wants_me: wants_me.then_some(true),
    }
}

fn merge(node: &Value, checks: Option<&Checks>) -> Merge {
    let status = node["mergeStateStatus"].as_str().unwrap_or("UNKNOWN");
    let running = checks.is_some_and(|c| c.running > 0) || rollup(node) == "PENDING";
    let lower = |value: &Value| some(value).map(|word| word.to_ascii_lowercase());
    let auto = lower(&node["autoMergeRequest"]["mergeMethod"]).map(|method| AutoMerge { method });
    let entry = &node["mergeQueueEntry"];
    let queue = entry["position"].as_u64().zip(lower(&entry["state"]));
    let queue = queue.map(|(position, state)| Queued { position, state });
    let state = match status {
        _ if node["isInMergeQueue"] == true => {
            return Merge {
                state: MergeState::Waiting,
                name: Some("queued".into()),
                auto,
                queue,
            };
        }
        _ if node["mergeable"] == "CONFLICTING" => MergeState::Conflict,
        _ if node["mergeable"] == "UNKNOWN" => MergeState::Unknown,
        _ if node["isDraft"] == true => MergeState::Blocked,
        "CLEAN" | "HAS_HOOKS" | "UNSTABLE" => MergeState::Ready,
        "DIRTY" => MergeState::Conflict,
        "BLOCKED" if running => MergeState::Waiting,
        "BLOCKED" | "BEHIND" | "DRAFT" => MergeState::Blocked,
        _ => MergeState::Unknown,
    };
    Merge {
        state,
        name: Some(status.to_ascii_lowercase()),
        auto,
        queue,
    }
}

/// The first that fits. While GitHub is still working out whether it can go in,
/// only what is known without that.
fn waits_for(
    node: &Value,
    draft: bool,
    checks: Option<&Checks>,
    review: &Review,
    merge: &Merge,
) -> Option<WaitsFor> {
    // Before its checks are read one by one there is their one word.
    let (failed, running) = match checks {
        Some(c) => (c.failed > 0, c.running > 0),
        None => match rollup(node) {
            "FAILURE" | "ERROR" => (true, false),
            "PENDING" | "EXPECTED" => (false, true),
            _ => (false, false),
        },
    };
    let name = merge.name.as_deref();
    Some(match (merge.state, review.state) {
        (MergeState::Conflict, _) => WaitsFor::Conflict,
        _ if failed => WaitsFor::FailedChecks,
        (_, ReviewState::ChangesRequested) => WaitsFor::ChangesRequested,
        _ if draft => WaitsFor::Draft,
        _ if review.wants_me == Some(true) => WaitsFor::MyReview,
        _ if running => WaitsFor::RunningChecks,
        (_, ReviewState::Waiting) => WaitsFor::Review,
        (MergeState::Blocked, _) if name == Some("behind") => WaitsFor::Behind,
        (MergeState::Waiting, _) if name == Some("queued") => WaitsFor::Queue,
        (MergeState::Waiting, _) => WaitsFor::Checks,
        (MergeState::Ready, _) => WaitsFor::Ready,
        (MergeState::Blocked, _) => WaitsFor::Blocked,
        (MergeState::Unknown, _) => return None,
    })
}

/// The row of a node of [`FIELDS`], with its [`PARTS`] once they are read.
/// `wants_me`: the search that found it says that this account's review is
/// asked for, which counts its teams too. Nothing for a node GitHub kept back.
pub(super) fn row(me: &Me, node: &Value, parts: Option<&Value>, wants_me: bool) -> Option<Item> {
    let kind = match node["__typename"].as_str()? {
        "PullRequest" => Kind::PullRequest,
        "Issue" => Kind::Issue,
        _ => return None,
    };
    let scope = some(&node["repository"]["nameWithOwner"])?;
    let number = node["number"].as_u64()?;
    let state = state(node);
    let pull = kind == Kind::PullRequest;
    let open = matches!(state.category, Category::Open | Category::Draft);
    let checks = parts.and_then(|p| checks(&newest_commit(p)["statusCheckRollup"]));
    let review = pull.then(|| review(node, parts, me, wants_me));
    let merge = (pull && open).then(|| merge(node, checks.as_ref()));
    let waits_for = review.as_ref().zip(merge.as_ref()).and_then(|(r, m)| {
        let draft = state.category == Category::Draft;
        waits_for(node, draft, checks.as_ref(), r, m)
    });
    let milestone = some(&node["milestone"]["title"]).map(|value| {
        vec![Field {
            name: "milestone".into(),
            value,
        }]
    });
    Some(Item {
        id: id_of(kind, &me.host, &scope, number),
        kind,
        provider: "github".into(),
        host: me.host.clone(),
        key: number.to_string(),
        label: format!("#{number}"),
        url: text(&node["url"]),
        title: text(&node["title"]),
        stack: None,
        reference: some(&node["id"]),
        account: Some(me.login.clone()),
        author: Some(person(&node["author"])),
        assignees: parts.map(|p| nodes(&p["assignees"]).iter().map(person).collect()),
        created_at: text(&node["createdAt"]),
        updated_at: text(&node["updatedAt"]),
        comments: parts.and_then(|p| p["said"]["totalCount"].as_u64()),
        labels: parts.map(|p| labels(&p["labels"])),
        branch: pull.then(|| Branch {
            head: text(&node["headRefName"]),
            base: text(&node["baseRefName"]),
            head_sha: text(&node["headRefOid"]),
            base_sha: some(&node["baseRefOid"]),
            fork: (node["isCrossRepository"] == true).then_some(true),
        }),
        review,
        merge,
        waits_for,
        size: parts.filter(|_| pull).and_then(size),
        private: node["repository"]["isPrivate"].as_bool(),
        fields: milestone,
        state,
        checks,
        scope,
    })
}

fn labels(connection: &Value) -> Vec<Label> {
    let all = nodes(connection).iter();
    all.map(|l| Label {
        name: text(&l["name"]),
        color: some(&l["color"]).map(|color| format!("#{color}")),
    })
    .collect()
}

fn size(parts: &Value) -> Option<Size> {
    Some(Size {
        additions: parts["additions"].as_u64()?,
        deletions: parts["deletions"].as_u64()?,
        files: parts["changedFiles"].as_u64()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn me() -> Me {
        Me {
            host: "github.com".into(),
            login: "ana".into(),
            key: "k".into(),
            since: crate::reads::kept::Order::next(),
        }
    }

    fn pull(over: Value) -> Value {
        let mut node = json!({
            "__typename": "PullRequest", "id": "PR_1", "number": 482, "title": "Retry", "url": "https://github.com/Acme/Shop/pull/482",
            "state": "OPEN", "isDraft": false, "createdAt": "2026-12-18T14:52:00Z", "updatedAt": "2026-12-18T16:40:00Z",
            "headRefName": "backoff", "baseRefName": "main", "headRefOid": "9f2c1ab", "baseRefOid": "1111111", "isCrossRepository": false,
            "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "isInMergeQueue": false, "reviewDecision": null,
            "repository": { "nameWithOwner": "Acme/Shop", "isPrivate": true },
            "author": { "__typename": "Bot", "login": "acme-agent", "avatarUrl": "https://a.test/1" },
        });
        for (key, value) in over.as_object().unwrap() {
            node[key] = value.clone();
        }
        node
    }

    fn run(name: &str, status: &str, conclusion: Value, started: &str) -> Value {
        json!({ "__typename": "CheckRun", "name": name, "status": status, "conclusion": conclusion, "startedAt": started,
            "checkSuite": { "workflowRun": { "event": "push", "workflow": { "name": "CI" } } } })
    }

    fn rolled(runs: Vec<Value>) -> Value {
        json!({ "contexts": { "totalCount": runs.len(), "nodes": runs } })
    }

    #[test]
    fn a_row_has_its_whole_address() {
        let row = row(&me(), &pull(json!({})), None, false).unwrap();
        assert_eq!(row.id, "pull_request:github.com/acme/shop#482");
        assert_eq!(
            (row.host.as_str(), row.scope.as_str()),
            ("github.com", "Acme/Shop")
        );
        let said = serde_json::to_value(&row).unwrap();
        assert_eq!(said["ref"], "PR_1");
        assert_eq!(said["author"]["id"], "app/acme-agent");
        // What was not read is left out, not empty.
        for field in ["labels", "checks", "assignees", "size", "stack", "comments"] {
            assert!(said.get(field).is_none(), "{field}");
        }
    }

    #[test]
    fn the_count_of_checks_adds_up() {
        let at = "2026-12-18T16:00:00Z";
        let c = checks(&rolled(vec![
            run("Lint", "COMPLETED", json!("SUCCESS"), at),
            run("e2e", "COMPLETED", json!("FAILURE"), at),
            run("e2e", "IN_PROGRESS", Value::Null, "2026-12-18T16:30:00Z"),
            run("Docs", "COMPLETED", json!("SKIPPED"), at),
            run("Links", "COMPLETED", json!("NEUTRAL"), at),
            run("Deploy", "WAITING", Value::Null, at),
            json!({ "__typename": "StatusContext", "context": "ci", "state": "ERROR", "createdAt": at }),
            // Required, and not reported yet.
            json!({ "__typename": "StatusContext", "context": "cla", "state": "EXPECTED", "createdAt": at }),
        ]))
        .unwrap();
        assert_eq!((c.passed, c.failed, c.running), (1, 1, 3));
        assert_eq!((c.total, c.waiting), (5, Some(2)));
        // A part kept back, and no checks at all.
        assert_eq!(checks(&rolled(vec![Value::Null])), None);
        assert_eq!(checks(&Value::Null), None);
        let many = json!({ "contexts": { "totalCount": 140, "nodes": [],
            "checkRunCountsByState": [{ "state": "SUCCESS", "count": 130 }, { "state": "SKIPPED", "count": 5 }, { "state": "QUEUED", "count": 5 }] } });
        let c = checks(&many).unwrap();
        assert_eq!((c.total, c.passed, c.running), (135, 130, 5));
    }

    #[test]
    fn whether_it_can_go_in() {
        let of = |over: Value| {
            let merge = row(&me(), &pull(over), None, false).unwrap().merge;
            merge.map(|m| m.state)
        };
        assert_eq!(of(json!({})), Some(MergeState::Ready));
        // GitHub is still working it out.
        let unknown = json!({ "mergeable": "UNKNOWN", "mergeStateStatus": "DIRTY" });
        assert_eq!(of(unknown), Some(MergeState::Unknown));
        let conflict = json!({ "mergeable": "CONFLICTING", "mergeStateStatus": "DIRTY" });
        assert_eq!(of(conflict), Some(MergeState::Conflict));
        let blocked = json!({ "mergeStateStatus": "BLOCKED" });
        assert_eq!(of(blocked), Some(MergeState::Blocked));
        let running =
            json!({ "mergeStateStatus": "BLOCKED", "statusCheckRollup": { "state": "PENDING" } });
        assert_eq!(of(running), Some(MergeState::Waiting));
        assert_eq!(
            of(json!({ "isInMergeQueue": true })),
            Some(MergeState::Waiting)
        );
        assert_eq!(of(json!({ "isDraft": true })), Some(MergeState::Blocked));
        assert_eq!(of(json!({ "state": "MERGED" })), None);
    }

    #[test]
    fn how_it_goes_in_by_itself() {
        let of = |over: Value| row(&me(), &pull(over), None, false).unwrap().merge.unwrap();
        let by_hand = of(json!({ "autoMergeRequest": null, "mergeQueueEntry": null }));
        assert_eq!((by_hand.auto, by_hand.queue), (None, None));
        let auto = of(json!({ "autoMergeRequest": { "mergeMethod": "SQUASH" } }));
        assert_eq!(auto.auto.unwrap().method, "squash");
        let entry = json!({ "position": 3, "state": "AWAITING_CHECKS" });
        let queued = of(json!({ "isInMergeQueue": true, "mergeQueueEntry": entry }));
        assert_eq!(queued.name.as_deref(), Some("queued"));
        let queue = queued.queue.unwrap();
        assert_eq!(
            (queue.position, queue.state.as_str()),
            (3, "awaiting_checks")
        );
    }

    /// What GitHub says of a case of the shared table.
    #[cfg(unix)]
    fn waits_for_of(case: &Value) -> Value {
        let item = &case["item"];
        let status = match item["merge"]["state"].as_str().unwrap() {
            _ if case["behind"] == true => "BEHIND",
            "ready" => "CLEAN",
            "conflict" => "DIRTY",
            "blocked" | "waiting" => "BLOCKED",
            _ => "UNKNOWN",
        };
        let queue = &item["merge"]["queue"];
        let waiting = item["merge"]["state"] == "waiting";
        let category = &item["state"]["category"];
        let node = pull(json!({
            "state": if category == "merged" { "MERGED" } else { "OPEN" },
            "isDraft": category == "draft",
            "mergeStateStatus": status,
            "mergeable": match status { "DIRTY" => "CONFLICTING", "UNKNOWN" => "UNKNOWN", _ => "MERGEABLE" },
            "isInMergeQueue": queue.is_object(),
            "mergeQueueEntry": queue,
            "statusCheckRollup": { "state": if waiting { "PENDING" } else { "SUCCESS" } },
            "reviewDecision": match item["review"]["state"].as_str() {
                Some("approved") => "APPROVED",
                Some("changes_requested") => "CHANGES_REQUESTED",
                Some("waiting") => "REVIEW_REQUIRED",
                _ => "",
            },
        }));
        let runs = [
            ("passed", "SUCCESS"),
            ("failed", "FAILURE"),
            ("running", ""),
        ];
        let runs = runs.iter().flat_map(|(field, end)| {
            let count = item["checks"][field].as_u64().unwrap_or(0);
            (0..count).map(move |n| {
                let name = format!("{field} {n}");
                let at = "2026-12-18T16:00:00Z";
                match *end {
                    "" => run(&name, "IN_PROGRESS", Value::Null, at),
                    end => run(&name, "COMPLETED", json!(end), at),
                }
            })
        });
        let rollup = rolled(runs.collect());
        let parts =
            json!({ "commits": { "nodes": [{ "commit": { "statusCheckRollup": rollup } }] } });
        let mine = item["review"]["wants_me"] == true;
        let row = row(&me(), &node, Some(&parts), mine).unwrap();
        serde_json::to_value(row).unwrap()["waits_for"].clone()
    }

    #[cfg(unix)]
    #[test]
    fn what_it_waits_for_is_the_shared_word() {
        for case in super::super::vectors::cases("waits_for") {
            assert_eq!(waits_for_of(&case), case["word"], "{}", case["name"]);
        }
    }

    #[test]
    fn what_it_waits_for_before_its_checks_are_read() {
        let of = |state: &str| {
            let node = pull(json!({ "statusCheckRollup": { "state": state } }));
            row(&me(), &node, None, false).unwrap().waits_for
        };
        assert_eq!(of("FAILURE"), Some(WaitsFor::FailedChecks));
        assert_eq!(of("PENDING"), Some(WaitsFor::RunningChecks));
        assert_eq!(of("SUCCESS"), Some(WaitsFor::Ready));
        // An issue says that it waits for nothing, and doesn't leave it out.
        let issue = json!({ "__typename": "Issue", "issueState": "OPEN" });
        let said = serde_json::to_value(row(&me(), &pull(issue), None, false)).unwrap();
        assert_eq!(said.get("waits_for"), Some(&Value::Null));
    }

    #[test]
    fn whose_review_it_waits_for() {
        let of = |decision: Value, parts: Value, found: bool| {
            let node = pull(json!({ "reviewDecision": decision }));
            let review = row(&me(), &node, Some(&parts), found).unwrap().review;
            let review = review.unwrap();
            (review.state, review.wants_me)
        };
        let asked =
            json!({ "reviewRequests": { "nodes": [{ "requestedReviewer": { "login": "Ana" } }] } });
        assert_eq!(
            of(Value::Null, asked, false),
            (ReviewState::Waiting, Some(true))
        );
        // Through a team, which only the search knows.
        assert_eq!(
            of(json!("REVIEW_REQUIRED"), json!({}), true),
            (ReviewState::Waiting, Some(true))
        );
        // Nobody has to review it, and somebody did.
        let said = json!({ "latestOpinionatedReviews": { "nodes": [{ "state": "APPROVED" }] } });
        assert_eq!(of(Value::Null, said, false), (ReviewState::Approved, None));
        assert_eq!(of(Value::Null, json!({}), false), (ReviewState::None, None));
    }

    #[test]
    fn a_check_that_ends_moves_the_stamp() {
        let of = |over: Value| stamp(&pull(over));
        let state = |state: &str| json!({ "statusCheckRollup": { "state": state } });
        assert_ne!(of(state("PENDING")), of(state("SUCCESS")));
        let elsewhere = json!({ "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "SUCCESS" } } }] } });
        assert_eq!(of(state("SUCCESS")), of(elsewhere));
    }
}
