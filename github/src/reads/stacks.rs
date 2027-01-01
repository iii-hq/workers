//! The stack a pull request is in: GitHub's own one, or else the chain that the
//! open pull requests of its repository make. GitHub says nothing of a chain, so
//! one that is not sure is not told.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::facts::{cut, nodes, some};
use super::gh::graphql;
use crate::config::Config;

/// Open pull requests of a repository that go into another branch than its
/// default one. With more, no chain of them is known.
const OFF_DEFAULT: u64 = 50;

/// Not known, in none, or in this one.
pub(super) type Stack = Option<Option<LinkedStack>>;

/// Pull requests that build on each other: GitHub's own stack, or else the open
/// ones of a repository where each goes into the branch of the one below.
#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct LinkedStack {
    /// The same for every pull request in it.
    pub id: String,
    /// How many are in it.
    pub size: u64,
    /// Its place: 1 is the lowest, which is merged first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<u64>,
}

/// What GitHub says of its own stacks, which not every Enterprise server has:
/// one that doesn't would refuse the whole query.
pub(super) fn of_github<'a>(host: &str, fields: &'a str) -> &'a str {
    if host == "github.com" { fields } else { "" }
}

/// The query for what so many repositories have open beside their default
/// branch: every pull request that builds on another is in it. What it builds
/// on is found by its branch, not by a name that a fork can have too. The two
/// counts say whether the search has them all: it lags behind, and `-base:main`
/// also drops those that go into `main-next`.
pub(crate) fn chains_query(repositories: usize, host: &str) -> String {
    let own = of_github(host, " stack { id }");
    let mut vars = Vec::new();
    let mut fields = String::new();
    for i in 0..repositories {
        vars.push(format!(
            "$s{i}: String!, $o{i}: String!, $n{i}: String!, $b{i}: String!"
        ));
        fields.push_str(&format!(
            "  r{i}: search(query: $s{i}, type: ISSUE, first: {OFF_DEFAULT}) {{ nodes {{ ...Layer }} }}
  c{i}: repository(owner: $o{i}, name: $n{i}) {{ open: pullRequests(states: OPEN) {{ totalCount }} main: pullRequests(states: OPEN, baseRefName: $b{i}) {{ totalCount }} }}\n"
        ));
    }
    format!(
        "query({}) {{\n{fields}}}
fragment Layer on PullRequest {{
  number state baseRefName{own}
  baseRef {{ associatedPullRequests(states: OPEN, first: 10) {{ nodes {{ number isCrossRepository{own} }} }} }}
}}",
        vars.join(", ")
    )
}

/// The repository a pull request goes into, and its default branch.
fn base(node: &Value) -> Option<(&str, &str)> {
    let base = &node["baseRepository"];
    let main = base["defaultBranchRef"]["name"].as_str()?;
    Some((base["nameWithOwner"].as_str()?, main))
}

/// Whether others that are open decide what stack it is in: GitHub has it in
/// none of its own, and it can build on one or be built on.
fn needs_others(node: &Value) -> bool {
    let off_default = base(node).is_none_or(|(_, main)| node["baseRefName"] != main);
    node["state"] == "OPEN"
        && !node["stack"].is_object()
        && (off_default || node["isCrossRepository"] != true)
}

/// The stack of a pull request, or of an issue, which is in none. `others` is
/// what [`chains_query`] found in its repository.
pub(super) fn stack(node: &Value, others: &Value) -> Stack {
    if needs_others(node) {
        return chain(node, others);
    }
    let own = &node["stack"];
    if own.is_null() {
        return Some(None);
    }
    Some(Some(LinkedStack {
        id: some(&own["id"])?,
        size: own["size"].as_u64()?,
        position: node["stackEntry"]["position"].as_u64(),
    }))
}

/// The open pull requests that build on each other, with this one among them.
/// Nothing when they are not one line, or not all known.
fn chain(node: &Value, others: &Value) -> Stack {
    let (repo, main) = base(node)?;
    let number = node["number"].as_u64()?;
    let listed = nodes(&others["listed"]);
    let count = |of: &str| others["counts"][of]["totalCount"].as_u64();
    // A row that is out of date could make up for one that isn't there yet.
    let current = |row: &Value| row["state"] == "OPEN" && row["baseRefName"] != main;
    if count("main")? + listed.len() as u64 != count("open")? || !listed.iter().all(current) {
        return None;
    }
    // By number, what each builds on; and the ones in a stack of GitHub's own.
    let mut below = BTreeMap::new();
    let mut own = BTreeSet::new();
    for one in listed {
        let under = nodes(&one["baseRef"]["associatedPullRequests"]);
        // One that goes into another repository is not below this.
        let under: Vec<_> = under
            .iter()
            .filter(|p| p["isCrossRepository"] == false)
            .collect();
        for pull in under.iter().copied().chain([one]) {
            if pull["stack"].is_object() {
                own.insert(pull["number"].as_u64()?);
            }
        }
        let under: Option<Vec<_>> = under.iter().map(|p| p["number"].as_u64()).collect();
        below.insert(one["number"].as_u64()?, under?);
    }
    // The search may not know it yet.
    if node["baseRefName"] != main && !below.contains_key(&number) {
        return None;
    }
    let above = |n: u64| -> Vec<u64> {
        let on_it = below.iter().filter(|(_, under)| under.contains(&n));
        on_it.map(|(one, _)| *one).collect()
    };
    let mut line = vec![number];
    while let Some(next) = below.get(&line[0]).filter(|under| !under.is_empty()) {
        if next.len() > 1 || line.contains(&next[0]) {
            return None;
        }
        line.insert(0, next[0]);
    }
    while let Some(next) = above(line[line.len() - 1]).first() {
        // A branch can be the head of two, into different ones.
        if line.contains(next) || below[next].len() > 1 {
            return None;
        }
        line.push(*next);
    }
    if line.iter().any(|n| own.contains(n) || above(*n).len() > 1) {
        return None;
    }
    let position = line.iter().position(|n| *n == number)? as u64 + 1;
    Some((line.len() > 1).then(|| LinkedStack {
        id: format!("{repo}#{}", line[0]),
        size: line.len() as u64,
        position: Some(position),
    }))
}

