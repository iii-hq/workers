//! The project's approval gate is away, on the fake engine of the turn's own
//! tests.
use super::*;
use crate::filesystem_scope::FILESYSTEM_ACCESS_WATCH_ID as WATCH;
use crate::functions::function_call::{self, FunctionCallResponse};
use crate::functions::observe::{approval_allows_unattended, scaffold_start_approval};
use crate::hooks::APPROVAL_GATE_ID as GATE;
use crate::hooks::gate::GATE_AWAY;
use crate::hooks::runner::PreCallOutcome;

const PRE_CALL: &str = crate::hooks::ON_PRE_CALL_FN;
const LIST: &str = "engine::functions::list";
/// Another hook of the same point. It runs after the gate.
const OTHER: &str = "test::other";
const PATIENCE: Duration = Duration::from_secs(2);
/// Longer than a test may take.
const FOREVER: Duration = Duration::from_secs(60);

/// The pre-call hook with these observers, which let every call go on.
fn observed_by(targets: &[&str]) -> Value {
    json!({ PRE_CALL: { "decision": "continue", "targets": targets } })
}

fn added(target: &str, revision: u64) -> Value {
    json!({ "type": "observeradded", "function_id": PRE_CALL, "revision": revision,
        "observer": { "id": format!("o_{PRE_CALL}#{target}"), "target": target } })
}

fn gate_returns(revision: u64) -> Value {
    added(GATE, revision)
}

fn gate_leaves(revision: u64) -> Value {
    json!({ "type": "observerremoved", "function_id": PRE_CALL, "revision": revision,
        "id": format!("o_{PRE_CALL}#{GATE}") })
}

/// The compose file of a project that has the gate, or does not.
fn project(has_gate: bool) -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    write_project(&file, has_gate);
    file
}

fn write_project(file: &tempfile::NamedTempFile, has_gate: bool) {
    let worker = if has_gate { "approval-gate" } else { "ide" };
    let text = format!("containers:\n  {worker}:\n    worker: package://{worker}\n");
    std::fs::write(file.path(), text).unwrap();
}

/// A reply that calls each of `functions`, in order.
fn calling(functions: &[&str]) -> Value {
    let mut reply = hold_reply()["message"].clone();
    let one = |(at, id): (usize, &&str)| {
        json!({ "type": "function_call", "id": format!("call_{at}"), "function_id": "agent_call",
            "arguments": { "function": id, "payload": {} } })
    };
    reply["content"] = functions.iter().enumerate().map(one).collect();
    reply
}

fn ran(calls: &[(String, Value)], function: &str) -> bool {
    calls.iter().any(|(f, _)| f == function)
}

/// How many of a step's calls were refused for the missing gate.
fn told_away(calls: &[(String, Value)]) -> usize {
    let told = calls.iter().filter(|(f, data)| {
        f == "session::append" && data["message"]["details"]["message"] == GATE_AWAY
    });
    told.count()
}

/// Calls `function` for the turn. What the agent reads when it is refused.
async fn call(deps: &Deps, function: &str) -> Result<(), String> {
    let request = json!({ "session_id": "s",
        "call": { "id": function, "function_id": function, "arguments": {} } });
    let request = serde_json::from_value(request).unwrap();
    match function_call::handle(deps, request).await.unwrap() {
        FunctionCallResponse::Result(result) if result.is_error => {
            Err(result.details["message"].as_str().unwrap().to_string())
        }
        FunctionCallResponse::Result(_) => Ok(()),
        FunctionCallResponse::Pending(_) => panic!("nothing holds {function}"),
    }
}

