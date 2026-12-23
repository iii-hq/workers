//! Who a call is from, and what each may have: the person on a screen, an agent, and everything that hides which of
//! the two it is. Closed by default: power over production is given on a screen, and nowhere else.

mod support;

use iii_cloud::handoff::{bind, create, stop};
use iii_cloud::power::{Act, Action, Caller, PERSONS, Reach, may, persons_call, reach};
use iii_cloud::types::*;
use iii_cloud::{acts, history, status};
use iii_sdk::{Activation, InvocationCtx};
use serde_json::{Value, json};
use support::live::*;

const SCREENS: [&str; 5] = [
    "browser:0a1b2c3d",
    "ide-android-4f2a9c1e7b30-0a1b2c3d",
    "ide-apple-4F2A9C1E7B30-0a1b2c3d",
    "ide-apple-4f2a9c1e7b30-ffffffff",
    "iii-desktop-0a1b2c3d",
];

/// The queue, a schedule, a request from outside, code an agent wrote, the CLI, and names that only look like a screen's.
const OTHERS: [&str; 24] = [
    "queue",
    "iii-queue",
    "cron",
    "http",
    "harness",
    "fp",
    "code-runner",
    "sandbox-code-runner:8c2f",
    "workflow",
    "mcp-server",
    "bridge",
    "mesh-peer",
    "database",
    "iii-engine",
    "box:4242",
    "my-script",
    "browser",
    "browser:",
    "browser:0a1b2c3",
    "browser:0A1B2C3D",
    "browser:0a1b2c3d:more",
    "rbac-proxy:s1:browser:0a1b2c3d",
    "ide-android-0a1b2c3d",
    "iii-desktop-0a1b2c3d-x",
];

/// What the engine says of a call that is not from a screen, in every way it says it.
fn not_a_screen() -> Vec<(String, Option<InvocationCtx>)> {
    let mut all: Vec<(String, Option<InvocationCtx>)> = OTHERS
        .iter()
        .map(|n| (n.to_string(), Some(called_by(Some(n)))))
        .collect();
    all.push(("an engine too old to say".into(), Some(called_by(None))));
    all.push(("no call at all".into(), None));
    // A screen's name is not enough: an agent's mark, an observer and a handler of a page are nobody at the screen.
    let mut marked = called_by(Some(SCREEN));
    marked.metadata = Some(json!({"__harness_session": "s-1"}));
    all.push(("an agent".into(), Some(marked)));
    let mut watched = called_by(Some(SCREEN));
    watched.activation = Some(activation());
    all.push(("an observer of a page".into(), Some(watched)));
    let mut handled = called_by(Some(SCREEN));
    handled.caller.as_mut().unwrap().function_id = Some("page::react".into());
    all.push(("a page's handler".into(), Some(handled)));
    all
}

fn activation() -> Activation {
    Activation {
        observer_id: "o-1".into(),
        activation_id: Some("a-1".into()),
    }
}

/// The engine calls the target of this observer.
fn observed() -> Caller {
    Caller::Observer("o-1".into())
}

fn to(id: &str, reach: Reach) -> HandoffReachRequest {
    HandoffReachRequest {
        handoff_id: id.into(),
        reach,
    }
}

fn back_to_v1(id: &str) -> AutoDeploymentRequest {
    AutoDeploymentRequest {
        handoff_id: id.into(),
        deployment_id: V1.into(),
        why: "The smaller pool broke orders.".into(),
        expected_serving: Some(V2.into()),
    }
}

async fn rolls_back(s: &Setup, chat: &str, id: &str) -> String {
    match as_agent(chat, acts::rollback(&s.h.ctx, back_to_v1(id))).await {
        Ok(_) => "yes".into(),
        Err(e) => e.code,
    }
}

