//! A chat stopped while its turn is starting a sub-agent, through the real
//! `harness::stop` and the release of an approved spawn, which holds the
//! chat's lock as the turn loop does.
use super::*;
use crate::functions::stop::{self, StopRequest, StopResponse};
use crate::types::turn::CallState;
use tokio::task::JoinHandle;

const PARENT: &str = "parent";
const TURN: &str = "t_p";
const CALL: &str = "call_1";
/// The session the fake engine creates.
const CHILD: &str = "created-child";

/// What a test waits for, which a stop that hangs would never give.
async fn soon<T>(what: impl Future<Output = T>) -> T {
    let limit = std::time::Duration::from_secs(20);
    tokio::time::timeout(limit, what).await.expect("hangs")
}

/// A chat whose turn waits for a person to approve a `harness::spawn`.
async fn waits_for_approval() -> Stack {
    let stack = Stack::new().await;
    // A held call must not time out on a busy machine.
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.session_timeout_ms = 30_000;
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    let mut parent = crate::types::turn::tests::record();
    parent.session_id = PARENT.into();
    parent.turn_id = TURN.into();
    parent.status = TurnStatus::AwaitingFunctions;
    parent.created_at = AgentMessage::now_ms() - 10;
    let call = json!({
        "state": "pending",
        "function_id": crate::functions::SPAWN_ID,
        "held_by": "approval::gate",
        "held_arguments": {"task": "say hi", "model": "m", "display": {"name": "Reader"}},
    });
    parent.calls = [(CALL.into(), serde_json::from_value(call).unwrap())].into();
    crate::state::put_turn(&stack.deps.iii, &parent, 1000)
        .await
        .unwrap();
    stack
}

/// The person approves: the spawn runs, and the turn goes on after it.
fn approve(stack: &Stack) -> JoinHandle<()> {
    let deps = stack.deps.clone();
    let req = json!({"session_id": PARENT, "turn_id": TURN, "function_call_id": CALL,
        "action": "execute"});
    let req = serde_json::from_value(req).unwrap();
    tokio::spawn(async move {
        let resolved = Box::pin(crate::deferred::resolve(&deps, req)).await;
        assert!(resolved.unwrap().turn_resumed);
    })
}

fn stop(stack: &Stack) -> JoinHandle<StopResponse> {
    let deps = stack.deps.clone();
    let req = StopRequest {
        session_id: PARENT.into(),
        ..Default::default()
    };
    tokio::spawn(async move { Box::pin(stop::handle(&deps, req)).await.unwrap() })
}

/// The stop has listed the chat's sub-agents and signalled its turn.
async fn signalled(stack: &Stack) {
    let mut stopped = stack.deps.cancels.watch(TURN);
    soon(stopped.wait_for(|fired| *fired)).await.unwrap();
}

async fn turn(stack: &Stack, session: &str) -> Option<TurnRecord> {
    crate::state::get_turn_unhydrated(&stack.deps.iii, session, 1000)
        .await
        .unwrap()
}

/// The step that waits in the queue for `session`.
async fn step(stack: &Stack, session: &str) {
    let record = turn(stack, session).await.unwrap();
    let payload = json!({"session_id": session, "turn_id": record.turn_id, "step": record.step});
    let payload = serde_json::from_value(payload).unwrap();
    Box::pin(crate::turn_loop::run_step(&stack.deps, payload))
        .await
        .unwrap();
}

/// The payloads of the calls of `function` about `session`.
fn calls(stack: &Stack, function: &str, session: &str) -> Vec<Value> {
    let data = stack.data.lock().unwrap();
    let calls = data.calls.iter();
    calls
        .filter(|(id, p)| id == function && p["session_id"] == session)
        .map(|(_, p)| p.clone())
        .collect()
}

/// What the spawn answered, as the chat's transcript has it.
fn answer(stack: &Stack) -> Value {
    let data = stack.data.lock().unwrap();
    let entries = data.messages[PARENT].iter();
    let mut answers = entries.filter(|e| e["message"]["function_call_id"] == CALL);
    let answer = answers.next().expect("the spawn answered")["message"].clone();
    assert!(answers.next().is_none(), "answered once");
    answer
}

/// The chat's reports on a sub-agent, which would wait for its end.
fn reports(stack: &Stack) -> usize {
    let data = stack.data.lock().unwrap();
    let rows = data.state.iter();
    // A compare-and-delete leaves a null in this fake.
    rows.filter(|((scope, _), row)| scope == crate::state::BINDING_SCOPE && !row.is_null())
        .count()
}

