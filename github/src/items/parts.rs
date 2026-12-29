//! Labels, people and checks of rows, by their ids: only of those that are new
//! or that changed. Kept for every list, since the same pull request is in
//! several.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::format::{Checks, Kind};
use super::me::Me;
use super::rows::{FIELDS, PARTS, checks_in, stamp};
use super::search::ListRequest;
use crate::config::Config;
use crate::reads::facts::{nodes, some, with_fragments};
use crate::reads::gh::graphql;
use crate::reads::kept::{FRESH_EVERY, Order};
use crate::reads::{budget, who};

/// Rows in one request. GitHub gives a query ten seconds, and the checks of
/// fifty pull requests take six.
const AT_ONCE: usize = 25;
/// Rows remembered at once.
const MANY: usize = 2000;
/// A label that gets another colour changes no row, so none stands for longer.
const OLD: Duration = Duration::from_secs(60 * 60);
/// Checks that run move nothing of a row until they are done, so they are read
/// again each time a list is: a little less than its two minutes. However many
/// windows ask in between, it is one read.
const RUNNING: Duration = Duration::from_secs(110);
/// One that failed can be run again, and whether that moves the one word of a
/// row while another failed too, GitHub does not say.
const FAILED: Duration = Duration::from_secs(10 * 60);
/// Accounts that have a turn at once.
const ACCOUNTS: usize = 16;

struct Known {
    stamp: String,
    asked: Order,
    read: Instant,
    at: DateTime<Utc>,
    node: Arc<Value>,
}

/// What is known of some rows beside their plain fields.
pub(super) struct Parts {
    /// By their ids.
    pub known: HashMap<String, Arc<Value>>,
    /// What kept some from being read: those have what was known of them, or
    /// nothing.
    pub failed: Option<Error>,
    /// When the oldest of the checks that run were read.
    pub oldest: Option<DateTime<Utc>>,
}

/// By account and id.
type Rows = HashMap<(String, String), Known>;
static KNOWN: LazyLock<Mutex<Rows>> = LazyLock::new(Mutex::default);
/// When something was written or told last.
static SINCE: Mutex<Option<Order>> = Mutex::new(None);
type Turns = HashMap<String, Arc<tokio::sync::Mutex<()>>>;
static TURNS: LazyLock<Mutex<Turns>> = LazyLock::new(Mutex::default);

fn known() -> MutexGuard<'static, Rows> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Two lists of one account with the same rows in them wait for one read, and
/// nobody for another account, whose host may be silent.
pub(super) fn turn(account: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut turns = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
    if turns.len() >= ACCOUNTS && !turns.contains_key(account) {
        turns.clear();
    }
    turns.entry(account.to_string()).or_default().clone()
}

/// Checks that run or failed and were asked for before this are read again.
pub(super) fn forget(before: Order) {
    let mut since = SINCE.lock().unwrap_or_else(PoisonError::into_inner);
    *since = Some(since.map_or(before, |since| since.max(before)));
}

pub(crate) fn query(kind: Kind) -> String {
    let parts = match kind {
        Kind::PullRequest => "PullParts",
        Kind::Issue => "IssueParts",
    };
    with_fragments(
        format!(
            "query($ids: [ID!]!) {{
  rateLimit {{ cost limit remaining resetAt }}
  nodes(ids: $ids) {{ id ...{parts} }}
}}"
        ),
        &[FIELDS, PARTS].concat(),
    )
}

impl Known {
    /// `fresh`: somebody wants to know it now.
    fn stands(&self, row: &Value, fresh: bool, since: Option<Order>) -> bool {
        let checks = checks_in(&self.node);
        let long = match (checks.running, checks.failed) {
            (0, 0) => OLD,
            _ if since.is_some_and(|since| since > self.asked) => return false,
            _ if fresh => FRESH_EVERY,
            (0, _) => FAILED,
            _ => RUNNING,
        };
        self.stamp == stamp(row) && self.read.elapsed() < long
    }
}