/// Tried for as long as a follower of the tests takes to see something.
async fn until(what: &str, is: impl Fn() -> bool) {
    for _ in 0..400 {
        if is() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

// ------------------------------------------------------------- production

#[tokio::test]
async fn each_screen_gives_production_and_the_record_says_which() {
    for name in SCREENS {
        let s = setup().await;
        let made = s.start(fix()).await;
        as_caller(name, reach(&s.h.ctx, to(&made.id, Reach::Production)))
            .await
            .unwrap_or_else(|e| panic!("{name}: {}", e.message));
        let h = s.handoff(&made.id);
        assert_eq!(h.live.reach, Some(Reach::Production));
        let last = h.live.given.last().unwrap();
        assert_eq!((last.reach, last.by.as_str()), (Reach::Production, name));
        let row = serde_json::to_value(history::row(&h)).unwrap();
        assert_eq!(row["given"][0]["by"], json!(name));
        assert_eq!(rolls_back(&s, "s-1", &made.id).await, "yes");
    }
}

#[tokio::test]
async fn nothing_else_gives_production() {
    let s = setup().await;
    for (who, call) in not_a_screen() {
        let request = Box::pin(create(&s.h.ctx, fix_production()));
        let e = iii_sdk::scope(call, request).await.unwrap_err();
        assert_eq!(e.code, "PERSON_ONLY", "{who}");
        assert!(
            e.message.contains("on a screen") && e.message.contains("the iii app"),
            "{who}: {}",
            e.message
        );
    }
    // Not even the hand-off it asked for, with less.
    assert!(s.h.ctx.store.read(|st| st.handoffs.is_empty()));
    assert!(s.sent().is_empty());

    let made = s.start(fix()).await;
    for (who, call) in not_a_screen() {
        let e = iii_sdk::scope(call, reach(&s.h.ctx, to(&made.id, Reach::Production)))
            .await
            .unwrap_err();
        assert_eq!(e.code, "PERSON_ONLY", "{who}");
        let h = s.handoff(&made.id);
        assert_eq!(h.live.reach, Some(Reach::Prepare), "{who}");
    }
    assert_eq!(
        rolls_back(&s, "s-1", &made.id).await,
        "PRODUCTION_IS_THE_PERSONS"
    );
    // The same start pressed again, with more.
    for (who, call) in not_a_screen() {
        let again = Box::pin(create(&s.h.ctx, fix_production()));
        assert!(iii_sdk::scope(call, again).await.is_err(), "{who}");
        assert_eq!(
            s.handoff(&made.id).live.reach,
            Some(Reach::Prepare),
            "{who}"
        );
    }
}

#[tokio::test]
async fn less_and_stop_are_anybodys_and_give_nothing_back() {
    for (who, call) in not_a_screen() {
        let s = setup().await;
        let (id, chat) = s.trusted().await;
        let counted = s.handoff(&id).live.counted_from;
        for less in [Reach::Prepare, Reach::Look] {
            let ask = reach(&s.h.ctx, to(&id, less));
            iii_sdk::scope(call.clone(), ask)
                .await
                .unwrap_or_else(|e| panic!("{who}: {}", e.message));
            assert_eq!(s.handoff(&id).live.reach, Some(less), "{who}");
        }
        assert_eq!(rolls_back(&s, &chat, &id).await, "NOT_AUTHORIZED");
        // Up again, one step, is the person's too.
        let ask = reach(&s.h.ctx, to(&id, Reach::Prepare));
        let e = iii_sdk::scope(call.clone(), ask).await.unwrap_err();
        assert_eq!(e.code, "PERSON_ONLY", "{who}");
        assert_eq!(s.handoff(&id).live.counted_from, counted);
        let ask = stop(&s.h.ctx, HandoffStopRequest { id: id.clone() });
        iii_sdk::scope(call, ask).await.unwrap();
        assert_eq!(s.handoff(&id).agent.state, AgentPhase::Stopped, "{who}");
    }
}

/// One that nobody let do anything in an environment gets that from a screen: `prepare` acts on staging.
#[tokio::test]
async fn prepare_is_more_than_nothing() {
    let s = setup().await;
    let made = s.start(fix()).await;
    let set = |kind: HandoffKind| {
        s.h.ctx.store.update(|st| {
            st.handoffs[0].kind = kind;
            st.handoffs[0].live.reach = None;
        });
        as_caller("box:4242", reach(&s.h.ctx, to(&made.id, Reach::Prepare)))
    };
    let e = set(HandoffKind::Ready).await.unwrap_err();
    assert_eq!(e.code, "PERSON_ONLY");
    // What an automatic one had already.
    set(HandoffKind::Auto).await.unwrap();
}

/// Sent the moment its connection opened, a call gets here before the engine put the name on it.
#[tokio::test]
async fn one_without_its_name_yet_is_asked_for_it() {
    let s = setup().await;
    let made = s.start(fix()).await;
    let unnamed = |mark: Option<&str>| {
        let mut call = called_by(Some(""));
        call.caller.as_mut().unwrap().worker_name = None;
        call.metadata = mark.map(|m| json!({ "__harness_session": m }));
        Some(call)
    };
    let knows = |name: Option<&'static str>, after: usize| {
        let asked = std::sync::atomic::AtomicUsize::new(0);
        s.h.fake.on("engine::workers::list", move |_| {
            let n = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let name = name.filter(|_| n >= after);
            Ok(json!({"workers": [{"id": "another", "name": SCREEN}, {"id": "w", "name": name}]}))
        });
    };
    let give = |mark| {
        iii_sdk::scope(
            unnamed(mark),
            reach(&s.h.ctx, to(&made.id, Reach::Production)),
        )
    };
    let who = |mark| iii_sdk::scope(unnamed(mark), Caller::asking(&s.h.ctx));
    let nobody = Caller::Relay("a connection with no name".into());
    // Nobody answers, and nobody knows it.
    assert_eq!(give(None).await.unwrap_err().code, "PERSON_ONLY");
    knows(None, 0);
    assert_eq!(give(None).await.unwrap_err().code, "PERSON_ONLY");
    // A mark is only as good as whoever wrote it.
    assert_eq!(who(Some("s-1")).await, nobody);
    let deploys = persons_call(&s.h.ctx, "iii-cloud::deploy", &nobody).await;
    assert_eq!(deploys.unwrap_err().code, "PERSON_ONLY");
    // The queue, with what it had left from before.
    knows(Some("queue"), 1);
    assert_eq!(who(None).await, Caller::Relay("queue".into()));
    // A page that comes back with a press that waited.
    knows(Some(SCREEN), 2);
    give(None).await.unwrap();
    assert_eq!(s.handoff(&made.id).live.reach, Some(Reach::Production));
}

// ------------------------------------------------------------- the person's functions

#[tokio::test]
async fn a_relay_never_reaches_what_is_the_persons() {
    let s = setup().await;
    let ctx = &s.h.ctx;
    let less = ["iii-cloud::handoff::stop", "iii-cloud::handoff::reach"];
    for id in PERSONS {
        let hook = id.starts_with("iii-cloud::on-")
            || ["iii-cloud::ui-content", "iii-cloud::native-ui"].contains(&id);
        for name in [
            "queue",
            "iii-queue",
            "sandbox-code-runner:8c2f",
            "code-runner",
            "fp",
            "harness",
            "http",
            "mcp-server",
            "rbac-proxy:s1:queue",
        ] {
            let caller = iii_sdk::scope(Some(called_by(Some(name))), async { Caller::now() }).await;
            assert_eq!(caller, Caller::Relay(name.into()));
            match persons_call(ctx, id, &caller).await {
                Ok(()) => assert!(less.contains(&id) || hook, "{id} from {name}"),
                Err(e) => {
                    assert!(!less.contains(&id) && !hook, "{id} from {name}");
                    assert_eq!(e.code, "PERSON_ONLY");
                    assert!(e.message.contains(name), "{}", e.message);
                }
            }
        }
        // As it always was: a screen, the CLI, and a worker of the person's own.
        for name in [SCREEN, "box:4242", "my-worker"] {
            let caller = iii_sdk::scope(Some(called_by(Some(name))), async { Caller::now() }).await;
            persons_call(ctx, id, &caller).await.unwrap();
        }
    }
}

/// Code in a sandbox connects by itself and writes what it likes in its calls: its mark is not the harness's.
#[tokio::test]
async fn a_mark_from_a_sandbox_is_nobodys() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let mut call = called_by(Some("sandbox-code-runner:8c2f"));
    call.metadata = Some(json!({"__harness_session": chat}));
    let e = iii_sdk::scope(Some(call), acts::rollback(&s.h.ctx, back_to_v1(&id)))
        .await
        .unwrap_err();
    assert_eq!(e.code, "NOT_YOUR_HANDOFF");
    assert!(s.writes().is_empty());
}

