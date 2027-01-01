//! What a send picked for its model: `model_options` of a turn. The picks go
//! to the chat's options record, which `options::set` writes too, so there is
//! one record and the newer pick wins. A harness sends the same list again
//! with each turn: only what changed in it since the last one is a new pick.
//!
//! A mode is not taken from here: a list that names one fails the turn. It
//! decides whether the chat asks before the agent acts, and the agent can
//! change it at any time, so a message could not promise it. A list left
//! without it does not reset it either.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::cache::{AgentCache, PERMISSION_OPTIONS};
use crate::config::AgentEntry;
use crate::descriptors::EFFORT;
use crate::habits::{Habits, Modes};
use crate::manager::Manager;
use crate::options::{AgentOption, ChatRecord, FAST_MODE, MOVED, OptionValue, check};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelOption {
    /// The id of one of the model's `option_descriptors`.
    pub id: String,
    /// One of the option's ids; true or false for a switch.
    pub value: OptionValue,
}

/// How a client says that it names no effort, unless the agent has a level of
/// that name.
pub(crate) const NO_EFFORT: &str = "default";

/// Whose models an agent runs, for one that offers several, as Goose does.
pub(crate) const PROVIDER: &str = "provider";

pub(crate) type Picks = BTreeMap<String, OptionValue>;

/// The effort `picks` names, of the `effort` option.
fn named_effort<'a>(picks: &'a Picks, effort: Option<&AgentOption>) -> Option<&'a OptionValue> {
    let none = OptionValue::Text(NO_EFFORT.to_string());
    let own = effort.is_some_and(|effort| effort.offers(&none));
    picks.get(EFFORT).filter(|value| own || **value != none)
}

/// The list with the ids and values `options` have: what the picker calls
/// `fastMode` goes by the agent's own name from here on.
fn picks(list: &[ModelOption], options: &[AgentOption]) -> Picks {
    let by_id = options.iter().find(|option| option.id == FAST_MODE);
    let fast = by_id.or_else(|| options.iter().find(|option| option.fast(true).is_some()));
    let own = |pick: &ModelOption| {
        let option = fast.filter(|_| pick.id == FAST_MODE)?;
        let value = match pick.value {
            OptionValue::Bool(on) => option.fast(on)?,
            // Refused later, with what it may be.
            OptionValue::Text(_) => pick.value.clone(),
        };
        Some((option.id.clone(), value))
    };
    (list.iter())
        .map(|pick| own(pick).unwrap_or_else(|| (pick.id.clone(), pick.value.clone())))
        .collect()
}

/// What the session offers, once it is in the turn's model.
struct Offer {
    /// As people read it.
    agent: String,
    model: String,
    options: Vec<AgentOption>,
    effort: Option<AgentOption>,
    /// The effort picked is not one of this model, but of another the agent
    /// has: a chat that changed its model still names it.
    effort_elsewhere: bool,
    /// The ids that decide what the agent asks.
    modes: BTreeSet<String>,
    /// What each option is without a pick, where that is known.
    defaults: Picks,
}

/// One value of the record to write; `value` None drops it.
#[derive(Debug, PartialEq)]
struct Change {
    id: String,
    value: Option<OptionValue>,
    /// The session has the option, so the turn sets it.
    waits: bool,
}

#[derive(Debug, Default, PartialEq)]
struct Plan {
    changes: Vec<Change>,
    ignored: BTreeSet<String>,
    effort_gone_in: Option<String>,
    /// The agent's effort option, to go back to its default.
    reset_effort: Option<String>,
    notices: Vec<String>,
}

/// The ids that no message sets, as far as anybody knows them: they decide
/// what the agent asks. `modes` can name one of the agent's own beside them.
pub(crate) fn mode_ids(
    modes: &Modes,
    live: &AgentCache,
    shared: &AgentCache,
    record: &ChatRecord,
) -> BTreeSet<String> {
    (live.known_modes().chain(shared.known_modes()))
        .chain(record.picks.iter().cloned())
        .chain(PERMISSION_OPTIONS.map(str::to_string))
        .chain(modes.own_id().map(str::to_string))
        .collect()
}

