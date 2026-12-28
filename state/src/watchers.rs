//! `state::watchers`: who reacts to a write of a key, from the engine's list
//! of observers: those of `state::on-changed`, which is told of every change,
//! and those of the functions that write, since iii lets any function be
//! observed. The second ones only may react: they follow calls, and a write
//! can be made by any of the four.
//!
//! What this does not see: a function that reads the key on a schedule, one
//! that follows the traces or the logs of the engine, and one that observes
//! whoever calls this worker.
//!
//! An observer is judged by [`Filter`], which is what decides its deliveries
//! too, in this worker's SDK and in the engine. What a write will carry (its
//! values, who makes it) is not known before it happens, so a filter is
//! evaluated twice with every condition that reads such a part taken as met,
//! then as not met: an observer that matches either way reacts, one that
//! matches only the first may react, and one that matches neither does not
//! listen to the key. Nothing here decides what a condition means.
//!
//! What is told of another worker is the name of a function and its own, as
//! `engine::observers::list` tells them. Filters are not passed on: they may
//! quote values.

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Doc, Filter, IIIClient};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::functions::event;
use crate::on_changed::{ON_CHANGED_FN, change_json};
use crate::structs::{StateEventType, StateWatcher, StateWatchersResult};

/// The functions that write a key, all with its `scope` and `key` as input.
const WRITE_FNS: [&str; 4] = [
    "state::set",
    "state::update",
    "state::delete",
    "state::compare-and-set",
];

/// Rows of one answer; `total` counts past them.
pub const MAX_WATCHERS: usize = 100;

const LIST_OBSERVERS_FN: &str = "engine::observers::list";
/// The namespace of a worker that named none.
const DEFAULT_NAMESPACE: &str = "default";

/// The one target of every observer an agent makes with `harness::observe`.
/// Which chat it belongs to and what it does there only the harness knows, and
/// its own conditions run after the delivery.
const AGENT_TARGET: &str = "harness::observer::deliver";
const AGENT_LABEL: &str = "An agent in a chat";

/// Targets that are an open screen following the store, not a function that
/// reacts to it: the listeners of the ADE's tabs and of the iii app on a phone
/// or tablet (`iii::…::<browser id>`), of the iii desktop app, and of an
/// `iii observe` running in a terminal.
const SCREEN_TARGETS: [&str; 3] = ["iii::", "iii-desktop::", "cli::observe::"];

#[derive(Debug, Deserialize)]
struct ObserversList {
    observers: Vec<ObserverInfo>,
}