/// Has the engine answer `function`, after its `frames_before`, and waits
/// until `target` observes the pre-call hook, or no longer does.
async fn engine_moves(deps: &Deps, function: &str, target: &str, observes: bool) {
    let request = iii_sdk::CallRequest {
        function_id: function.into(),
        payload: json!({}),
        action: None,
        timeout_ms: Some(2_000),
    };
    deps.iii.call(request).await.unwrap();
    let observers = || deps.hooks.bindings(crate::hooks::HookPoint::PreCall);
    while observers().iter().any(|hook| hook.target == target) != observes {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn timed<T>(work: impl std::future::Future<Output = T>) -> (T, Duration) {
    let started = std::time::Instant::now();
    (work.await, started.elapsed())
}

/// All calls share one wait: the second and the third are refused after the
/// time the second waited, and the turn goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_leaves_in_the_middle_of_a_turn_stops_the_next_calls() {
    let mut hooks = observed_by(&[GATE]);
    hooks["frames_before"] = json!({ "test::one": [gate_leaves(2)] });
    let reply = calling(&["test::one", "test::two", "test::three"]);
    let step = |deps: Deps| async move {
        deps.hooks.gate.set(None, PATIENCE);
        timed(step_one(deps)).await
    };
    let ((result, took), calls, _) =
        run_on_fake_engine(json!({}), json!([]), Some(reply), hooks, step).await;
    assert_eq!(result.unwrap().next_step, Some(2));
    assert!(ran(&calls, "test::one"), "{calls:?}");
    assert!(!ran(&calls, "test::two"), "{calls:?}");
    assert!(!ran(&calls, "test::three"), "{calls:?}");
    assert_eq!(told_away(&calls), 2, "{calls:?}");
    assert!((PATIENCE..PATIENCE * 2).contains(&took), "{took:?}");
}

/// Each outage has a wait of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_comes_back_within_the_wait_judges_the_call() {
    let mut hooks = observed_by(&[GATE]);
    hooks["frames_before"] = json!({ "test::leave": [gate_leaves(2)],
        "test::return": [gate_returns(3)], "test::leave-again": [gate_leaves(4)] });
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(None, FOREVER);
        engine_moves(&deps, "test::leave", GATE, false).await;
        let back = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            engine_moves(&deps, "test::return", GATE, true).await;
        };
        let (one, ()) = tokio::join!(call(&deps, "test::one"), back);
        deps.hooks.gate.set(None, PATIENCE);
        engine_moves(&deps, "test::leave-again", GATE, false).await;
        let two = timed(call(&deps, "test::two")).await;
        (one, two, timed(call(&deps, "test::three")).await)
    };
    let ((one, two, three), calls, _) =
        run_on_fake_engine(json!({}), json!([]), None, hooks, drive).await;
    assert_eq!(one, Ok(()));
    assert!(ran(&calls, "test::one"), "{calls:?}");
    let asked = calls.iter().filter(|(f, _)| f == PRE_CALL).count();
    assert_eq!(asked, 1, "the gate judged the first call only: {calls:?}");
    for (refused, _) in [&two, &three] {
        assert_eq!(*refused, Err(GATE_AWAY.to_string()));
    }
    assert!(two.1 >= PATIENCE, "{two:?}");
    assert!(three.1 < PATIENCE, "{three:?}");
}

/// The harness started while the gate is down: the project's file is enough,
/// until the gate is removed from it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declared_gate_that_never_came_up_refuses_and_a_project_without_one_does_not() {
    let file = project(true);
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(Some(file.path()), PATIENCE);
        let declared = call(&deps, "test::one").await;
        write_project(&file, false);
        (declared, timed(call(&deps, "test::two")).await)
    };
    let ((declared, (removed, _)), calls, _) =
        run_on_fake_engine(json!({}), json!([]), None, json!({}), drive).await;
    assert_eq!(declared, Err(GATE_AWAY.to_string()));
    assert_eq!(removed, Ok(()));
    assert!(!ran(&calls, "test::one"), "{calls:?}");
    assert!(ran(&calls, "test::two"), "{calls:?}");

    let file = project(false);
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(Some(file.path()), FOREVER);
        call(&deps, "test::one").await
    };
    let (without, calls, _) =
        run_on_fake_engine(json!({}), json!([]), None, json!({}), drive).await;
    assert_eq!(without, Ok(()));
    assert!(ran(&calls, "test::one"), "{calls:?}");
}