const NOT_KNOWN: &str = "the stacks of linked pull requests are not known";

/// Whether the log didn't say this of this host within the last hour: a chat's
/// items are read after each of its turns.
fn is_news(host: &str, code: &str) -> bool {
    static TOLD: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);
    const FOR: Duration = Duration::from_secs(3_600);
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    told.retain(|_, at| at.elapsed() < FOR);
    let this = format!("{host} {code}");
    let is_news = !told.contains_key(&this);
    if is_news {
        told.insert(this, Instant::now());
    }
    is_news
}

/// The stacks of these, with one more query when others decide some of them.
/// Without its answer those are not known, and the rest still is.
pub(super) async fn stacks(cfg: &Config, host: &str, items: &[&Value]) -> Vec<Stack> {
    let others = items.iter().filter(|node| needs_others(node));
    let repos: BTreeSet<_> = others.filter_map(|node| base(node)).collect();
    let repos: Vec<_> = repos.into_iter().collect();
    let mut found = Value::Null;
    if !repos.is_empty() {
        let mut vars = Map::new();
        for (i, (repo, main)) in repos.iter().enumerate() {
            let (owner, name) = repo.split_once('/').unwrap_or_default();
            let words = format!("repo:{repo} is:pr is:open -base:{main}");
            vars.insert(format!("s{i}"), json!(words));
            vars.insert(format!("o{i}"), json!(owner));
            vars.insert(format!("n{i}"), json!(name));
            vars.insert(format!("b{i}"), json!(main));
        }
        let query = chains_query(repos.len(), host);
        let why = match graphql(cfg, Some(host), &query, Value::Object(vars)).await {
            Ok(answer) if answer.problems.is_empty() => {
                found = answer.data;
                None
            }
            // With something kept back, a chain could look shorter than it is.
            Ok(mut answer) => {
                let first = answer.problems.swap_remove(0);
                Some((first.code, first.message))
            }
            Err(Error::Remote { code, message, .. }) => Some((code, message)),
            Err(other) => Some(("failed".to_string(), other.to_string())),
        };
        if let Some((code, message)) = why {
            let repositories: Vec<_> = repos.iter().map(|(repo, _)| *repo).collect();
            let said = cut(&message, 300);
            if is_news(host, &code) {
                tracing::warn!(%host, ?repositories, %code, %said, "{NOT_KNOWN}");
            } else {
                tracing::debug!(%host, ?repositories, %code, %said, "{NOT_KNOWN}");
            }
        }
    }
    let of = |node: &Value| {
        let at = base(node).and_then(|b| repos.iter().position(|r| *r == b));
        at.map_or(
            Value::Null,
            |i| json!({ "listed": found[format!("r{i}")], "counts": found[format!("c{i}")] }),
        )
    };
    items.iter().map(|node| stack(node, &of(node))).collect()
}

#[cfg(test)]
mod tests {
    use super::super::linked::linked;
    use super::*;

    #[test]
    fn the_log_says_the_same_of_a_host_once() {
        let said = ["rate_limited", "rate_limited", "saml"].map(|code| is_news("one.test", code));
        assert_eq!(said, [true, false, true]);
        assert!(is_news("two.test", "saml"));
    }

    /// An open pull request into `base`.
    fn open(number: u64, base: &str) -> Value {
        json!({
            "state": "OPEN", "number": number, "isCrossRepository": false, "baseRefName": base,
            "baseRepository": { "nameWithOwner": "acme/shop", "defaultBranchRef": { "name": "main" } },
            "stack": null, "stackEntry": null,
        })
    }

