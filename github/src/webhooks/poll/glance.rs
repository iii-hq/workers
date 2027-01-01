//! A glance at many pull requests and issues: whether something of each moved.
//! Only what moved is then read as a whole, which costs ten times as much.

use std::collections::BTreeSet;

use chrono::Utc;
use serde_json::Value;
use tokio::time::Instant;

use super::read::{self, nodes, string};
use super::{Clock, Thing, thing};
use crate::config::Config;
use crate::items::seen;
use crate::reads::gh::{Rate, graphql};
use crate::reads::{budget, limit};
use crate::webhooks::types::{Topic, Watch};
use crate::webhooks::{Failure, Result, Service};

/// Pull requests in one glance. For GitHub's points it is three of them.
const AT_ONCE: usize = 100;

/// How the checks of a commit stand, without the checks.
pub(super) const COUNTS: &str = "fragment Counts on StatusCheckRollupContextConnection {
  totalCount checkRunCountsByState { state count } statusContextCountsByState { state count }
}";
const PULL_REQUEST: &str = "fragment Glanced on PullRequest {
  state isDraft merged updatedAt headRefOid baseRefName mergeable mergeStateStatus
  autoMergeRequest { mergeMethod } isInMergeQueue mergeQueueEntry { position state }
  commits(last: 1) { nodes { commit { oid
    statusCheckRollup { state contexts { ...Counts } }
    checkSuites(last: 50) { nodes { status conclusion updatedAt } }
  } } }
}";
const ISSUE: &str = "fragment GlancedIssue on Issue {
  state stateReason updatedAt
  closers: closedByPullRequestsReferences(first: 10, includeClosedPrs: true) { nodes { merged } }
}";

pub(crate) fn query(topics: &[Topic]) -> String {
    let (vars, fields) = read::fields(topics, "...Glanced", "...GlancedIssue");
    // GitHub refuses a fragment that nothing uses.
    let mut parts = Vec::new();
    if topics.contains(&Topic::PullRequest) {
        parts.extend([PULL_REQUEST, COUNTS]);
    }
    if topics.contains(&Topic::Issue) {
        parts.push(ISSUE);
    }
    format!(
        "query({vars}) {{\n  rateLimit {{ cost limit remaining resetAt }}\n{fields}}}\n{}",
        parts.join("\n")
    )
}

/// What tells that something of it moved. A whole look has the same fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stamp {
    /// A comment moves it too, which a look at the checks alone does not read.
    updated: String,
    /// Whether it can be merged, and what keeps it back: each `None` while GitHub
    /// works it out.
    merges: [Option<String>; 2],
    checks: String,
    rest: String,
}

impl Stamp {
    pub fn of(node: &Value) -> Self {
        let commit = &node["commits"]["nodes"][0]["commit"];
        let rollup = &commit["statusCheckRollup"];
        let contexts = &rollup["contexts"];
        let mut counts = Vec::new();
        for by_state in ["checkRunCountsByState", "statusContextCountsByState"] {
            for row in contexts[by_state].as_array().into_iter().flatten() {
                counts.push(format!("{by_state} {} {}", row["state"], row["count"]));
            }
        }
        counts.sort();
        // A run without a job, as one that waits for approval, is in no count, and two
        // checks can change places in them. The time of one that goes on moves with
        // each of its steps.
        let suites = nodes(&commit["checkSuites"]).map(|suite| {
            let done = suite["status"] == "COMPLETED";
            let at = done.then(|| string(&suite["updatedAt"]));
            format!("{} {} {at:?}", suite["status"], suite["conclusion"])
        });
        let suites: Vec<String> = suites.collect();
        let word = |field: &str| (node[field] != "UNKNOWN").then(|| node[field].to_string());
        let rest = [
            "state",
            "stateReason",
            "isDraft",
            "merged",
            "headRefOid",
            "baseRefName",
            "autoMergeRequest",
            "isInMergeQueue",
            "mergeQueueEntry",
        ];
        let rest: Vec<String> = rest.iter().map(|field| node[field].to_string()).collect();
        let closers: Vec<bool> = nodes(&node["closers"])
            .map(|pr| pr["merged"] == true)
            .collect();
        Self {
            updated: string(&node["updatedAt"]),
            merges: [word("mergeable"), word("mergeStateStatus")],
            checks: format!(
                "{} {} {counts:?} {suites:?}",
                rollup["state"], contexts["totalCount"]
            ),
            // The newest commit can still be the one before, right after a push.
            rest: format!("{rest:?} {} {closers:?}", commit["oid"]),
        }
    }