/// The part read of a row of `engine::observers::list`.
#[derive(Debug, Deserialize)]
struct ObserverInfo {
    /// The function it observes.
    function_id: String,
    #[serde(default)]
    args: Value,
    #[serde(default)]
    filters: Value,
    target: ObserverTarget,
    #[serde(default)]
    worker: ObservingWorker,
    state: String,
    /// Absent from an engine that predates it, where it means success.
    #[serde(default)]
    fires_on: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct ObserverTarget {
    function_id: String,
    #[serde(default)]
    namespace: String,
}

#[derive(Debug, Default, Deserialize)]
struct ObservingWorker {
    #[serde(default)]
    worker_name: Option<String>,
}

/// Asks the engine who observes the changes and the functions that write, and
/// keeps who a write of `key` (of any key of `scope`, without one) would reach.
/// `told`: whether changes are told at all (`events_enabled`).
pub async fn watchers(
    iii: &IIIClient,
    scope: &str,
    key: Option<&str>,
    told: bool,
) -> Result<StateWatchersResult, Error> {
    let changes = async {
        if told {
            observers_of(iii, ON_CHANGED_FN).await
        } else {
            Ok(Vec::new())
        }
    };
    let [set, update, delete, swap] = WRITE_FNS.map(|function| observers_of(iii, function));
    let (changes, set, update, delete, swap) =
        tokio::try_join!(changes, set, update, delete, swap)?;
    let observers = [changes, set, update, delete, swap].into_iter().flatten();
    Ok(resolve(observers, scope, key))
}

async fn observers_of(iii: &IIIClient, function_id: &str) -> Result<Vec<ObserverInfo>, Error> {
    let namespace = iii.namespace();
    let answer = iii
        .call(CallRequest {
            function_id: LIST_OBSERVERS_FN.to_string(),
            payload: json!({
                "function_id": function_id,
                "namespace": namespace.as_deref().unwrap_or(DEFAULT_NAMESPACE),
            }),
            action: None,
            timeout_ms: Some(5000),
        })
        .await
        .map_err(|e| Error::Handler(format!("WATCHERS_ERROR: Failed to list observers: {e}")))?;
    let list: ObserversList = serde_json::from_value(answer)
        .map_err(|e| Error::Handler(format!("WATCHERS_ERROR: Unexpected observers list: {e}")))?;
    Ok(list.observers)
}

/// One row per function: the same one observing twice, or in two replicas of
/// its worker, is one function. Each agent is a row of its own.
fn resolve(
    observers: impl IntoIterator<Item = ObserverInfo>,
    scope: &str,
    key: Option<&str>,
) -> StateWatchersResult {
    let (changes, calls) = (Writes::told(scope, key), Writes::called(scope, key));
    // With each row, its namespace and which of the changes surely reach it.
    let mut rows: Vec<(String, Vec<bool>, StateWatcher)> = Vec::new();
    for observer in observers {
        // Only an active observer is delivered to, and one that fires on an
        // error alone hears of no write that was made.
        let delivers = observer.state == "active"
            && observer
                .fires_on
                .as_ref()
                .is_none_or(|outcomes| outcomes.iter().any(|outcome| outcome == "success"));
        let target = observer.target.function_id;
        if !delivers
            || SCREEN_TARGETS
                .iter()
                .any(|screen| target.starts_with(screen))
        {
            continue;
        }
        let change = observer.function_id == ON_CHANGED_FN;
        let writes = if change { &changes } else { &calls };
        let Some(mut certain) = writes.reach(&observer.filters) else {
            continue;
        };
        let agent = target == AGENT_TARGET;
        // The function takes no args, so the engine refuses an observer with
        // any; if one ever comes through, what they select is unknown here.
        let no_args = observer.args.as_object().is_none_or(Map::is_empty);
        if !change || !no_args || agent {
            certain = vec![false; changes.inputs.len()];
        }
        let row = StateWatcher {
            target,
            worker: observer.worker.worker_name,
            label: agent.then(|| AGENT_LABEL.to_string()),
            exact: false,
        };
        let namespace = observer.target.namespace;
        let same = rows.iter_mut().find(|(ns, _, other)| {
            !agent && *ns == namespace && other.target == row.target && other.worker == row.worker
        });
        match same {
            // One observer for the created and one for the rest reach it always.
            Some((_, known, _)) => known.iter_mut().zip(certain).for_each(|(a, b)| *a |= b),
            None => rows.push((namespace, certain, row)),
        }
    }
    let mut watchers: Vec<StateWatcher> = rows
        .into_iter()
        .map(|(_, certain, row)| StateWatcher {
            exact: certain.iter().all(|certain| *certain),
            ..row
        })
        .collect();
    watchers.sort_by(|a, b| (b.exact, &a.target, &a.worker).cmp(&(a.exact, &b.target, &b.worker)));
    let total = watchers.len() as u64;
    watchers.truncate(MAX_WATCHERS);
    StateWatchersResult { watchers, total }
}

/// The writes a key can have, as far as they are known before they happen.
struct Writes {
    /// The inputs an observer can be given: for `state::on-changed`, one event
    /// of each type, since a key can be created, updated or deleted.
    inputs: Vec<Value>,
    /// The fields of an input that hold what they will hold.
    known: &'static [&'static str],
    /// Whether the function returns its input, as `state::on-changed` does.
    returned: bool,
}

impl Writes {
    /// As calls of the functions that write. What they share is all that is
    /// known of them, whichever it will be.
    fn called(scope: &str, key: Option<&str>) -> Self {
        Self {
            inputs: vec![json!({ "scope": scope, "key": key.unwrap_or_default() })],
            known: match key {
                Some(_) => &["scope", "key"],
                None => &["scope"],
            },
            returned: false,
        }
    }