#[tokio::test]
async fn an_observer_is_whoever_made_it() {
    let s = setup().await;
    let mut call = called_by(Some("iii-engine"));
    call.activation = Some(activation());
    let caller = iii_sdk::scope(Some(call), async { Caller::now() }).await;
    assert_eq!(caller, observed());
    let ask = || persons_call(&s.h.ctx, "iii-cloud::deploy", &caller);
    // Nobody can say who made it.
    assert_eq!(ask().await.unwrap_err().code, "PERSON_ONLY");
    let made_by = |name: &'static str| {
        s.h.fake.on("engine::observers::get", move |req| {
            assert_eq!(req["id"], json!("o-1"));
            Ok(json!({"id": "o-1", "worker": {"worker_id": "w", "worker_name": name}}))
        });
    };
    for relay in [
        "harness",
        "queue",
        "code-runner",
        "sandbox-code-runner:8c2f",
        "",
    ] {
        made_by(relay);
        assert_eq!(ask().await.unwrap_err().code, "PERSON_ONLY", "{relay}");
    }
    made_by("my-worker");
    ask().await.unwrap();
}

#[tokio::test]
async fn a_schedule_deploys_when_the_person_made_it() {
    let s = setup().await;
    let cron = Caller::Other(Some("cron".into()));
    let ask = || persons_call(&s.h.ctx, "iii-cloud::deploy", &cron);
    assert_eq!(ask().await.unwrap_err().code, "PERSON_ONLY", "unreadable");
    let schedule = |origin: &str, target: &str, kind: &str, by: &str| json!({"origin": origin, "target": {"function_id": target}, "owner": {"kind": kind}, "created_by": by});
    let person = schedule("saved", "iii-cloud::deploy", "person", SCREEN);
    let has = |all: Vec<Value>| {
        let all = json!({ "schedules": all });
        s.h.fake
            .on("cron::schedules::list", move |_| Ok(all.clone()));
    };
    has(vec![person.clone()]);
    ask().await.unwrap();
    for other in [
        schedule("saved", "iii-cloud::deploy", "chat", "agent"),
        schedule("saved", "iii-cloud::deploy", "person", "code-runner"),
        schedule(
            "saved",
            "iii-cloud::deploy",
            "person",
            "sandbox-code-runner:8c2f",
        ),
        schedule("saved", "iii-cloud::deploy", "person", "queue"),
    ] {
        // One of an agent's is enough: cron calls in its own name, and nobody can tell which one it is.
        has(vec![person.clone(), other]);
        assert_eq!(ask().await.unwrap_err().code, "PERSON_ONLY");
    }
    for none in [
        vec![],
        vec![schedule("saved", "iii-cloud::check", "person", SCREEN)],
    ] {
        has(none);
        assert_eq!(ask().await.unwrap_err().code, "PERSON_ONLY");
    }
}

