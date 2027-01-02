//! What a conversation in another harness is told and held to
//! (chat-harnesses Part 9): `instructions`, its limits and
//! `harness::limits::check`, over the foreign-turn mock of
//! `ext_turn_tests.rs`.
use super::*;
use crate::limits::check::{CheckRequest, CheckResponse, Decision, check};

const TURN: &str = "acp-fake::harness::turn";

async fn harness(capabilities: Value) -> Stack {
    let stack = Stack::new()
        .await
        .with_registry(&["acp-fake::harness::describe", TURN])
        .await;
    {
        let mut data = stack.data.lock().unwrap();
        data.describe.insert(
            "acp-fake".into(),
            json!({ "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
                "capabilities": capabilities }),
        );
        data.harness = json!("acp-fake");
    }
    stack
}

fn limits() -> Value {
    json!({ "allow": ["home::*", "engine::functions::list"], "ask": ["*"],
        "ask_each": ["shell::exec"], "deny": ["home::import", "approval::*"] })
}

fn chats() -> Value {
    json!({ "functions": { "allow": ["*"], "deny": [] } })
}

async fn say(stack: &Stack, text: &str, options: Value) -> SendResponse {
    let sent = request(json!({ "session_id": "s1", "message": text, "options": options }));
    handle(&stack.deps, sent).await.unwrap()
}

/// The running turn ends, as its worker reports it.
async fn end(stack: &Stack) {
    let turn_id = stack.record("s1").await.turn_id;
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    assert!(report(&stack.deps, report_req(done)).await.unwrap().ok);
}

fn last_turn(stack: &Stack) -> Value {
    stack.calls(TURN).pop().unwrap()
}

fn policy(value: Value) -> Option<FunctionPolicy> {
    Some(serde_json::from_value(value).unwrap())
}

async fn checked(stack: &Stack, command: &str) -> CheckResponse {
    let request = CheckRequest {
        session_id: "s1".into(),
        command: command.into(),
    };
    check(&stack.deps, request).await.unwrap()
}

