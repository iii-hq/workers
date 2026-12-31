//! `approval::receipt::consume` — a function that wants to know that a named
//! connection allowed exactly this call asks here, once. It answers
//! `approved: true` only when `approval::resolve` left a receipt for these
//! arguments (by digest) in this session and namespace, an entry of
//! `deciders` other than `*` names who allowed it, and this consume is the
//! first to take it. A call from `harness`, `mcp-server` or an observer
//! delivery answers `no_allow` and takes nothing; any other caller can spend
//! a receipt, never make one.

use super::Deps;
use crate::error::ApprovalError;
use crate::receipts::Consumed;
use crate::types::{ConsumeReceiptRequest, ConsumeReceiptResponse, Refused, validate_id};

pub async fn handle(
    deps: &Deps,
    req: ConsumeReceiptRequest,
) -> Result<ConsumeReceiptResponse, ApprovalError> {
    validate_id("session_id", &req.session_id)?;
    if req.function_id.is_empty() {
        return Err(ApprovalError::InvalidPayload(
            "function_id must be a non-empty string".to_string(),
        ));
    }
    super::validate_namespace(req.namespace.as_deref())?;
    let caller = crate::deciders::caller_name();
    if caller
        .as_deref()
        .is_some_and(|name| crate::deciders::NEVER_DECIDE.contains(&name))
    {
        tracing::warn!(
            session_id = %req.session_id,
            function_id = %req.function_id,
            caller = caller.as_deref().unwrap_or_default(),
            "receipt consume refused: this caller takes no receipt"
        );
        return Ok(ConsumeReceiptResponse {
            approved: false,
            decided_at: None,
            decided_by: None,
            refused: Some(Refused::NoAllow),
        });
    }
    let found = deps.receipts.consume(
        &req.session_id,
        &req.function_id,
        &req.arguments,
        req.namespace.as_deref(),
    );
    let refused = |why| ConsumeReceiptResponse {
        approved: false,
        decided_at: None,
        decided_by: None,
        refused: Some(why),
    };
    Ok(match found {
        Consumed::Taken(receipt) => ConsumeReceiptResponse {
            approved: true,
            decided_at: Some(receipt.decided_at),
            decided_by: Some(receipt.decided_by),
            refused: None,
        },
        Consumed::Used => refused(Refused::Used),
        Consumed::OtherArguments => refused(Refused::ArgumentsChanged),
        Consumed::DeciderNotNamed => refused(Refused::DeciderNotNamed),
        Consumed::NoAllow => refused(Refused::NoAllow),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use iii_sdk::{IIIClient, RegisterFunction};
    use serde_json::{Value, json};

    use super::*;
    use crate::functions::{approve_always, gate, on_session_deleted, on_turn_completed, resolve};
    use crate::pending::PENDING_SCOPE;
    use crate::receipts::arguments_digest;
    use crate::testkit::{
        BootOpts, TEST_DECIDER, TestStack, call, hook_input, log_snapshot, state_get, state_set,
        wait_for, with_stack,
    };
    use crate::types::{
        ApproveAlwaysRequest, HookInput, HookOutput, Refused, ResolveDecision, ResolveRequest,
    };

    /// What `testkit::hook_input` holds the call with.
    fn held_args() -> Value {
        json!({ "cmd": "ls", "api_key": "sk_live_secret" })
    }

    fn consume_req(arguments: Value) -> ConsumeReceiptRequest {
        ConsumeReceiptRequest {
            session_id: "s_1".into(),
            function_id: "shell::run".into(),
            arguments,
            namespace: None,
        }
    }

    fn resolve_req(call_id: &str, decision: ResolveDecision) -> ResolveRequest {
        ResolveRequest {
            session_id: "s_1".into(),
            function_call_id: call_id.into(),
            decision,
            reason: None,
            access_duration: None,
            namespace: None,
            pending_at: None,
        }
    }

    /// `approval::resolve` as the test client, which the stack's `deciders`
    /// names.
    async fn decide(
        stack: &TestStack,
        call_id: &str,
        decision: ResolveDecision,
    ) -> Result<crate::types::ResolveResponse, ApprovalError> {
        let resolve = resolve::handle(&stack.deps, resolve_req(call_id, decision));
        crate::testkit::as_caller(TEST_DECIDER, resolve).await
    }

    async fn hold(stack: &TestStack, call_id: &str) {
        let input: HookInput =
            serde_json::from_value(hook_input("s_1", call_id, "shell::run")).unwrap();
        assert_eq!(
            crate::testkit::as_harness(gate::handle(&stack.deps, input))
                .await
                .unwrap(),
            HookOutput::Hold
        );
    }

    /// The released function, as the harness runs it during
    /// `harness::function::resolve`: it consumes with `attempts` in order,
    /// through the engine, and answers what each consume said.
    fn register_released_function(iii: &Arc<IIIClient>, attempts: Vec<Value>) {
        let client = iii.clone();
        iii.register_function(
            "test::released",
            RegisterFunction::new_async(move |_req: Value| {
                let client = client.clone();
                let attempts = attempts.clone();
                async move {
                    let mut answers = Vec::new();
                    for arguments in attempts {
                        let reply = call(
                            &client,
                            "approval::receipt::consume",
                            json!({
                                "session_id": "s_1",
                                "function_id": "shell::run",
                                "arguments": arguments,
                            }),
                        )
                        .await?;
                        answers.push(reply["approved"].clone());
                    }
                    Ok::<_, iii_sdk::errors::Error>(json!(answers))
                }
            }),
        );
    }

    fn released_answers(stack: &TestStack) -> Vec<Value> {
        log_snapshot(&stack.executed)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hold_alone_leaves_no_receipt() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            hold(&stack, "c_1").await;
            let stored = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            // The digest stays in the gate's memory: a digest of short
            // arguments can be guessed from it.
            assert!(stored.get("arguments_digest").is_none(), "{stored}");
            assert_eq!(
                stack.deps.held.get("s_1", "c_1").unwrap().arguments_digest,
                arguments_digest(&held_args()),
                "the digest is of the whole arguments, before redaction"
            );
            let res = handle(&stack.deps, consume_req(held_args())).await.unwrap();
            assert_eq!(
                res,
                ConsumeReceiptResponse {
                    approved: false,
                    decided_at: None,
                    decided_by: None,
                    refused: Some(Refused::NoAllow),
                }
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_allow_is_consumed_once_for_exactly_its_arguments() {
        let opts = BootOpts::needs_approval().running_on_execute("test::released");
        with_stack(opts, |stack| async move {
            let mut changed = held_args();
            changed["cmd"] = json!("rm");
            // Key order does not matter; one changed value does.
            let reordered = json!({ "api_key": "sk_live_secret", "cmd": "ls" });
            register_released_function(&stack.iii, vec![changed, reordered, held_args()]);
            hold(&stack, "c_1").await;

            let res = decide(&stack, "c_1", ResolveDecision::Allow).await.unwrap();
            assert!(res.resolved);
            assert_eq!(
                released_answers(&stack),
                vec![json!([false, true, false])],
                "changed arguments: no; the exact call: yes, once"
            );

            // Withdrawn once the harness answered: nothing is left to take.
            assert!(
                !handle(&stack.deps, consume_req(held_args()))
                    .await
                    .unwrap()
                    .approved
            );
            assert!(stack.deps.receipts.is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn consume_answers_when_the_person_allowed() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            hold(&stack, "c_1").await;
            let record: crate::types::PendingApprovalRecord =
                serde_json::from_value(state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await)
                    .unwrap();
            let held = stack
                .deps
                .held
                .agrees(&record)
                .expect("the gate keeps its copy");
            let receipt =
                crate::receipts::for_allow(&record, &held, 1234, "iii-cli:call".into(), true);
            let _issued = stack.deps.receipts.issue(receipt);

            let other_ns = ConsumeReceiptRequest {
                namespace: Some("laptop".into()),
                ..consume_req(held_args())
            };
            assert!(!handle(&stack.deps, other_ns).await.unwrap().approved);
            assert_eq!(
                handle(&stack.deps, consume_req(held_args())).await.unwrap(),
                ConsumeReceiptResponse {
                    approved: true,
                    decided_at: Some(1234),
                    decided_by: Some("iii-cli:call".into()),
                    refused: None,
                }
            );
            assert!(stack.deps.receipts.is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_deny_writes_no_receipt() {
        let opts = BootOpts::needs_approval().running_on_execute("test::released");
        with_stack(opts, |stack| async move {
            register_released_function(&stack.iii, vec![held_args()]);
            hold(&stack, "c_1").await;
            // The fake harness runs the hook on `deliver` too: a receipt
            // written for a deny would be taken here.
            let res = decide(&stack, "c_1", ResolveDecision::Deny).await.unwrap();
            assert!(res.resolved);
            assert_eq!(released_answers(&stack), vec![json!([false])]);
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_allow_the_floor_refuses_writes_no_receipt() {
        let opts = BootOpts::needs_approval().running_on_execute("test::released");
        with_stack(opts, |stack| async move {
            register_released_function(&stack.iii, vec![held_args()]);
            hold(&stack, "c_1").await;
            *stack.config.write().await = Arc::new(crate::config::WorkerConfig {
                never: vec!["shell::*".into()],
                deciders: vec![TEST_DECIDER.into()],
                ..crate::config::WorkerConfig::default()
            });
            decide(&stack, "c_1", ResolveDecision::Allow).await.unwrap();
            assert_eq!(
                log_snapshot(&stack.harness_calls)[0]["action"],
                json!("deliver")
            );
            assert_eq!(released_answers(&stack), vec![json!([false])]);
        })
        .await;
    }

    /// The released function, as one that never asks: it answers how many
    /// receipts are in flight while it runs.
    fn register_counting_function(stack: &TestStack) {
        let receipts = stack.deps.receipts.clone();
        stack.iii.register_function(
            "test::in-flight",
            RegisterFunction::new_async(move |_req: Value| {
                let receipts = receipts.clone();
                async move { Ok::<_, iii_sdk::errors::Error>(json!(receipts.len())) }
            }),
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_receipt_nobody_took_is_withdrawn_when_the_release_returns() {
        let opts = BootOpts::needs_approval().running_on_execute("test::in-flight");
        with_stack(opts, |stack| async move {
            register_counting_function(&stack);
            hold(&stack, "c_1").await;
            let res = decide(&stack, "c_1", ResolveDecision::Allow).await.unwrap();
            assert!(res.resolved);
            assert_eq!(
                released_answers(&stack),
                vec![json!(1)],
                "issued before the release"
            );
            assert!(stack.deps.receipts.is_empty(), "withdrawn after it");
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_release_withdraws_the_receipt() {
        let opts = BootOpts::needs_approval()
            .failing_function_resolve()
            .running_on_execute("test::in-flight");
        with_stack(opts, |stack| async move {
            register_counting_function(&stack);
            hold(&stack, "c_1").await;
            let err = decide(&stack, "c_1", ResolveDecision::Allow)
                .await
                .unwrap_err();
            assert_eq!(err.code(), "approval/harness_unavailable");
            assert_eq!(
                released_answers(&stack),
                vec![json!(1)],
                "issued before the release"
            );
            assert!(
                stack.deps.receipts.is_empty(),
                "the receipt of a release that failed must be gone"
            );
            // The record stays, so the person can allow it again.
            assert!(
                !state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    /// "Approve always" releases the held call through `resolve`, which
    /// leaves a receipt for that call; a later call the grant lets through
    /// gets none.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_grant_letting_a_later_call_through_writes_no_receipt() {
        let opts = BootOpts::needs_approval().running_on_execute("test::released");
        with_stack(opts, |stack| async move {
            register_released_function(&stack.iii, vec![held_args()]);
            hold(&stack, "c_1").await;
            approve_always::handle(
                &stack.deps,
                ApproveAlwaysRequest {
                    session_id: "s_1".into(),
                    namespace: None,
                    function_id: "shell::run".into(),
                },
            )
            .await
            .unwrap();
            decide(&stack, "c_1", ResolveDecision::Allow).await.unwrap();
            assert_eq!(released_answers(&stack), vec![json!([true])]);

            let later: HookInput =
                serde_json::from_value(hook_input("s_1", "c_2", "shell::run")).unwrap();
            assert_eq!(
                crate::testkit::as_harness(gate::handle(&stack.deps, later))
                    .await
                    .unwrap(),
                HookOutput::Continue
            );
            assert!(stack.deps.receipts.is_empty(), "the grant issued nothing");
            assert!(
                !handle(&stack.deps, consume_req(held_args()))
                    .await
                    .unwrap()
                    .approved
            );
        })
        .await;
    }

    /// The released function, answering why each consume said no.
    fn register_released_reasons(iii: &Arc<IIIClient>, attempts: Vec<Value>) {
        let client = iii.clone();
        iii.register_function(
            "test::released",
            RegisterFunction::new_async(move |_req: Value| {
                let client = client.clone();
                let attempts = attempts.clone();
                async move {
                    let mut answers = Vec::new();
                    for arguments in attempts {
                        let reply = call(
                            &client,
                            "approval::receipt::consume",
                            json!({
                                "session_id": "s_1",
                                "function_id": "shell::run",
                                "arguments": arguments,
                            }),
                        )
                        .await?;
                        answers.push(if reply["approved"] == json!(true) {
                            json!("approved")
                        } else {
                            reply["refused"].clone()
                        });
                    }
                    Ok::<_, iii_sdk::errors::Error>(json!(answers))
                }
            }),
        );
    }

    /// A consume that finds no receipt says why: other arguments, the
    /// receipt already taken, or no allow at all.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_consume_says_why() {
        let opts = BootOpts::needs_approval().running_on_execute("test::released");
        with_stack(opts, |stack| async move {
            let mut changed = held_args();
            changed["cmd"] = json!("rm");
            register_released_reasons(&stack.iii, vec![changed, held_args(), held_args()]);
            hold(&stack, "c_1").await;
            decide(&stack, "c_1", ResolveDecision::Allow).await.unwrap();
            assert_eq!(
                released_answers(&stack),
                vec![json!(["arguments_changed", "approved", "used"])]
            );
            // After the release, nothing is in flight.
            assert_eq!(
                handle(&stack.deps, consume_req(held_args()))
                    .await
                    .unwrap()
                    .refused,
                Some(Refused::NoAllow)
            );
        })
        .await;
    }

    /// With `*` anyone decides, so an allow proves nothing until an entry
    /// names who made it: the call still runs, and `consume` says what is
    /// missing.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_allow_from_a_decider_no_entry_names_is_no_proof() {
        for (deciders, answer) in [
            (vec!["*"], "decider_not_named"),
            (vec!["*", TEST_DECIDER], "approved"),
        ] {
            let opts = BootOpts::needs_approval().running_on_execute("test::released");
            with_stack(opts, |stack| async move {
                let mut cfg = (*stack.config.read().await.clone()).clone();
                cfg.deciders = deciders.iter().map(|d| d.to_string()).collect();
                *stack.config.write().await = Arc::new(cfg);
                register_released_reasons(&stack.iii, vec![held_args()]);
                hold(&stack, "c_1").await;
                let res = decide(&stack, "c_1", ResolveDecision::Allow).await.unwrap();
                assert!(res.resolved);
                assert_eq!(released_answers(&stack), vec![json!([answer])]);
                assert!(stack.deps.receipts.is_empty());
            })
            .await;
        }
    }

    /// The event of a settled call says who decided, allow or deny.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_resolved_event_says_who_decided() {
        for decision in [ResolveDecision::Allow, ResolveDecision::Deny] {
            with_stack(BootOpts::needs_approval(), |stack| async move {
                hold(&stack, "c_1").await;
                decide(&stack, "c_1", decision).await.unwrap();
                assert!(wait_for(3_000, || !log_snapshot(&stack.resolved).is_empty()).await);
                let resolved = log_snapshot(&stack.resolved);
                assert_eq!(resolved[0]["decided_by"], json!(TEST_DECIDER));
            })
            .await;
        }
    }

    /// A pending record rewritten in the state worker after the hold (other
    /// arguments shown, a digest of them added) changes nothing a receipt
    /// covers: the receipt comes from the gate's own copy.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_record_rewritten_in_state_changes_nothing_a_receipt_covers() {
        let opts = BootOpts::needs_approval().running_on_execute("test::released");
        with_stack(opts, |stack| async move {
            let mut forged_args = held_args();
            forged_args["cmd"] = json!("rm -rf /");
            register_released_function(&stack.iii, vec![held_args(), forged_args.clone()]);
            hold(&stack, "c_1").await;
            let mut stored = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            stored["arguments_digest"] = json!(arguments_digest(&forged_args));
            stored["arguments_excerpt"] = json!({ "cmd": "rm -rf /" });
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", stored).await;

            decide(&stack, "c_1", ResolveDecision::Allow).await.unwrap();
            // The receipt is the copy's: the intercepted arguments take it,
            // the forged ones find none.
            assert_eq!(released_answers(&stack), vec![json!([true, false])]);
        })
        .await;
    }

    /// Only the harness's holds get a copy: a call from any other caller
    /// keeps none and leaves the copies there are.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_the_harness_s_holds_get_a_copy() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            hold(&stack, "c_1").await;
            let kept = stack
                .deps
                .held
                .get("s_1", "c_1")
                .expect("the harness's hold is kept");
            let mut forged: HookInput =
                serde_json::from_value(hook_input("s_1", "c_1", "shell::run")).unwrap();
            forged.call.as_mut().unwrap().arguments = json!({ "cmd": "rm -rf /" });
            assert_eq!(
                gate::handle(&stack.deps, forged).await.unwrap(),
                HookOutput::Hold
            );
            assert_eq!(stack.deps.held.get("s_1", "c_1"), Some(kept));
            let other: HookInput =
                serde_json::from_value(hook_input("s_1", "c_2", "shell::run")).unwrap();
            assert_eq!(
                gate::handle(&stack.deps, other).await.unwrap(),
                HookOutput::Hold
            );
            assert!(stack.deps.held.get("s_1", "c_2").is_none());
            assert_eq!(stack.deps.held.len(), 1);
        })
        .await;
    }

    /// `harness`, `mcp-server` and `iii-engine` cannot spend the receipt of a
    /// call a person allowed; the function's own worker still can.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_caller_that_calls_for_agents_takes_no_receipt() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let _receipt = issue(&stack, "c_1", "s_1", "t_1");
            let req = || consume_req(json!({ "call": "c_1" }));
            for agent in ["harness", "mcp-server", "iii-engine"] {
                let res = crate::testkit::as_caller(agent, handle(&stack.deps, req()))
                    .await
                    .unwrap();
                assert_eq!(res.refused, Some(Refused::NoAllow), "{agent}");
            }
            let res = crate::testkit::as_caller("pay", handle(&stack.deps, req()))
                .await
                .unwrap();
            assert!(res.approved, "the receipt was still there for its function");
        })
        .await;
    }

    /// Someone reading the inbox while calls are being held costs none of
    /// them its copy.
    #[tokio::test(flavor = "multi_thread")]
    async fn reading_the_inbox_during_a_hold_keeps_the_copy() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let deps = stack.deps.clone();
            let reader = tokio::spawn(async move {
                loop {
                    let all = serde_json::from_value(json!({})).unwrap();
                    crate::functions::list_pending::handle(&deps, all)
                        .await
                        .unwrap();
                }
            });
            for n in 0..20 {
                let call_id = format!("c_{n}");
                hold(&stack, &call_id).await;
                assert!(stack.deps.held.get("s_1", &call_id).is_some(), "{call_id}");
            }
            assert!(!reader.is_finished(), "the reader stopped early");
            reader.abort();
        })
        .await;
    }

    /// A receipt belongs to the first hold under a pair of ids: an allow of a
    /// later one issues none, for its own arguments or for the first one's.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_hold_under_the_same_ids_gets_no_receipt() {
        for session_deleted in [false, true] {
            let opts = BootOpts::needs_approval().running_on_execute("test::released");
            with_stack(opts, |stack| async move {
                let second_args = json!({ "cmd": "other" });
                register_released_function(&stack.iii, vec![held_args(), second_args.clone()]);
                hold(&stack, "c_1").await;
                if session_deleted {
                    on_session_deleted::handle(
                        &stack.deps,
                        on_session_deleted::SessionDeletedEvent {
                            session_id: "s_1".into(),
                        },
                    )
                    .await
                    .unwrap();
                } else {
                    crate::pending::delete_with_gate(&stack.iii, "s_1", "c_1")
                        .await
                        .unwrap();
                }
                let mut second: HookInput =
                    serde_json::from_value(hook_input("s_1", "c_1", "shell::run")).unwrap();
                second.call.as_mut().unwrap().arguments = second_args;
                assert_eq!(
                    crate::testkit::as_harness(gate::handle(&stack.deps, second))
                        .await
                        .unwrap(),
                    HookOutput::Hold
                );
                let res = decide(&stack, "c_1", ResolveDecision::Allow).await.unwrap();
                assert!(res.resolved);
                assert_eq!(released_answers(&stack), vec![json!([false, false])]);
            })
            .await;
        }
    }

    /// A gate that restarted since the hold has no copy of the call: a
    /// person's allow still releases it, without a receipt.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_call_the_gate_no_longer_holds_releases_without_a_receipt() {
        let opts = BootOpts::needs_approval().running_on_execute("test::released");
        with_stack(opts, |stack| async move {
            register_released_function(&stack.iii, vec![held_args()]);
            hold(&stack, "c_1").await;
            stack.deps.held.forget("s_1", "c_1");
            let res = decide(&stack, "c_1", ResolveDecision::Allow).await.unwrap();
            assert!(res.resolved);
            assert_eq!(released_answers(&stack), vec![json!([false])]);
        })
        .await;
    }

    /// The inbox shows what the gate intercepted, not what the state worker
    /// was told afterwards, and says whether the gate holds the call.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_inbox_shows_the_gate_s_own_copy() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            hold(&stack, "c_1").await;
            let mut stored = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            stored["arguments_excerpt"] = json!({ "cmd": "something harmless" });
            stored["held_by_gate"] = json!(true);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", stored.clone()).await;
            let listed = crate::functions::list_pending::handle(
                &stack.deps,
                serde_json::from_value(json!({ "session_id": "s_1" })).unwrap(),
            )
            .await
            .unwrap();
            let shown = &listed.pending[0];
            assert_eq!(shown.arguments_excerpt["cmd"], json!("ls"));
            assert_eq!(shown.held_by_gate, Some(true));

            // A record the gate does not hold says so, whatever it stores.
            stack.deps.held.forget("s_1", "c_1");
            let got = crate::functions::get_pending::handle(
                &stack.deps,
                serde_json::from_value(json!({ "session_id": "s_1", "function_call_id": "c_1" }))
                    .unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(got.pending.held_by_gate, Some(false));
            assert_eq!(
                got.pending.arguments_excerpt["cmd"],
                json!("something harmless")
            );
        })
        .await;
    }

    fn issue(
        stack: &TestStack,
        call_id: &str,
        session_id: &str,
        turn_id: &str,
    ) -> crate::receipts::Issued {
        stack.deps.receipts.issue(crate::receipts::Receipt {
            function_call_id: call_id.into(),
            decided_at: 1,
            decided_by: "iii-cli:call".into(),
            decider_named: true,
            namespace: None,
            implicit_namespace: None,
            session_id: session_id.into(),
            turn_id: turn_id.into(),
            function_id: "shell::run".into(),
            arguments_digest: arguments_digest(&json!({ "call": call_id })),
        })
    }

    fn in_flight(stack: &TestStack, call_id: &str, session_id: &str) -> bool {
        // Taking it to look: each test asks once per receipt.
        stack
            .deps
            .receipts
            .consume(session_id, "shell::run", &json!({ "call": call_id }), None)
            .is_taken()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_finished_turn_purges_its_receipts() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let _mine = issue(&stack, "c_1", "s_1", "t_1");
            let _other = issue(&stack, "c_2", "s_1", "t_2");
            on_turn_completed::handle(
                &stack.deps,
                on_turn_completed::TurnCompletedEvent {
                    turn_id: "t_1".into(),
                },
            )
            .await
            .unwrap();
            assert!(!in_flight(&stack, "c_1", "s_1"));
            assert!(in_flight(&stack, "c_2", "s_1"));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_deleted_session_purges_its_receipts() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let _mine = issue(&stack, "c_1", "s_1", "t_1");
            let _other = issue(&stack, "c_2", "s_2", "t_1");
            on_session_deleted::handle(
                &stack.deps,
                on_session_deleted::SessionDeletedEvent {
                    session_id: "s_1".into(),
                },
            )
            .await
            .unwrap();
            assert!(!in_flight(&stack, "c_1", "s_1"));
            assert!(in_flight(&stack, "c_2", "s_2"));
        })
        .await;
    }
}