    /// `whole`: also what only a whole look reads. That GitHub works out again
    /// whether it can be merged is nothing that moved; the next word is, when it
    /// is another one.
    pub fn moved_since(&self, before: &Self, whole: bool) -> bool {
        let mut merges = self.merges.iter().zip(&before.merges);
        merges.any(|(now, was)| now.is_some() && now != was)
            || self.checks != before.checks
            || self.rest != before.rest
            || (whole && self.updated != before.updated)
    }
}

/// One for each of `things`, or nothing where GitHub shows none.
async fn stamps(cfg: &Config, things: &[Thing]) -> Result<(Vec<Option<Stamp>>, Option<Rate>)> {
    let topics: Vec<_> = things.iter().map(|(topic, ..)| *topic).collect();
    let answer = graphql(cfg, None, &query(&topics), read::variables(things)).await;
    let answer = limit::noted(cfg, None, answer).await;
    let data = answer.map_err(Failure::read)?.data;
    let stamp = |(i, topic): (usize, &Topic)| {
        let node = &data[format!("r{i}")][read::field(*topic)];
        (!node.is_null()).then(|| Stamp::of(node))
    };
    let stamps = topics.iter().enumerate().map(stamp).collect();
    Ok((stamps, Rate::read(&data)))
}

impl Service {
    /// Which of `things` are as the last look found them, and need none now.
    /// `due`: the watches whose turn it is. `whole`: as for a look.
    pub(super) async fn unmoved(
        &self,
        cfg: &Config,
        clock: &mut Clock,
        due: &[&Watch],
        things: &[Thing],
        whole: bool,
    ) -> Result<BTreeSet<Thing>> {
        let now = Instant::now();
        let mut unmoved = BTreeSet::new();
        let mut batches: Vec<Vec<Thing>> = things.chunks(AT_ONCE).map(<[Thing]>::to_vec).collect();
        batches.reverse();
        while let Some(mut things) = batches.pop() {
            if !budget::may_ask(cfg, None).await {
                break;
            }
            let asked_at = Utc::now();
            let (stamps, rate) = match stamps(cfg, &things).await {
                Ok(found) => found,
                Err(e) if e.may_be_one_of_them() => {
                    // A single one is read as a whole, which says what is wrong.
                    if things.len() > 1 {
                        let half = things.split_off(things.len() / 2);
                        batches.extend([half, things]);
                    }
                    continue;
                }
                Err(e) => {
                    let failing = self.unread(&things, &e, whole).await?;
                    if whole {
                        let _guard = self.operations.lock().await;
                        self.end_overdue(&failing).await?;
                    }
                    clock.refused(now);
                    return Err(e);
                }
            };
            clock.answered(rate);
            let mut same: Vec<&Watch> = Vec::new();
            for (one, stamp) in things.into_iter().zip(stamps) {
                let Some(stamp) = stamp else {
                    continue;
                };
                let of_it = due.iter().copied().filter(|w| thing(w) == one);
                let of_it: Vec<&Watch> = of_it.collect();
                if of_it.iter().any(|w| clock.moved(w, &stamp, whole)) {
                    continue;
                }
                if of_it.iter().all(|w| clock.is_as_read(w, &stamp)) {
                    seen::still(&one.1, one.2, asked_at);
                }
                same.extend(of_it);
                unmoved.insert(one);
            }
            self.found_again(clock, &same, now, whole)?;
        }
        Ok(unmoved)
    }

    /// These are as the last look left them, `health` too: a trouble since then is
    /// over.
    fn found_again(
        &self,
        clock: &mut Clock,
        same: &[&Watch],
        now: Instant,
        whole: bool,
    ) -> Result<()> {
        let is_other = |w: &&&Watch| w.limits.has_failed() || w.error.as_ref() != clock.error(w);
        let others: Vec<_> = same.iter().filter(is_other).collect();
        if !others.is_empty() {
            self.store()?.change(|d| {
                for w in others {
                    let id = &w.spec.watch_id;
                    if let Some(now) = d.watches.get_mut(id) {
                        now.error = clock.error(w).cloned();
                        now.limits.read();
                    }
                }
                Ok(())
            })?;
        }
        for w in same {
            clock.tries(&w.spec.watch_id, now);
            clock.saw(&w.spec.watch_id, now, whole);
        }
        Ok(())
    }
}