/// The chat's turn ended by the stop, and waits for nothing.
async fn assert_stopped(stack: &Stack) {
    step(stack, PARENT).await;
    let ended = turn(stack, PARENT).await.unwrap();
    assert_eq!(
        (&*ended.turn_id, ended.status),
        (TURN, TurnStatus::Cancelled)
    );
    assert!(ended.exchange_finished, "{ended:?}");
    assert_eq!(reports(stack), 0);
}

/// The person writes again: that turn starts a sub-agent as any other, a new
/// one or in the session that the stopped spawn left.
async fn assert_starts_one_after_the_next_message(stack: &Stack, reuse: bool) {
    let sent = Box::pin(handle_call(
        &stack.deps,
        request(PARENT, "Go on.", Some("Go on."), None),
    ))
    .await
    .unwrap();
    let next = turn(stack, PARENT).await.unwrap();
    assert_eq!(next.turn_id, sent.turn_id);
    assert_ne!(next.turn_id, TURN);
    let mut args = json!({"task": "say hi", "model": "m"});
    if reuse {
        args["session_id"] = json!(CHILD);
    }
    let child = Box::pin(crate::subagent::spawn_from_turn(
        &stack.deps,
        &next,
        "call_2",
        &args,
        false,
    ));
    let child = child.await.unwrap_or_else(|e| panic!("{}", e.details));
    assert_eq!(child.reused, reuse);
    let started = turn(stack, CHILD).await.unwrap();
    assert_eq!(started.turn_id, child.turn_id);
    assert_eq!(started.status, TurnStatus::Running);
    assert!(!started.abort && !stack.deps.cancels.is_fired(&started.turn_id));
}

/// The stop comes before the sub-agent has its session, or right after, before
/// it has its task: either way none starts, and the chat says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_before_the_sub_agent_has_its_task_starts_none() {
    for (held, has_session) in [
        // The spawn looks at its parent.
        ("session::get", false),
        // The session is being made: the stop can't list it.
        ("session::create", true),
        // It is there, and the chat's report on it is being added.
        ("harness::state::compare-and-set", true),
    ] {
        let stack = waits_for_approval().await;
        let (came, go_on) = stack.hold(held);
        let approved = approve(&stack);
        soon(came).await.unwrap();
        let stopped = stop(&stack);
        signalled(&stack).await;
        go_on.send(()).unwrap();
        soon(approved).await.unwrap();
        assert!(soon(stopped).await.unwrap().stopping, "{held}");

        assert!(turn(&stack, CHILD).await.is_none(), "{held}: it got a turn");
        assert!(calls(&stack, "harness::turn", CHILD).is_empty(), "{held}");
        // Nothing says that it works.
        assert!(calls(&stack, "session::set-status", CHILD).is_empty());
        let created = stack.data.lock().unwrap().children.contains_key(PARENT);
        assert_eq!(created, has_session, "{held}");

        let call = turn(&stack, PARENT).await.unwrap().calls[CALL].clone();
        assert_eq!(call.state, CallState::Done, "{held}");
        assert_eq!(call.child_session_id, None, "{held}");
        let answer = answer(&stack);
        assert_eq!(answer["is_error"], true, "{held}: {answer}");
        assert!(answer.to_string().contains("parent_stopping"), "{answer}");
        assert_stopped(&stack).await;

        assert_starts_one_after_the_next_message(&stack, has_session).await;
    }
}

/// The task is on its way when the stop comes: the sub-agent has a turn by the
/// time the stop looks for one, and that ends before it asks the model.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_ends_a_sub_agent_that_just_got_its_task() {
    // A new one, and one that is given another task.
    for again in [false, true] {
        let stack = waits_for_approval().await;
        if again {
            stack.reset(CHILD, TurnStatus::Completed).await;
            let children = [(PARENT.into(), vec![CHILD.into()])];
            stack.data.lock().unwrap().children = children.into();
            let mut parent = turn(&stack, PARENT).await.unwrap();
            let call = parent.calls.get_mut(CALL).unwrap();
            call.held_arguments.as_mut().unwrap()["session_id"] = json!(CHILD);
            crate::state::put_turn(&stack.deps.iii, &parent, 1000)
                .await
                .unwrap();
        }
        let (came, go_on) = stack.hold("session::append");
        let approved = approve(&stack);
        soon(came).await.unwrap();
        let stopped = stop(&stack);
        signalled(&stack).await;
        go_on.send(()).unwrap();
        soon(approved).await.unwrap();
        assert!(soon(stopped).await.unwrap().stopping);
        assert_child_stopped(&stack).await;
    }
}

