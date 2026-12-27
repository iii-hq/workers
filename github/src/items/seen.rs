//! What a look at a watched item tells the pages: the poller of the watches
//! reads a pull request or an issue for a chat every two minutes, and whoever
//! shows it in a list hears that it changed.
//!
//! Only this way round. A watch must not miss a comment, and what a page reads
//! does not have all that a watch tells.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use super::change::{self, Change};
use super::format::Kind;
use super::rows::newest_commit;
use crate::reads::facts::nodes;
use crate::reads::who::digest;

/// A look every two minutes, on a maintenance tick of ten seconds.
const HOLDS: Duration = Duration::from_secs(135);
/// Items remembered at once.
const MANY: usize = 500;

struct Seen {
    stamp: Stamp,
    looked: Instant,
}

/// By repository in lower case, and number.
type Items = HashMap<(String, u64), Seen>;
static SEEN: LazyLock<Mutex<Items>> = LazyLock::new(Mutex::default);

/// Everything of an item that a page shows: the same as long as nothing happened
/// to it.
#[derive(PartialEq, Eq)]
struct Stamp {
    item: String,
    /// Of the first hundred checks.
    checks: String,
}

fn stamp(node: &Value) -> Stamp {
    let plain = [
        "title",
        "updatedAt",
        "stateReason",
        "headRefOid",
        "isDraft",
        "mergeable",
        "mergeStateStatus",
    ];
    let mut item: Vec<String> = plain.iter().map(|field| node[field].to_string()).collect();
    item.push(crate::reads::facts::state(node));
    let fields = [
        "name",
        "context",
        "status",
        "state",
        "conclusion",
        "startedAt",
    ];
    let checks = nodes(contexts(node)).iter();
    let checks = checks.flat_map(|check| fields.iter().map(move |field| check[field].to_string()));
    let checks: Vec<String> = checks.collect();
    let of = |all: &[String]| digest(&all.iter().map(String::as_str).collect::<Vec<_>>());
    Stamp {
        item: of(&item),
        checks: of(&checks),
    }
}

fn contexts(node: &Value) -> &Value {
    &newest_commit(node)["statusCheckRollup"]["contexts"]
}

/// A watch looked at this item, on gh's own host.
pub(crate) fn looked(repo: &str, kind: Kind, number: u64, node: &Value) {
    let key = (repo.to_ascii_lowercase(), number);
    let now = Seen {
        stamp: stamp(node),
        looked: Instant::now(),
    };
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if seen.len() >= MANY {
        seen.retain(|_, s| s.looked.elapsed() < HOLDS);
    }
    let moved = seen.get(&key).filter(|before| before.stamp != now.stamp);
    let checks = moved.map(|before| before.stamp.item == now.stamp.item);
    seen.insert(key, now);
    drop(seen);
    if let Some(checks) = checks {
        change::tell(Change::noticed(repo, (kind, number), checks));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A pull request as the poller of the watches asks for it.
    fn pull(status: &str) -> Value {
        let check = json!({ "__typename": "CheckRun", "databaseId": 7, "name": "e2e", "status": status, "conclusion": null, "startedAt": "2026-12-18T16:00:00Z" });
        let contexts = json!({ "contexts": { "nodes": [check] } });
        json!({ "title": "Retry", "updatedAt": "2026-12-18T16:40:00Z", "headRefOid": "9f2c1ab", "isDraft": false,
            "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED", "state": "OPEN", "comments": { "nodes": [] },
            "commits": { "nodes": [{ "commit": { "oid": "9f2c1ab", "statusCheckRollup": contexts } }] } })
    }

    #[test]
    fn a_look_says_whether_only_checks_changed() {
        let mut changes = change::changes();
        let mut told = || {
            let all = std::iter::from_fn(|| changes.try_recv().ok());
            let own = all.filter(|c| c.items == [(Kind::PullRequest, 77)]);
            own.map(|c| c.checks).collect::<Vec<_>>()
        };
        let look = |node: &Value| looked("seen/told", Kind::PullRequest, 77, node);
        look(&pull("QUEUED"));
        look(&pull("QUEUED"));
        assert!(told().is_empty());
        look(&pull("IN_PROGRESS"));
        assert_eq!(told(), [true]);
        let mut said = pull("COMPLETED");
        said["updatedAt"] = json!("2026-12-18T16:41:00Z");
        look(&said);
        assert_eq!(told(), [false], "somebody wrote something too");
    }
}
