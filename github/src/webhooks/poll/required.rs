//! Which checks the base branch requires. One that never reported is in no list
//! of a commit's checks: a look alone would take the others for all of them.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::read::{Found, Look, nodes};
use super::{Thing, take_in, watches_of};
use crate::config::Config;
use crate::reads::gh::{Problem, graphql};
use crate::webhooks::listeners::hears;
use crate::webhooks::notifications::{NotificationPolicy, effective};
use crate::webhooks::types::{Category, Data, Watch};
use crate::webhooks::{Result, Service, standing};

/// The older branch protection and the rulesets: a branch can have both.
pub(crate) const QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { baseRef {
    refUpdateRule { requiredStatusCheckContexts }
    rules(first: 100) { nodes { parameters {
      ... on RequiredStatusChecksParameters { requiredStatusChecks { context } }
    } } }
  } } }
}";

/// Their names; none when GitHub does not say.
async fn names(cfg: &Config, repo: &str, number: u64) -> Vec<String> {
    let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
    let vars = json!({ "owner": owner, "name": name, "number": number });
    let answer = match graphql(cfg, None, QUERY, vars).await {
        Ok(answer) => answer,
        Err(e) => {
            tracing::warn!(error = %e, "cannot read which checks {repo}#{number} requires");
            return Vec::new();
        }
    };
    let base = &answer.data["repository"]["pullRequest"]["baseRef"];
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let mut names = list(&base["refUpdateRule"]["requiredStatusCheckContexts"]);
    for rule in nodes(&base["rules"]) {
        let checks = list(&rule["parameters"]["requiredStatusChecks"]);
        names.extend(checks.iter().map(|check| check["context"].clone()));
    }
    let names: BTreeSet<&str> = names.iter().filter_map(Value::as_str).collect();
    names.into_iter().map(str::to_owned).collect()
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

/// Whether only the required checks decide if `look` lets this watch say that
/// all have passed.
fn decides(d: &Data, id: &str, look: &Look, default: &NotificationPolicy) -> bool {
    let Some(w) = d.watches.get(id).filter(|w| asked_for(d, id, w, default)) else {
        return false;
    };
    let mut then = w.clone();
    take_in(&mut then, look, true).is_ok() && standing::passed_untold(&then)
}

impl Service {
    /// Asks for the required checks of the pull requests where they matter now:
    /// what reported has passed, and GitHub still blocks the merge.
    /// `asked`: as for `absorb`.
    pub(super) async fn ask_required(
        &self,
        cfg: &Config,
        looks: &mut [(Thing, std::result::Result<Found, Problem>)],
        asked: Option<&str>,
    ) -> Result<()> {
        let data = self.store()?.read()?;
        let default = &cfg.webhooks.notifications;
        for (thing, look) in looks {
            let Ok(Found::PullRequest(look)) = look else {
                continue;
            };
            if !look.blocked() || look.unread_checks {
                continue;
            }
            let ids = watches_of(&data, thing, asked);
            if ids.iter().any(|id| decides(&data, id, look, default)) {
                look.required = Some(names(cfg, &thing.1, thing.2).await);
            }
        }
        Ok(())
    }
}