async fn decided(stack: &Stack, command: &str) -> Decision {
    let answer = checked(stack, command).await;
    assert!(answer.calls_iii, "{command}: {answer:?}");
    answer.decision
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_takes_instructions_gets_them_in_every_turn_of_the_conversation() {
    let stack = harness(json!({ "instructions": true })).await;
    say(
        &stack,
        "hello",
        json!({ "system_prompt": " You are Home. " }),
    )
    .await;
    assert_eq!(last_turn(&stack)["instructions"], "You are Home.");
    // One that waits, one from Chats and a notification: nobody names them.
    say(&stack, "and then", chats()).await;
    end(&stack).await;
    assert_eq!(
        last_turn(&stack)["message"]["content"][0]["text"],
        "and then"
    );
    assert_eq!(last_turn(&stack)["instructions"], "You are Home.");
    end(&stack).await;
    let fired = AgentMessage::user_text("[notification] it fired");
    inject(&stack.deps, "s1", fired, Some("e_1"), Marks::default())
        .await
        .unwrap();
    assert_eq!(last_turn(&stack)["instructions"], "You are Home.");
    // Another text replaces them from the message that brings it on.
    say(&stack, "new", json!({ "system_prompt": "Be brief." })).await;
    assert_eq!(
        stack.record("s1").await.instructions.as_deref(),
        Some("Be brief.")
    );
    end(&stack).await;
    assert_eq!(last_turn(&stack)["instructions"], "Be brief.");
    assert_eq!(stack.calls(TURN).len(), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_harness_gets_no_instructions_and_a_text_that_does_not_fit_is_refused() {
    let stack = harness(json!({})).await;
    let long = "x".repeat(INSTRUCTIONS_MAX + 1);
    say(&stack, "hello", json!({ "system_prompt": long })).await;
    assert!(last_turn(&stack).get("instructions").is_none());
    assert_eq!(stack.record("s1").await.instructions, None);

    let stack = harness(json!({ "instructions": true })).await;
    let sent = request(json!({ "session_id": "s1", "message": "hello",
        "options": { "system_prompt": long } }));
    let error = handle(&stack.deps, sent).await.unwrap_err();
    assert_eq!(
        error.rejected_code().as_deref(),
        Some("instructions_too_long")
    );
    assert!(stack.calls(TURN).is_empty());
    let blank = json!({ "system_prompt": "  " });
    say(&stack, "hello", blank).await;
    assert!(last_turn(&stack).get("instructions").is_none());
}

/// Its worker is replaced by one that declares `capabilities`; `None`: it goes
/// away.
async fn replaced(stack: Stack, capabilities: Option<Value>) -> Stack {
    let ids: &[&str] = match capabilities {
        Some(capabilities) => {
            let mut data = stack.data.lock().unwrap();
            data.describe.get_mut("acp-fake").unwrap()["capabilities"] = capabilities;
            &["acp-fake::harness::describe", TURN, "acp-fake::newer"]
        }
        None => &["home::look"],
    };
    stack.with_registry(ids).await
}

async fn refused(stack: &Stack, text: &str, options: Value) -> Value {
    let sent = request(json!({ "session_id": "s1", "message": text, "options": options }));
    match handle(&stack.deps, sent).await.unwrap_err() {
        HarnessError::Rejected(wire) => serde_json::from_str(&wire).unwrap(),
        other => panic!("{other:?}"),
    }
}

fn known_unheld() -> Value {
    let mut limits = limits();
    limits["unheld"] = json!(true);
    json!({ "functions": limits })
}

// Prevents: a message that has to wait for the person's yes running where
// nothing makes it wait, and nobody being told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_holds_nobody_gets_no_message_under_limits() {
    let stack = harness(json!({ "retry": true })).await;
    let error = refused(&stack, "hello", json!({ "functions": limits() })).await;
    assert_eq!(error["code"], "limits_not_held");
    assert_eq!(error["harness"], "acp-fake");
    assert!(error["to_send_all_the_same"].is_string());
    let message = error["message"].as_str().unwrap();
    assert!(message.starts_with("Fake can't hold"), "{message}");
    assert!(message.ends_with(" iii can."), "{message}");
    assert!(stack.calls("session::ensure").is_empty());
    assert!(stack.appended("s1").is_empty());
    let each = json!({ "functions": { "allow": ["*"], "ask_each": ["shell::exec"] } });
    assert_eq!(
        refused(&stack, "hello", each).await["code"],
        "limits_not_held"
    );
    assert!(stack.calls(TURN).is_empty());

    // What asks nobody is as it was.
    let plain = json!({ "functions": { "allow": ["*"], "deny": ["shell::*"] } });
    say(&stack, "hello", plain).await;
    end(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 1);
}

/// What Fake says of itself now, with nothing new in the registry.
fn describes(stack: &Stack, limits: bool, why: Option<&str>) {
    let mut data = stack.data.lock().unwrap();
    let fake = data.describe.get_mut("acp-fake").unwrap();
    fake["capabilities"]["limits"] = json!(limits);
    fake["limits_detail"] = json!(why);
}

// Prevents: a person who took their rule away refused until a worker comes or
// goes, and one who has it told to use something else with no word of why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rule_of_the_persons_is_named_and_counts_only_while_it_is_there() {
    let why = "Your Codex rule \"iii call\" lets it call functions without asking.";
    let stack = harness(json!({ "retry": true })).await;
    describes(&stack, false, Some(why));
    let own = json!({ "functions": limits() });
    let error = refused(&stack, "hello", own.clone()).await;
    assert_eq!(error["code"], "limits_not_held");
    assert_eq!(
        error["message"],
        format!(
            "Nothing would hold Fake to this conversation's limits, so it didn't get the message. \
             {why} iii can hold it to them."
        )
    );
    describes(&stack, true, None);
    say(&stack, "hello", own.clone()).await;

    // One that waits, and a retry, are judged by what it says then.
    say(&stack, "queued", chats()).await;
    describes(&stack, false, Some(why));
    stack.deps.routes.forget();
    end(&stack).await;
    let record = stack.record("s1").await;
    assert_eq!(record.failure.unwrap().code, "limits_not_held");
    assert!(record.reason.unwrap().contains(why));
    describes(&stack, true, None);
    retry(&stack.deps, "s1").await.unwrap();
    assert_eq!(stack.calls(TURN).len(), 2);
}

// Prevents: a client that does not know the word taking it from a conversation
// whose person was told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whoever_knows_that_nothing_holds_it_sends_and_it_stays_known() {
    let stack = harness(json!({ "steer": true, "retry": true })).await;
    say(&stack, "hello", known_unheld()).await;
    // Its worker may know why it doesn't, and is told that the person does.
    let turn = last_turn(&stack);
    assert_eq!(
        (&turn["limited"], &turn["unheld"]),
        (&json!(true), &json!(true))
    );
    say(&stack, "steered", chats()).await;
    stack.data.lock().unwrap().steer = json!({ "accepted": false });
    assert_eq!(say(&stack, "queued", chats()).await.queued, Some(true));
    end(&stack).await;
    end(&stack).await;
    say(&stack, "from Chats", chats()).await;
    end(&stack).await;
    let fired = AgentMessage::user_text("[notification] it fired");
    inject(&stack.deps, "s1", fired, Some("e_1"), Marks::default())
        .await
        .unwrap();
    assert_eq!(stack.calls(TURN).len(), 4);
    let kept = stack.record("s1").await.limits.unwrap();
    assert!(kept.unheld);
    // Whoever sets the limits again without it does not know.
    let again = json!({ "functions": limits() });
    assert_eq!(refused(&stack, "x", again).await["code"], "limits_not_held");
}

