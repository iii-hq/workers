//! Chat keys over the isolated foreign-turn stack: `acp-fake` runs the chat
//! `s1` in the connection `w-fake`, and `mcp-server` is `w-mcp`.
use super::*;
use crate::functions::ext_turn::tests::{Stack, foreign_session, start, stop_req};
use crate::functions::ext_turn::{ReportKind, ReportStatus, TurnReportRequest, report};
use std::time::Duration;

/// A made-up digest: 64 times the same hex character.
pub(crate) fn digest(c: char) -> String {
    c.to_string().repeat(64)
}

fn connection(id: &str, name: &str) -> RelayCaller {
    RelayCaller {
        worker_id: Some(id.into()),
        worker_name: Some(name.into()),
        activation: false,
    }
}

pub(crate) fn adapter() -> RelayCaller {
    connection("w-fake", "fake")
}

/// `mcp-server`, by its own connection.
pub(crate) fn mcp() -> Caller {
    Caller {
        connection: connection("w-mcp", "mcp-server"),
        context: None,
    }
}

/// A connection of a listener whose sign-in left `context`.
pub(crate) fn listener(context: Value) -> Caller {
    Caller {
        connection: connection("w-shell", "iii-cli"),
        context: Some(context),
    }
}

/// The context an auth function makes of a digest, as the contract words it.
pub(crate) fn context(session_id: &str, digest: &str) -> Value {
    json!({ "session_id": session_id, "key": &sha256_hex(digest)[..16] })
}

pub(crate) fn connect_workers(stack: &Stack) {
    let mut data = stack.data.lock().unwrap();
    for (name, id, function) in [
        ("fake", "w-fake", "acp-fake::harness::turn"),
        ("two", "w-two", "acp-two::harness::turn"),
        ("mcp-server", "w-mcp", ENDPOINT_ID),
        ("iii-cli", "w-shell", "other::function"),
    ] {
        let worker = (id.to_string(), vec![function.to_string()]);
        data.workers.insert(name.into(), worker);
    }
}

/// `s1` runs a turn in `acp-fake`, and has a key with this digest.
pub(crate) async fn chat_with_key(stack: &Stack, digest: &str) -> String {
    foreign_session(stack);
    connect_workers(stack);
    let turn = start(stack, "hello").await;
    set_key(stack, "s1", digest, adapter()).await.unwrap();
    turn
}

async fn set_key(
    stack: &Stack,
    session_id: &str,
    digest: &str,
    caller: RelayCaller,
) -> Result<RegisterResponse, HarnessError> {
    let turn = ext_turn::get_record(&stack.deps, session_id).await.unwrap();
    let turn_id = turn.map(|turn| turn.turn_id).unwrap_or_default();
    set_key_for(stack, session_id, digest, &turn_id, caller).await
}

async fn set_key_for(
    stack: &Stack,
    session_id: &str,
    digest: &str,
    turn_id: &str,
    caller: RelayCaller,
) -> Result<RegisterResponse, HarnessError> {
    let req = RegisterRequest {
        session_id: session_id.into(),
        digest: digest.into(),
        turn_id: turn_id.into(),
    };
    register(&stack.deps, req, caller).await
}

async fn check_key(stack: &Stack, digest: &str) -> Result<CheckResponse, HarnessError> {
    let digest = digest.to_string();
    check(&stack.deps, CheckRequest { digest }).await
}

pub(crate) async fn end_turn(stack: &Stack, turn_id: &str) {
    let req = TurnReportRequest {
        session_id: "s1".into(),
        turn_id: turn_id.into(),
        kind: ReportKind::Completed,
        status: Some(ReportStatus::Completed),
        reason: None,
        result_error: None,
        error_kind: None,
        context: None,
        failure: None,
        undelivered: false,
        lost: Vec::new(),
        read: Vec::new(),
        account: None,
        stopped_by: None,
    };
    assert!(report(&stack.deps, req).await.unwrap().ok);
}

fn code<T: std::fmt::Debug>(result: Result<T, HarnessError>) -> String {
    result.unwrap_err().rejected_code().unwrap_or_default()
}