/// A gate that came and went between two calls, in no compose file, is known
/// to the call after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_no_call_met_is_missed_all_the_same() {
    let hooks = json!({ "frames_before": {
        "test::visit": [gate_returns(2), gate_leaves(3), added(OTHER, 4)] } });
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(None, PATIENCE);
        engine_moves(&deps, "test::visit", OTHER, true).await;
        call(&deps, "test::one").await
    };
    let (refused, calls, _) = run_on_fake_engine(json!({}), json!([]), None, hooks, drive).await;
    assert_eq!(refused, Err(GATE_AWAY.to_string()));
    assert!(!ran(&calls, "test::one"), "{calls:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_hook_does_not_stand_in_for_the_missing_gate() {
    let mut hooks = observed_by(&[GATE, OTHER]);
    hooks["frames_before"] = json!({ "test::leave": [gate_leaves(2)] });
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(None, PATIENCE);
        engine_moves(&deps, "test::leave", GATE, false).await;
        call(&deps, "test::one").await
    };
    let (refused, calls, _) = run_on_fake_engine(json!({}), json!([]), None, hooks, drive).await;
    assert_eq!(refused, Err(GATE_AWAY.to_string()));
    assert!(!ran(&calls, PRE_CALL), "no hook sees it: {calls:?}");
    assert!(!ran(&calls, "test::one"), "{calls:?}");
}

/// The gate goes while the hooks run: nobody can tell whether it judged the
/// call, so the others' yes is not enough.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_leaves_while_the_hooks_run_refuses_the_call() {
    let mut hooks = observed_by(&[GATE, OTHER]);
    hooks["frames_before"] = json!({ PRE_CALL: [gate_leaves(2)] });
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(None, PATIENCE);
        call(&deps, "test::one").await
    };
    let (refused, calls, _) = run_on_fake_engine(json!({}), json!([]), None, hooks, drive).await;
    assert_eq!(refused, Err(GATE_AWAY.to_string()));
    let asked = calls.iter().filter(|(f, _)| f == PRE_CALL).count();
    assert_eq!(asked, 2, "both hooks let it go on: {calls:?}");
    assert!(!ran(&calls, "test::one"), "{calls:?}");
}

/// What a gate that can show the namespace of a call lists.
fn shows_namespaces() -> Value {
    json!({ "functions": [{ "function_id": GATE, "metadata": { "call_namespace": true } }] })
}

/// A gate that comes back during the wait may be an older one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_gate_that_comes_back_does_not_judge_a_call_in_another_namespace() {
    let shows_none = json!({ "functions": [] });
    for (listed, runs) in [(shows_none, false), (shows_namespaces(), true)] {
        let file = project(true);
        let mut hooks = observed_by(&[OTHER]);
        hooks[LIST] = listed;
        hooks["frames_before"] = json!({ "test::return": [gate_returns(2)] });
        let step = |deps: Deps| async move {
            deps.hooks.gate.set(Some(file.path()), FOREVER);
            let back = async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                engine_moves(&deps, "test::return", GATE, true).await;
            };
            tokio::join!(step_one(deps.clone()), back).0
        };
        let reply = Some(hold_reply_in("zz-a"));
        let (result, calls, _) = run_on_fake_engine(json!({}), json!([]), reply, hooks, step).await;
        assert_eq!(result.unwrap().next_step, Some(2));
        assert_eq!(ran(&calls, "test::hold"), runs, "{calls:?}");
        assert_eq!(ran(&calls, PRE_CALL), runs, "{calls:?}");
        let too_old = calls.iter().any(|(f, data)| {
            f == "session::append" && data.to_string().contains("the approval gate is too old")
        });
        assert_eq!(too_old, !runs, "{calls:?}");
    }
}

