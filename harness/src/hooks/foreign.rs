//! iii's hooks in a chat another harness runs. Its worker tells the harness
//! what its agent is about to do and what it has done
//! (`harness::hook::report`), and the harness asks the same hook points it asks
//! for a turn of its own.
//!
//! Four rules keep a hook honest there:
//! - An observer gets another harness's calls only when its args name the
//!   harness (`harnesses`). One that names none is asked for iii's own chats
//!   alone, as before there were others.
//! - A hook can only refuse. Nothing it answers approves a call, and one that
//!   wants the call changed or held refuses it: the call must not run as it
//!   was.
//! - What has ended is only told ([`HookRegistry::tell_foreign_call_ended`]):
//!   the agent has read the result already.
//! - Each harness says what a hook can do in it ([`HookReach`]). A point its
//!   agent only tells of afterwards is never offered as one that can refuse.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use iii_helpers::observability::opentelemetry::{Context, trace::FutureExt as _};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::runner::{ChainDecision, HookChainOutcome, globs_match};
use super::{APPROVAL_GATE_ID, HookAnswer, HookBinding, HookPoint, HookRegistry};
use crate::deps::Deps;
use crate::functions::ext_turn::ExtTurnRecord;
use crate::functions::harnesses::III;
use crate::private_form::Reader;

/// The longest a harness's worker waits for the hooks of one call. Its agent
/// stands still meanwhile, and its own hook has a deadline to meet.
pub const CHAIN_TIMEOUT: Duration = Duration::from_secs(50);

/// What a hook can do at a point in one harness.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HookReach {
    /// What an observer may answer there besides `continue`.
    pub can: Vec<HookAnswer>,
    /// The hook is asked only about the calls that the agent asks permission
    /// for, by its own mode and rules. What it does without asking runs with
    /// no hook asked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_when_asked: bool,
}

/// What hooks can do in one harness, by point (`pre_call`). A point that is
/// missing is never reported by the harness's worker.
pub type HookReaches = BTreeMap<String, HookReach>;

impl HookPoint {
    /// Whether another harness's worker can report this point.
    pub fn reported(self) -> bool {
        matches!(self, HookPoint::PreCall | HookPoint::PostCall)
    }

    /// Whether an observer is only told of it in another harness's chat,
    /// whatever it may answer in an iii chat.
    fn told_there(self) -> bool {
        self == HookPoint::PostCall
    }
}

/// What a hook can do in iii's own chats: everything its point allows.
pub fn own_reaches() -> HookReaches {
    HookPoint::all()
        .filter(|point| *point != HookPoint::PrePrompt)
        .map(|point| {
            let reach = HookReach {
                can: point.answers().to_vec(),
                ..Default::default()
            };
            (point.input_name().to_string(), reach)
        })
        .collect()
}

/// The reach a harness's description declares, without what cannot be true: a
/// point this harness does not know or is never told of there, and any answer
/// but a refusal. A point that comes before something and could not stop it is
/// left out: its name would promise what it does not do. One an observer is only
/// told of stands with nothing it can do.
pub fn declared_reaches(declared: &Value) -> HookReaches {
    HookPoint::all()
        .filter(|point| point.reported())
        .filter(|point| {
            let can = declared[point.input_name()]["can"].as_array();
            can.is_some_and(|can| point.told_there() || can.contains(&json!(HookAnswer::Deny)))
        })
        .map(|point| {
            let reach = match point.told_there() {
                true => HookReach::default(),
                false => HookReach {
                    can: vec![HookAnswer::Deny],
                    only_when_asked: declared[point.input_name()]["only_when_asked"] == true,
                },
            };
            (point.input_name().to_string(), reach)
        })
        .collect()
}

/// The reach of a harness that takes a hook's note with a message (`notes`): the
/// harness itself asks `on-pre-prompt` there, whatever its worker declares.
pub fn with_prompt_notes(declared: Option<HookReaches>, notes: bool) -> Option<HookReaches> {
    if !notes {
        return declared;
    }
    let mut reaches = declared.unwrap_or_default();
    let reach = HookReach {
        can: vec![HookAnswer::Mutate],
        ..Default::default()
    };
    reaches.insert(HookPoint::PrePrompt.input_name().to_string(), reach);
    Some(reaches)
}