// ------------------------------------------------------------- whose chat it is

/// No chat of the worker's: the harness refuses. Another agent's sub-agent has the marker in its first words.
async fn planted(request: HandoffRequest) -> (Setup, HandoffResponse) {
    let s = setup().await;
    s.h.fake.on("harness::send", |_| {
        Err(iii_cloud::error::CloudError::new(
            "ENGINE_CALL_FAILED",
            "no",
        ))
    });
    let made = s.start(request).await;
    assert_eq!(made.session_id, None);
    let marker = made.marker.clone();
    let now = chrono::Utc::now().timestamp_millis();
    s.h.fake.on("session::list", move |_| {
        Ok(
            json!({"sessions": [{"session_id": "s-planted", "status": "working", "created_at": now,
            "parent_session_id": "s-other", "metadata": {}}]}),
        )
    });
    s.h.fake.on("session::messages", move |_| {
        Ok(json!({"messages": [{"message": {"role": "user", "content": [{"type": "text", "text": format!("A task. {marker}")}]}}]}))
    });
    let id = made.id.clone();
    until("the planted chat is followed", || {
        s.handoff(&id).agent.session_id.as_deref() == Some("s-planted")
    })
    .await;
    (s, made)
}

fn named(id: &str, chat: &str) -> HandoffBindRequest {
    HandoffBindRequest {
        handoff_id: id.into(),
        session_id: chat.into(),
    }
}

#[tokio::test]
async fn a_chat_found_by_its_words_never_gets_production_and_the_persons_takes_its_place() {
    let (s, made) = planted(fix()).await;
    let ask = || as_person(reach(&s.h.ctx, to(&made.id, Reach::Production)));
    let e = ask().await.unwrap_err();
    assert_eq!(e.code, "CHAT_CANT_ACT");
    assert_eq!(s.handoff(&made.id).live.reach, Some(Reach::Prepare));
    // What is not production is not its either.
    assert_eq!(
        rolls_back(&s, "s-planted", &made.id).await,
        "NOT_YOUR_HANDOFF"
    );

    as_person(bind(&s.h.ctx, named(&made.id, "s-page")))
        .await
        .unwrap();
    until("the page's chat is followed", || {
        s.handoff(&made.id).agent.session_id.as_deref() == Some("s-page")
    })
    .await;
    ask().await.unwrap();
    assert_eq!(s.handoff(&made.id).live.chat.as_deref(), Some("s-page"));
    assert_eq!(
        rolls_back(&s, "s-planted", &made.id).await,
        "NOT_YOUR_HANDOFF"
    );
    assert_eq!(rolls_back(&s, "s-page", &made.id).await, "yes");
    // One it has from the person stays.
    let e = as_person(bind(&s.h.ctx, named(&made.id, "s-third"))).await;
    assert_eq!(e.unwrap_err().code, "ALREADY_BOUND");
}