/// The gate goes while the engine says what it can show, and would be back
/// before the other hook has answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_leaves_while_it_is_looked_up_is_waited_for_again() {
    let mut hooks = observed_by(&[GATE, OTHER]);
    hooks[LIST] = shows_namespaces();
    hooks["frames_before"] = json!({ LIST: [gate_leaves(2)], PRE_CALL: [gate_returns(3)] });
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(None, PATIENCE);
        let record = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000);
        let record = record.await.unwrap().unwrap();
        let (args, id, namespace) = (json!({}), "test::one", "zz-a");
        let hooks = &deps.hooks;
        hooks
            .run_pre_call(
                &deps, &record, 1, "call_1", id, namespace, &args, None, None,
            )
            .await
    };
    let (outcome, calls, _) = run_on_fake_engine(json!({}), json!([]), None, hooks, drive).await;
    assert!(
        matches!(&outcome, PreCallOutcome::Deny(reason) if reason == GATE_AWAY),
        "{outcome:?}"
    );
    assert!(!ran(&calls, PRE_CALL), "no hook sees it: {calls:?}");
}

/// The gate goes between the look for it and the read of the hooks to run. One
/// that is there is not asked again about a call a later hook held.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hooks_read_without_the_gate_do_not_judge_a_call_that_needs_it() {
    let mut hooks = observed_by(&[GATE, OTHER]);
    hooks["frames_before"] = json!({ "test::leave": [gate_leaves(2)] });
    let drive = |deps: Deps| async move {
        let record = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000);
        let record = record.await.unwrap().unwrap();
        let args = json!({});
        let chain = |holder| {
            let (id, hooks) = ("test::one", &deps.hooks);
            hooks.pre_call_chain(
                &deps, &record, 1, "call_1", id, "", &args, None, holder, true,
            )
        };
        let released = chain(Some(OTHER)).await;
        engine_moves(&deps, "test::leave", GATE, false).await;
        (released, chain(None).await)
    };
    let ((released, missed), calls, _) =
        run_on_fake_engine(json!({}), json!([]), None, hooks, drive).await;
    assert!(
        matches!(released, PreCallOutcome::Continue { .. }),
        "{released:?}"
    );
    assert!(
        matches!(&missed, PreCallOutcome::Deny(reason) if reason == GATE_AWAY),
        "{missed:?}"
    );
    assert!(!ran(&calls, PRE_CALL), "no hook sees either: {calls:?}");
}

/// A gate that names only another harness checks no call of iii's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_for_another_harness_does_not_judge_a_call_that_needs_one() {
    for (harnesses, judges) in [(json!(["claude-code"]), false), (json!(["*"]), true)] {
        let gate = json!({ "id": format!("o_{PRE_CALL}#{GATE}"), "target": GATE,
            "args": { "harnesses": harnesses } });
        let hooks = json!({ PRE_CALL: { "decision": "continue", "observers": [gate] } });
        let drive = |deps: Deps| async move {
            let record = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000);
            let record = record.await.unwrap().unwrap();
            let (id, args) = ("test::one", json!({}));
            let chain = (deps.hooks)
                .pre_call_chain(&deps, &record, 1, "call_1", id, "", &args, None, None, true);
            chain.await
        };
        let (outcome, calls, _) =
            run_on_fake_engine(json!({}), json!([]), None, hooks, drive).await;
        let away = matches!(&outcome, PreCallOutcome::Deny(reason) if reason == GATE_AWAY);
        assert_eq!(away, !judges, "{outcome:?}");
        assert_eq!(ran(&calls, PRE_CALL), judges, "{calls:?}");
    }
}

