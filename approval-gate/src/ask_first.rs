//! `ask_first`: functions of the deployment's own choosing that the gate asks
//! right before it would ask a person. Each may refuse the call, or leave it
//! to the person; one the deployment trusts with it (`may_allow`) may let it
//! run. No answer in time, or one that cannot be read, leaves it to the person.
//!
//! The strictest answer counts: a deny, then "ask", then an allow. The gate
//! calls the functions itself, as it calls the `policy`.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::WorkerConfig;
use crate::ladder::{CallView, Denial, HoldCause};
use crate::permissions::PatternList;
use crate::policy::{
    self, POLICY_TIMEOUT_LIMIT_MS, PolicyClient, PolicyRequest, PolicyVerdict, Subject,
};
use crate::types::PermissionMode;

/// More than this is a list nobody reads any more.
pub const MOST: usize = 8;

/// One function the gate asks before a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AskFirst {
    /// Called in the gate's own namespace. Not an `approval::*` function.
    pub function_id: String,
    /// Whether its `allow` lets a call run without the person: only one of
    /// `functions`, which then holds exact ids. Without it the function can only
    /// refuse, or leave the call to the person.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub may_allow: bool,
    /// The called functions it is asked about, patterns as in `always_ask`.
    /// Empty: every call the gate would ask about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub functions: Vec<String>,
    /// How long the gate waits for it, in milliseconds. At least 1, below
    /// 4000; all of them are asked at the same time.
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_timeout_ms() -> u64 {
    policy::DEFAULT_POLICY_TIMEOUT_MS
}

/// What the functions made of a call the gate would have asked about.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Verdict {
    Deny(Denial),
    /// By this function.
    Allow(String),
    /// The person decides, as without them.
    Ask,
}

/// One entry of the setting, or why the gate cannot use it. The entry itself is
/// not quoted: it may hold an expanded secret.
fn read(entry: &Value) -> Result<AskFirst, &'static str> {
    let entry: AskFirst = serde_json::from_value(entry.clone())
        .map_err(|_| "not an object of `function_id`, `may_allow`, `functions` and `timeout_ms`")?;
    if policy::check_target(&entry.function_id, entry.timeout_ms).is_err() {
        return Err("a `function_id` or a `timeout_ms` the gate cannot ask with");
    }
    if PatternList::compile(&entry.functions).is_err() {
        return Err("`functions` holds a pattern the gate refuses");
    }
    // What an allow lets run is what the person wrote down, name by name.
    let exact = |id: &String| !id.contains(['*', '?', '[', ']', '{', '}']);
    if entry.may_allow && (entry.functions.is_empty() || !entry.functions.iter().all(exact)) {
        return Err("`may_allow` needs `functions`, each an exact function id");
    }
    Ok(entry)
}

/// The usable entries, and whether that is all of them. While it is not, no
/// allow counts: the line nobody can read may be the one that wanted the person.
fn entries(cfg: &WorkerConfig) -> (Vec<AskFirst>, bool) {
    let mut readable = cfg.ask_first.len() <= MOST;
    if !readable {
        tracing::warn!(
            most = MOST,
            "`ask_first` lists too many functions; none of their allows counts"
        );
    }
    let mut usable = Vec::new();
    for (index, entry) in cfg.ask_first.iter().take(MOST).enumerate() {
        match read(entry) {
            Ok(entry) => usable.push(entry),
            Err(why) => {
                tracing::warn!(
                    index,
                    why,
                    "the gate cannot use an entry of `ask_first`; the person decides"
                );
                readable = false;
            }
        }
    }
    (usable, readable)
}

impl AskFirst {
    fn concerns(&self, call: &CallView<'_>) -> bool {
        let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
        self.functions.is_empty()
            || PatternList::compile(&self.functions)
                .is_ok_and(|list| list.matching(ns, implicit, id).is_some())
    }

    /// Like every list that lifts a question, it counts only for what it
    /// names, not for what it merely covers.
    fn may_allow(&self, call: &CallView<'_>) -> bool {
        let namespace = call.namespace.or(call.implicit_namespace);
        self.may_allow
            && PatternList::compile_lifting(&self.functions)
                .is_ok_and(|list| list.names(namespace, call.function_id))
    }
}