/// Those of `rows` that a list has shown, and whose checks ran or had failed
/// then, each with what they were. Of these the row alone doesn't say when a check moves. One that no list
/// has read is nobody's to read again.
pub(super) fn moving<'a>(me: &Me, rows: &[&'a Value]) -> Vec<(&'a Value, Checks)> {
    let known = known();
    let all = rows.iter().filter_map(|row| {
        let id = some(&row["id"])?;
        let checks = checks_in(&known.get(&(me.key.clone(), id))?.node);
        (checks.running > 0 || checks.failed > 0).then_some((*row, checks))
    });
    all.collect()
}

/// The parts of `rows`, which `r` found. `late`: GitHub gave no new answer for
/// the page, so it is not asked for these either.
pub(super) async fn parts(
    cfg: &Config,
    host: Option<&str>,
    me: &Me,
    r: &ListRequest,
    rows: &[&Value],
    late: bool,
) -> Parts {
    let key = |id: &str| (me.key.clone(), id.to_string());
    let fresh = r.fresh == Some(true);
    let wanted = || -> HashMap<String, String> {
        let since = *SINCE.lock().unwrap_or_else(PoisonError::into_inner);
        let known = known();
        let stands = |id: &str, row: &Value| {
            let known = known.get(&key(id));
            known.is_some_and(|known| known.stands(row, fresh, since))
        };
        let ids = rows.iter().filter_map(|row| Some((some(&row["id"])?, row)));
        ids.filter(|(id, row)| !stands(id, row))
            .map(|(id, row)| (id, stamp(row)))
            .collect()
    };
    let mut failed = None;
    if !late && !wanted().is_empty() {
        let turn = turn(&me.key);
        let _turn = turn.lock().await;
        // Whoever had it before may have read them.
        let wanted = wanted();
        let (asked, began, at) = (Order::next(), Instant::now(), Utc::now());
        let read = read(cfg, host, me, r.kind, &wanted).await;
        let mut known = known();
        for part in read {
            match part {
                Ok(found) => {
                    if known.len() + found.len() > MANY {
                        known.retain(|_, k| k.read.elapsed() < OLD);
                    }
                    if known.len() + found.len() > MANY {
                        known.clear();
                    }
                    for (id, node) in found {
                        let now = Known {
                            stamp: wanted.get(&id).cloned().unwrap_or_default(),
                            asked,
                            read: began,
                            at,
                            node: Arc::new(node),
                        };
                        known.insert(key(&id), now);
                    }
                }
                Err(e) => failed = Some(e),
            }
        }
    }
    let known = known();
    let ids = rows.iter().filter_map(|row| some(&row["id"]));
    let all: Vec<(String, &Known)> = ids
        .filter_map(|id| known.get(&key(&id)).map(|known| (id, known)))
        .collect();
    let run = all
        .iter()
        .filter(|(_, known)| checks_in(&known.node).running > 0);
    Parts {
        oldest: run.map(|(_, known)| known.at).min(),
        known: all
            .iter()
            .map(|(id, k)| (id.clone(), k.node.clone()))
            .collect(),
        failed,
    }
}

type Found = Vec<(String, Value)>;

async fn read(
    cfg: &Config,
    host: Option<&str>,
    me: &Me,
    kind: Kind,
    wanted: &HashMap<String, String>,
) -> Vec<Result<Found, Error>> {
    if wanted.is_empty() {
        return Vec::new();
    }
    if let Err(e) = budget::spare_here(cfg, host, &me.key) {
        return vec![Err(e)];
    }
    let ids: Vec<&String> = wanted.keys().collect();
    let (ids, query) = (&ids, &query(kind));
    let part = |n: usize| async move {
        let Some(ids) = ids.chunks(AT_ONCE).nth(n) else {
            return Ok(Vec::new());
        };
        let answer = graphql(cfg, host, query, json!({ "ids": ids })).await?;
        let found = nodes(&answer.data).iter();
        let found = found.filter_map(|node| Some((some(&node["id"])?, node.clone())));
        Ok::<Found, Error>(found.collect())
    };
    // A list has a hundred rows at most. One that fails lets the others end.
    let (a, b, c, d) = tokio::join!(part(0), part(1), part(2), part(3));
    // What another login may see is not kept as this one's.
    match who::account_now(cfg, host).await {
        Ok(account) if account.key == me.key => vec![a, b, c, d],
        Ok(_) => vec![Err(who::changed())],
        Err(e) => vec![Err(e)],
    }
}