/// The gate observes the pre-call hook a moment before its file access watch
/// observes the post-call one. The first call waits for the gate, the second
/// runs in that moment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_waited_for_the_gate_stays_in_the_chats_folder() {
    let boundaries = |calls: &[(String, Value)], function: &str| -> Vec<Value> {
        let sent = calls.iter().filter(|(f, _)| f == function);
        let scope = |(_, data): &(String, Value)| {
            let call = data.pointer("/call/arguments").unwrap_or(data);
            call["fs_scope"]["boundary"].clone()
        };
        sent.map(scope).collect()
    };
    let file = project(true);
    let hooks = json!({ "frames_before": { "test::return": [gate_returns(2)] } });
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(Some(file.path()), FOREVER);
        root_turn(&deps, Some("/repo")).await;
        let back = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            engine_moves(&deps, "test::return", GATE, true).await;
        };
        let (step, ()) = tokio::join!(step_one(deps.clone()), back);
        (step, call(&deps, "shell::exec").await)
    };
    let reply = Some(calling(&["shell::exec"]));
    let ((step, direct), calls, _) =
        run_on_fake_engine(json!({}), json!([]), reply, hooks, drive).await;
    assert_eq!(step.unwrap().next_step, Some(2));
    assert_eq!(direct, Ok(()));
    let held_to_it = [json!("workspace"), json!("workspace")];
    assert_eq!(boundaries(&calls, "shell::exec"), held_to_it);
    assert_eq!(boundaries(&calls, PRE_CALL), held_to_it, "what is judged");

    let file = project(false);
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(Some(file.path()), FOREVER);
        root_turn(&deps, Some("/repo")).await;
        call(&deps, "shell::exec").await
    };
    let (without, calls, _) =
        run_on_fake_engine(json!({}), json!([]), None, json!({}), drive).await;
    assert_eq!(without, Ok(()));
    assert_eq!(boundaries(&calls, "shell::exec"), ["configured_roots"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_ends_the_wait_for_the_gate() {
    let file = project(true);
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(Some(file.path()), FOREVER);
        let stop = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            deps.cancels.fire("t1");
        };
        tokio::join!(call(&deps, "test::one"), stop).0
    };
    let (stopped, calls, _) =
        run_on_fake_engine(json!({}), json!([]), None, json!({}), drive).await;
    assert_eq!(stopped, Err(GATE_AWAY.to_string()));
    assert!(!ran(&calls, "test::one"), "{calls:?}");
}

/// The person answered on a card of the gate's own, for the call or for a
/// folder. A call another hook held was never the gate's: it is refused, and
/// the turn goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_runs_without_the_gate_only_when_the_gate_held_it() {
    for (holder, runs) in [(GATE, true), (WATCH, true), ("test::gate", false)] {
        let mut held = held_call();
        held["held_by"] = json!(holder);
        let file = project(true);
        let release = |deps: Deps| async move {
            deps.hooks.gate.set(Some(file.path()), PATIENCE);
            crate::deferred::resolve(&deps, resolve_request("call_hold", "execute")).await
        };
        let held = json!({ "call_hold": held });
        let (result, calls, turn) =
            run_on_fake_engine(held, json!([]), None, json!({}), release).await;
        let result = result.unwrap();
        assert!(result.resolved && result.turn_resumed, "{holder}");
        assert_eq!(turn["calls"]["call_hold"]["state"], "done", "{holder}");
        assert_eq!(ran(&calls, "test::hold"), runs, "{holder}: {calls:?}");
        assert_eq!(told_away(&calls), usize::from(!runs), "{holder}: {calls:?}");
    }
}