/// The whole spawn fits between the stop's list of the sub-agents and its
/// signal: the stop lists them once more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_ends_a_sub_agent_that_started_after_it_listed_them() {
    let stack = waits_for_approval().await;
    // The reports it drops, between the two.
    let (came, go_on) = stack.hold("harness::state::list");
    let stopped = stop(&stack);
    soon(came).await.unwrap();
    assert!(!stack.deps.cancels.is_fired(TURN));
    let listed = stack.data.lock().unwrap().children.contains_key(PARENT);
    assert!(!listed, "it was there when the stop listed them");
    soon(approve(&stack)).await.unwrap();
    assert_eq!(calls(&stack, "harness::turn", CHILD).len(), 1);
    go_on.send(()).unwrap();
    assert!(soon(stopped).await.unwrap().stopping);
    assert_child_stopped(&stack).await;
}

/// A turn of `session`, started by the turn `by` of `parent`, as the store has it.
fn started_by(session: &str, turn: &str, (parent, by): (&str, &str)) -> Value {
    let mut record = crate::types::turn::tests::record();
    record.session_id = session.into();
    record.turn_id = turn.into();
    record.status = TurnStatus::Running;
    record.parent = Some(crate::types::turn::ParentLink {
        session_id: parent.into(),
        turn_id: by.into(),
        function_call_id: CALL.into(),
    });
    serde_json::to_value(record).unwrap()
}

/// While the stop ends the chat's own turn, `happens` elsewhere: after it
/// signalled everyone, and before it comes to the sub-agents.
async fn stop_while(stack: &Stack, happens: impl FnOnce(&mut Data) + Send + 'static) {
    stack.data.lock().unwrap().meanwhile = Some(("session::set-status", Box::new(happens)));
    assert!(soon(stop(stack)).await.unwrap().stopping);
    let happened = stack.data.lock().unwrap().meanwhile.is_none();
    assert!(happened);
}

/// A sub-agent got its next task just before the stop, and has started one of
/// its own by the time the stop comes to it: that one is stopped as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_ends_what_a_sub_agent_started_before_the_stop_came_to_it() {
    const BELOW: &str = "below";
    let stack = waits_for_approval().await;
    stack.reset(CHILD, TurnStatus::Completed).await;
    stack.data.lock().unwrap().children = [(PARENT.into(), vec![CHILD.into()])].into();
    stop_while(&stack, |data| {
        let turns = crate::state::TURN_SCOPE;
        let child = started_by(CHILD, "t_again", (PARENT, TURN));
        let below = started_by(BELOW, "t_below", (CHILD, "t_again"));
        data.state.insert((turns.into(), CHILD.into()), child);
        data.state.insert((turns.into(), BELOW.into()), below);
        data.children.insert(CHILD.into(), vec![BELOW.into()]);
        data.created_by.insert(BELOW.into(), json!("t_again"));
    })
    .await;
    assert!(turn(&stack, CHILD).await.unwrap().abort);
    assert!(turn(&stack, BELOW).await.unwrap().abort, "it runs on");
}

/// The person has written again, and that turn gave the sub-agent another
/// task before the stop listed them once more: it is not what was stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_leaves_a_sub_agent_to_the_next_turn_that_gave_it_a_task() {
    let stack = waits_for_approval().await;
    stop_while(&stack, |data| {
        let child = started_by(CHILD, "t_child", (PARENT, "t_next"));
        let key = (crate::state::TURN_SCOPE.into(), CHILD.into());
        data.state.insert(key, child);
        data.children.insert(PARENT.into(), vec![CHILD.into()]);
        data.created_by.insert(CHILD.into(), json!(TURN));
    })
    .await;
    assert!(!turn(&stack, CHILD).await.unwrap().abort);
    assert!(!stack.deps.cancels.is_fired("t_child"));
}

/// The sub-agent started, and its turn ends as stopped before it asked the
/// model anything. The chat knows which one it was.
async fn assert_child_stopped(stack: &Stack) {
    assert!(turn(stack, CHILD).await.unwrap().abort, "it runs on");
    let call = turn(stack, PARENT).await.unwrap().calls[CALL].clone();
    assert_eq!(call.child_session_id.as_deref(), Some(CHILD));
    step(stack, CHILD).await;
    let ended = turn(stack, CHILD).await.unwrap();
    assert_eq!(ended.status, TurnStatus::Cancelled);
    let statuses = calls(stack, "session::set-status", CHILD);
    assert_ne!(statuses.last().unwrap()["status"], "working");
    assert_stopped(stack).await;
    let asked = {
        let data = stack.data.lock().unwrap();
        data.calls.iter().any(|(id, _)| id == "router::chat")
    };
    assert!(!asked, "it asked the model");
    assert_starts_one_after_the_next_message(stack, true).await;
}
