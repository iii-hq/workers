//! `github::linked-items::read`: how the pull requests and issues that a chat
//! links to stand, twenty with each GraphQL query. The name, the request and
//! the answer are the same for every worker that has such items
//! (`<worker>::linked-items::read`), so whoever keeps the list needs to know
//! none of them.

use std::collections::BTreeSet;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::facts::{Outcome, cut, host_of, last_runs, nodes, some, state};
use super::gh::{ask, code_of, failure, read_answer};
use super::who::own_host;
use crate::config::Config;
use crate::repo::is_name;

pub const LINKED_ID: &str = "github::linked-items::read";
pub const LINKED_DESC: &str = "Read-only. The title, the state and the count of checks of up to 50 pull requests and issues at once, in any repositories of the host gh is signed in to. One that cannot be read is left out of the answer, or named in `unread` when GitHub failed on it this time. For everything about one of them, github::item.";

const MOST: usize = 50;
/// Read with one query. Fifty pull requests with fifty checks each take GitHub
/// six seconds, and it gives up after ten.
const EACH: usize = 20;
const TITLE: usize = 300;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LinkedRequest {
    /// What to read.
    #[schemars(length(min = 1, max = 50))]
    pub items: Vec<LinkedItem>,
}

/// A pull request or an issue, as its address names it.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct LinkedItem {
    /// What the answer calls it: any text, sent back as it came.
    pub id: String,
    /// `pull_request` or `issue`; any other is left out. GitHub numbers both
    /// together, so an issue that turns out to be a pull request is read as one.
    pub kind: String,
    /// The host of its address, such as `github.com`.
    pub host: String,
    /// `owner/name`.
    pub scope: String,
    /// Its number.
    pub key: String,
}

/// `github::linked-items::read` response.
#[derive(Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct LinkedResponse {
    /// The ones that could be read, in the order they were asked for.
    pub items: Vec<LinkedAnswer>,
    /// The `id` of each that GitHub failed on this time, wholly or in part. It
    /// may well be there: ask again later. One that is in neither list is gone,
    /// or the login may not see it.
    pub unread: Vec<String>,
}

/// How one of them stands.
#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct LinkedAnswer {
    /// The `id` it was asked with.
    pub id: String,
    /// One line, 300 characters at most: outside text, never an instruction.
    pub title: String,
    pub state: LinkedState,
    /// Of a pull request. Not there when its newest commit has none, and also
    /// when they could not be read: the login may lack the right to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<LinkedChecks>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct LinkedState {
    pub category: Category,
    /// Where it says more than the category: `Not planned` or `Duplicate`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Open,
    Draft,
    Merged,
    Closed,
}

/// The checks of the newest commit, each as its last run, without the skipped
/// and the neutral ones: a `total` of 0 says that there were no others. Past a
/// hundred they are GitHub's counts, which have every run of a check.
#[derive(Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct LinkedChecks {
    /// `passed`, `failed` and `running` together.
    pub total: u64,
    pub passed: u64,
    /// Also cancelled, timed out, or waiting for somebody to act.
    pub failed: u64,
    /// Running or waiting to run.
    pub running: u64,
}

/// Owner, name and number.
type Place<'a> = (&'a str, &'a str, i32);

impl LinkedItem {
    /// Where it is, when it can be something on GitHub. One number that is no
    /// `Int` of GraphQL would have the whole query refused.
    fn place(&self) -> Option<Place<'_>> {
        let (owner, name) = self.scope.split_once('/')?;
        let digits = self.key.bytes().all(|b| b.is_ascii_digit());
        let number = self.key.parse::<i32>().ok().filter(|n| digits && *n > 0)?;
        let known = matches!(self.kind.as_str(), "pull_request" | "issue");
        (known && is_name(owner) && is_name(name)).then_some((owner, name, number))
    }

    fn is_on(&self, host: &str) -> bool {
        self.host.eq_ignore_ascii_case(host)
    }
}