// Prevents: an older worker put back in the middle of a conversation, that
// goes on as if it still asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_stops_holding_them_gets_nothing_more_until_the_person_knows() {
    let held = json!({ "limits": true, "steer": true, "retry": true });
    let stack = harness(held.clone()).await;
    say(&stack, "hello", json!({ "functions": limits() })).await;
    stack.data.lock().unwrap().steer = json!({ "accepted": false });
    say(&stack, "queued", chats()).await;
    let stack = replaced(stack, Some(json!({ "steer": true, "retry": true }))).await;
    let steers = stack.calls("acp-fake::harness::steer").len();
    // While a turn runs, whatever the message brings.
    for options in [chats(), json!({ "functions": limits() })] {
        let error = refused(&stack, "joins it", options).await;
        assert_eq!(error["code"], "limits_not_held");
    }
    assert_eq!(stack.calls("acp-fake::harness::steer").len(), steers);
    // The one that waited is not handed over, and is not lost.
    end(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 1);
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Failed);
    assert_eq!(record.failure.as_ref().unwrap().code, "limits_not_held");
    assert!(holds_queue(&record));
    let error = retry(&stack.deps, "s1").await.unwrap_err();
    assert_eq!(error.rejected_code().as_deref(), Some("limits_not_held"));
    let fired = AgentMessage::user_text("[notification] it fired");
    inject(&stack.deps, "s1", fired, None, Marks::default())
        .await
        .unwrap();
    assert_eq!(stack.calls(TURN).len(), 1);

    // The person knows now: what waited goes first.
    say(&stack, "go on", known_unheld()).await;
    let texts = |stack: &Stack| -> Vec<Value> {
        let turns = stack.calls(TURN).into_iter();
        turns
            .map(|turn| turn["message"]["content"][0]["text"].clone())
            .collect()
    };
    assert_eq!(texts(&stack), ["hello", "queued"]);
    end(&stack).await;
    end(&stack).await;
    end(&stack).await;
    assert_eq!(
        texts(&stack),
        ["hello", "queued", "[notification] it fired", "go on"]
    );
}

// Prevents: a worker that is away for a moment said to hold nobody.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_is_away_is_not_one_that_holds_nobody() {
    let stack = harness(json!({ "limits": true, "retry": true })).await;
    say(&stack, "hello", json!({ "functions": limits() })).await;
    say(&stack, "queued", chats()).await;
    let stack = replaced(stack, None).await;
    end(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 1);
    let record = stack.record("s1").await;
    let reason = record.reason.unwrap();
    assert!(
        reason.starts_with("Fake did not start the turn"),
        "{reason}"
    );
    let error = refused(&stack, "there?", chats()).await;
    assert_eq!(error["code"], "harness_unavailable");
}