impl HookBinding {
    /// Whether it is the approval gate, asked for iii's own chats: one that
    /// names only other harnesses checks no call here.
    pub(crate) fn is_own_gate(&self) -> bool {
        self.target == APPROVAL_GATE_ID && self.covers(III)
    }

    /// Whether the observer is asked for the chats `harness` runs.
    pub fn covers(&self, harness: &str) -> bool {
        match self.harnesses.as_deref() {
            None | Some([]) => harness == III,
            Some(globs) => globs_match(Some(globs), harness),
        }
    }
}

/// Refuse `harnesses` on a point no other harness's worker reports: the
/// observer would wait for calls that do not come.
pub(super) fn check_harnesses(
    point: HookPoint,
    harnesses: Option<&[String]>,
) -> Result<(), String> {
    let others = harnesses
        .unwrap_or_default()
        .iter()
        .find(|harness| harness.as_str() != III);
    if point == HookPoint::PrePrompt
        && others.is_none()
        && harnesses.is_some_and(|names| !names.is_empty())
    {
        return Err(format!(
            "{} is asked in other harnesses' chats only; name one, or none for all",
            point.function_id()
        ));
    }
    match others {
        Some(other) if !point.reported() && point != HookPoint::PrePrompt => Err(format!(
            "{} does not take `harnesses` that name `{other}`",
            point.function_id()
        )),
        _ => Ok(()),
    }
}

/// A call another harness's agent is about to make, or has made.
#[derive(Debug, Clone)]
pub struct ForeignCall<'a> {
    pub id: &'a str,
    pub function_id: &'a str,
    pub arguments: &'a Value,
    /// The agent's own sub-agent that makes it.
    pub subagent: Option<&'a Value>,
}

impl HookRegistry {
    /// The observers of `point` asked for the chat `session_id` of `harness`.
    pub fn foreign_bindings(
        &self,
        point: HookPoint,
        harness: &str,
        session_id: &str,
    ) -> Vec<HookBinding> {
        let mut bindings = self.bindings(point);
        bindings.retain(|binding| {
            binding.covers(harness) && super::runner::sessions_match(binding, session_id)
        });
        bindings
    }

    /// Ask the pre_call observers about `call`, of the turn `record`, and say
    /// why it is refused, if it is. A hook still thinking at `deadline` has
    /// failed, and its `on_error` decides. The agent reads the answer, so it
    /// has no private value in it.
    pub async fn refuse_foreign_call(
        &self,
        deps: &Deps,
        record: &ExtTurnRecord,
        call: ForeignCall<'_>,
        deadline: Instant,
    ) -> Option<String> {
        let input = foreign_input(HookPoint::PreCall, record, &call);
        let observers = self.iii.observers(HookPoint::PreCall.function_id());
        let outcome = self
            .call_point_with(
                HookPoint::PreCall,
                input,
                observers,
                None,
                Some(deadline),
                deps,
                Reader::agent(&record.session_id),
            )
            .await;
        refusal(outcome.unwrap_or_default(), call.arguments)
    }

    /// Tell the post_call observers that `call`, of the turn `record`, ended
    /// with `content`. Nothing waits for them, and nothing they answer counts.
    pub fn tell_foreign_call_ended(
        &self,
        deps: &Deps,
        record: &ExtTurnRecord,
        call: ForeignCall<'_>,
        content: &[Value],
        is_error: bool,
    ) {
        let mut input = foreign_input(HookPoint::PostCall, record, &call);
        input["result"] = json!({
            "function_call_id": call.id,
            "function_id": call.function_id,
            "content": content,
            "is_error": is_error,
            "details": Value::Null,
        });
        let (hooks, deps) = (self.clone(), deps.clone());
        let session_id = record.session_id.clone();
        let told = async move {
            let agent = Reader::agent(&session_id);
            (hooks.call_point(HookPoint::PostCall, input, &deps, agent)).await
        };
        // In the trace of the call that told it.
        tokio::spawn(told.with_context(Context::current()));
    }
}