/// A person set or reset `id` after the turn began: newer than its list.
fn set_since(record: &ChatRecord, before: &ChatRecord, id: &str) -> bool {
    record.waiting.contains(id)
        && (!before.waiting.contains(id) || record.values.get(id) != before.values.get(id))
}

/// The provider a turn runs with: the one its list names anew, else the chat's.
pub(crate) fn provider(
    list: Option<&[ModelOption]>,
    record: &ChatRecord,
    before: &ChatRecord,
) -> Option<OptionValue> {
    let named = list.into_iter().flatten().find(|pick| pick.id == PROVIDER);
    let last = record.sent.as_ref().and_then(|last| last.get(PROVIDER));
    let anew = named.filter(|pick| last != Some(&pick.value));
    let anew = anew.filter(|_| !set_since(record, before, PROVIDER));
    let anew = anew.map(|pick| pick.value.clone());
    anew.or_else(|| record.values.get(PROVIDER).cloned())
}

/// What a chat reads whose model has not the effort it goes on with. It stays
/// refused where no model has it: that is a typo, which must not run.
pub(crate) fn level_gone(agent: &str, effort: &OptionValue, at_default: bool) -> String {
    let now = match at_default {
        true => "it runs at its default",
        false => "it was ignored",
    };
    let effort = json!(effort);
    format!("{agent} has no effort level {effort} for this model, so {now}.")
}

/// Refuses a value the model does not have; changes nothing.
fn plan(picks: &Picks, record: &ChatRecord, offer: &Offer) -> Result<Plan, String> {
    let agent = &offer.agent;
    let last = record.sent.as_ref();
    // The first list, or one emptied, says something about every option.
    let whole = last.is_none_or(|last| picks.is_empty() && !last.is_empty());
    let fresh = |id: &str| whole || last.and_then(|last| last.get(id)) != picks.get(id);
    let listed = |id: &str| offer.options.iter().find(|option| option.id == id);
    let named = |picks: &Picks| named_effort(picks, offer.effort.as_ref()).is_some();
    let mut plan = Plan::default();

    for (id, value) in picks {
        if id == EFFORT && !named(picks) && (offer.effort.is_some() || listed(id).is_none()) {
            continue;
        }
        if let Some(effort) = offer.effort.as_ref().filter(|_| id == EFFORT) {
            if effort.offers(value) {
                continue;
            }
            if !offer.effort_elsewhere {
                return Err(format!(
                    "{agent} has no effort level {}. It offers: {}.",
                    json!(value),
                    effort.offered().join(", ")
                ));
            }
            plan.ignored.insert(id.clone());
            plan.effort_gone_in = Some(offer.model.clone());
            if fresh(id) || record.effort_gone_in != plan.effort_gone_in {
                let default = offer.defaults.contains_key(EFFORT);
                plan.notices.push(level_gone(agent, value, default));
                plan.reset_effort = default.then(|| effort.id.clone());
            }
            continue;
        }
        if offer.modes.contains(id) {
            let name = listed(id).map_or(id.as_str(), |option| option.name.as_str());
            return Err(format!(
                "{agent}'s {name} is not set with a message: pick {} in the chat's options.",
                json!(value)
            ));
        }
        let told = record.ignored.contains(id) && !fresh(id);
        let new = fresh(id) || record.ignored.contains(id);
        // What the list said is in the record until something newer is.
        let replaced = !new && record.values.get(id) != Some(value);
        let Some(option) = listed(id) else {
            if replaced {
                continue;
            }
            if !told {
                plan.notices.push(format!(
                    "{agent} has no option \"{id}\" for this model, so it was ignored."
                ));
            }
            plan.ignored.insert(id.clone());
            if record.values.contains_key(id) {
                // Not lost: the list brings it back with a model that has it.
                plan.changes.push(Change {
                    id: id.clone(),
                    value: None,
                    waits: false,
                });
            }
            continue;
        };
        if replaced {
            continue;
        }
        check(agent, option, value)?;
        if new {
            plan.changes.push(Change {
                id: id.clone(),
                value: Some(value.clone()),
                waits: true,
            });
        }
    }

    for id in record.values.keys() {
        let ours = last.is_some_and(|last| last.contains_key(id)) && !record.ignored.contains(id);
        let option = listed(id);
        if picks.contains_key(id)
            || offer.modes.contains(id)
            || !fresh(id)
            || (option.is_none() && !ours)
            // Picked beside the chat's first list, which could not know of it.
            || (last.is_none() && record.waiting.contains(id))
        {
            continue;
        }
        let known = offer.defaults.contains_key(id);
        if let Some(option) = option.filter(|_| !known) {
            plan.notices.push(stays(agent, &option.name));
        }
        plan.changes.push(Change {
            id: id.clone(),
            value: None,
            waits: option.is_some() && known,
        });
    }

    if let Some(effort) = &offer.effort
        && !named(picks)
        && (whole || last.is_some_and(named) || record.named_since.is_some())
    {
        if offer.defaults.contains_key(EFFORT) {
            plan.reset_effort = Some(effort.id.clone());
        } else if last.is_some_and(named) || record.named_since.is_some() {
            plan.notices.push(stays(agent, &effort.name));
        }
    }
    Ok(plan)
}