// Prevents: what the agent already did in its terminal missing from the Chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_its_own_worker_tells_of_is_taken() {
    let stack = harness(json!({ "limits": true })).await;
    say(&stack, "hello", json!({ "functions": limits() })).await;
    end(&stack).await;
    let stack = replaced(stack, Some(json!({}))).await;
    let caller = iii_sdk::InvocationCtx {
        function_id: "harness::send".into(),
        invocation_id: "i".into(),
        caller: Some(iii_sdk::Caller {
            worker_name: Some("fake".into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    iii_sdk::scope(caller, say(&stack, "typed in the terminal", chats())).await;
    assert_eq!(stack.calls(TURN).len(), 2);
}

// Prevents: a conversation that opened with limits losing them to the policy
// every client sends, or to a turn nobody sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn limits_stay_with_the_conversation_and_never_reach_the_worker_whole() {
    let stack = harness(json!({ "limits": true })).await;
    say(&stack, "hello", json!({ "functions": limits() })).await;
    let turn = last_turn(&stack);
    assert_eq!(turn["limited"], true);
    assert!(turn.get("unheld").is_none());
    assert!(turn.get("limits").is_none(), "{turn}");
    for text in ["queued", "started"] {
        say(&stack, text, chats()).await;
        assert_eq!(stack.record("s1").await.limits, policy(limits()), "{text}");
        end(&stack).await;
    }
    end(&stack).await;
    let fired = AgentMessage::user_text("[notification] it fired");
    inject(&stack.deps, "s1", fired, Some("e_1"), Marks::default())
        .await
        .unwrap();
    assert_eq!(stack.calls(TURN).len(), 4);
    assert!(stack.calls(TURN).iter().all(|turn| turn["limited"] == true));
    assert_eq!(stack.record("s1").await.limits, policy(limits()));

    // A conversation without them is no different from before.
    let stack = harness(json!({ "limits": true })).await;
    say(&stack, "hello", chats()).await;
    assert!(last_turn(&stack).get("limited").is_none());
    assert_eq!(stack.record("s1").await.limits, None);
}

// Prevents: an older message that waited bringing back what the person has
// since taken away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_last_limits_sent_hold_at_once_and_for_what_waits() {
    let stack = harness(json!({ "limits": true })).await;
    say(&stack, "hello", json!({ "functions": limits() })).await;
    let mut narrower = limits();
    narrower["allow"] = json!([]);
    say(&stack, "one more", json!({ "functions": limits() })).await;
    say(&stack, "careful", json!({ "functions": narrower })).await;
    assert_eq!(decided(&stack, "iii call home::look").await, Decision::Ask);
    end(&stack).await;
    let turn = last_turn(&stack);
    assert_eq!(turn["message"]["content"][0]["text"], "one more");
    assert_eq!(stack.record("s1").await.limits, policy(narrower));
    assert_eq!(decided(&stack, "iii call home::look").await, Decision::Ask);
}

// Prevents: a call that started before the person tightened what the
// conversation may do, giving it back what it had with every sentence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn limits_older_than_the_conversations_do_not_come_back() {
    let stack = harness(json!({ "limits": true })).await;
    let at = |rev: u64, allow: Value| {
        let mut limits = limits();
        limits["rev"] = json!(rev);
        limits["allow"] = allow;
        limits
    };
    let look = async || decided(&stack, "iii call home::look").await;
    let wide = at(6, json!(["home::*"]));
    let tight = at(7, json!([]));
    say(&stack, "hello", json!({ "functions": wide })).await;
    assert_eq!(look().await, Decision::Allow);
    say(&stack, "careful", json!({ "functions": tight })).await;
    // While a turn runs, and in one of its own.
    say(&stack, "look again", json!({ "functions": wide })).await;
    assert_eq!(look().await, Decision::Ask);
    for _ in 0..3 {
        end(&stack).await;
        assert_eq!(look().await, Decision::Ask);
    }
    say(&stack, "and now", json!({ "functions": wide })).await;
    assert_eq!(look().await, Decision::Ask);
    say(
        &stack,
        "go on",
        json!({ "functions": at(8, json!(["home::*"])) }),
    )
    .await;
    assert_eq!(look().await, Decision::Allow);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_iii_call_in_a_shell_is_judged_as_that_function() {
    let stack = harness(json!({ "limits": true })).await;
    let request = |command: &str| CheckRequest {
        session_id: "s1".into(),
        command: command.into(),
    };
    say(&stack, "hello", chats()).await;
    let error = check(&stack.deps, request("iii call home::look")).await;
    let code = error.unwrap_err().rejected_code();
    assert_eq!(code.as_deref(), Some("not_limited"));

    say(&stack, "again", json!({ "functions": limits() })).await;
    let answer = checked(&stack, "iii call home::look --json '{}'").await;
    let allowed = json!({ "calls_iii": true, "decision": "allow", "function_id": "home::look" });
    assert_eq!(serde_json::to_value(answer).unwrap(), allowed);
    for command in [
        "iii call slack::chat::post text=hi",
        "iii call shell::exec command=ls",
        "iii call slack::chat::post -n laptop",
        "iii compose down",
        "III_URL=ws://127.0.0.1:1 iii call home::look",
        // From a shell they would start a conversation without these limits.
        "iii call harness::spawn --json '{\"task\": \"x\"}'",
        "iii call harness::send --json '{\"message\": \"x\"}'",
        r#"iii call fp::pipe --json '{"through": [{"function": "home::look"}, {"function": "slack::chat::post"}]}'"#,
        "iii call fp::pipe",
        // Repeated, the command line refuses it; and what may be iii.
        "iii call home::look --json '{}' --json '{}'",
        "$X call \"$F\"",
        "iii project deploy",
    ] {
        assert_eq!(decided(&stack, command).await, Decision::Ask, "{command}");
    }
    let laptop = checked(&stack, "iii call slack::chat::post -n laptop").await;
    assert_eq!(laptop.namespace.as_deref(), Some("laptop"));
    for command in [
        "iii call home::import",
        "iii call approval::set-mode mode=full",
        // Whatever the lists say: these are the person's own controls.
        "iii call harness::limits::forget session_id=s1",
        "iii call harness::ask::answer",
        "iii call harness::function::resolve",
        // What a worker's harness is driven with: as if from the person.
        "iii call claude-code::harness::steer --json '{\"session_id\": \"s1\"}'",
        "iii call claude-code::harness::steer -n other",
        "iii call acp-fake::harness::turn text=hi",
        "iii call claude-code::background::stop",
        "iii call shell::kill-session-jobs --json '{\"session_ids\": [\"s1\"]}'",
        "iii call acp-fake::harness::options::set",
        "III_URL=ws://127.0.0.1:1 iii call harness::ask::answer",
        "iii call home::look | sh",
        "sh -c 'iii call home::look'",
        // Its own limits, and the gate's settings, in the engine's state.
        "iii call state::set scope=harness_turn key=s1 value={}",
        "iii call state::set --json '{\"scope\": \"harness_turn\", \"key\": \"s1\"}'",
        "iii call state::update --json '{\"\\u0073cope\": \"\\u0068arness_turn\"}'",
        "iii call state::delete 'scope=\"approval_settings\"' key=s1",
        // In a step of a call that makes others.
        r#"iii call fp::pipe --json '{"through": [{"function": "state::set", "payload": {"scope": "harness_limits"}}]}'"#,
        r#"iii call fp::batch --json '{"calls": [{"function": "harness::ask::answer"}]}'"#,
        r#"iii call cron::schedules::create 'target={"function_id": "harness::limits::always"}'"#,
        "iii call shell::exec command=iii 'args=[\"call\", \"harness::function::resolve\"]'",
        // Only an agent's own call has its own chat written into it.
        "iii call harness::link-card session_id=s_other ticket=KAN-1",
        "iii call harness::link-card session_id=s_other ticket=KAN-1 --engine ws://127.0.0.1:1",
        r#"iii call fp::batch --json '{"calls": [{"function": "harness::link-card"}]}'"#,
        "iii call shell::exec command=iii 'args=[\"call\", \"harness::link-card\", \"--engine\", \"ws://h\"]'",
    ] {
        let answer = checked(&stack, command).await;
        assert_eq!(answer.decision, Decision::Deny, "{command}: {answer:?}");
        assert!(answer.reason.is_some(), "{command}");
    }
    let other = checked(&stack, "cargo test").await;
    assert!(!other.calls_iii && other.decision == Decision::Ask);
    assert_eq!(decided(&stack, "iii --help").await, Decision::Allow);
    let read = "iii call state::get scope=harness_turn key=s1";
    assert_eq!(decided(&stack, read).await, Decision::Ask);
    // Another harness's agent has no other way to link its chat.
    let link = r#"iii call harness::link --json '{"session_id": "s1", "items": []}'"#;
    assert_eq!(decided(&stack, link).await, Decision::Ask);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_person_always_allows_is_read_and_forgotten() {
    use crate::limits::check::{SessionRequest, forget_all, get};
    let stack = harness(json!({ "limits": true })).await;
    let session = || SessionRequest {
        session_id: "s1".into(),
    };
    assert!(!get(&stack.deps, session()).await.unwrap().limited);
    say(&stack, "hello", json!({ "functions": limits() })).await;
    for function in ["slack::chat::post", "shell::exec"] {
        crate::limits::keep_always(&stack.deps, "s1", function)
            .await
            .unwrap();
    }
    let kept = get(&stack.deps, session()).await.unwrap();
    assert!(kept.limited);
    assert_eq!(kept.always, ["slack::chat::post", "shell::exec"]);
    let post = "iii call slack::chat::post text=hi";
    assert_eq!(decided(&stack, post).await, Decision::Allow);
    // Asked about every time, and another machine's, all the same.
    let shell = "iii call shell::exec command=ls";
    assert_eq!(decided(&stack, shell).await, Decision::Ask);
    let laptop = "iii call -n laptop slack::chat::post";
    assert_eq!(decided(&stack, laptop).await, Decision::Ask);
    let forgotten = forget_all(&stack.deps, session()).await.unwrap();
    assert_eq!(forgotten.forgotten, 2);
    assert_eq!(decided(&stack, post).await, Decision::Ask);
    let again = forget_all(&stack.deps, session()).await.unwrap();
    assert_eq!(again.forgotten, 0);
}

/// The worker puts the choice on its card, and hands the person's yes back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_of_an_iii_call_offers_always_where_one_of_iiis_own_would() {
    use crate::limits::check::{AlwaysRequest, allow_always};
    let stack = harness(json!({ "limits": true })).await;
    let always = async |function: &str| {
        let request = AlwaysRequest {
            session_id: "s1".into(),
            function_id: function.into(),
            namespace: None,
        };
        allow_always(&stack.deps, request).await
    };
    let code = always("slack::chat::post").await.unwrap_err();
    assert_eq!(code.rejected_code().as_deref(), Some("not_limited"));
    say(&stack, "hello", json!({ "functions": limits() })).await;
    let post = "iii call slack::chat::post text=hi";
    let choice = checked(&stack, post).await.choice.unwrap();
    assert_eq!(choice["id"], "always_here");
    assert_eq!(choice["kind"], "allow_always");
    assert_eq!(choice["rule"]["text"], "slack::chat::post");
    for command in [
        "iii call home::look",
        "iii call home::import",
        "iii call shell::exec command=ls",
        "iii call harness::send message=x",
        "iii compose down",
        "iii call slack::chat::post | sh",
        "ls",
    ] {
        assert_eq!(checked(&stack, command).await.choice, None, "{command}");
    }
    for function in [
        "shell::exec",
        "home::import",
        "harness::send",
        "harness::link-card",
    ] {
        let refused = always(function).await.unwrap_err().rejected_code();
        assert_eq!(refused.as_deref(), Some("asked_every_time"), "{function}");
    }
    let kept = always("slack::chat::post").await.unwrap();
    assert_eq!(kept.always, ["slack::chat::post"]);
    assert_eq!(decided(&stack, post).await, Decision::Allow);
    // Allowed already: nothing to keep.
    let kept = always("home::look").await.unwrap();
    assert_eq!(kept.always, ["slack::chat::post"]);
}

// Prevents: another agent's message, or a notification, read as a command of
// the agent of a conversation with limits (`!ls` runs with no question).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_worker_knows_which_messages_a_person_wrote() {
    const STEER: &str = "acp-fake::harness::steer";
    let stack = harness(json!({ "limits": true, "steer": true })).await;
    let stack = stack
        .with_registry(&["acp-fake::harness::describe", TURN, STEER])
        .await;
    let send = async |text: &str, key: Option<&str>, options: Value| {
        let mut sent = json!({ "session_id": "s1", "message": text, "options": options });
        if let Some(key) = key {
            sent["idempotency_key"] = json!(key);
        }
        handle(&stack.deps, request(sent)).await.unwrap()
    };
    let person = |payload: Value| payload.get("person").cloned();
    // Without limits the worker gets what it always got.
    send("hello", Some("k1"), chats()).await;
    assert_eq!(person(last_turn(&stack)), None);
    end(&stack).await;
    let bound = json!({ "functions": limits() });
    send("!ls", Some("k2"), bound.clone()).await;
    assert_eq!(person(last_turn(&stack)), Some(json!(true)));
    send("and this", Some("k3"), chats()).await;
    assert_eq!(person(stack.calls(STEER).pop().unwrap()), Some(json!(true)));
    // Said aloud: "Allow once" would answer the card that just opened.
    let aloud = json!({ "voice": {} });
    send("Allow once", Some("k3b"), aloud).await;
    assert_eq!(person(stack.calls(STEER).pop().unwrap()), None);
    // Neither the command line, nor what an agent's own call brings.
    send("!ls", None, chats()).await;
    assert_eq!(person(stack.calls(STEER).pop().unwrap()), None);
    end(&stack).await;
    send("!ls", None, chats()).await;
    assert_eq!(person(last_turn(&stack)), None);
    end(&stack).await;
    let agent: SendRequest = request(json!({ "session_id": "s1", "message": "!ls",
        "idempotency_key": "k4", "options": chats() }));
    crate::functions::send::handle_from_invoke(&stack.deps, agent, "s_other", false, None)
        .await
        .unwrap();
    assert_eq!(person(last_turn(&stack)), None);
    end(&stack).await;
    let fired = AgentMessage::user_text("!ls");
    inject(&stack.deps, "s1", fired, Some("e_1"), Marks::default())
        .await
        .unwrap();
    assert_eq!(person(last_turn(&stack)), None);
}