/// What every hook input of another harness's turn has: no `step`, `depth` or
/// `agent_id`, for that harness has no word for them.
pub(super) fn envelope(point: HookPoint, record: &ExtTurnRecord) -> Value {
    let mut input = json!({
        "point": point.input_name(),
        "harness": record.harness,
        "session_id": record.session_id,
        "turn_id": record.turn_id,
        "own_namespace": crate::clients::engine::own_namespace(),
    });
    if let Some(cwd) = &record.cwd {
        input["metadata"] = json!({ "fs_scope": { "root": cwd } });
    }
    input
}

/// The hook input of `call` at `point`: an iii chat's with the harness it runs in.
fn foreign_input(point: HookPoint, record: &ExtTurnRecord, call: &ForeignCall<'_>) -> Value {
    let namespace = crate::clients::engine::resolve_namespace(call.function_id, None);
    let mut input = envelope(point, record);
    input["call"] = json!({
        "id": call.id,
        "function_id": call.function_id,
        "namespace": namespace,
        "implicit_namespace": namespace,
        "arguments": call.arguments,
    });
    if point == HookPoint::PreCall && record.limits.is_some() {
        input["limited"] = json!(true);
    }
    if let Some(subagent) = call.subagent {
        input["subagent"] = subagent.clone();
    }
    input
}