#[tokio::test]
async fn production_without_a_chat_of_the_persons_is_taken_back_and_said() {
    let (s, made) = planted(fix_production()).await;
    // Before the person walks away.
    assert_eq!(made.reach, Some(Reach::Production));
    let note = made.reach_note.unwrap();
    assert!(note.contains("Claude Code") && note.contains("production stays yours"));
    assert_eq!(
        rolls_back(&s, "s-planted", &made.id).await,
        "NOT_YOUR_HANDOFF"
    );
    // Nobody names its chat: it does not stay "production" with nobody at it.
    until("it is taken back", || {
        s.handoff(&made.id).live.reach == Some(Reach::Prepare)
    })
    .await;
    let row = history::row(&s.handoff(&made.id));
    assert!(
        row.reach_note
            .unwrap()
            .contains("nobody can say it is the one you started")
    );
}

#[tokio::test]
async fn who_names_the_chat_of_one_that_may_act_is_on_a_screen() {
    let s = setup().await;
    let made = s
        .start(HandoffRequest {
            draft: Some(true),
            ..fix_production()
        })
        .await;
    for (who, call) in not_a_screen() {
        let ask = bind(&s.h.ctx, named(&made.id, "s-planted"));
        let e = iii_sdk::scope(call, ask).await.unwrap_err();
        assert_eq!(e.code, "PERSON_ONLY", "{who}");
    }
    assert_eq!(s.handoff(&made.id).live.chat, None);
    let out = as_person(bind(&s.h.ctx, named(&made.id, "s-page")))
        .await
        .unwrap();
    assert_eq!(out.note, None);
    assert_eq!(rolls_back(&s, "s-page", &made.id).await, "yes");
}

// ------------------------------------------------------------- a chat in another harness

fn runs_in(s: &Setup, harness: Option<&'static str>) {
    s.h.fake.on("session::get", move |req| {
        Ok(json!({"meta": {"session_id": req["session_id"], "status": "working", "harness": harness,
            "updated_at": chrono::Utc::now().timestamp_millis()}}))
    });
}

#[tokio::test]
async fn a_chat_in_claude_code_is_not_given_what_it_cannot_use() {
    let s = setup().await;
    let made = s.start(fix()).await;
    // iii's own agent: nothing to say.
    let give = || as_person(reach(&s.h.ctx, to(&made.id, Reach::Production)));
    assert_eq!(give().await.unwrap().note, None);
    as_person(reach(&s.h.ctx, to(&made.id, Reach::Prepare)))
        .await
        .unwrap();

    runs_in(&s, Some("claude-code"));
    let e = give().await.unwrap_err();
    assert_eq!(e.code, "CHAT_CANT_ACT");
    assert!(
        e.message.contains("Claude Code") && e.message.contains("production stays yours"),
        "{}",
        e.message
    );
    assert_eq!(s.handoff(&made.id).live.reach, Some(Reach::Prepare));
    // Its own calls have no mark, and are told why.
    let e = as_caller("box:4242", acts::rollback(&s.h.ctx, back_to_v1(&made.id)))
        .await
        .unwrap_err();
    assert_eq!(e.code, "NOT_YOUR_HANDOFF");
    assert!(e.message.contains("Claude Code"), "{}", e.message);
}

#[tokio::test]
async fn a_chat_moved_to_claude_code_loses_production_and_the_person_reads_it() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    runs_in(&s, Some("claude-code"));
    until("it is taken back", || {
        s.handoff(&id).live.reach == Some(Reach::Prepare)
    })
    .await;
    let row = serde_json::to_value(history::row(&s.handoff(&id))).unwrap();
    assert_eq!(row["reach"], json!("prepare"));
    assert!(row["reach_note"].as_str().unwrap().contains("Claude Code"));
    // The record still says what the person gave.
    assert_eq!(row["given"][0]["reach"], json!("production"));
    until("its agent hears it", || {
        s.sent().iter().any(|m| {
            m["session_id"] == json!(chat)
                && m["message"]
                    .as_str()
                    .is_some_and(|t| t.contains("Production is theirs"))
        })
    })
    .await;
}