    /// As the events of `state::on-changed`.
    fn told(scope: &str, key: Option<&str>) -> Self {
        let sample = |kind| {
            let key = key.unwrap_or_default().to_owned();
            Value::Object(change_json(event(
                kind,
                scope.to_owned(),
                key,
                None,
                Value::Null,
                None,
                None,
            )))
        };
        Self {
            inputs: vec![
                sample(StateEventType::Created),
                sample(StateEventType::Updated),
                sample(StateEventType::Deleted),
            ],
            known: match key {
                Some(_) => &["type", "event_type", "scope", "key"],
                None => &["type", "event_type", "scope"],
            },
            returned: true,
        }
    }

    /// Whether an observer with `filters` (in the engine's normal form) gets
    /// these writes: `None` when it gets none, else for each of the inputs
    /// whether it surely does, or that depends on the write.
    fn reach(&self, filters: &Value) -> Option<Vec<bool>> {
        let compiled =
            |unknown: bool| Filter::from_normalized(&self.fill_unknown(filters, unknown));
        let (Ok(at_most), Ok(at_least)) = (compiled(true), compiled(false)) else {
            // A filter that this SDK cannot compile, as one nested deeper than its limit.
            return Some(vec![false; self.inputs.len()]);
        };
        let matches = |filter: &Filter, input: &Value| {
            filter.matches(&Doc {
                input: Some(input),
                ..Doc::default()
            })
        };
        self.inputs
            .iter()
            .any(|input| matches(&at_most, input))
            .then(|| self.inputs.iter().map(|input| matches(&at_least, input)))
            .map(Iterator::collect)
    }

    /// `filter` with each condition on an unknown part replaced by one that
    /// always holds (`unknown`) or never does. Under a `$not` it is the other
    /// way round, so `true` gives the widest the filter can be and `false` the
    /// narrowest.
    fn fill_unknown(&self, filter: &Value, unknown: bool) -> Value {
        let Value::Object(clauses) = filter else {
            return filter.clone();
        };
        let settled = |filters: &Value| match filters {
            Value::Array(filters) => filters
                .iter()
                .map(|f| self.fill_unknown(f, unknown))
                .collect(),
            other => other.clone(),
        };
        let clauses: Vec<Value> = clauses
            .iter()
            .map(|(name, operand)| match name.as_str() {
                "$and" | "$or" => json!({ name: settled(operand) }),
                "$not" => json!({ name: self.fill_unknown(operand, !unknown) }),
                path if self.is_known(path, operand) => json!({ as_input(path): operand }),
                _ if unknown => json!({}),
                _ => json!({ "input.scope": { "$exists": false } }),
            })
            .collect();
        if clauses.is_empty() {
            return json!({});
        }
        json!({ "$and": clauses })
    }

    /// Whether a condition reads only what is known of a write: some fields of
    /// the input, and that a call that succeeds has no `error`.
    fn is_known(&self, path: &str, operand: &Value) -> bool {
        let read = as_input(path);
        if !self.returned && read != path {
            return false;
        }
        let path = read;
        let Ok(condition) = Filter::from_normalized(&json!({ path: operand })) else {
            return false;
        };
        let roots = condition.roots();
        !roots.caller
            && !roots.metadata
            && condition
                .input_fields()
                .is_some_and(|fields| fields.iter().all(|f| self.known.contains(&f.as_ref())))
    }
}