// Prevents: a person's command refused when their message runs again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_waits_or_runs_again_is_still_the_persons() {
    let stack = harness(json!({ "limits": true, "retry": true })).await;
    let send = async |key: &str| {
        let sent = json!({ "session_id": "s1", "message": "!ls", "idempotency_key": key,
            "options": { "functions": limits() } });
        handle(&stack.deps, request(sent)).await.unwrap()
    };
    send("k1").await;
    send("k2").await;
    end(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 2);
    assert_eq!(last_turn(&stack)["person"], true);
    let turn_id = stack.record("s1").await.turn_id;
    let failed = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed",
        "status": "failed", "undelivered": true });
    assert!(report(&stack.deps, report_req(failed)).await.unwrap().ok);
    retry(&stack.deps, "s1").await.unwrap().unwrap();
    assert_eq!(stack.calls(TURN).len(), 3);
    assert_eq!(last_turn(&stack)["user_entry_id"], "e_idem_k2");
    assert_eq!(last_turn(&stack)["person"], true);
}

// Prevents: the first message with limits going into a turn whose agent runs
// without them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_message_that_brings_the_first_limits_waits_for_a_turn_that_has_them() {
    const STEER: &str = "acp-fake::harness::steer";
    let stack = harness(json!({ "limits": true, "steer": true })).await;
    let stack = stack
        .with_registry(&["acp-fake::harness::describe", TURN, STEER])
        .await;
    say(&stack, "hello", chats()).await;
    say(&stack, "into it", chats()).await;
    assert_eq!(stack.calls(STEER).len(), 1);
    say(&stack, "careful", json!({ "functions": limits() })).await;
    assert_eq!(stack.calls(STEER).len(), 1);
    end(&stack).await;
    assert_eq!(last_turn(&stack)["limited"], true);
    say(&stack, "and this", chats()).await;
    assert_eq!(stack.calls(STEER).len(), 2);
}