/// Why the chain's `outcome` refuses a call with these `arguments`. What
/// another harness cannot do is a refusal too.
fn refusal(outcome: HookChainOutcome, arguments: &Value) -> Option<String> {
    match outcome.decision {
        ChainDecision::Deny => Some(outcome.reason.unwrap_or_else(|| "denied by hook".into())),
        ChainDecision::Hold => Some(format!(
            "The hook {} wants this call to wait, which only an iii chat can do.",
            outcome.held_by.as_deref().unwrap_or("of iii")
        )),
        ChainDecision::Continue => outcome
            .arguments
            .is_some_and(|changed| changed != *arguments)
            .then(|| "A hook wants this call changed, which only an iii chat can do.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(args: Value) -> Result<HookBinding, String> {
        HookBinding::parse(HookPoint::PreCall, "o", "rules::check", &args)
    }

    #[test]
    fn an_observer_that_names_no_harness_is_asked_for_iii_alone() {
        for args in [
            json!({}),
            json!({ "harnesses": [] }),
            json!({ "functions": ["*"] }),
        ] {
            let binding = binding(args).unwrap();
            assert!(binding.covers("iii"));
            assert!(!binding.covers("claude-code"));
        }
    }

    #[test]
    fn harnesses_are_globs_and_iii_is_one_of_them() {
        let only = binding(json!({ "harnesses": ["claude-code"] })).unwrap();
        assert!(only.covers("claude-code"));
        assert!(!only.covers("iii"));
        let acp = binding(json!({ "harnesses": ["iii", "acp-*"] })).unwrap();
        assert!(acp.covers("iii") && acp.covers("acp-codex"));
        assert!(!acp.covers("claude-code"));
        assert!(
            binding(json!({ "harnesses": ["*"] }))
                .unwrap()
                .covers("iii")
        );
    }

    #[test]
    fn a_point_no_other_harness_reports_takes_none() {
        let parse = |harnesses: Value| {
            let args = json!({ "harnesses": harnesses });
            HookBinding::parse(HookPoint::PreGenerate, "o", "t", &args)
        };
        assert!(parse(json!(["iii"])).is_ok());
        for named in [json!(["claude-code"]), json!(["iii", "*"])] {
            let error = parse(named).unwrap_err();
            assert!(
                error.contains("on-pre-generate does not take `harnesses`"),
                "{error}"
            );
        }
    }

    #[test]
    fn a_declared_reach_keeps_only_what_can_be_true() {
        let declared = |value: Value| serde_json::to_value(declared_reaches(&value)).unwrap();
        assert_eq!(
            declared(json!({
                "pre_call": { "can": ["deny", "mutate", "hold", "teleport"] },
                "pre_generate": { "can": ["deny"] },
                "pre_flight": { "can": ["deny"] },
            })),
            json!({ "pre_call": { "can": ["deny"] } })
        );
        // An agent that runs some calls without asking says so.
        let asking = json!({ "pre_call": { "can": ["deny"], "only_when_asked": true } });
        assert_eq!(declared(asking.clone()), asking);
        // Told of a call that ended, whatever else the description says.
        for can in [json!([]), json!(["mutate", "hold"])] {
            let ended = json!({ "post_call": { "can": can, "only_when_asked": true } });
            assert_eq!(declared(ended), json!({ "post_call": { "can": [] } }));
        }
        // A "before" that stops nothing, and shapes of another version.
        for nothing in [
            json!({ "pre_call": { "can": [] } }),
            json!({ "pre_call": { "can": ["mutate"] } }),
            json!({ "pre_call": true }),
            json!({ "post_call": true }),
            json!(["pre_call"]),
            Value::Null,
        ] {
            assert_eq!(declared(nothing), json!({}));
        }
    }

    #[test]
    fn a_prompt_note_is_for_every_other_harness_that_takes_one() {
        let parse = |args: Value| HookBinding::parse(HookPoint::PrePrompt, "o", "t", &args);
        let all = parse(json!({})).unwrap();
        assert!(all.covers("claude-code") && all.covers("acp-codex"));
        let one = parse(json!({ "harnesses": ["claude-code"] })).unwrap();
        assert!(one.covers("claude-code") && !one.covers("acp-codex"));
        assert!(
            parse(json!({ "harnesses": [] }))
                .unwrap()
                .covers("acp-codex")
        );
        assert!(parse(json!({ "harnesses": ["iii"] })).is_err());
        assert!(
            !parse(json!({ "on_error": "fail_open" }))
                .unwrap()
                .fail_closed
        );
        let held = parse(json!({ "on_error": "fail_closed" })).unwrap_err();
        assert!(held.contains("stops no message"), "{held}");

        let listed =
            |declared, said| serde_json::to_value(with_prompt_notes(declared, said)).unwrap();
        assert_eq!(listed(None, false), Value::Null);
        let note = json!({ "pre_prompt": { "can": ["mutate"] } });
        assert_eq!(listed(None, true), note);
        let calls = declared_reaches(&json!({ "pre_call": { "can": ["deny"] } }));
        assert_eq!(listed(Some(calls), true)["pre_prompt"], note["pre_prompt"]);
    }

    #[test]
    fn iii_itself_can_do_what_its_points_allow() {
        let own = own_reaches();
        // All but the one that is for other harnesses' chats alone.
        assert_eq!(own.len(), HookPoint::all().count() - 1);
        assert!(!own.contains_key("pre_prompt"));
        assert!(own["pre_call"].can.contains(&HookAnswer::Hold));
        assert!(own["post_generate"].can.is_empty());
    }

    #[test]
    fn what_the_agent_cannot_do_refuses_the_call() {
        let args = json!({ "command": "make" });
        let refused = |decision, arguments: &Value| {
            let outcome = HookChainOutcome {
                decision,
                arguments: Some(arguments.clone()),
                ..HookChainOutcome::default()
            };
            refusal(outcome, &args).is_some()
        };
        assert!(!refused(ChainDecision::Continue, &args));
        assert!(refused(ChainDecision::Deny, &args));
        assert!(refused(ChainDecision::Hold, &args));
        let changed = json!({ "command": "make test" });
        assert!(refused(ChainDecision::Continue, &changed));
        assert!(
            refusal(HookChainOutcome::default(), &args).is_none(),
            "nobody was asked"
        );
    }
}
