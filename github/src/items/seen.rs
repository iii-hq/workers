//! What a look at a watched item tells the pages. The poller of the watches
//! reads a pull request or an issue for a chat every two minutes; whoever has it
//! open on a page need not ask GitHub the same again.
//!
//! Only this way round. A watch must not miss a comment, and what a page reads
//! does not have all that a watch tells.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::Value;
use tokio::time::Instant;

use super::change::{self, Change};
use super::format::Kind;
use super::rows::{merges, newest_commit};
use crate::reads::facts::nodes;
use crate::reads::who::digest;

/// A look every two minutes, on a maintenance tick of ten seconds.
const HOLDS: Duration = Duration::from_secs(135);
/// Items remembered at once.
const MANY: usize = 500;

struct Seen {
    stamp: Stamp,
    /// When the look began.
    at: DateTime<Utc>,
    looked: Instant,
}

/// By repository in lower case, and number.
type Items = HashMap<(String, u64), Seen>;
static SEEN: LazyLock<Mutex<Items>> = LazyLock::new(Mutex::default);

/// Everything of an item that both a watch and a page read: the same in both
/// as long as nothing happened to it.
#[derive(PartialEq, Eq)]
struct Stamp {
    item: String,
    /// Whether it can go in, as GitHub knew it last: that it works it out again is
    /// no news.
    merges: Option<String>,
    /// Of the first hundred checks, which both read, and of its place in a merge
    /// queue: these move by themselves.
    checks: String,
}