fn stays(agent: &str, name: &str) -> String {
    format!(
        "{agent} does not say what its {name} is by default for this model, so it stays as it is."
    )
}

impl Manager {
    /// A turn's list in the words of the agent, as the session lists its
    /// options in the turn's model.
    pub(crate) async fn picks_of(
        &self,
        key: &str,
        list: &[ModelOption],
        live: &AgentCache,
    ) -> Picks {
        let shared = self.cache(key).await;
        let shared = shared.unwrap_or_else(|| AgentCache::new(""));
        picks(list, &offered(live, &shared).0)
    }

    /// Takes a turn's list into the chat's record, before the turn sets the
    /// options. `before` is the record as the turn began, `live` what the
    /// session lists in the turn's model, `asked` that model where it lists
    /// nothing. Answers what to tell the person, and whether the turn has to
    /// set the effort's default itself, as the record could not be written.
    pub(crate) async fn take_model_options(
        self: &Arc<Self>,
        entry: &AgentEntry,
        session_id: &str,
        picks: &Picks,
        before: &ChatRecord,
        live: &AgentCache,
        asked: Option<&str>,
    ) -> Result<(Vec<String>, bool), String> {
        let shared = self.cache(&entry.key).await;
        let shared = shared.unwrap_or_else(|| AgentCache::new(""));
        let (options, effort) = offered(live, &shared);
        let model = live.turn_model(asked, &shared);
        let record = self.chat_record(session_id, &entry.key);
        let modes = mode_ids(&Habits::of(entry).modes, live, &shared, &record);
        let mut defaults: Picks = (options.iter())
            .filter_map(|o| Some((o.id.clone(), shared.default_of(&model, &o.id)?)))
            .collect();
        if effort.is_some() {
            defaults.remove(EFFORT);
        }
        if let Some(effort) = shared.default_effort(&model) {
            defaults.insert(EFFORT.into(), OptionValue::Text(effort));
        }
        let effort_elsewhere = match named_effort(picks, effort.as_ref()) {
            Some(OptionValue::Text(level)) => shared.knows_effort(level),
            _ => false,
        };
        let offer = Offer {
            agent: entry.name.clone(),
            model,
            options,
            effort,
            effort_elsewhere,
            modes,
            defaults,
        };
        let plan = plan(picks, &record, &offer)?;
        let unchanged = plan.changes.is_empty()
            && plan.reset_effort.is_none()
            && plan.ignored == record.ignored
            && plan.effort_gone_in == record.effort_gone_in
            && record.named_since.is_none()
            && record.sent.as_ref() == Some(picks);
        if unchanged {
            return Ok((plan.notices, false));
        }
        let values = record.values;
        let Plan {
            changes,
            ignored,
            effort_gone_in,
            reset_effort,
            notices,
        } = plan;
        let only_effort = |ids: &BTreeSet<String>| ids.iter().all(|id| id == EFFORT);
        let effort_only =
            changes.is_empty() && only_effort(&ignored) && only_effort(&record.ignored);
        let resets = reset_effort.is_some();
        let written = self
            .write_options(&entry.key, session_id, |record| {
                for change in changes {
                    // The lock was free meanwhile: a pick made then stays.
                    if set_since(record, before, &change.id) || record.picks.contains(&change.id) {
                        continue;
                    }
                    if change.waits {
                        record.waiting.insert(change.id.clone());
                    }
                    match change.value {
                        Some(value) => record.values.insert(change.id, value),
                        None => record.values.remove(&change.id),
                    };
                }
                record.waiting.extend(reset_effort);
                record.ignored = ignored;
                record.effort_gone_in = effort_gone_in;
                record.sent = Some(picks.clone());
                record.named_since = None;
            })
            .await;
        let record = match written {
            Ok(record) => record,
            // It is about the effort alone, which is set on the session anyway.
            Err(error) if effort_only && error != MOVED => {
                tracing::warn!(session = %session_id, %error, "a turn's model_options were not kept");
                return Ok((notices, resets));
            }
            Err(error) => return Err(error),
        };
        if record.values != values {
            self.tell_later(entry.clone(), Some(shared), record);
        }
        Ok((notices, false))
    }