/// The path of a condition, on the input where it was on the output. They are
/// the same for `state::on-changed`.
fn as_input(path: &str) -> String {
    match path.strip_prefix("output") {
        Some(rest) => format!("input{rest}"),
        None => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::on_changed::event_json;

    /// What the engine stores for a filter as an observer writes it.
    fn normal(filters: Value) -> Value {
        Filter::parse(&filters).expect("a filter").to_normalized()
    }

    fn reach(filters: Value, scope: &str, key: Option<&str>) -> Option<bool> {
        surely(Writes::told(scope, key).reach(&normal(filters)))
    }

    fn surely(reach: Option<Vec<bool>>) -> Option<bool> {
        reach.map(|certain| certain.iter().all(|certain| *certain))
    }

    const NO: Option<bool> = None;
    const MAY: Option<bool> = Some(false);
    const YES: Option<bool> = Some(true);

    #[test]
    fn a_filter_on_the_scope_and_the_key_is_certain() {
        let key = Some("4821");
        for (filters, expected) in [
            (json!({}), YES),
            (json!({ "input.scope": { "$eq": "orders" } }), YES),
            (json!({ "input.scope": { "$eq": "carts" } }), NO),
            (
                json!({ "input.scope": { "$in": ["carts", "orders"] } }),
                YES,
            ),
            (json!({ "output.scope": { "$eq": "orders" } }), YES),
            (json!({ "output.scope": { "$eq": "carts" } }), NO),
            (json!({ "input.key": { "$prefix": "48" } }), YES),
            (json!({ "input.key": { "$prefix": "49" } }), NO),
            (json!({ "input.key": { "$ne": "4821" } }), NO),
            (json!({ "input.type": { "$eq": "state" } }), YES),
            (json!({ "input.scope.name": { "$exists": true } }), NO),
            (json!({ "error.code": { "$exists": false } }), YES),
            (json!({ "error.code": { "$eq": "X" } }), NO),
        ] {
            assert_eq!(reach(filters.clone(), "orders", key), expected, "{filters}");
        }
    }

    #[test]
    fn what_only_the_write_will_tell_may_react() {
        let key = Some("4821");
        for filters in [
            json!({ "input.new_value.status": { "$eq": "paid" } }),
            json!({ "output.new_value": { "$exists": true } }),
            json!({ "input.old_value": { "$eq": null } }),
            json!({ "input.writer.worker_name": { "$ne": "checkout" } }),
            json!({ "caller.parent.worker_name": { "$eq": "checkout" } }),
            json!({ "metadata.origin": { "$eq": "import" } }),
            json!({ "input": { "$exists": true } }),
            json!({ "output": { "$exists": true } }),
            json!({ "input.new_value.items": { "$any": { "@.qty": { "$gt": 1 } } } }),
            json!({ "input.scope": { "$eq": "orders" }, "input.new_value.total": { "$gte": 500 } }),
        ] {
            assert_eq!(reach(filters.clone(), "orders", key), MAY, "{filters}");
        }
        // The rest of the filter still rules it out.
        let elsewhere = json!({
            "input.scope": { "$eq": "carts" }, "input.new_value.total": { "$gte": 500 },
        });
        assert_eq!(reach(elsewhere, "orders", key), NO);
    }

    #[test]
    fn one_kind_of_change_may_react_and_every_kind_does() {
        let on = |kinds: Value| json!({ "input.event_type": { "$in": kinds } });
        let all = json!(["state:created", "state:updated", "state:deleted"]);
        assert_eq!(reach(on(all), "orders", Some("1")), YES);
        assert_eq!(
            reach(on(json!(["state:deleted"])), "orders", Some("1")),
            MAY
        );
        assert_eq!(reach(on(json!(["state:moved"])), "orders", Some("1")), NO);
    }

    #[test]
    fn without_a_key_a_condition_on_it_may_react() {
        let one = json!({ "input.scope": { "$eq": "orders" }, "input.key": { "$eq": "4821" } });
        assert_eq!(reach(one.clone(), "orders", None), MAY);
        assert_eq!(reach(one, "carts", None), NO);
        assert_eq!(
            reach(
                json!({ "input.scope": { "$eq": "orders" } }),
                "orders",
                None
            ),
            YES
        );
        // The empty key is a key.
        let empty = json!({ "input.key": { "$eq": "" } });
        assert_eq!(reach(empty.clone(), "orders", Some("")), YES);
        assert_eq!(reach(empty, "orders", None), MAY);
    }

    #[test]
    fn alternatives_and_negations_keep_what_is_known_of_them() {
        let unknown = json!({ "input.new_value.a": { "$eq": 1 } });
        let here = json!({ "input.scope": { "$eq": "orders" } });
        let there = json!({ "input.scope": { "$eq": "carts" } });
        for (filters, expected) in [
            (json!({ "$or": [here, unknown] }), YES),
            (json!({ "$or": [there, unknown] }), MAY),
            (json!({ "$or": [{ "$and": [there, unknown] }, there] }), NO),
            (json!({ "$not": unknown }), MAY),
            (json!({ "$not": here }), NO),
            (json!({ "$not": { "$and": [there, unknown] } }), YES),
            (json!({ "$not": { "$or": [here, unknown] } }), NO),
            (
                json!({ "$not": { "$not": { "$and": [here, unknown] } } }),
                MAY,
            ),
        ] {
            assert_eq!(
                reach(filters.clone(), "orders", Some("1")),
                expected,
                "{filters}"
            );
        }
    }

    #[test]
    fn the_deepest_and_the_widest_filter_still_compile() {
        let mut deep = json!({ "input.new_value.a": { "$eq": 1 } });
        // MAX_DEPTH 8: the filter itself and seven `$not`s.
        for _ in 0..7 {
            deep = json!({ "$not": deep });
        }
        assert_eq!(reach(deep, "orders", Some("1")), MAY);
        let wide: Vec<Value> = (0..63)
            .map(|i| json!({ format!("input.new_value.f{i}"): { "$eq": i } }))
            .collect();
        assert_eq!(reach(json!({ "$or": wide }), "orders", Some("1")), MAY);
    }

    #[test]
    fn a_filter_this_sdk_cannot_read_may_react() {
        let newer = json!({ "$and": [{ "input.key": { "$glob": "48*" } }] });
        for writes in [Writes::told, Writes::called] {
            assert_eq!(surely(writes("orders", Some("1")).reach(&newer)), MAY);
        }
    }

    /// A settled filter never disagrees with the filter itself: whatever a
    /// write turns out to carry, one that reacts is delivered it and one that
    /// is left out is not.
    #[test]
    fn the_answer_holds_for_every_write() {
        let conditions = [
            json!({ "input.scope": { "$eq": "orders" } }),
            json!({ "input.key": { "$prefix": "48" } }),
            json!({ "input.event_type": { "$ne": "state:deleted" } }),
            json!({ "input.new_value.n": { "$gt": 1 } }),
            json!({ "caller.parent.worker_name": { "$eq": "checkout" } }),
        ];
        let mut filters = conditions.to_vec();
        for a in &conditions {
            filters.push(json!({ "$not": a }));
            for b in &conditions {
                filters.push(json!({ "$and": [a, { "$not": b }] }));
                filters.push(json!({ "$or": [a, b] }));
                filters.push(json!({ "$not": { "$or": [{ "$not": a }, b] } }));
            }
        }
        for source in filters {
            let filter = Filter::parse(&source).unwrap();
            for (scope, key) in [("orders", "4821"), ("orders", "77"), ("carts", "4821")] {
                let said = reach(source.clone(), scope, Some(key));
                for kind in [
                    StateEventType::Created,
                    StateEventType::Updated,
                    StateEventType::Deleted,
                ] {
                    for (n, worker) in [(0, "checkout"), (5, "checkout"), (0, "web"), (5, "web")] {
                        let value = json!({ "n": n });
                        let event = event_json(event(
                            kind.clone(),
                            scope.into(),
                            key.into(),
                            None,
                            value,
                            None,
                            None,
                        ));
                        let caller = json!({ "parent": { "worker_name": worker } });
                        let delivered = filter.matches(&Doc {
                            input: Some(&event),
                            output: Some(&event),
                            caller: Some(&caller),
                            ..Doc::default()
                        });
                        match said {
                            YES => assert!(delivered, "{source} {event}"),
                            NO => assert!(!delivered, "{source} {event}"),
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    /// A row as the engine answers it, with the fields this worker ignores.
    fn observer(target: &str, worker: Option<&str>, filters: Value) -> Value {
        json!({
            "id": "o-1",
            "function_id": ON_CHANGED_FN,
            "namespace": "default",
            "args": {},
            "filters": normal(filters),
            "target": { "function_id": target, "namespace": "default" },
            "capture": ["input"],
            "fires_on": ["success"],
            "worker": { "worker_id": "w-1", "worker_name": worker },
            "state": "active",
            "fires": 0,
        })
    }

    fn resolved(observers: Value) -> StateWatchersResult {
        let list: ObserversList =
            serde_json::from_value(json!({ "observers": observers })).unwrap();
        resolve(list.observers, "orders", Some("4821"))
    }

    #[test]
    fn rows_name_functions_certain_ones_first() {
        let paid = json!({ "input.new_value.status": { "$eq": "paid" } });
        let answer = resolved(json!([
            observer("email::receipt", Some("email"), paid),
            observer("warehouse::pick", Some("warehouse"), json!({})),
            observer(
                "carts::sync",
                Some("carts"),
                json!({ "input.scope": { "$eq": "carts" } })
            ),
            observer("audit::log", None, json!({})),
        ]));
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            json!({
                "watchers": [
                    { "target": "audit::log", "exact": true },
                    { "target": "warehouse::pick", "worker": "warehouse", "exact": true },
                    { "target": "email::receipt", "worker": "email", "exact": false },
                ],
                "total": 3,
            })
        );
    }

    #[test]
    fn screens_and_whoever_is_not_delivered_to_are_left_out() {
        let with = |patch: Value| {
            let mut row = observer("email::receipt", Some("email"), json!({}));
            for (name, value) in patch.as_object().unwrap() {
                row[name] = value.clone();
            }
            row
        };
        let screen = |target: &str| with(json!({ "target": { "function_id": target } }));
        let answer = resolved(json!([
            screen("iii::state-ui::events::3f2a"),
            screen("iii::shell-ui::on-changed::android-3::console-3f2a"),
            screen("iii-desktop::on-event::0a1b2c3d4e5f"),
            screen("cli::observe::7f3c"),
            with(json!({ "state": "suspended" })),
            with(json!({ "state": "pending" })),
            with(json!({ "state": "error" })),
            with(json!({ "state": "disposed" })),
            with(json!({ "fires_on": ["error"] })),
        ]));
        assert!(answer.watchers.is_empty(), "{answer:?}");
        assert_eq!(answer.total, 0);
        // An older engine does not say when an observer fires: on success.
        let mut older = observer("email::receipt", Some("email"), json!({}));
        older.as_object_mut().unwrap().remove("fires_on");
        assert_eq!(resolved(json!([older])).total, 1);
    }

    #[test]
    fn a_function_is_one_row_and_each_agent_its_own() {
        let key = |key: &str| json!({ "input.key": { "$eq": key } });
        let paid = json!({ "input.new_value.status": { "$eq": "paid" } });
        let answer = resolved(json!([
            observer("email::receipt", Some("email"), paid),
            observer("email::receipt", Some("email"), key("4821")),
            observer(AGENT_TARGET, Some("harness"), key("4821")),
            observer(AGENT_TARGET, Some("harness"), key("4821")),
            observer(AGENT_TARGET, Some("harness"), key("4822")),
        ]));
        let agent = json!({
            "target": "harness::observer::deliver",
            "worker": "harness",
            "label": "An agent in a chat",
            "exact": false,
        });
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            json!({
                "watchers": [
                    { "target": "email::receipt", "worker": "email", "exact": true }, agent, agent,
                ],
                "total": 3,
            })
        );
    }

    /// The observers of one function reach it together, each with its part.
    #[test]
    fn a_function_that_hears_of_every_change_between_its_observers_reacts() {
        let from = |worker, filters| observer("email::receipt", Some(worker), filters);
        let on = |kinds: &[&str]| from("email", json!({ "input.event_type": { "$in": kinds } }));
        let (created, updated, deleted) = ("state:created", "state:updated", "state:deleted");
        let large = json!({ "input.new_value.total": { "$gt": 100 } });
        for (observers, exact) in [
            (json!([on(&[created]), on(&[updated, deleted])]), true),
            (json!([on(&[created, updated]), on(&[updated])]), false),
            // Whether it hears of the deleted depends on what was there.
            (
                json!([on(&[created, updated]), from("email", large)]),
                false,
            ),
            // Two workers: each row is told of its own part only.
            (
                json!([
                    on(&[created]),
                    from("mail", json!({ "input.event_type": { "$ne": created } }))
                ]),
                false,
            ),
        ] {
            let answer = resolved(observers.clone());
            assert!(
                answer.watchers.iter().all(|row| row.exact == exact),
                "{observers} {answer:?}"
            );
        }
    }

    /// An observer of a function that writes, and not of the changes.
    fn of_calls(function_id: &str, target: &str, filters: Value) -> Value {
        let mut row = observer(target, Some("shop"), filters);
        row["function_id"] = json!(function_id);
        row
    }

    #[test]
    fn who_observes_a_function_that_writes_may_react() {
        let here = json!({ "input.scope": { "$eq": "orders" }, "input.key": { "$eq": "4821" } });
        let answer = resolved(json!([
            of_calls("state::set", "shop::any-set", json!({})),
            of_calls("state::update", "shop::this-key", here.clone()),
            of_calls(
                "state::delete",
                "shop::another-key",
                json!({ "input.key": { "$eq": "77" } })
            ),
            of_calls(
                "state::compare-and-set",
                "shop::swapped",
                json!({ "output.swapped": { "$eq": true } })
            ),
            of_calls(
                "state::set",
                "shop::paid",
                json!({ "input.scope": { "$eq": "orders" }, "input.value.status": { "$eq": "paid" } })
            ),
            of_calls("state::set", "cli::observe::7f3c", json!({})),
            // It follows both: every change reaches it.
            of_calls("state::set", "shop::both", json!({})),
            observer("shop::both", Some("shop"), here),
        ]));
        let rows: Vec<(&str, bool)> = answer
            .watchers
            .iter()
            .map(|row| (row.target.as_str(), row.exact))
            .collect();
        assert_eq!(
            rows,
            [
                ("shop::both", true),
                ("shop::any-set", false),
                ("shop::paid", false),
                ("shop::swapped", false),
                ("shop::this-key", false),
            ]
        );
    }

    #[test]
    fn a_filter_on_a_call_is_read_as_one_on_its_own_input() {
        let reach = |filters: Value, scope: &str, key: Option<&str>| {
            surely(Writes::called(scope, key).reach(&normal(filters)))
        };
        let key = Some("4821");
        for (filters, expected) in [
            (json!({}), YES),
            (json!({ "input.scope": { "$eq": "orders" } }), YES),
            (json!({ "input.scope": { "$eq": "carts" } }), NO),
            (json!({ "input.key": { "$prefix": "49" } }), NO),
            (json!({ "error.code": { "$eq": "X" } }), NO),
            // Not the event: what it returns is not what it is given.
            (json!({ "output.scope": { "$eq": "carts" } }), MAY),
            (
                json!({ "input.event_type": { "$eq": "state:deleted" } }),
                MAY,
            ),
            (json!({ "input.ops": { "$exists": true } }), MAY),
            (json!({ "output.new_value.total": { "$gte": 500 } }), MAY),
            (json!({ "caller.worker_name": { "$eq": "shop" } }), MAY),
            (
                json!({ "$not": { "input.value": { "$eq": 1 }, "input.scope": { "$eq": "orders" } } }),
                MAY,
            ),
            (
                json!({ "$not": { "$or": [{ "input.value": { "$eq": 1 } }, { "input.scope": { "$eq": "orders" } }] } }),
                NO,
            ),
        ] {
            assert_eq!(reach(filters.clone(), "orders", key), expected, "{filters}");
        }
        let one = json!({ "input.key": { "$eq": "4821" } });
        assert_eq!(reach(one, "orders", None), MAY);
    }

    #[test]
    fn a_long_list_is_cut_and_still_counted() {
        let rows: Vec<Value> = (0..250)
            .map(|i| observer(&format!("w{i:03}::react"), Some("w"), json!({})))
            .collect();
        let answer = resolved(Value::Array(rows));
        assert_eq!(answer.watchers.len(), MAX_WATCHERS);
        assert_eq!(answer.total, 250);
    }
}