async fn waiting(stack: &Stack) -> Vec<QueuedMessage> {
    crate::state::list_queued(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap()
}

async fn send_now(
    stack: &Stack,
    entry_id: &str,
) -> Result<crate::functions::send_queued::Sent, HarnessError> {
    let req = crate::functions::send_queued::SendQueuedRequest {
        session_id: "s1".into(),
        entry_id: entry_id.into(),
    };
    let sent = crate::functions::send_queued::handle(&stack.deps, req).await;
    sent.map(|answer| answer.sent)
}

/// A person's message that waits for the end of the turn.
async fn for_later(stack: &Stack, text: &str, functions: Value) {
    let options = json!({ "after_turn": true, "functions": functions });
    let req = request(
        json!({ "session_id": "s1", "message": text, "idempotency_key": text,
        "options": options }),
    );
    crate::functions::send::handle_call(&stack.deps, req)
        .await
        .unwrap();
}

// Prevents: "Send now", or a message that passes one that waits, going into a turn that
// began before the conversation had limits and asks nobody.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_joins_a_turn_that_began_without_the_limits() {
    const STEER: &str = "acp-fake::harness::steer";
    let stack = harness(json!({ "limits": true, "steer": true })).await;
    let stack = stack
        .with_registry(&["acp-fake::harness::describe", TURN, STEER])
        .await;
    say(&stack, "hello", chats()).await;
    for_later(&stack, "careful", limits()).await;

    say(&stack, "and this", chats()).await;
    let careful = waiting(&stack).await[0].entry_id.clone();
    let sent = send_now(&stack, &careful).await.unwrap();

    assert_eq!(sent, crate::functions::send_queued::Sent::Next);
    assert!(stack.calls(STEER).is_empty());
    assert_eq!(waiting(&stack).await.len(), 2);
    end(&stack).await;
    assert_eq!(last_turn(&stack)["limited"], true);
}