    /// The effort of a turn that brought `picks`: the one picked, else the
    /// default when it was just dropped, else none, which leaves the session's.
    pub(crate) async fn picked_effort(
        &self,
        entry: &AgentEntry,
        session_id: &str,
        picks: &Picks,
        live: &AgentCache,
        asked: Option<&str>,
    ) -> Option<String> {
        let listed = live.effort_option();
        let picked = named_effort(picks, listed.as_ref());
        // One the model does not have was told, and is at its default.
        let has = |value: &&OptionValue| listed.as_ref().is_none_or(|l| l.offers(value));
        if let Some(OptionValue::Text(effort)) = picked.filter(has) {
            return Some(effort.clone());
        }
        let option = live.effort()?;
        let record = self.chat_record(session_id, &entry.key);
        if !record.waiting.contains(&option.id) {
            return None;
        }
        self.start_effort(&entry.key, live, asked).await
    }

    /// The effort a new session starts with in the turn's model, where the
    /// session offers it: it may offer less than the agent's list did.
    pub(crate) async fn start_effort(
        &self,
        key: &str,
        live: &AgentCache,
        asked: Option<&str>,
    ) -> Option<String> {
        let option = live.effort()?;
        let shared = self.cache(key).await?;
        let default = shared.default_effort(&live.turn_model(asked, &shared))?;
        (option.values.iter().any(|(value, _)| *value == default)).then_some(default)
    }
}

/// The options and the effort of a session. One that never listed its own has
/// the agent's last list.
fn offered(live: &AgentCache, shared: &AgentCache) -> (Vec<AgentOption>, Option<AgentOption>) {
    if live.lists_options() {
        return (live.chat_options(), live.effort_option());
    }
    let own = live.chat_options();
    let mut options = own.clone();
    let lacks = |o: &AgentOption| !own.iter().any(|have| have.id == o.id);
    options.extend(shared.chat_options().into_iter().filter(lacks));
    let effort = live.effort_option();
    (options, effort.or_else(|| shared.effort_option()))
}

/// The picks the session reports with another value after the turn set them.
pub(crate) fn untaken(
    agent: &str,
    picks: &Picks,
    record: &ChatRecord,
    live: &AgentCache,
) -> Vec<String> {
    let reported = |id: &str, value: &OptionValue| {
        if let Some(effort) = live.effort_option().filter(|_| id == EFFORT) {
            named_effort(picks, Some(&effort)).filter(|value| effort.offers(value))?;
            return Some((effort.name, effort.current?));
        }
        // Only what the record still says: a newer pick is not the list's.
        let ours = record.values.get(id) == Some(value) && !record.ignored.contains(id);
        let (name, now) = live.listed(id).filter(|_| ours)?;
        Some((name, now?))
    };
    (picks.iter())
        .filter_map(|(id, value)| {
            let (name, now) = reported(id, value).filter(|(_, now)| now != value)?;
            let (value, now) = (json!(value), json!(now));
            Some(format!(
                "{agent} did not take {value} as its {name}: it reports {now}."
            ))
        })
        .collect()
}

#[cfg(test)]
#[path = "model_options_tests.rs"]
mod tests;