    /// What the search finds: each of these builds on those.
    fn off_default(all: &[(u64, &[u64])]) -> Value {
        let nodes = all.iter().map(|(number, under)| {
            let under = under
                .iter()
                .map(|n| json!({ "number": n, "isCrossRepository": false, "stack": null }));
            let under = json!({ "nodes": under.collect::<Vec<_>>() });
            json!({
                "number": number, "state": "OPEN", "baseRefName": "one", "stack": null,
                "baseRef": { "associatedPullRequests": under },
            })
        });
        let nodes: Vec<_> = nodes.collect();
        json!({
            "counts": { "open": { "totalCount": nodes.len() + 4 }, "main": { "totalCount": 4 } },
            "listed": { "nodes": nodes },
        })
    }

    fn third(position: u64) -> Stack {
        Some(Some(LinkedStack {
            id: "acme/shop#1".into(),
            size: 3,
            position: Some(position),
        }))
    }

    #[test]
    fn a_chain_of_open_ones_is_a_stack_with_one_id() {
        // 4 goes into a branch that is nobody's, and 9 on another line.
        let found = off_default(&[(3, &[2]), (2, &[1]), (4, &[]), (9, &[8])]);
        assert_eq!(stack(&open(1, "main"), &found), third(1));
        assert_eq!(stack(&open(2, "one"), &found), third(2));
        assert_eq!(stack(&open(3, "two"), &found), third(3));
        assert_eq!(stack(&open(4, "release"), &found), Some(None));
        assert_eq!(stack(&open(5, "main"), &found), Some(None));
    }

    #[test]
    fn a_stack_that_is_not_sure_is_not_told() {
        // Two build on the lowest: none of the three has a place in a line.
        let two = off_default(&[(2, &[1]), (3, &[1])]);
        for node in [open(1, "main"), open(2, "one"), open(3, "one")] {
            assert_eq!(stack(&node, &two), None);
        }
        // One branch is the head of two; a circle; one the search has not yet.
        let two = off_default(&[(3, &[1, 2])]);
        for node in [open(1, "main"), open(2, "main"), open(3, "x")] {
            assert_eq!(stack(&node, &two), None);
        }
        let circle = off_default(&[(1, &[2]), (2, &[1])]);
        assert_eq!(stack(&open(1, "two"), &circle), None);
        assert_eq!(stack(&open(3, "two"), &off_default(&[(2, &[1])])), None);
        // One more is open than the search has, or one less; and no answer at all.
        for open_now in [4, 6] {
            let mut other = off_default(&[(2, &[1])]);
            other["counts"]["open"]["totalCount"] = json!(open_now);
            assert_eq!(stack(&open(1, "main"), &other), None);
        }
        // As many as there are, but one of them has ended or goes elsewhere now.
        for (field, now) in [("state", "MERGED"), ("baseRefName", "main")] {
            let mut other = off_default(&[(2, &[1]), (9, &[])]);
            other["listed"]["nodes"][1][field] = json!(now);
            assert_eq!(stack(&open(1, "main"), &other), None);
        }
        assert_eq!(stack(&open(1, "main"), &Value::Null), None);
        // GitHub has the lower two in a stack of its own, without this one.
        let mut mixed = off_default(&[(3, &[2]), (2, &[1])]);
        mixed["listed"]["nodes"][1]["stack"] = json!({ "id": "PRS_1" });
        assert_eq!(stack(&open(3, "two"), &mixed), None);
    }

    #[test]
    fn a_branch_of_a_fork_is_not_the_one_of_that_name() {
        // Out of this repository, from the branch that 2 goes into.
        let mut found = off_default(&[(2, &[7])]);
        let into = &mut found["listed"]["nodes"][0]["baseRef"];
        into["associatedPullRequests"]["nodes"][0]["isCrossRepository"] = json!(true);
        assert_eq!(stack(&open(2, "one"), &found), Some(None));
        // Nobody here can build on one that comes from a fork.
        let mut fork = open(1, "main");
        fork["isCrossRepository"] = json!(true);
        assert!(!needs_others(&fork));
        assert_eq!(stack(&fork, &Value::Null), Some(None));
    }

    #[test]
    fn a_stack_of_github_needs_no_others() {
        let mut node = open(2, "one");
        node["stack"] = json!({ "id": "PRS_1", "size": 2 });
        node["stackEntry"] = json!({ "position": 2 });
        assert!(!needs_others(&node));
        let wants = json!({ "id": "PRS_1", "size": 2, "position": 2 });
        assert_eq!(json!(stack(&node, &Value::Null)), wants);
        // Merged on its own, and an issue: in none.
        let mut merged = open(2, "one");
        merged["state"] = json!("MERGED");
        let issue = json!({ "issueState": "OPEN", "stateReason": null });
        for node in [&merged, &issue] {
            assert!(!needs_others(node));
            assert_eq!(stack(node, &Value::Null), Some(None));
        }
    }

    #[test]
    fn the_stacks_of_github_are_asked_of_github_alone() {
        assert!(chains_query(1, "github.com").contains("stack {"));
        assert!(linked("github.com").contains("stackEntry"));
        let elsewhere = chains_query(1, "ghe.example.com") + &linked("ghe.example.com");
        assert!(!elsewhere.contains("stack"), "{elsewhere}");
    }
}