// Prevents: any worker binding itself to a chat it does not run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_worker_that_runs_the_chat_sets_or_ends_its_key() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    connect_workers(&stack);
    let turn = start(&stack, "hello").await;
    let activation = RelayCaller {
        activation: true,
        ..adapter()
    };
    let strangers = [
        connection("w-two", "two"),
        // The right name, on another connection.
        connection("w-other", "fake"),
        activation,
        RelayCaller::default(),
    ];
    for caller in strangers.clone() {
        let set = set_key(&stack, "s1", &digest('a'), caller).await;
        assert_eq!(code(set), "chat_key.not_owner");
    }
    set_key(&stack, "s1", &digest('a'), adapter())
        .await
        .unwrap();
    for caller in strangers {
        let session_id = "s1".to_string();
        let ended = revoke(&stack.deps, RevokeRequest { session_id }, caller).await;
        assert_eq!(code(ended), "chat_key.not_owner");
    }
    let known = check_key(&stack, &digest('a')).await.unwrap();
    assert_eq!(known.turn_id, Some(turn));
}

// Prevents: a key for a turn that is over, or for none, set by an agent that
// was slow to start, in place of the running turn's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_names_the_running_turn() {
    let stack = Stack::new().await.with_fake_worker().await;
    let first = chat_with_key(&stack, &digest('a')).await;
    end_turn(&stack, &first).await;
    let late = set_key_for(&stack, "s1", &digest('b'), &first, adapter()).await;
    assert_eq!(code(late), "chat_key.other_turn");

    let second = start(&stack, "again").await;
    set_key_for(&stack, "s1", &digest('c'), &second, adapter())
        .await
        .unwrap();
    for turn_id in [first.as_str(), "", "t-unknown"] {
        let late = set_key_for(&stack, "s1", &digest('b'), turn_id, adapter()).await;
        assert_eq!(code(late), "chat_key.other_turn", "{turn_id:?}");
    }
    assert_eq!(
        code(check_key(&stack, &digest('b')).await),
        "chat_key.refused"
    );
    let proven = prove(&stack.deps, &mcp(), Some(&digest('c'))).await;
    assert_eq!(proven.unwrap().turn.turn_id, second);
}

// Prevents: an agent that stops asking the person where no gate asks either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_registration_says_whether_the_approval_gate_is_bound() {
    for (stack, gated) in [
        (Stack::with_approval_gate().await, true),
        (Stack::new().await, false),
    ] {
        let stack = stack.with_fake_worker().await;
        chat_with_key(&stack, &digest('a')).await;
        let again = set_key(&stack, "s1", &digest('b'), adapter()).await;
        assert_eq!(again.unwrap(), RegisterResponse { ok: true, gated });
        let proven = prove(&stack.deps, &mcp(), Some(&digest('b'))).await;
        assert_eq!(proven.unwrap().gated, gated);
    }
}

// Prevents: a chat of iii's own agent getting a key before that is built.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_of_iii_takes_no_key() {
    let stack = Stack::new().await.with_fake_worker().await;
    connect_workers(&stack);
    let set = set_key(&stack, "s1", &digest('a'), adapter()).await;
    assert_eq!(code(set), "chat_key.not_owner");
}

// Prevents: a turn that never starts. The harness holds the session lock
// while the chat's worker takes the turn, and the worker registers the key
// before it answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_is_taken_while_a_turn_starts() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    connect_workers(&stack);
    start(&stack, "hello").await;
    let _starting = stack.deps.locks.guard("s1").await;
    let digest = digest('a');
    let set = set_key(&stack, "s1", &digest, adapter());
    tokio::time::timeout(Duration::from_secs(5), set)
        .await
        .expect("no wait for the session lock")
        .unwrap();
}

// Prevents: a replaced or revoked key that still opens the chat, and an
// answer that tells which of them it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_a_revoked_and_an_unknown_key_get_the_same_refusal() {
    let stack = Stack::new().await.with_fake_worker().await;
    let turn = chat_with_key(&stack, &digest('a')).await;
    let known = check_key(&stack, &digest('a')).await.unwrap();
    assert_eq!(
        known,
        CheckResponse {
            session_id: "s1".into(),
            harness: "acp-fake".into(),
            turn_id: Some(turn),
        }
    );

    set_key(&stack, "s1", &digest('b'), adapter())
        .await
        .unwrap();
    let replaced = check_key(&stack, &digest('a')).await.unwrap_err();
    let used = prove(&stack.deps, &mcp(), Some(&digest('a'))).await;
    assert_eq!(used.unwrap_err(), replaced);
    prove(&stack.deps, &mcp(), Some(&digest('b')))
        .await
        .unwrap();

    let session_id = "s1".to_string();
    revoke(&stack.deps, RevokeRequest { session_id }, adapter())
        .await
        .unwrap();
    let revoked = check_key(&stack, &digest('b')).await.unwrap_err();
    let unknown = check_key(&stack, &digest('c')).await.unwrap_err();
    let malformed = check_key(&stack, "not a digest").await.unwrap_err();
    assert_eq!(replaced.rejected_code().unwrap(), "chat_key.refused");
    assert_eq!(replaced, revoked);
    assert_eq!(replaced, unknown);
    assert_eq!(replaced, malformed);
}

