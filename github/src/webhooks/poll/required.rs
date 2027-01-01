//! Which checks the base branch requires. One that never reported is in no list
//! of a commit's checks: a look alone would take the others for all of them.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use super::read::{Found, Look, left_for_later, nodes, string};
use super::{Thing, take_in, watches_of};
use crate::config::Config;
use crate::reads::gh::{Problem, graphql};
use crate::reads::{budget, limit};
use crate::webhooks::listeners::hears;
use crate::webhooks::notifications::{NotificationPolicy, effective};
use crate::webhooks::types::{Category, Data, Watch};
use crate::webhooks::{Failure, standing};

/// The older branch protection and the rulesets: a branch can have both. Of the
/// `baseRef`, for [`names_in`].
pub(crate) const RULES: &str = "refUpdateRule { requiredStatusCheckContexts }
    rules(first: 100) { nodes { parameters {
      ... on RequiredStatusChecksParameters { requiredStatusChecks { context } }
    } } }";

pub(crate) fn query() -> String {
    format!(
        "query($owner: String!, $name: String!, $number: Int!) {{
  repository(owner: $owner, name: $name) {{ pullRequest(number: $number) {{ baseRef {{
    {RULES}
  }} }} }}
}}"
    )
}

/// The checks that this `baseRef` requires, by their names.
pub(crate) fn names_in(base: &Value) -> Vec<String> {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let mut names = list(&base["refUpdateRule"]["requiredStatusCheckContexts"]);
    for rule in nodes(&base["rules"]) {
        let checks = list(&rule["parameters"]["requiredStatusChecks"]);
        names.extend(checks.iter().map(|check| check["context"].clone()));
    }
    let names: BTreeSet<&str> = names.iter().filter_map(Value::as_str).collect();
    names.into_iter().map(str::to_owned).collect()
}

/// How long an answer is kept: a missing check would cost a request at every look.
/// Less than passes between two whole looks of the clock, so that each sees a rule
/// that changed.
const KEPT: Duration = Duration::from_secs(10 * 60);

/// What each pull request required when it was last asked. In memory.
#[derive(Default, Clone)]
pub(super) struct Kept(BTreeMap<Thing, Answer>);
#[derive(Clone)]
struct Answer {
    /// The newest commit, and the branch it is to go into.
    about: (String, String),
    at: Instant,
    names: Vec<String>,
}

impl Kept {
    /// What is known about this commit and branch, and not too old at `now`.
    pub(super) fn names(
        &self,
        thing: &Thing,
        about: &(String, String),
        now: Instant,
    ) -> Option<Vec<String>> {
        let answer = self.0.get(thing)?;
        let counts = answer.about == *about && now.duration_since(answer.at) < KEPT;
        counts.then(|| answer.names.clone())
    }
    /// Takes in what another copy learned.
    pub(super) fn learn(&mut self, other: Self) {
        self.0.extend(other.0);
    }
    pub(super) fn forget_unwatched(&mut self, d: &Data) {
        self.0.retain(|(topic, repo, number), _| {
            d.watches.values().any(|w| {
                let spec = &w.spec;
                w.live() && spec.topic == *topic && spec.repo == *repo && spec.number == *number
            })
        });
    }
}

/// Their names; none when GitHub will not say. `None`: it could not answer this
/// time, and the next look asks again.
async fn names(cfg: &Config, repo: &str, number: u64) -> Option<Vec<String>> {
    let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
    let vars = json!({ "owner": owner, "name": name, "number": number });
    let read = graphql(cfg, None, &query(), vars).await;
    let read = limit::noted(cfg, None, read).await.map_err(Failure::read);
    let data = match read.and_then(|answer| match answer.rules_failed {
        Some(problem) => Err(problem.into()),
        None => Ok(answer.data),
    }) {
        Ok(data) => data,
        Err(e) => {
            tracing::warn!(error = %e, "cannot read which checks {repo}#{number} requires");
            // An older GitHub server without these fields never says.
            let unknown = e.to_string().contains("doesn't exist on type");
            return (unknown || !e.passes()).then(Vec::new);
        }
    };
    Some(names_in(&data["repository"]["pullRequest"]["baseRef"]))
}

/// Whether somebody who hears `w` wants to know when all its checks have passed.
pub(super) fn asked_for(d: &Data, id: &str, w: &Watch, default: &NotificationPolicy) -> bool {
    let of_checks = |chosen: &BTreeSet<Category>| chosen.contains(&Category::Ci);
    of_checks(&w.spec.events)
        && d.subscribers.values().any(|s| {
            hears(s, id, w)
                && s.filter.categories.as_ref().is_none_or(of_checks)
                && effective(s, default).notify_all_passed
        })
}

/// Whether only the names of the required checks decide if `look` lets this watch
/// say that all have passed, or that the required ones have.
fn decides(d: &Data, id: &str, look: &Look, default: &NotificationPolicy) -> bool {
    let Some(w) = d.watches.get(id).filter(|w| asked_for(d, id, w, default)) else {
        return false;
    };
    let mut then = w.clone();
    let base = string(&look.pr["base"]["ref"]);
    let lacks = |w: &Watch| look.may_lack_checks() && standing::passed_untold(w, &look.expected);
    take_in(&mut then, look, true).is_ok()
        && (lacks(&then) || standing::some_passed_untold(&then, &base))
}

/// Asks for the required checks of the pull requests where they matter now: what
/// reported has passed, and GitHub does not say that it can be merged, or some have
/// passed and others not.
/// `data`: the watches as they will be when `looks` come in. `asked`: as for
/// `absorb`. One whose checks may not be asked for now is left for later as a
/// whole.
pub(super) async fn ask(
    cfg: &Config,
    data: &Data,
    looks: &mut [(Thing, std::result::Result<Found, Problem>)],
    asked: Option<&str>,
    kept: &mut Kept,
) {
    let default = &cfg.webhooks.notifications;
    for (thing, found) in looks {
        let Ok(Found::PullRequest(look)) = found else {
            continue;
        };
        if look.unread_checks {
            continue;
        }
        let ids = watches_of(data, thing, asked);
        if !ids.iter().any(|id| decides(data, id, look, default)) {
            continue;
        }
        let (head, base) = (&look.pr["head"]["sha"], &look.pr["base"]["ref"]);
        let about = (string(head), string(base));
        look.required = kept.names(thing, &about, Instant::now());
        if look.required.is_some() {
            continue;
        }
        if !budget::may_ask(cfg, None).await {
            *found = Err(left_for_later());
            continue;
        }
        if let Some(names) = names(cfg, &thing.1, thing.2).await {
            look.required = Some(names.clone());
            let at = Instant::now();
            kept.0.insert(thing.clone(), Answer { about, at, names });
        } else {
            look.asks_again = true;
        }
    }
}