// Prevents: "Send now" to an agent that nothing holds to the limits any more, and a refused
// message that is paused or lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_now_is_refused_where_nothing_holds_the_agent() {
    const STEER: &str = "acp-fake::harness::steer";
    let stack = harness(json!({ "limits": true, "steer": true })).await;
    say(&stack, "hello", json!({ "functions": limits() })).await;
    for_later(&stack, "later", chats()["functions"].clone()).await;
    let before = waiting(&stack).await;
    let stack = replaced(stack, Some(json!({ "steer": true }))).await;

    let Err(HarnessError::Rejected(wire)) = send_now(&stack, &before[0].entry_id).await else {
        panic!("it was not refused");
    };

    let refused: Value = serde_json::from_str(&wire).unwrap();
    assert_eq!(refused["code"], LIMITS_NOT_HELD);
    assert!(stack.calls(STEER).is_empty());
    assert_eq!(waiting(&stack).await, before);
}

#[test]
fn no_agent_calls_the_limits_themselves() {
    use crate::functions::observe::agents_never_call;
    use crate::limits::check::{ALWAYS_ID, CHECK_ID, FORGET_ID, GET_ID};
    for function in [CHECK_ID, GET_ID, FORGET_ID, ALWAYS_ID] {
        assert!(agents_never_call(function), "{function}");
    }
}