/// The hook that held the call left the chain, and its place in it with it.
/// The gate, which may not have seen the call, is asked; not about a call its
/// own watch held, which it let run before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_asks_the_gate_when_the_holder_left_the_chain() {
    for (holder, asked) in [("test::gone", true), (WATCH, false)] {
        let mut held = held_call();
        held["held_by"] = json!(holder);
        let hooks = json!({ PRE_CALL: {
            "decision": "deny", "reason": "not this one", "targets": [GATE, OTHER] } });
        let release = |deps: Deps| async move {
            crate::deferred::resolve(&deps, resolve_request("call_hold", "execute")).await
        };
        let held = json!({ "call_hold": held });
        let (result, calls, _) = run_on_fake_engine(held, json!([]), None, hooks, release).await;
        assert!(result.unwrap().turn_resumed, "{holder}");
        let judged = calls.iter().filter(|(f, _)| f == PRE_CALL).count();
        assert_eq!(judged, usize::from(asked), "{holder}: {calls:?}");
        assert_eq!(ran(&calls, "test::hold"), !asked, "{holder}: {calls:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_in_another_harness_does_not_start_without_the_gate() {
    let mut reply = hold_reply()["message"].clone();
    reply["content"][0]["arguments"] = json!({ "function": crate::functions::SPAWN_ID,
        "payload": { "task": "fix the test", "harness": "claude-code" } });
    let file = project(true);
    let step = |deps: Deps| async move {
        deps.hooks.gate.set(Some(file.path()), PATIENCE);
        step_one(deps).await
    };
    let (result, calls, turn) =
        run_on_fake_engine(json!({}), json!([]), Some(reply), json!({}), step).await;
    assert_eq!(result.unwrap().next_step, Some(2));
    assert_eq!(told_away(&calls), 1, "{calls:?}");
    assert!(
        turn["calls"]["call_hold"]["child_session_id"].is_null(),
        "{turn}"
    );
}

/// What an observer calls, its conditions and a scaffold's start ask the gate
/// outside the hook.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_an_observer_calls_needs_the_gate_the_project_has() {
    async fn allowed(deps: &Deps) -> (bool, bool) {
        let args = json!({});
        let target = approval_allows_unattended(deps, "test::one", "s", &args, false).await;
        let policy = crate::types::turn::FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        };
        let policy = CompiledPolicy::from(Some(&policy));
        let scaffold = crate::clients::engine::SCAFFOLD_WORKER;
        let start = scaffold_start_approval(deps, &policy, scaffold, &args, "s").await;
        (target.is_ok(), matches!(start, call::StartGate::Pass))
    }
    let absent = json!({ "code": "function_not_found", "message": "approval::evaluate" });
    let evaluate: fn(&str, &Value) -> bool = |function, _| function == "approval::evaluate";

    // The gate is there, leaves and returns. The function list is from
    // before it came.
    let mut hooks = observed_by(&[GATE]);
    hooks["approval::evaluate"] = json!({ "verdict": "allow" });
    hooks["frames_before"] =
        json!({ "test::leave": [gate_leaves(2)], "test::return": [gate_returns(3)] });
    let drive = |deps: Deps| async move {
        deps.hooks.gate.set(None, PATIENCE);
        let mut listed = crate::discovery::snapshot_of(Vec::new());
        listed.generation = 1;
        *deps.functions.write().await = Arc::new(listed);
        let there = allowed(&deps).await;
        engine_moves(&deps, "test::leave", GATE, false).await;
        let gone = allowed(&deps).await;
        engine_moves(&deps, "test::return", GATE, true).await;
        (there, gone, allowed(&deps).await)
    };
    let (seen, calls, _) = run_on_fake_engine(json!({}), json!([]), None, hooks, drive).await;
    assert_eq!(seen, ((true, true), (false, false), (true, true)));
    let asked = calls.iter().filter(|(f, _)| f == "approval::evaluate");
    assert_eq!(asked.count(), 4, "asked while it is there: {calls:?}");

    // A gate that cannot say what it would decide is no yes; a project that
    // has no gate goes by the function policy.
    for (hooks, runs) in [(observed_by(&[GATE]), false), (observed_by(&[OTHER]), true)] {
        let (seen, _, _) = run_on_engine_refusing_with(
            json!({}),
            json!([]),
            None,
            hooks,
            evaluate,
            |_, _| false,
            absent.clone(),
            None,
            |deps| async move { allowed(&deps).await },
        )
        .await;
        assert_eq!(seen, (runs, runs));
    }
}