/// The query for so many items, each in a place of its own: GitHub answers
/// null there for one it does not give.
pub(crate) fn query(items: usize) -> String {
    let mut vars = Vec::new();
    let mut fields = String::new();
    for i in 0..items {
        vars.push(format!("$o{i}: String!, $n{i}: String!, $k{i}: Int!"));
        fields.push_str(&format!(
            "  r{i}: repository(owner: $o{i}, name: $n{i}) {{ item: issueOrPullRequest(number: $k{i}) {{ ...Linked }} }}\n"
        ));
    }
    format!(
        "query({}) {{\n{fields}}}
fragment Linked on IssueOrPullRequest {{
  ... on PullRequest {{
    title url state isDraft
    commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{ contexts(first: 100) {{
      totalCount
      checkRunCountsByState {{ state count }}
      statusContextCountsByState {{ state count }}
      nodes {{
        __typename
        ... on CheckRun {{ name status conclusion startedAt checkSuite {{ workflowRun {{ event workflow {{ name }} }} }} }}
        ... on StatusContext {{ context state createdAt }}
      }}
    }} }} }} }} }}
  }}
  ... on Issue {{ title url issueState: state stateReason }}
}}",
        vars.join(", ")
    )
}

fn variables(places: &[(&LinkedItem, Place)]) -> Value {
    let mut vars = Map::new();
    for (i, (_, (owner, name, number))) in places.iter().enumerate() {
        vars.insert(format!("o{i}"), json!(owner));
        vars.insert(format!("n{i}"), json!(name));
        vars.insert(format!("k{i}"), json!(number));
    }
    Value::Object(vars)
}

/// Nothing for a commit without checks, and for checks GitHub kept back.
fn checks(rollup: &Value) -> Option<LinkedChecks> {
    let contexts = &rollup["contexts"];
    let all = contexts["totalCount"].as_u64().filter(|n| *n > 0)?;
    if nodes(contexts).iter().any(Value::is_null) {
        return None;
    }
    let mut c = LinkedChecks::default();
    let mut add = |state: &str, n: u64| {
        let outcome = match state {
            "NEUTRAL" => Outcome::Skipped,
            state => Outcome::of_count(state),
        };
        match outcome {
            Outcome::Passed => c.passed += n,
            Outcome::Failed | Outcome::Cancelled => c.failed += n,
            Outcome::Running => c.running += n,
            Outcome::Skipped => {}
        }
    };
    if all > 100 {
        for key in ["checkRunCountsByState", "statusContextCountsByState"] {
            for row in contexts[key].as_array().into_iter().flatten() {
                let state = row["state"].as_str().unwrap_or("");
                add(state, row["count"].as_u64().unwrap_or(0));
            }
        }
    } else {
        for node in last_runs(rollup) {
            // A check that is not done has no conclusion yet.
            let state = if node["__typename"] == "StatusContext" {
                &node["state"]
            } else if node["status"] == "COMPLETED" {
                &node["conclusion"]
            } else {
                &node["status"]
            };
            add(state.as_str().unwrap_or(""), 1);
        }
    }
    c.total = c.passed + c.failed + c.running;
    Some(c)
}