/// Why the gate would ask, for the functions to judge by.
fn why(cause: &HoldCause) -> &'static str {
    match cause {
        HoldCause::NoRule => "no_rule",
        HoldCause::Policy { .. }
        | HoldCause::PolicyUnparseable { .. }
        | HoldCause::Unjudged { .. } => "policy",
        HoldCause::AlwaysAsk { .. } => "always_ask",
        HoldCause::ForeignSpawn => "sub_agent",
        HoldCause::OwnEntry => "gate_settings",
        HoldCause::Marked | HoldCause::MarkedEachTime { .. } | HoldCause::MarkUnread => {
            "needs_human"
        }
        HoldCause::Unmarked => "unmarked",
        HoldCause::PolicyAllowedProbe | HoldCause::PersonAllowed => "other",
    }
}

/// Ask every function of `cfg.ask_first` that concerns the call, all at once.
/// They have until [`POLICY_TIMEOUT_LIMIT_MS`] after `started`, so a hold still
/// gets its record written.
pub(crate) async fn ask(
    started: tokio::time::Instant,
    cfg: &WorkerConfig,
    mode: PermissionMode,
    call: &CallView<'_>,
    cause: &HoldCause,
    client: &dyn PolicyClient,
) -> Verdict {
    let (mut asked, readable) = entries(cfg);
    asked.retain(|entry| entry.concerns(call));
    let left = || {
        let spent = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        POLICY_TIMEOUT_LIMIT_MS.saturating_sub(spent)
    };
    if asked.is_empty() || left() == 0 {
        return Verdict::Ask;
    }
    let subject = Subject {
        function_id: call.function_id,
        namespace: call.namespace,
        implicit_namespace: call.implicit_namespace,
        session_id: call.session_id,
        args: call.arguments,
        judged: false,
    };
    let contract = policy::contract_for(client, left(), &subject).await;
    let (request, withheld) = PolicyRequest::new(&subject, &contract);
    // An allow must not rest on a value it never saw.
    let saw_everything = request.args == *call.arguments;
    let mut payload = serde_json::to_value(&request).expect("PolicyRequest serializes");
    payload["mode"] = json!(mode);
    payload["why"] = json!(why(cause));

    let left = left();
    if left == 0 {
        return Verdict::Ask;
    }
    let mut answers = Vec::with_capacity(asked.len());
    for entry in &asked {
        let timeout_ms = entry.timeout_ms.min(left);
        let reply = policy::detached(client.ask(&entry.function_id, payload.clone(), timeout_ms));
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
        answers.push(tokio::time::timeout_at(deadline, reply));
    }
    let mut allowed = None;
    let mut to_the_person = !readable || !saw_everything;
    let mut denied = None;
    for (entry, reply) in asked.iter().zip(join_all(answers).await) {
        let function_id = &entry.function_id;
        let reply = match reply {
            // It has nothing to say about this call.
            Ok(Ok(Value::Null)) => continue,
            Ok(Ok(reply)) => reply,
            Ok(Err(error)) => {
                tracing::warn!(%function_id, %error, "a function of `ask_first` failed; the person decides");
                to_the_person = true;
                continue;
            }
            Err(_elapsed) => {
                tracing::warn!(%function_id, "a function of `ask_first` did not answer in time; the person decides");
                to_the_person = true;
                continue;
            }
        };
        match policy::parse_reply_withholding(reply, function_id, &withheld) {
            PolicyVerdict::Deny {
                rule_id,
                reason,
                matched_constraint,
            } => {
                denied.get_or_insert(Denial::Policy {
                    rule_id,
                    reason,
                    matched_constraint,
                });
            }
            PolicyVerdict::Allow if entry.may_allow(call) => {
                allowed.get_or_insert_with(|| function_id.clone());
            }
            PolicyVerdict::Allow
            | PolicyVerdict::NeedsApproval { .. }
            | PolicyVerdict::Unparseable { .. }
            | PolicyVerdict::Unavailable { .. } => to_the_person = true,
        }
    }
    match denied {
        Some(denial) => Verdict::Deny(denial),
        None => match allowed {
            Some(function_id) if !to_the_person => {
                tracing::info!(%function_id, called = %call.function_id, "a function of `ask_first` allows the call");
                Verdict::Allow(function_id)
            }
            _ => Verdict::Ask,
        },
    }
}