// Prevents: a replaced key that opens the chat because its pointer was not
// cleared, which is only tried once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pointer_left_behind_opens_nothing() {
    let stack = Stack::new().await.with_fake_worker().await;
    chat_with_key(&stack, &digest('a')).await;
    set_key(&stack, "s1", &digest('b'), adapter())
        .await
        .unwrap();
    let pointer = (FINGERPRINT_SCOPE.to_string(), sha256_hex(&digest('a')));
    let mut left = std::collections::BTreeMap::from([(pointer, json!("s1"))]);
    stack.data.lock().unwrap().state.append(&mut left);
    assert_eq!(
        code(check_key(&stack, &digest('a')).await),
        "chat_key.refused"
    );
    let proven = prove(&stack.deps, &mcp(), Some(&digest('a'))).await;
    assert_eq!(code(proven), "chat_key.refused");
    check_key(&stack, &digest('b')).await.unwrap();
}

// Prevents: a digest read in a trace opening the chat from any connection,
// one that calls itself `mcp-server` included.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_digest_is_a_proof_only_from_the_mcp_endpoint() {
    let stack = Stack::new().await.with_fake_worker().await;
    let turn = chat_with_key(&stack, &digest('a')).await;
    let proven = prove(&stack.deps, &mcp(), Some(&digest('a'))).await;
    assert_eq!(proven.unwrap().turn.turn_id, turn);

    let mut activation = mcp();
    activation.connection.activation = true;
    for connection in [
        connection("w-shell", "iii-cli"),
        connection("w-impostor", "mcp-server"),
        // The chat's own adapter holds no such right either.
        adapter(),
        activation.connection,
        RelayCaller::default(),
    ] {
        let caller = Caller {
            connection,
            context: None,
        };
        let proven = prove(&stack.deps, &caller, Some(&digest('a'))).await;
        assert_eq!(code(proven), "chat_key.refused", "{caller:?}");
    }
}

// Prevents: a listener's connection, which keeps its context for life,
// outliving the key it signed in with; and a context of only some fields.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_context_is_compared_with_the_present_key() {
    let stack = Stack::new().await.with_fake_worker().await;
    let turn = chat_with_key(&stack, &digest('a')).await;
    let old = listener(context("s1", &digest('a')));
    assert_eq!(
        prove(&stack.deps, &old, None).await.unwrap().turn.turn_id,
        turn
    );

    for context in [
        json!({ "session_id": "s1" }),
        json!({ "key": context("s1", &digest('a'))["key"] }),
        json!({ "session_id": "s1", "key": "" }),
        json!({ "session_id": "s1", "key": &digest('a')[..16] }),
        json!({ "session_id": "s2", "key": context("s1", &digest('a'))["key"] }),
        json!("s1"),
    ] {
        let caller = listener(context);
        let proven = prove(&stack.deps, &caller, None).await;
        assert_eq!(code(proven), "chat_key.refused", "{caller:?}");
    }

    set_key(&stack, "s1", &digest('b'), adapter())
        .await
        .unwrap();
    assert_eq!(
        code(prove(&stack.deps, &old, None).await),
        "chat_key.refused"
    );
    let new = listener(context("s1", &digest('b')));
    prove(&stack.deps, &new, None).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_proofs_together_and_none_are_refused() {
    let stack = Stack::new().await.with_fake_worker().await;
    chat_with_key(&stack, &digest('a')).await;
    let both = Caller {
        context: Some(context("s1", &digest('a'))),
        ..mcp()
    };
    let proven = prove(&stack.deps, &both, Some(&digest('a'))).await;
    assert_eq!(code(proven), "chat_key.refused");
    assert_eq!(
        code(prove(&stack.deps, &mcp(), None).await),
        "chat_key.refused"
    );
}