fn stamp(node: &Value) -> Stamp {
    let plain = [
        "title",
        "updatedAt",
        "stateReason",
        "headRefOid",
        "isDraft",
        "autoMergeRequest",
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
    let entry = &node["mergeQueueEntry"];
    let queue = [&node["isInMergeQueue"], &entry["position"], &entry["state"]];
    let queue = queue.iter().map(|field| field.to_string());
    let checks: Vec<String> = checks.chain(queue).collect();
    let of = |all: &[String]| digest(&all.iter().map(String::as_str).collect::<Vec<_>>());
    Stamp {
        item: of(&item),
        merges: merges(node),
        checks: of(&checks),
    }
}

fn contexts(node: &Value) -> &Value {
    &newest_commit(node)["statusCheckRollup"]["contexts"]
}

/// A watch looked at this item, on gh's own host. `at` is when it asked: what
/// happened after that is not in the answer.
pub(crate) fn looked(repo: &str, kind: Kind, number: u64, node: &Value, at: DateTime<Utc>) {
    let key = (repo.to_ascii_lowercase(), number);
    let mut now = Seen {
        stamp: stamp(node),
        at,
        looked: Instant::now(),
    };
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if seen.len() >= MANY {
        seen.retain(|_, s| s.looked.elapsed() < HOLDS);
    }
    if now.stamp.merges.is_none() {
        now.stamp.merges = seen
            .get(&key)
            .and_then(|before| before.stamp.merges.clone());
    }
    let moved = seen.get(&key).filter(|before| before.stamp != now.stamp);
    let checks = moved.map(|before| {
        let (was, now) = (&before.stamp, &now.stamp);
        was.item == now.item && was.merges == now.merges
    });
    seen.insert(key, now);
    drop(seen);
    if let Some(checks) = checks {
        change::tell(Change::noticed(repo, (kind, number), checks));
    }
}

/// A glance found it as that look had it.
pub(crate) fn still(repo: &str, number: u64, at: DateTime<Utc>) {
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = seen.get_mut(&(repo.to_ascii_lowercase(), number)) {
        (known.at, known.looked) = (at, Instant::now());
    }
}

/// What a look since then says of something that was read.
pub(crate) enum Since {
    /// Nobody looked, or not lately.
    Unknown,
    /// It was still the same at this moment.
    Same(DateTime<Utc>),
    Moved,
}

pub(crate) fn since(repo: &str, number: u64, node: &Value, read_at: DateTime<Utc>) -> Since {
    let seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = seen.get(&(repo.to_ascii_lowercase(), number));
    let known = known.filter(|s| s.at > read_at && s.looked.elapsed() < HOLDS);
    // Only a page has the numbers of the checks past the first hundred.
    let more = contexts(node)["totalCount"].as_u64().unwrap_or(0) > 100;
    let page = stamp(node);
    let is_other = |s: &Seen| {
        let merges = s.stamp.merges.is_some() && s.stamp.merges != page.merges;
        merges || s.stamp.item != page.item || s.stamp.checks != page.checks
    };
    match known {
        None => Since::Unknown,
        Some(s) if is_other(s) => Since::Moved,
        Some(_) if more => Since::Unknown,
        Some(s) => Since::Same(s.at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;
    use serde_json::json;

    /// A pull request as the poller of the watches asks for it, and as a page
    /// does.
    fn both(status: &str) -> (Value, Value) {
        let plain = json!({ "title": "Retry", "updatedAt": "2026-12-18T16:40:00Z", "headRefOid": "9f2c1ab", "isDraft": false,
            "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED", "state": "OPEN" });
        let of = |check: Value| {
            let mut node = plain.clone();
            let contexts = json!({ "contexts": { "nodes": [check] } });
            node["commits"] = json!({ "nodes": [{ "commit": { "oid": "9f2c1ab", "statusCheckRollup": contexts } }] });
            node
        };
        let check = json!({ "__typename": "CheckRun", "name": "e2e", "status": status, "conclusion": null, "startedAt": "2026-12-18T16:00:00Z" });
        let (mut watch, mut page) = (check.clone(), check);
        watch["databaseId"] = json!(7);
        watch["url"] = json!("https://github.com/x");
        page["checkSuite"] = json!({ "workflowRun": { "event": "push" } });
        let (mut watch, mut page) = (of(watch), of(page));
        watch["comments"] = json!({ "nodes": [] });
        page["said"] = json!({ "totalCount": 3 });
        (watch, page)
    }

    #[test]
    fn a_watch_says_whether_a_page_is_up_to_date() {
        let read_at = Utc::now() - TimeDelta::seconds(30);
        let asked_at = read_at + TimeDelta::seconds(20);
        let pull = Kind::PullRequest;
        let (watch, page) = both("QUEUED");
        let since = |page: &Value, at| since("Seen/Repo", 1, page, at);
        assert!(matches!(since(&page, read_at), Since::Unknown));
        looked("seen/repo", pull, 1, &watch, asked_at);
        assert!(matches!(since(&page, read_at), Since::Same(at) if at == asked_at));
        // It was looked at before this was read, though the look ended later.
        let between = asked_at + TimeDelta::seconds(5);
        assert!(matches!(since(&page, between), Since::Unknown));
        // Of 140 checks a look compares the first hundred.
        let mut many = page.clone();
        let commit = &mut many["commits"]["nodes"][0]["commit"];
        commit["statusCheckRollup"]["contexts"]["totalCount"] = json!(140);
        assert!(matches!(since(&many, read_at), Since::Unknown));
        let mut queued = page.clone();
        queued["isInMergeQueue"] = json!(true);
        assert!(matches!(since(&queued, read_at), Since::Moved));
        let mut auto = page.clone();
        auto["autoMergeRequest"] = json!({ "mergeMethod": "SQUASH" });
        assert!(matches!(since(&auto, read_at), Since::Moved));
        // The page has an old word, and GitHub works out a new one.
        let mut unsettled = watch.clone();
        unsettled["mergeable"] = json!("UNKNOWN");
        looked("seen/repo", pull, 1, &unsettled, asked_at);
        assert!(matches!(since(&page, read_at), Since::Same(_)));
        assert!(matches!(since(&unsettled, read_at), Since::Moved));
        // A check began.
        looked("seen/repo", pull, 1, &both("IN_PROGRESS").0, asked_at);
        assert!(matches!(since(&page, read_at), Since::Moved));
        assert!(matches!(since(&many, read_at), Since::Moved));
    }

    #[test]
    fn a_look_says_whether_only_checks_changed() {
        let mut changes = change::changes();
        let mut told = || {
            let all = std::iter::from_fn(|| changes.try_recv().ok());
            let own = all.filter(|c| c.items == [(Kind::PullRequest, 77)]);
            own.map(|c| c.checks).collect::<Vec<_>>()
        };
        let look = |node: &Value| looked("seen/told", Kind::PullRequest, 77, node, Utc::now());
        look(&both("QUEUED").0);
        look(&both("QUEUED").0);
        assert!(told().is_empty());
        let mut unsettled = both("QUEUED").0;
        unsettled["mergeStateStatus"] = json!("UNKNOWN");
        look(&unsettled);
        look(&both("QUEUED").0);
        assert!(told().is_empty(), "GitHub works it out again");
        look(&both("IN_PROGRESS").0);
        assert_eq!(told(), [true]);
        let mut said = both("COMPLETED").0;
        said["updatedAt"] = json!("2026-12-18T16:41:00Z");
        look(&said);
        assert_eq!(told(), [false], "somebody wrote something too");
    }
}