/// Every future's answer, in order, all of them running at once (here rather
/// than from a crate this worker does not depend on yet).
async fn join_all<F: Future>(futures: Vec<F>) -> Vec<F::Output> {
    let mut waiting: Vec<_> = futures.into_iter().map(Box::pin).map(Some).collect();
    let mut answers: Vec<Option<F::Output>> = waiting.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        for (slot, answer) in waiting.iter_mut().zip(answers.iter_mut()) {
            if let Some(future) = slot
                && let std::task::Poll::Ready(value) = future.as_mut().poll(cx)
            {
                *answer = Some(value);
                *slot = None;
            }
        }
        if waiting.iter().all(Option::is_none) {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
    answers.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::ladder::tests::{config, settings};
    use crate::ladder::{Asker, Outcome, decide};
    use crate::policy::{ContractCall, Mark, MarkCall, PolicyCall};

    /// Answers by function id; one it does not know never answers.
    struct Answers {
        by: Vec<(&'static str, Result<Value, String>)>,
        mark: Mark,
        asked: Mutex<Vec<(String, Value)>>,
    }

    fn answers(by: &[(&'static str, Value)]) -> Answers {
        Answers {
            by: by
                .iter()
                .map(|(id, reply)| (*id, Ok(reply.clone())))
                .collect(),
            mark: Mark::None,
            asked: Mutex::new(Vec::new()),
        }
    }

    impl Answers {
        fn asked(&self) -> Vec<String> {
            self.asked
                .lock()
                .unwrap()
                .iter()
                .map(|(id, _)| id.clone())
                .collect()
        }
    }

    impl PolicyClient for Answers {
        fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
            Box::pin(async { Ok(None) })
        }

        fn needs_human(&self, _: &str, _: Option<&str>, _: u64) -> MarkCall {
            let mark = self.mark.clone();
            Box::pin(async move { Ok(mark) })
        }

        fn ask(&self, function_id: &str, payload: Value, _: u64) -> PolicyCall {
            self.asked
                .lock()
                .unwrap()
                .push((function_id.to_string(), payload));
            let reply = self.by.iter().find(|(id, _)| *id == function_id);
            match reply.map(|(_, reply)| reply.clone()) {
                Some(reply) => Box::pin(async move { reply }),
                None => Box::pin(std::future::pending()),
            }
        }
    }

    fn entry(function_id: &str, may_allow: bool) -> AskFirst {
        AskFirst {
            function_id: function_id.into(),
            may_allow,
            functions: if may_allow {
                vec!["mail::send".into()]
            } else {
                Vec::new()
            },
            timeout_ms: 1_000,
        }
    }

    fn asking(ask_first: Vec<AskFirst>) -> WorkerConfig {
        WorkerConfig {
            ask_first: ask_first.iter().map(|entry| json!(entry)).collect(),
            ..config(vec![], None)
        }
    }

    async fn outcome(cfg: &WorkerConfig, function_id: &str, client: &Answers) -> Outcome {
        outcome_for(cfg, function_id, &json!({ "to": "a" }), client, Asker::Gate).await
    }

    async fn outcome_for(
        cfg: &WorkerConfig,
        function_id: &str,
        arguments: &Value,
        client: &Answers,
        asker: Asker,
    ) -> Outcome {
        let call = CallView {
            session_id: "s_1",
            function_id,
            namespace: Some("laptop"),
            implicit_namespace: Some("laptop"),
            arguments,
            limited: false,
        };
        decide(
            cfg,
            &settings(PermissionMode::Manual, &[]),
            &call,
            client,
            asker,
        )
        .await
    }

    const HELD: Outcome = Outcome::Hold(HoldCause::NoRule);

    fn allowed() -> Outcome {
        Outcome::AllowedBy("a::one".into())
    }

    fn denied_by(outcome: &Outcome) -> Option<&str> {
        match outcome {
            Outcome::Deny(Denial::Policy { rule_id, .. }) => Some(rule_id),
            _ => None,
        }
    }

    /// Prevents: an allow that beats a function which wants the person, or a
    /// refusal that is lost beside one.
    #[tokio::test]
    async fn the_strictest_answer_counts() {
        let allow = || json!({ "decision": "allow" });
        let ask = || json!({ "decision": "needs_approval" });
        let deny = || json!({ "decision": "deny", "reason": "Not after six." });
        let cfg = asking(vec![entry("a::one", true), entry("b::two", true)]);
        for (one, two, expected) in [
            (allow(), allow(), allowed()),
            (allow(), Value::Null, allowed()),
            (allow(), ask(), HELD),
            (allow(), json!({}), HELD),
            (allow(), json!("allow"), HELD),
            (Value::Null, Value::Null, HELD),
        ] {
            let client = answers(&[("a::one", one.clone()), ("b::two", two.clone())]);
            let got = outcome(&cfg, "mail::send", &client).await;
            assert_eq!(got, expected, "{one} {two}");
        }
        for other in [allow(), ask(), Value::Null] {
            let client = answers(&[("a::one", other), ("b::two", deny())]);
            let got = outcome(&cfg, "mail::send", &client).await;
            assert_eq!(denied_by(&got), Some("b::two"));
        }
    }

    /// Prevents: a function that answers late or not at all, or fails, letting
    /// a call run because another one allows it.
    #[tokio::test(start_paused = true)]
    async fn no_answer_leaves_it_to_the_person() {
        let cfg = asking(vec![entry("a::one", true), entry("b::silent", false)]);
        let mut client = answers(&[("a::one", json!({ "decision": "allow" }))]);
        assert_eq!(outcome(&cfg, "mail::send", &client).await, HELD);
        client.by.push(("b::silent", Err("timed out".into())));
        assert_eq!(outcome(&cfg, "mail::send", &client).await, HELD);
    }

    /// Prevents: a function the deployment only lets refuse speaking for the
    /// person, or one speaking for calls its list does not name.
    #[tokio::test]
    async fn only_a_function_that_may_allow_does() {
        let client = answers(&[("a::one", json!({ "decision": "allow" }))]);
        let cfg = asking(vec![entry("a::one", false)]);
        assert_eq!(outcome(&cfg, "mail::send", &client).await, HELD);

        let cfg = asking(vec![entry("a::one", true)]);
        assert_eq!(outcome(&cfg, "mail::send", &client).await, allowed());
        let client = answers(&[("a::one", json!({ "decision": "allow" }))]);
        assert_eq!(outcome(&cfg, "bank::pay", &client).await, HELD);
        assert!(client.asked().is_empty());
    }

    /// Prevents: an allow that lifts what the deployment, the function's own
    /// worker or the gate itself keeps for the person. A deny still counts.
    #[tokio::test]
    async fn an_allow_lifts_nothing_the_person_is_meant_for() {
        let allow = answers(&[("a::one", json!({ "decision": "allow" }))]);
        let deny = answers(&[("a::one", json!({ "decision": "deny" }))]);
        let list = || vec![entry("a::one", true)];
        let always_ask = WorkerConfig {
            always_ask: vec!["mail::*".into()],
            ..asking(list())
        };
        let unreadable = WorkerConfig {
            rules: vec![json!({ "function": "x", "action": "maybe" })],
            ..asking(list())
        };
        for cfg in [always_ask, unreadable] {
            let held = outcome(&cfg, "mail::send", &allow).await;
            assert!(matches!(held, Outcome::Hold(_)), "{held:?}");
            let refused = outcome(&cfg, "mail::send", &deny).await;
            assert_eq!(denied_by(&refused), Some("a::one"));
        }

        let own = json!({ "id": "approval-gate", "value": { "ask_first": [] } });
        let writes = AskFirst {
            functions: vec!["configuration::set".into()],
            ..entry("a::one", true)
        };
        let cfg = asking(vec![writes]);
        let got = outcome_for(&cfg, "configuration::set", &own, &allow, Asker::Gate).await;
        assert_eq!(got, Outcome::Hold(HoldCause::OwnEntry));

        // The mark of a function no rule matched, and of one a rule allows.
        for rules in [vec![], vec![json!("*")]] {
            for (mark, cause) in [
                (Mark::NeedsHuman, HoldCause::Marked),
                (
                    Mark::EachTime { description: None },
                    HoldCause::MarkedEachTime { description: None },
                ),
            ] {
                let marked = Answers {
                    mark,
                    ..answers(&[("a::one", json!({ "decision": "allow" }))])
                };
                let cfg = WorkerConfig {
                    rules: rules.clone(),
                    ..asking(list())
                };
                assert_eq!(
                    outcome(&cfg, "mail::send", &marked).await,
                    Outcome::Hold(cause)
                );
                assert_eq!(marked.asked(), ["a::one"], "asked once");
            }
        }
    }

    /// Prevents: a call the person already allowed, or a probe, judged again.
    #[tokio::test]
    async fn nobody_is_asked_about_a_call_the_gate_does_not_ask_about() {
        let client = answers(&[("a::one", json!({ "decision": "deny" }))]);
        let open = WorkerConfig {
            rules: vec![json!("*")],
            ..asking(vec![entry("a::one", true)])
        };
        assert_eq!(outcome(&open, "mail::send", &client).await, Outcome::Allow);
        let cfg = asking(vec![entry("a::one", true)]);
        for asker in [Asker::Approved, Asker::Probe] {
            assert_eq!(
                outcome_for(&cfg, "mail::send", &json!({}), &client, asker).await,
                HELD
            );
        }
        assert!(client.asked().is_empty());
    }

    /// Prevents: a credential handed on, a function that cannot tell which call
    /// and why, and an allow for a value it did not see.
    #[tokio::test]
    async fn an_allow_for_a_call_with_a_credential_does_not_count() {
        let client = answers(&[("a::one", json!({ "decision": "allow" }))]);
        let cfg = asking(vec![entry("a::one", true)]);
        let arguments = json!({ "to": "a", "token": "t0k" });
        let got = outcome_for(&cfg, "mail::send", &arguments, &client, Asker::Gate).await;
        assert_eq!(got, HELD);
        let (_, payload) = client.asked.lock().unwrap().pop().unwrap();
        assert_eq!(
            payload,
            json!({
                "function_id": "mail::send", "namespace": "laptop", "session_id": "s_1",
                "args": { "to": "a", "token": crate::redact::REDACTED },
                "mode": "manual", "why": "no_rule",
            })
        );
    }

    /// Prevents: an allow that counts beside a line nobody can read, and one
    /// for more than the person wrote down. A deny still counts.
    #[tokio::test]
    async fn no_allow_counts_beside_an_entry_the_gate_cannot_use() {
        let usable = json!(entry("a::one", true));
        for broken in [
            json!("b::two"),
            json!({ "function_id": "approval::resolve" }),
            json!({ "function_id": " b::two" }),
            json!({ "function_id": "b::two", "timeout_ms": 4000 }),
            json!({ "function_id": "b::two", "functions": ["!x"] }),
            json!({ "function_id": "b::two", "may_alow": true }),
            json!({ "function_id": "b::two", "may_allow": true }),
            json!({ "function_id": "b::two", "may_allow": true, "functions": ["mail::*"] }),
        ] {
            let cfg = WorkerConfig {
                ask_first: vec![usable.clone(), broken.clone()],
                ..config(vec![], None)
            };
            for (reply, denied) in [("allow", None), ("deny", Some("a::one"))] {
                let client = answers(&[("a::one", json!({ "decision": reply }))]);
                let got = outcome(&cfg, "mail::send", &client).await;
                assert_eq!(denied_by(&got), denied, "{broken}");
                assert_eq!(got == HELD, denied.is_none(), "{broken}");
                assert_eq!(client.asked(), ["a::one"], "{broken}");
            }
        }
        let many = WorkerConfig {
            ask_first: vec![usable; MOST + 1],
            ..config(vec![], None)
        };
        let client = answers(&[("a::one", json!({ "decision": "allow" }))]);
        assert_eq!(outcome(&many, "mail::send", &client).await, HELD);
    }

    #[test]
    fn an_older_gate_reads_an_entry_without_the_list() {
        let stored = WorkerConfig::default().to_json();
        assert!(stored.get("ask_first").is_none(), "{stored}");
    }
}