// Prevents: a background job using the chat after its turn, and a good key
// that looks broken between turns.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_opens_nothing_between_turns() {
    let stack = Stack::new().await.with_fake_worker().await;
    let turn = chat_with_key(&stack, &digest('a')).await;
    end_turn(&stack, &turn).await;
    let proven = prove(&stack.deps, &mcp(), Some(&digest('a'))).await;
    assert_eq!(code(proven), "chat_key.no_turn");
    let shell = listener(context("s1", &digest('a')));
    assert_eq!(
        code(prove(&stack.deps, &shell, None).await),
        "chat_key.no_turn"
    );
    assert_eq!(check_key(&stack, &digest('a')).await.unwrap().turn_id, None);

    let next = start(&stack, "again").await;
    let proven = prove(&stack.deps, &mcp(), Some(&digest('a'))).await;
    assert_eq!(proven.unwrap().turn.turn_id, next);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_is_being_stopped_takes_no_more_calls() {
    let stack = Stack::new().await.with_fake_worker().await;
    chat_with_key(&stack, &digest('a')).await;
    let asked_at = stack.deps.cancels.tick(None);
    ext_turn::stop(&stack.deps, &stop_req(None), asked_at, None)
        .await
        .unwrap();
    let proven = prove(&stack.deps, &mcp(), Some(&digest('a'))).await;
    assert_eq!(code(proven), "chat_key.no_turn");
}

// Prevents: one key for two chats, where the second takes it from the first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_of_another_chat_is_not_taken() {
    let stack = Stack::new().await.with_fake_worker().await;
    chat_with_key(&stack, &digest('a')).await;
    let set = set_key(&stack, "s2", &digest('a'), adapter()).await;
    assert_eq!(code(set), "chat_key.taken");
    let known = check_key(&stack, &digest('a')).await.unwrap();
    assert_eq!(known.session_id, "s1");
    // The same one again is no replacement.
    set_key(&stack, "s1", &digest('a'), adapter())
        .await
        .unwrap();
    check_key(&stack, &digest('a')).await.unwrap();
}

// Prevents: a key that outlives its chat, or its chat's harness.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_ends_with_its_chat_and_with_a_switch() {
    use crate::functions::on_session_deleted::{SessionDeletedEvent, handle};
    let stack = Stack::new().await.with_fake_worker().await;
    chat_with_key(&stack, &digest('a')).await;
    let session_id = "s1".to_string();
    handle(&stack.deps, SessionDeletedEvent { session_id })
        .await
        .unwrap();
    assert_eq!(
        code(check_key(&stack, &digest('a')).await),
        "chat_key.refused"
    );

    let stack = Stack::new().await.with_switch_workers().await;
    let turn = chat_with_key(&stack, &digest('a')).await;
    end_turn(&stack, &turn).await;
    let req = serde_json::from_value(json!({ "session_id": "s1", "harness": "acp-two" }));
    crate::functions::switch::handle(&stack.deps, req.unwrap())
        .await
        .unwrap();
    assert_eq!(
        code(check_key(&stack, &digest('a')).await),
        "chat_key.refused"
    );
    // The old harness's worker no longer sets keys for it, the new one does.
    let set = set_key(&stack, "s1", &digest('b'), adapter()).await;
    assert_eq!(code(set), "chat_key.not_owner");
    start(&stack, "in the other one").await;
    set_key(&stack, "s1", &digest('b'), connection("w-two", "two"))
        .await
        .unwrap();
}

// Prevents: the digest in the harness's state, where a row would show it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_stored_rows_do_not_hold_the_digest() {
    let stack = Stack::new().await.with_fake_worker().await;
    chat_with_key(&stack, &digest('a')).await;
    let data = stack.data.lock().unwrap();
    let rows = format!("{:?}", data.state);
    assert!(rows.contains(SCOPE));
    assert!(!rows.contains(&digest('a')));
}

// `caller.context` is in no released SDK yet: its absence is the normal case.
#[test]
fn the_context_is_read_from_the_engines_caller_when_it_is_there() {
    let caller = iii_sdk::protocol::Caller {
        worker_id: Some("w".into()),
        ..Default::default()
    };
    assert_eq!(context_of(&serde_json::to_value(caller).unwrap()), None);
    assert_eq!(
        context_of(&json!({ "worker_id": "w", "context": {} })),
        None
    );
    assert_eq!(
        context_of(&json!({ "context": null, "worker_id": "w" })),
        None
    );
    let context = json!({ "session_id": "s1", "key": "k" });
    // A caller of the caller proves nothing.
    let parent = json!({ "worker_id": "w", "parent": { "context": context } });
    assert_eq!(context_of(&parent), None);
    let caller = json!({ "worker_id": "w", "context": context });
    assert_eq!(context_of(&caller), Some(context));
    assert!(Caller::current().context.is_none());
}