#[tokio::test]
async fn naming_a_chat_in_claude_code_says_so_at_once() {
    let s = setup().await;
    let made = s
        .start(HandoffRequest {
            draft: Some(true),
            ..fix_production()
        })
        .await;
    assert!(made.reach_note.is_some());
    runs_in(&s, Some("claude-code"));
    let out = as_person(bind(&s.h.ctx, named(&made.id, "s-page")))
        .await
        .unwrap();
    assert!(out.note.unwrap().contains("Claude Code"));
    assert_eq!(s.handoff(&made.id).live.reach, Some(Reach::Prepare));
}

// ------------------------------------------------------------- done

#[tokio::test]
async fn done_ends_its_power_whatever_wakes_it_later() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    s.chats.lock().unwrap().status = "done".into();
    until("it is done", || {
        s.handoff(&id).agent.state == AgentPhase::Done
    })
    .await;
    assert!(history::row(&s.handoff(&id)).finished);
    assert_eq!(rolls_back(&s, &chat, &id).await, "HANDOFF_ENDED");
    // The person writes to it: that is no word on how far it goes.
    let say = AgentSendRequest {
        text: "Thanks. Look at the mail worker too.".into(),
        handoff_id: Some(id.clone()),
        intent: Some(Intent::Fix),
        context: None,
        environment_id: Some(COURIER.into()),
    };
    as_person(Box::pin(iii_cloud::minichat::send(&s.h.ctx, say)))
        .await
        .unwrap();
    assert_eq!(s.handoff(&id).agent.state, AgentPhase::Working);
    assert_eq!(rolls_back(&s, &chat, &id).await, "HANDOFF_ENDED");
    // Nor does an observer it left, that wakes its chat.
    s.chats.lock().unwrap().status = "working".into();
    until("it is up again", || {
        s.handoff(&id).agent.state == AgentPhase::Working
    })
    .await;
    assert_eq!(rolls_back(&s, &chat, &id).await, "HANDOFF_ENDED");
    assert!(s.writes().is_empty());
    // The person lets it again.
    as_person(reach(&s.h.ctx, to(&id, Reach::Production)))
        .await
        .unwrap();
    assert_eq!(rolls_back(&s, &chat, &id).await, "yes");
}

/// Between the last read and the write.
#[tokio::test]
async fn one_that_is_done_meanwhile_sends_nothing() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let action = Action {
        act: Act::Rollback,
        target: V1.into(),
        why: Some("The smaller pool broke orders.".into()),
        expected_serving: Some(V2.into()),
        commit: None,
        value: None,
    };
    let p = as_agent(&chat, may(&s.h.ctx, &id, action)).await.unwrap();
    s.h.ctx
        .store
        .update(|st| st.handoffs[0].live.finished = true);
    let e = as_agent(&chat, p.writing()).await.unwrap_err();
    assert_eq!(e.code, "HANDOFF_ENDED");
}

// ------------------------------------------------------------- what others read

#[tokio::test]
async fn another_agent_reads_what_it_does_and_no_id_to_act_with() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let c = &s.h.ctx;
    let request = UseRequest {
        path: s.checkout.to_string_lossy().into(),
        environment_id: Some(COURIER.into()),
        mode: WorkspaceMode::Worktree,
        cloud_project_id: Some(COURIER_PROJECT.into()),
        from: None,
        source: None,
    };
    // Picked by the agent itself, which it may do. What of it iii cloud does not answer here does not matter.
    let _ = as_agent(
        "s-other",
        Box::pin(iii_cloud::project::use_project(c, request)),
    )
    .await;
    found_ready(&s, &id, &s.v2);
    let all = || async {
        let st = status::status(c, StatusRequest::default()).await.unwrap();
        let list = history::handoffs(c, HandoffsRequest::default())
            .await
            .unwrap();
        (
            serde_json::to_string(&st).unwrap(),
            serde_json::to_string(&list).unwrap(),
        )
    };
    let (st, list) = as_agent("s-other", all()).await;
    for (what, text) in [("status", &st), ("handoffs", &list)] {
        assert!(!text.contains(&id[..8]), "{what}: {text}");
    }
    // It still reads that an agent is at it.
    assert!(list.contains("no connection in the pool") && list.contains("\"working\""));
    // Its own chat, and the person, read it whole.
    for (st, list) in [as_agent(&chat, all()).await, as_person(all()).await] {
        assert!(st.contains(&id) && list.contains(&id));
    }
}