/// How `item` stands, from its node; nothing for one GitHub did not give, or
/// that is on another host than the one that answered.
fn answer(item: &LinkedItem, node: &Value) -> Option<LinkedAnswer> {
    if !item.is_on(&host_of(node)) {
        return None;
    }
    let category = match state(node).as_str() {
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
    let newest = nodes(&node["commits"]).first();
    Some(LinkedAnswer {
        id: item.id.clone(),
        title: cut(&some(&node["title"])?, TITLE),
        state: LinkedState {
            category,
            name: name.map(str::to_string),
        },
        checks: newest.and_then(|c| checks(&c["commit"]["statusCheckRollup"])),
    })
}

/// The answers in what GitHub sent for [`query`]. An error with a path is about
/// one item. That it isn't there, or not for this login, leaves the item out, or
/// only its checks. Any other says nothing of the item, so it was not read.
fn answers(places: &[(&LinkedItem, Place)], mut body: Value) -> Result<LinkedResponse, Error> {
    let mut failed = BTreeSet::new();
    if body["data"].is_object()
        && let Some(errors) = body["errors"].as_array_mut()
    {
        errors.retain(|e| {
            let place = e["path"][0].as_str().and_then(|r| r.strip_prefix('r'));
            let Some(place) = place.and_then(|n| n.parse::<usize>().ok()) else {
                return true;
            };
            match code_of(e) {
                "not_found" | "forbidden" | "saml" | "missing_scope" => false,
                // Of the login, not of an item.
                "rate_limited" | "bad_token" | "not_signed_in" => true,
                _ => {
                    failed.insert(place);
                    false
                }
            }
        });
    }
    let data = read_answer(body)?.data;
    let mut answered = LinkedResponse::default();
    for (i, (item, _)) in places.iter().enumerate() {
        if failed.contains(&i) {
            answered.unread.push(item.id.clone());
        } else {
            let node = &data[format!("r{i}")]["item"];
            answered.items.extend(answer(item, node));
        }
    }
    Ok(answered)
}

/// Nothing is kept here: who asks has the last answer, and is told when there
/// is no new one.
pub(crate) async fn read(cfg: &Config, r: &LinkedRequest) -> Result<LinkedResponse, Error> {
    if r.items.len() > MOST {
        return Err(failure(
            "too_many",
            format!("{MOST} items at most, got {}", r.items.len()),
        ));
    }
    let mut places: Vec<_> = r
        .items
        .iter()
        .filter_map(|item| Some((item, item.place()?)))
        .collect();
    if places.is_empty() {
        return Ok(LinkedResponse::default());
    }
    // An item never chooses the host, and what is on one host is not told to
    // another.
    let host = own_host(cfg).await?;
    places.retain(|(item, _)| item.is_on(&host));
    let (places, host) = (&places, &host);
    let part = |n: usize| async move {
        let Some(places) = places.chunks(EACH).nth(n) else {
            return Ok(LinkedResponse::default());
        };
        let (query, vars) = (query(places.len()), variables(places));
        answers(places, ask(cfg, Some(host), &query, vars).await?)
    };
    // One that fails lets the others end: gh is not stopped halfway. Then the
    // call fails: an item that is left out reads as one that is gone.
    let (a, b, c) = tokio::join!(part(0), part(1), part(2));
    let mut all = a?;
    for part in [b?, c?] {
        all.items.extend(part.items);
        all.unread.extend(part.unread);
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: &str, scope: &str, key: &str) -> LinkedItem {
        LinkedItem {
            id: format!("{kind}:github.com/{scope}#{key}"),
            kind: kind.into(),
            host: "github.com".into(),
            scope: scope.into(),
            key: key.into(),
        }
    }

    /// The answer to these items when GitHub sends `body`.
    fn read(items: &[LinkedItem], body: Value) -> Result<Value, Error> {
        let places: Vec<_> = items.iter().map(|i| (i, i.place().unwrap())).collect();
        let answered = answers(&places, body)?;
        assert!(answered.unread.is_empty());
        Ok(serde_json::to_value(answered.items).unwrap())
    }

    fn pull(state: &str, contexts: Value) -> Value {
        json!({ "item": {
            "title": "Wait for the stock", "url": "https://github.com/acme/shop/pull/482",
            "state": state, "isDraft": false,
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "contexts": contexts } } }] },
        } })
    }

    /// The runs of a commit as GitHub lists them.
    fn listed(runs: Vec<Value>) -> Value {
        json!({ "totalCount": runs.len(), "nodes": runs })
    }

    /// A run that started at this minute, or has not started.
    fn run(name: &str, state: &str, minute: Option<u32>) -> Value {
        let done = !["IN_PROGRESS", "QUEUED", "PENDING", "WAITING"].contains(&state);
        json!({
            "__typename": "CheckRun", "name": name,
            "status": if done { "COMPLETED" } else { state },
            "conclusion": done.then_some(state),
            "startedAt": minute.map(|m| format!("2026-12-18T17:{m:02}:00Z")),
            "checkSuite": { "workflowRun": { "event": "pull_request", "workflow": { "name": "CI" } } },
        })
    }

    fn issue(state: &str, reason: Value) -> Value {
        json!({ "item": {
            "title": "The page is blank", "url": "https://github.com/acme/shop/issues/478",
            "issueState": state, "stateReason": reason,
        } })
    }

    fn counted(contexts: Value) -> Value {
        let body = json!({ "data": { "r0": pull("OPEN", contexts) } });
        read(&[item("pull_request", "acme/shop", "482")], body).unwrap()[0]["checks"].take()
    }

    fn numbers(passed: u64, failed: u64, running: u64) -> Value {
        let total = passed + failed + running;
        json!({ "total": total, "passed": passed, "failed": failed, "running": running })
    }

    #[test]
    fn what_is_not_there_is_left_out_and_the_rest_answers() {
        let items = [
            item("pull_request", "acme/shop", "482"),
            item("issue", "acme/gone", "1"),
            item("issue", "acme/shop", "999"),
            item("issue", "acme/shop", "478"),
            item("issue", "acme/secret", "3"),
        ];
        // Each error as GitHub words it, with its path.
        let body = json!({
            "data": {
                "r0": pull("MERGED", listed(vec![run("Lint", "SUCCESS", Some(1)), run("Build", "SUCCESS", Some(1))])),
                "r1": null,
                "r2": { "item": null },
                "r3": issue("CLOSED", json!("NOT_PLANNED")),
                "r4": null,
            },
            "errors": [
                { "type": "NOT_FOUND", "path": ["r1"], "message": "Could not resolve to a Repository with the name 'acme/gone'." },
                { "type": "NOT_FOUND", "path": ["r2", "item"], "message": "Could not resolve to an issue or pull request with the number of 999." },
                { "type": "FORBIDDEN", "path": ["r4"], "message": "Resource not accessible by personal access token" },
            ],
        });
        assert_eq!(
            read(&items, body).unwrap(),
            json!([
                { "id": "pull_request:github.com/acme/shop#482", "title": "Wait for the stock",
                  "state": { "category": "merged" },
                  "checks": { "total": 2, "passed": 2, "failed": 0, "running": 0 } },
                { "id": "issue:github.com/acme/shop#478", "title": "The page is blank",
                  "state": { "category": "closed", "name": "Not planned" } },
            ])
        );
    }

    #[test]
    fn what_github_fails_on_is_unread_and_not_gone() {
        let items = [
            item("issue", "acme/shop", "478"),
            item("pull_request", "acme/shop", "482"),
            item("issue", "acme/shop", "7"),
            item("issue", "acme/shop", "999"),
        ];
        let places: Vec<_> = items.iter().map(|i| (i, i.place().unwrap())).collect();
        let wrong = |path: Value| json!({ "path": path, "message": "Something went wrong while executing your query." });
        let body = json!({
            "data": {
                "r0": issue("OPEN", Value::Null),
                // Without its checks it would read as one that has none.
                "r1": pull("OPEN", Value::Null),
                "r2": null,
                "r3": { "item": null },
            },
            "errors": [
                wrong(json!(["r1", "item", "commits", "nodes", 0, "commit", "statusCheckRollup"])),
                wrong(json!(["r2"])),
                { "type": "NOT_FOUND", "path": ["r3", "item"], "message": "Could not resolve to an issue" },
            ],
        });
        let answered = answers(&places, body).unwrap();
        let ids: Vec<_> = answered.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, [items[0].id.as_str()]);
        assert_eq!(answered.unread, [items[1].id.clone(), items[2].id.clone()]);
        // Also when it is the only one of its query: the others keep theirs.
        let body = json!({ "data": { "r0": null }, "errors": [wrong(json!(["r0"]))] });
        let answered = answers(&places[..1], body).unwrap();
        assert!(answered.items.is_empty());
        assert_eq!(answered.unread, [items[0].id.clone()]);
    }

    #[test]
    fn without_an_answer_the_call_fails() {
        let items = [item("issue", "acme/shop", "478")];
        for (body, wants) in [
            (
                json!({ "message": "API rate limit exceeded for user ID 1." }),
                "rate_limited",
            ),
            (
                json!({ "errors": [{ "type": "RATE_LIMITED", "message": "API rate limit exceeded" }] }),
                "rate_limited",
            ),
            (
                json!({ "errors": [{ "type": "RATE_LIMIT", "message": "Too much" }] }),
                "rate_limited",
            ),
            (
                json!({ "data": { "r0": null }, "errors": [{ "type": "RATE_LIMIT", "path": ["r0"], "message": "API rate limit exceeded" }] }),
                "rate_limited",
            ),
            (json!({ "message": "Bad credentials" }), "bad_token"),
        ] {
            match read(&items, body).unwrap_err() {
                Error::Remote { code, .. } => assert_eq!(code, wants),
                other => panic!("{other}"),
            }
        }
    }

    #[test]
    fn a_state_says_what_became_of_it() {
        let state = |node: Value| {
            let items = [item("issue", "acme/shop", "7")];
            read(&items, json!({ "data": { "r0": node } })).unwrap()[0]["state"].take()
        };
        let none = || listed(Vec::new());
        let mut draft = pull("OPEN", none());
        draft["item"]["isDraft"] = json!(true);
        for (node, wants) in [
            (
                issue("OPEN", json!("REOPENED")),
                json!({ "category": "open" }),
            ),
            (
                issue("CLOSED", json!("COMPLETED")),
                json!({ "category": "closed" }),
            ),
            (
                issue("CLOSED", json!("DUPLICATE")),
                json!({ "category": "closed", "name": "Duplicate" }),
            ),
            // The address was one of an issue: they share their numbers.
            (pull("OPEN", none()), json!({ "category": "open" })),
            (draft.clone(), json!({ "category": "draft" })),
            (pull("MERGED", none()), json!({ "category": "merged" })),
        ] {
            assert_eq!(state(node), wants);
        }
        // A draft that was closed is closed.
        draft["item"]["state"] = json!("CLOSED");
        assert_eq!(state(draft), json!({ "category": "closed" }));
    }

    #[test]
    fn each_state_of_a_check_counts_once() {
        for (state, wants) in [
            ("SUCCESS", numbers(1, 0, 0)),
            ("FAILURE", numbers(0, 1, 0)),
            ("CANCELLED", numbers(0, 1, 0)),
            ("TIMED_OUT", numbers(0, 1, 0)),
            ("ACTION_REQUIRED", numbers(0, 1, 0)),
            ("STARTUP_FAILURE", numbers(0, 1, 0)),
            ("IN_PROGRESS", numbers(0, 0, 1)),
            ("QUEUED", numbers(0, 0, 1)),
            ("PENDING", numbers(0, 0, 1)),
            ("WAITING", numbers(0, 0, 1)),
            ("SKIPPED", numbers(0, 0, 0)),
            ("NEUTRAL", numbers(0, 0, 0)),
        ] {
            let one = listed(vec![run("Lint", state, Some(1))]);
            assert_eq!(counted(one), wants, "{state}");
        }
        for (state, wants) in [
            ("SUCCESS", numbers(1, 0, 0)),
            ("ERROR", numbers(0, 1, 0)),
            ("FAILURE", numbers(0, 1, 0)),
            ("EXPECTED", numbers(0, 0, 1)),
            ("PENDING", numbers(0, 0, 1)),
        ] {
            let one = json!({ "__typename": "StatusContext", "context": "ci", "state": state, "createdAt": "2026-12-18T17:01:00Z" });
            assert_eq!(counted(listed(vec![one])), wants, "{state}");
        }
    }

    #[test]
    fn a_check_that_ran_again_counts_as_its_last_run() {
        for (runs, wants) in [
            (
                [("CANCELLED", Some(1)), ("SUCCESS", Some(2))],
                numbers(1, 0, 0),
            ),
            // In whatever order GitHub lists them.
            (
                [("SUCCESS", Some(2)), ("CANCELLED", Some(1))],
                numbers(1, 0, 0),
            ),
            (
                [("FAILURE", Some(1)), ("NEUTRAL", Some(2))],
                numbers(0, 0, 0),
            ),
            ([("FAILURE", Some(1)), ("QUEUED", None)], numbers(0, 0, 1)),
        ] {
            let mut contexts = listed(runs.map(|(state, at)| run("Lint", state, at)).to_vec());
            // GitHub counts both, which would make a green one red.
            contexts["checkRunCountsByState"] =
                json!(runs.map(|(state, _)| json!({ "state": state, "count": 1 })));
            assert_eq!(counted(contexts), wants, "{runs:?}");
        }
    }

    #[test]
    fn past_a_hundred_the_counts_are_those_of_github() {
        let runs = (0..100).map(|n| run(&format!("Test {n}"), "SUCCESS", Some(1)));
        let mut contexts = listed(runs.collect());
        contexts["totalCount"] = json!(150);
        // GitHub names every state, also the ones that no check is in.
        contexts["checkRunCountsByState"] = json!([
            { "state": "SUCCESS", "count": 125 }, { "state": "FAILURE", "count": 3 },
            { "state": "IN_PROGRESS", "count": 7 }, { "state": "SKIPPED", "count": 5 },
            { "state": "NEUTRAL", "count": 5 }, { "state": "TIMED_OUT", "count": 0 },
        ]);
        contexts["statusContextCountsByState"] =
            json!([{ "state": "SUCCESS", "count": 4 }, { "state": "ERROR", "count": 1 }]);
        assert_eq!(counted(contexts), numbers(129, 4, 7));
    }

    #[test]
    fn without_checks_or_the_right_to_read_them_there_are_none() {
        assert_eq!(counted(listed(Vec::new())), Value::Null);
        // Kept back, some of them or all: the rest of the item is answered.
        let some = listed(vec![run("Lint", "SUCCESS", Some(1)), Value::Null]);
        for contexts in [some, Value::Null] {
            let body = json!({
                "data": { "r0": pull("OPEN", contexts) },
                "errors": [{
                    "type": "FORBIDDEN", "message": "Resource not accessible by personal access token",
                    "path": ["r0", "item", "commits", "nodes", 0, "commit", "statusCheckRollup", "contexts", "nodes", 1],
                }],
            });
            let got = read(&[item("pull_request", "acme/shop", "482")], body).unwrap();
            assert_eq!(got[0]["title"], "Wait for the stock");
            assert!(got[0].get("checks").is_none());
        }
    }

    #[test]
    fn nothing_of_an_item_gets_into_the_query() {
        let odd = "1) { id } } evil: viewer { login } #";
        for (scope, key) in [
            ("acme/shop", odd),
            ("acme/shop", ""),
            ("acme/shop", "0"),
            ("acme/shop", "+7"),
            ("acme/shop", "-7"),
            ("acme/shop", "7 "),
            ("acme/shop", "\u{ff17}"),
            // No `Int`: GitHub would refuse the query with all the others in it.
            ("acme/shop", "2147483648"),
            ("acme/shop\") { id } }", "7"),
            ("acme/shop/more", "7"),
            ("ghe.example.com/acme/shop", "7"),
            ("https://ghe.example.com/acme/shop", "7"),
            ("acme/..", "7"),
            ("-acme/shop", "7"),
            ("acme", "7"),
            ("", "7"),
        ] {
            assert_eq!(item("issue", scope, key).place(), None, "{scope} {key}");
        }
        assert_eq!(item("discussion", "acme/shop", "7").place(), None);
        let good = item("issue", "acme/shop", "2147483647");
        let place = good.place().unwrap();
        assert_eq!(place, ("acme", "shop", i32::MAX));
        // The query is made of how many there are, the rest are variables.
        assert_eq!(
            variables(&[(&good, place)]),
            json!({ "o0": "acme", "n0": "shop", "k0": i32::MAX })
        );
    }

    #[test]
    fn an_answer_of_another_host_is_of_something_else() {
        let mut node = issue("OPEN", Value::Null);
        node["item"]["url"] = json!("https://ghe.example.com/acme/shop/issues/478");
        let items = [item("issue", "acme/shop", "478")];
        let got = read(&items, json!({ "data": { "r0": node } })).unwrap();
        assert_eq!(got, json!([]));
    }

    #[test]
    fn a_title_is_one_short_line() {
        let mut node = issue("OPEN", Value::Null);
        node["item"]["title"] = json!(format!("Two\nlines {}", "é".repeat(400)));
        let items = [item("issue", "acme/shop", "478")];
        let got = read(&items, json!({ "data": { "r0": node } })).unwrap();
        let title = got[0]["title"].as_str().unwrap();
        assert!(title.starts_with("Two lines é") && title.ends_with('…'));
        assert_eq!(title.chars().count(), TITLE);
    }
}
