//! How far an agent may go (`power::may`), attacked: by an agent that calls whatever it can with whatever it likes, by
//! text somebody left for it, twice at once, after a stop, after a restart, and while the ground moves.

mod support;

use iii_cloud::error::{CloudError, Res};
use iii_cloud::handoff::{create, function_policy, stop};
use iii_cloud::minichat::{answer, send};
use iii_cloud::power::{
    Act, ActOutcome, Action, Caller, NOTHING, PERSONS, Permit, Reach, may, persons_call, recover,
};
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::live::*;
use support::repo::git;

fn back_to_v1() -> Action {
    Action {
        act: Act::Rollback,
        target: V1.into(),
        why: Some("The smaller pool broke orders.".into()),
        expected_serving: Some(V2.into()),
        commit: None,
        value: None,
    }
}

fn deploy_of(commit: &str) -> Action {
    Action {
        act: Act::Deploy,
        target: commit.into(),
        commit: Some(commit.into()),
        ..back_to_v1()
    }
}

/// `may`, asked by the agent of this chat.
async fn ask(s: &Setup, chat: &str, id: &str, action: Action) -> Res<Permit> {
    as_agent(chat, may(&s.h.ctx, id, action)).await
}

async fn code(s: &Setup, chat: &str, id: &str, action: Action) -> String {
    match ask(s, chat, id, action).await {
        Ok(_) => "yes".into(),
        Err(e) => e.code,
    }
}

async fn set(s: &Setup, id: &str, to: Reach) -> Res<HandoffReachResponse> {
    as_person(says(&s.h.ctx, support::live::to(id, to))).await
}

fn refused(e: Res<Permit>) -> CloudError {
    e.map(|_| ()).unwrap_err()
}

// ------------------------------------------------------------- who has it

#[tokio::test]
async fn production_takes_the_persons_word_and_nothing_less() {
    let s = setup().await;
    // Nobody said how far: its own copy, and no production.
    let made = s.start(fix()).await;
    let chat = made.session_id.unwrap();
    assert_eq!(s.handoff(&made.id).live.reach, Some(Reach::Prepare));
    let e = refused(ask(&s, &chat, &made.id, back_to_v1()).await);
    assert_eq!(e.code, "PRODUCTION_IS_THE_PERSONS");
    set(&s, &made.id, Reach::Look).await.unwrap();
    assert_eq!(
        code(&s, &chat, &made.id, back_to_v1()).await,
        "NOT_AUTHORIZED"
    );
    set(&s, &made.id, Reach::Production).await.unwrap();
    assert_eq!(code(&s, &chat, &made.id, back_to_v1()).await, "yes");
    // What was refused left no trace of having been tried on the person's record of what was done.
    assert_eq!(s.handoff(&made.id).live.acts.len(), 1);
}

#[tokio::test]
async fn a_hand_off_id_is_no_power_in_another_chat() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    for other in ["s-before", "s-other", ""] {
        assert_eq!(code(&s, other, &id, back_to_v1()).await, "NOT_YOUR_HANDOFF");
    }
    // A mark that names no chat, and no mark at all (a script the agent runs, a pipe's step).
    let unnamed = iii_sdk::scope(Some(stamp(json!(7))), may(&s.h.ctx, &id, back_to_v1())).await;
    assert_eq!(refused(unnamed).code, "NOT_YOUR_HANDOFF");
    let nobody = may(&s.h.ctx, &id, back_to_v1()).await;
    assert_eq!(refused(nobody).code, "NOT_YOUR_HANDOFF");
    // The eight characters every message of the chat carries.
    assert_eq!(
        code(&s, &chat, &id[..8], back_to_v1()).await,
        "INVALID_REQUEST"
    );
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "yes");
}

#[tokio::test]
async fn a_chat_that_only_carries_the_marker_gets_nothing() {
    let s = setup().await;
    // The page opens this one's chat; nobody bound it yet.
    let made = s
        .start(HandoffRequest {
            draft: Some(true),
            ..fix_production()
        })
        .await;
    assert_eq!(made.session_id, None);
    // An agent started a chat of its own with the marker in it, and the worker found that one.
    s.h.ctx.store.update(|st| {
        st.handoffs[0].agent.session_id = Some("s-planted".into());
        st.handoffs[0].agent.state = AgentPhase::Working;
    });
    assert_eq!(
        code(&s, "s-planted", &made.id, back_to_v1()).await,
        "NOT_YOUR_HANDOFF"
    );
}

#[tokio::test]
async fn an_agent_never_calls_what_gives_it_power() {
    let s = setup().await;
    let ctx = &s.h.ctx;
    let agent = Caller::Agent(Some("s-1".into()));
    let deny = function_policy(Intent::Fix)["deny"].clone();
    let deny: Vec<&str> = deny
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap())
        .collect();
    let root = include_str!("../../iii-permissions.yaml");
    let own = include_str!("../iii-permissions.yaml");
    for id in PERSONS {
        // What only takes power away is anybody's; `handoff::reach` asks for a screen itself when it gives.
        let less = ["iii-cloud::handoff::stop", "iii-cloud::handoff::reach"].contains(&id);
        for caller in [&agent, &Caller::Agent(None)] {
            match persons_call(ctx, id, caller).await {
                Ok(()) => assert!(less, "{id}"),
                Err(e) => assert!(!less && e.code == "PERSON_ONLY", "{id}: {}", e.code),
            }
        }
        // The CLI goes on as it did.
        let cli = Caller::Other(Some("box:4242".into()));
        persons_call(ctx, id, &cli).await.unwrap();
        assert!(deny.contains(&id), "{id} in a turn's policy");
        for (name, file) in [("root", root), ("own", own)] {
            assert!(
                file.contains(&format!("- '!{id}'")),
                "{id} in the {name} permissions"
            );
        }
    }
    persons_call(ctx, "iii-cloud::check", &agent).await.unwrap();
}

#[test]
fn no_function_an_agent_may_call_takes_a_reach() {
    let deny = function_policy(Intent::Fix)["deny"].clone();
    let deny: Vec<&str> = deny
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap())
        .collect();
    let mut takes = vec![];
    for f in iii_cloud::functions::catalog() {
        if serde_json::to_string(&f.request_schema)
            .unwrap()
            .contains("\"reach\"")
        {
            takes.push(f.function_id);
        }
    }
    assert_eq!(takes, ["iii-cloud::handoff", "iii-cloud::handoff::reach"]);
    assert!(takes.iter().all(|id| deny.contains(id)));
}

#[tokio::test]
async fn nothing_said_or_answered_raises_it() {
    let s = setup().await;
    let made = s.start(fix()).await;
    let chat = made.session_id.clone().unwrap();
    s.h.fake
        .on("harness::ask::answer", |_| Ok(json!({"ok": true})));
    s.chats.lock().unwrap().question = Some("May I deploy to production?".into());
    // The person's plain "yes" to its question answers the question.
    answer(
        &s.h.ctx,
        AgentAnswerRequest {
            question_id: "q1".into(),
            choice: None,
            text: Some("Yes, go to production".into()),
            answers: None,
            handoff_id: Some(made.id.clone()),
            environment_id: Some(COURIER.into()),
        },
    )
    .await
    .unwrap();
    s.chats.lock().unwrap().question = None;
    for text in ["Fix it, and deploy it to production", "go ahead"] {
        send(
            &s.h.ctx,
            AgentSendRequest {
                text: text.into(),
                handoff_id: Some(made.id.clone()),
                intent: None,
                context: None,
                environment_id: Some(COURIER.into()),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            s.handoff(&made.id).live.reach,
            Some(Reach::Prepare),
            "{text}"
        );
    }
    assert_eq!(
        code(&s, &chat, &made.id, back_to_v1()).await,
        "PRODUCTION_IS_THE_PERSONS"
    );
}

#[tokio::test]
async fn a_question_looks_and_its_fix_gets_no_more_than_a_copy() {
    let s = setup().await;
    let asked = s
        .start(HandoffRequest {
            text: Some("Why do orders fail?".into()),
            kind: HandoffKind::Ask,
            ..fix_production()
        })
        .await;
    let h = s.handoff(&asked.id);
    assert_eq!((h.live.reach, Reach::of(&h)), (None, Reach::Look));
    assert_eq!(
        set(&s, &asked.id, Reach::Production)
            .await
            .unwrap_err()
            .code,
        "INVALID_REQUEST"
    );
    send(
        &s.h.ctx,
        AgentSendRequest {
            text: "Fix it".into(),
            handoff_id: Some(asked.id),
            intent: None,
            context: None,
            environment_id: Some(COURIER.into()),
        },
    )
    .await
    .unwrap();
    let fix = s.h.ctx.store.read(|st| st.handoffs[0].clone());
    assert_eq!(fix.live.reach, Some(Reach::Prepare));
}

#[tokio::test]
async fn one_that_looks_reads_until_the_person_says_to_fix_it() {
    let s = setup().await;
    let made = s
        .start(HandoffRequest {
            reach: Some(Reach::Look),
            ..fix()
        })
        .await;
    let policy = &s.sent()[0]["options"]["functions"]["allow"];
    assert!(!policy.to_string().contains("\"*\""), "{policy}");
    let id = Some(made.id.as_str());
    assert_eq!(
        iii_cloud::handoff::authorized(&s.h.ctx, id)
            .unwrap_err()
            .code,
        "NOT_AUTHORIZED"
    );
    let say = |text: &str| AgentSendRequest {
        text: text.into(),
        handoff_id: Some(made.id.clone()),
        intent: None,
        context: None,
        environment_id: Some(COURIER.into()),
    };
    send(&s.h.ctx, say("What did you find?")).await.unwrap();
    assert_eq!(s.handoff(&made.id).live.reach, Some(Reach::Look));
    send(&s.h.ctx, say("Fix it")).await.unwrap();
    assert_eq!(s.handoff(&made.id).live.reach, Some(Reach::Prepare));
    iii_cloud::handoff::authorized(&s.h.ctx, id).unwrap();
}

// ------------------------------------------------------------- what it was given for

#[tokio::test]
async fn the_same_start_with_more_reach_raises_it_and_other_work_never_joins_it() {
    let s = setup().await;
    let made = s.start(fix()).await;
    let again = s.start(fix_production()).await;
    assert_eq!((again.id.as_str(), again.reused), (made.id.as_str(), true));
    assert_eq!(s.handoff(&made.id).live.reach, Some(Reach::Production));
    // Pressed again without a word on it: it stays as the person left it.
    s.start(fix()).await;
    assert_eq!(s.handoff(&made.id).live.reach, Some(Reach::Production));
    assert_eq!(s.chats.lock().unwrap().started, 1);
    // Another problem starts without it.
    let mut other = fix();
    other.moment.as_mut().unwrap().line = None;
    let next = s.start(other).await;
    assert_ne!(next.id, made.id);
    assert_eq!(s.handoff(&next.id).live.reach, Some(Reach::Prepare));
    // The one before is over, and what it did is still told.
    let past = s.h.ctx.store.read(|st| st.past_handoffs.clone());
    assert_eq!(
        (past[0].id.as_str(), past[0].open),
        (made.id.as_str(), false)
    );
    assert_eq!(
        code(
            &s,
            made.session_id.as_deref().unwrap(),
            &made.id,
            back_to_v1()
        )
        .await,
        "INVALID_REQUEST"
    );
}

#[tokio::test]
async fn a_request_with_another_reach_never_joins_the_agent_at_work() {
    let s = setup().await;
    s.h.ctx.store.update(|st| {
        let mut c: Check = serde_json::from_value(json!({
            "id": "chk", "environment_id": COURIER, "commit": "abc", "base": "", "checked_at": "t", "duration_ms": 0,
            "plan": {"status": "clean", "fingerprint": null, "digest": null, "blocking": 0, "warnings": 0, "at_least": false,
                "confirmations": {"resources": [], "overrides": []}, "web_candidates": null, "error": null},
            "here": {"problems": 0, "iii_version": null, "accepts_cloud_block": true},
            "problems": [], "run": null, "ready": false, "deployable": false, "report": "", "manifest": null, "handoff_id": null, "commits": []
        }))
        .unwrap();
        c.environment_id = COURIER.into();
        st.put_check_for(c, false);
    });
    let ready = |reach: Option<Reach>| HandoffRequest {
        check_id: Some("chk".into()),
        text: Some("Fix what blocks it".into()),
        reach,
        ..request(HandoffKind::Ready)
    };
    // A double click, before the screen sent back what the first was answered with: one hand-off, and the last answer
    // counts.
    let once = s.ask(ready(Some(Reach::Production))).await;
    let twice = s.ask(ready(Some(Reach::Production))).await;
    assert_eq!((&twice.id, twice.reused), (&once.id, true));
    assert!(twice.confirm.is_some() && twice.confirm != once.confirm);
    let first = s.start(ready(Some(Reach::Production))).await;
    assert_eq!(
        (&first.id, first.reach),
        (&once.id, Some(Reach::Production))
    );
    s.h.ctx.store.update(|st| {
        st.handoffs[0].agent.session_id = Some("s-page".into());
        st.handoffs[0].agent.state = AgentPhase::Working;
    });
    let e = create(&s.h.ctx, ready(None)).await.unwrap_err();
    assert_eq!(e.code, "AGENT_BUSY");
    // The same, asked with the same reach, is the same agent's.
    let same = s.start(ready(Some(Reach::Production))).await;
    assert_eq!((same.id, same.reused), (first.id, true));
}

#[tokio::test]
async fn raising_it_is_told_to_the_agent_and_to_whoever_listens() {
    let s = setup().await;
    let made = s.start(fix()).await;
    let before = s.sent().len();
    let out = set(&s, &made.id, Reach::Production).await.unwrap();
    assert!(out.told);
    let news = s.sent()[before]["message"].as_str().unwrap().to_string();
    assert!(news.contains("iii-cloud news: The person lets you act on production"));
    let row =
        s.h.fake
            .events
            .lock()
            .unwrap()
            .iter()
            .rfind(|e| e.kind == EventKind::Handoff)
            .cloned()
            .unwrap();
    assert_eq!(
        (row.id.as_str(), &row.record["reach"]),
        (made.id.as_str(), &json!("production"))
    );
    // The same again changes nothing for it but its count, and one that ended gets no more.
    s.stop(&made.id).await;
    let e = set(&s, &made.id, Reach::Production).await.unwrap_err();
    assert_eq!(e.code, "HANDOFF_ENDED");
    // Less is always taken.
    set(&s, &made.id, Reach::Look).await.unwrap();
}

// ------------------------------------------------------------- what it saw

#[tokio::test]
async fn it_acts_on_what_it_saw() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let mut unsaid = back_to_v1();
    unsaid.expected_serving = None;
    let e = refused(ask(&s, &chat, &id, unsaid).await);
    assert_eq!(e.code, "MOVED_ON");
    assert!(e.message.contains(V2), "{}", e.message);
    for wrong in [
        V1,
        NOTHING,
        "",
        "#42",
        "D2D2D2D2-0000-4000-8000-000000000002",
    ] {
        let mut a = back_to_v1();
        a.expected_serving = Some(wrong.into());
        assert_eq!(code(&s, &chat, &id, a).await, "MOVED_ON", "{wrong}");
    }
    let mut mute = back_to_v1();
    mute.why = Some(" \n ".into());
    assert_eq!(code(&s, &chat, &id, mute).await, "INVALID_REQUEST");
    assert!(s.handoff(&id).live.acts.is_empty());
    // Nothing serves, and it knows.
    {
        let mut c = s.cloud.lock().unwrap();
        c.deployments
            .iter_mut()
            .for_each(|d| d["current"] = json!(false));
        c.machines["current_deployment_id"] = Value::Null;
    }
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "MOVED_ON");
    let mut none = back_to_v1();
    none.expected_serving = Some(NOTHING.into());
    assert_eq!(code(&s, &chat, &id, none).await, "yes");
}

#[tokio::test]
async fn a_version_older_than_the_page_of_deployments_is_still_what_serves() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    // The list names none as current; the machines do.
    s.cloud
        .lock()
        .unwrap()
        .deployments
        .iter_mut()
        .for_each(|d| d["current"] = json!(false));
    let p = ask(&s, &chat, &id, back_to_v1()).await.unwrap();
    assert_eq!(s.handoff(&id).live.acts[0].undo.as_deref(), Some(V2));
    drop(p);
}

#[tokio::test]
async fn nothing_is_decided_from_what_iii_cloud_did_not_say() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    for down in ["everything", "deployments"] {
        s.cloud.lock().unwrap().down.insert(down);
        assert_eq!(
            code(&s, &chat, &id, back_to_v1()).await,
            "CLOUD_UNREADABLE",
            "{down}"
        );
        s.cloud.lock().unwrap().down.clear();
    }
    // It answers with another project's environment.
    let mine = s.cloud.lock().unwrap().env["project_id"].clone();
    s.cloud.lock().unwrap().env["project_id"] = json!("another");
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "CLOUD_UNREADABLE");
    s.cloud.lock().unwrap().env["project_id"] = mine;
    // The harness can't say whether the person was asked something.
    s.h.fake.on("harness::ask::list", |_| {
        Err(CloudError::new("ENGINE_CALL_FAILED", "no answer"))
    });
    assert_ne!(code(&s, &chat, &id, back_to_v1()).await, "yes");
}

#[tokio::test]
async fn an_environment_that_became_production_is_production() {
    let s = setup().await;
    let made = s
        .start(HandoffRequest {
            environment_id: Some(STAGING.into()),
            ..fix()
        })
        .await;
    assert!(!s.handoff(&made.id).env.unwrap().production);
    let chat = made.session_id.unwrap();
    // Not production: what it prepares, it may also try there.
    let p = ask(&s, &chat, &made.id, back_to_v1()).await.unwrap();
    // The person makes it production while the agent is at it.
    s.cloud.lock().unwrap().staging["production"] = json!(true);
    let e = as_agent(&chat, p.writing()).await.unwrap_err();
    assert_eq!(e.code, "PRODUCTION_IS_THE_PERSONS");
    drop(p);
    assert_eq!(
        code(&s, &chat, &made.id, back_to_v1()).await,
        "PRODUCTION_IS_THE_PERSONS"
    );
    // Also for one that may reach production: what was judged as staging is not sent to production.
    s.cloud.lock().unwrap().staging["production"] = json!(false);
    set(&s, &made.id, Reach::Production).await.unwrap();
    let p = ask(&s, &chat, &made.id, back_to_v1()).await.unwrap();
    s.cloud.lock().unwrap().staging["production"] = json!(true);
    assert_eq!(
        as_agent(&chat, p.writing()).await.unwrap_err().code,
        "MOVED_ON"
    );
}

#[tokio::test]
async fn a_deployment_is_of_the_commit_its_own_newest_check_found_ready() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let v2 = s.v2.clone();
    // No check of its own.
    assert_eq!(code(&s, &chat, &id, deploy_of(&v2)).await, "NOT_READY");
    // One the person made, for the same environment.
    let theirs = found_ready(&s, &id, &s.v1);
    s.h.ctx.store.update(|st| {
        st.checks.iter_mut().for_each(|c| c.handoff_id = None);
        st.handoffs[0].check_id = Some(theirs);
    });
    assert_eq!(code(&s, &chat, &id, deploy_of(&s.v1)).await, "NOT_READY");
    found_ready(&s, &id, &v2);
    assert_eq!(code(&s, &chat, &id, deploy_of(&s.v1)).await, "NOT_READY");
    let p = ask(&s, &chat, &id, deploy_of(&v2)).await.unwrap();
    // A newer check, of other code, while this one is on its way.
    found_ready(&s, &id, &s.wip);
    assert_eq!(
        as_agent(&chat, p.writing()).await.unwrap_err().code,
        "NOT_READY"
    );
}

// ------------------------------------------------------------- a chat that is already open

/// "Let this chat deploy", pressed on the card of a check of courier's staging.
fn this_chat(s: &Setup, chat: &str) -> HandoffRequest {
    let check = Check {
        environment_id: STAGING.into(),
        handoff_id: None,
        ..check_of(s, &s.v2)
    };
    let check_id = check.id.clone();
    s.h.ctx.store.update(|st| st.put_check_for(check, false));
    HandoffRequest {
        check_id: Some(check_id),
        mode: Some(AutoMode::Production),
        environment_id: Some(STAGING.into()),
        session_id: Some(chat.into()),
        ..request(HandoffKind::Auto)
    }
}

async fn given(s: &Setup, chat: &str) -> Res<HandoffResponse> {
    as_person(Box::pin(create(&s.h.ctx, this_chat(s, chat)))).await
}

#[tokio::test]
async fn the_chat_the_person_is_in_may_deploy_what_is_not_production() {
    let s = setup().await;
    let made = given(&s, "s-mine").await.unwrap();
    assert_eq!(made.session_id.as_deref(), Some("s-mine"));
    assert!(made.delivered && !made.reused);
    let h = s.handoff(&made.id);
    assert_eq!(h.live.reach, Some(Reach::Prepare));
    assert_eq!(h.live.chat.as_deref(), Some("s-mine"));
    // It is on the record who said it, and where.
    assert_eq!(h.live.given.len(), 1);
    // One message, into that chat, and no new one.
    let sent = s.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["session_id"], "s-mine");
    let said = sent[0]["message"].as_str().unwrap();
    assert!(said.starts_with(&made.marker), "{said}");
    assert!(said.contains("You may deploy to staging"), "{said}");
    // The brief lets it deploy, and never fill in values.
    let brief = s.brief(&made.id).await;
    assert_eq!(brief["auto"]["may_deploy"], true);
    assert_eq!(brief["auto"]["may_fill"], false);

    // The check on the card was not of this hand-off: only its own is what it deploys.
    let v2 = s.v2.clone();
    assert_eq!(
        code(&s, "s-mine", &made.id, deploy_of(&v2)).await,
        "NOT_READY"
    );
    found_ready(&s, &made.id, &v2);
    for other in ["s-before", "s-other", ""] {
        assert_eq!(
            code(&s, other, &made.id, deploy_of(&v2)).await,
            "NOT_YOUR_HANDOFF"
        );
    }
    assert_eq!(code(&s, "s-mine", &made.id, deploy_of(&v2)).await, "yes");
    // It became production meanwhile.
    s.cloud.lock().unwrap().staging["production"] = json!(true);
    assert_eq!(
        code(&s, "s-mine", &made.id, deploy_of(&v2)).await,
        "PRODUCTION_IS_THE_PERSONS"
    );
    s.cloud.lock().unwrap().staging["production"] = json!(false);
    // Stop ends it.
    s.stop(&made.id).await;
    assert_eq!(
        code(&s, "s-mine", &made.id, deploy_of(&v2)).await,
        "HANDOFF_ENDED"
    );
}

/// An agent in Claude Code calls with `iii call`, which doesn't say which chat it is from: it deploys with the whole id,
/// which only its brief has. What asks for the chat itself stays closed to it.
#[tokio::test]
async fn an_agent_in_claude_code_deploys_with_the_whole_id_and_does_nothing_else() {
    let s = setup().await;
    let made = given(&s, "s-mine").await.unwrap();
    let v2 = s.v2.clone();
    found_ready(&s, &made.id, &v2);
    let shell = async |id: &str, action: Action| {
        let call = Box::pin(may(&s.h.ctx, id, action));
        as_caller("somebodys-mac:4242", call)
            .await
            .map(|_| ())
            .map_err(|e| e.code)
    };
    let short = &made.id[..8];
    assert_eq!(
        shell(short, deploy_of(&v2)).await,
        Err("INVALID_REQUEST".into())
    );
    assert_eq!(
        shell(&made.id, back_to_v1()).await,
        Err("NOT_YOUR_HANDOFF".into())
    );
    assert_eq!(shell(&made.id, deploy_of(&v2)).await, Ok(()));
}

#[tokio::test]
async fn only_a_screen_gives_a_chat_the_power_and_never_over_production() {
    let s = setup().await;
    let ctx = &s.h.ctx;
    let r = this_chat(&s, "s-mine");
    let refused = |e: Res<HandoffResponse>| e.unwrap_err().code;
    // The agent itself, a queue, a program with another name, and nobody.
    let call = || Box::pin(create(ctx, r.clone()));
    assert_eq!(refused(as_agent("s-mine", call()).await), "PERSON_ONLY");
    assert_eq!(refused(as_caller("iii-queue", call()).await), "PERSON_ONLY");
    assert_eq!(refused(as_caller("my-tool", call()).await), "PERSON_ONLY");
    assert_eq!(refused(call().await), "PERSON_ONLY");
    let with = async |r: HandoffRequest| refused(as_person(Box::pin(create(ctx, r))).await);
    let production = HandoffRequest {
        environment_id: Some(COURIER.into()),
        ..r.clone()
    };
    assert_eq!(with(production).await, "PRODUCTION_IS_THE_PERSONS");
    for reach in [Reach::Look, Reach::Production] {
        let more = HandoffRequest {
            reach: Some(reach),
            ..r.clone()
        };
        assert_eq!(with(more).await, "INVALID_REQUEST");
    }
    let another_kind = HandoffRequest {
        kind: HandoffKind::Ready,
        ..r.clone()
    };
    assert_eq!(with(another_kind).await, "INVALID_REQUEST");
    // Placeholders are never for a chat that is already open.
    let test = HandoffRequest {
        mode: Some(AutoMode::Test),
        ..r.clone()
    };
    assert_eq!(with(test).await, "INVALID_REQUEST");
    let nobody = HandoffRequest {
        session_id: Some(" ".into()),
        ..r.clone()
    };
    assert_eq!(with(nobody).await, "INVALID_REQUEST");
    // A chat that is not there.
    s.h.fake.on("session::get", |_| Ok(json!({"meta": null})));
    assert_eq!(with(r.clone()).await, "CHAT_NOT_REACHED");
    assert!(s.sent().is_empty());
    assert!(ctx.store.read(|st| st.handoffs.is_empty()));
}

#[tokio::test]
async fn a_chat_that_did_not_get_the_message_has_no_power() {
    let s = setup().await;
    s.h.fake.on("harness::send", |_| {
        Err(CloudError::new("ENGINE_CALL_FAILED", "no answer"))
    });
    assert_eq!(
        given(&s, "s-mine").await.unwrap_err().code,
        "CHAT_NOT_REACHED"
    );
    assert!(s.h.ctx.store.read(|st| st.handoffs.is_empty()));
}

#[tokio::test]
async fn a_chat_never_takes_the_place_of_another_agent_at_work() {
    let s = setup().await;
    let made = given(&s, "s-mine").await.unwrap();
    // Pressed twice: the same one, and nothing more is said.
    let again = given(&s, "s-mine").await.unwrap();
    assert_eq!((again.id, again.reused), (made.id.clone(), true));
    assert_eq!(s.sent().len(), 1);
    // In another chat, while this one is at it.
    assert_eq!(given(&s, "s-two").await.unwrap_err().code, "AGENT_BUSY");
    assert_eq!(s.sent().len(), 1);
    // Two presses at once, in two chats: one has it.
    s.stop(&made.id).await;
    let (a, b) = tokio::join!(given(&s, "s-two"), given(&s, "s-three"));
    let won = [&a, &b].iter().filter(|r| r.is_ok()).count();
    assert_eq!(won, 1);
    // What the first one had is over.
    found_ready(&s, a.or(b).unwrap().id.as_str(), &s.v2);
    let old = code(&s, "s-mine", &made.id, deploy_of(&s.v2)).await;
    assert_eq!(old, "INVALID_REQUEST");
}

/// "Until this work is done": what the chat goes on with after that is other work, and takes another press.
#[tokio::test]
async fn once_its_work_is_done_the_chat_has_no_power_whatever_wakes_it() {
    let s = setup().await;
    let ctx = &s.h.ctx;
    let v2 = s.v2.clone();
    let made = given(&s, "s-mine").await.unwrap();
    found_ready(&s, &made.id, &v2);
    assert_eq!(code(&s, "s-mine", &made.id, deploy_of(&v2)).await, "yes");
    let over = async || {
        let status = iii_cloud::status::status(ctx, StatusRequest::default());
        let agents = status.await.unwrap().agents;
        agents.iter().any(|a| a.power_over)
    };
    assert!(!over().await);
    // Its work is done, and later its chat is at something else.
    ctx.store.update(|st| {
        st.handoffs[0].live.finished = true;
        st.handoffs[0].agent.state = AgentPhase::Working;
    });
    assert_eq!(
        code(&s, "s-mine", &made.id, deploy_of(&v2)).await,
        "HANDOFF_ENDED"
    );
    assert_eq!(s.brief(&made.id).await["auto"]["may_deploy"], false);
    assert!(over().await);
    // Another chat waits for this one, and so does the page's own start.
    assert_eq!(given(&s, "s-two").await.unwrap_err().code, "AGENT_BUSY");
    let page = HandoffRequest {
        session_id: None,
        ..this_chat(&s, "s-mine")
    };
    let page = as_person(Box::pin(create(ctx, page))).await;
    assert_eq!(page.unwrap_err().code, "AGENT_BUSY");
    // Pressed again in this chat: another piece of work, with its own power.
    let again = given(&s, "s-mine").await.unwrap();
    assert!(!again.reused && again.id != made.id);
    found_ready(&s, &again.id, &v2);
    assert_eq!(code(&s, "s-mine", &again.id, deploy_of(&v2)).await, "yes");
    assert!(!over().await);
}

/// The page starts something else while the press is on its way: it waits, and never takes its place.
#[tokio::test]
async fn a_start_from_the_page_waits_for_the_one_on_its_way() {
    let s = setup().await;
    let ctx = &s.h.ctx;
    let press = this_chat(&s, "s-mine");
    let ready = HandoffRequest {
        kind: HandoffKind::Ready,
        mode: None,
        session_id: None,
        ..press.clone()
    };
    let later = async {
        while ctx.starting.try_lock().is_ok() {
            tokio::task::yield_now().await;
        }
        as_person(Box::pin(create(ctx, ready))).await
    };
    let (chat, page) = tokio::join!(as_person(Box::pin(create(ctx, press))), later);
    let (chat, page) = (chat.unwrap(), page.unwrap());
    assert_eq!(page.id, chat.id, "it joined the one that was there");
    assert_eq!(s.handoff(&chat.id).live.chat.as_deref(), Some("s-mine"));
}

// ------------------------------------------------------------- one at a time, and not for ever

#[tokio::test]
async fn one_thing_at_a_time_whoever_asks() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let (a, b) = tokio::join!(
        ask(&s, &chat, &id, back_to_v1()),
        ask(&s, &chat, &id, back_to_v1())
    );
    let codes: Vec<&str> = [&a, &b]
        .iter()
        .filter_map(|r| r.as_ref().err().map(|e| e.code.as_str()))
        .collect();
    assert_eq!(codes, ["DEPLOY_BUSY"]);
    // The person's own deploy waits for it too.
    let e = iii_cloud::deploy::deploy(
        &s.h.ctx,
        DeployRequest {
            handoff_id: Some(id.clone()),
            check_id: "any".into(),
            pr: None,
            deployment_id: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "DEPLOY_BUSY");
    drop((a, b));
    // And what iii cloud is making is waited for, or cancelled.
    s.cloud.lock().unwrap().made("push", "abc1234");
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "DEPLOY_BUSY");
    let mut cancel = back_to_v1();
    cancel.act = Act::Cancel;
    assert_eq!(code(&s, &chat, &id, cancel).await, "yes");
}

/// Sent, and nobody heard back.
async fn lose_one(s: &Setup, chat: &str, id: &str, action: Action) {
    let p = ask(s, chat, id, action).await.unwrap();
    as_agent(chat, p.writing()).await.unwrap();
}

#[tokio::test]
async fn after_three_deployments_to_production_it_asks_and_can_still_go_back() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let v2 = s.v2.clone();
    found_ready(&s, &id, &v2);
    // What was not sent is not one of them.
    for _ in 0..4 {
        drop(ask(&s, &chat, &id, deploy_of(&v2)).await.unwrap());
    }
    let mut retry = deploy_of(&v2);
    retry.act = Act::Retry;
    for a in [deploy_of(&v2), retry, deploy_of(&v2)] {
        lose_one(&s, &chat, &id, a).await;
    }
    let e = refused(ask(&s, &chat, &id, deploy_of(&v2)).await);
    assert_eq!(e.code, "ASK_THE_PERSON");
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "yes");
    // The person says it again: that is their answer.
    set(&s, &id, Reach::Production).await.unwrap();
    assert_eq!(code(&s, &chat, &id, deploy_of(&v2)).await, "yes");
}

#[tokio::test]
async fn it_does_not_go_on_for_ever() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let restart = Action {
        act: Act::Restart,
        target: "web".into(),
        ..back_to_v1()
    };
    let mut done = 0;
    let last = loop {
        match ask(&s, &chat, &id, restart.clone()).await {
            Ok(p) => drop(p.ended(Ok(None))),
            Err(e) => break e,
        }
        done += 1;
        assert!(done < 100);
    };
    assert_eq!((last.code.as_str(), done), ("ASK_THE_PERSON", 40));
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "yes");
}

// ------------------------------------------------------------- the person's hand on it

#[tokio::test]
async fn a_stop_ends_what_was_not_sent() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let p = ask(&s, &chat, &id, back_to_v1()).await.unwrap();
    stop(&s.h.ctx, HandoffStopRequest { id: id.clone() })
        .await
        .unwrap();
    let e = as_agent(&chat, p.writing()).await.unwrap_err();
    assert_eq!(e.code, "HANDOFF_ENDED");
    p.ended(Err(&e));
    let act = s.handoff(&id).live.acts[0].clone();
    assert_eq!(act.outcome, ActOutcome::NotSent);
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "HANDOFF_ENDED");
}

#[tokio::test]
async fn a_stop_the_harness_did_not_take_still_ends_its_power() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    s.chats.lock().unwrap().stop_fails = true;
    assert!(
        stop(&s.h.ctx, HandoffStopRequest { id: id.clone() })
            .await
            .is_err()
    );
    // Its turn goes on, and the page says so.
    assert_ne!(s.handoff(&id).agent.state, AgentPhase::Stopped);
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "HANDOFF_ENDED");
}

#[tokio::test]
async fn less_reach_ends_what_was_being_prepared() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    for (to, code) in [
        (Reach::Prepare, "PRODUCTION_IS_THE_PERSONS"),
        (Reach::Look, "NOT_AUTHORIZED"),
    ] {
        set(&s, &id, Reach::Production).await.unwrap();
        let p = ask(&s, &chat, &id, back_to_v1()).await.unwrap();
        set(&s, &id, to).await.unwrap();
        assert_eq!(as_agent(&chat, p.writing()).await.unwrap_err().code, code);
    }
}

#[tokio::test]
async fn it_waits_while_a_question_is_open_either_way() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    // Its own, to the person.
    s.chats.lock().unwrap().question = Some("Go back to #41?".into());
    let e = refused(ask(&s, &chat, &id, back_to_v1()).await);
    assert_eq!(e.code, "NOT_AUTHORIZED");
    assert!(e.message.contains("not answered"), "{}", e.message);
    s.chats.lock().unwrap().question = None;
    // The person's, to it.
    let say = |text: &str| AgentSendRequest {
        text: text.into(),
        handoff_id: Some(id.clone()),
        intent: None,
        context: None,
        environment_id: Some(COURIER.into()),
    };
    send(&s.h.ctx, say("Are you sure?")).await.unwrap();
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "NOT_AUTHORIZED");
    send(&s.h.ctx, say("Go ahead")).await.unwrap();
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "yes");
}

#[tokio::test]
async fn what_serves_changed_right_before_the_write() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let p = ask(&s, &chat, &id, back_to_v1()).await.unwrap();
    // Leo rolled it back in the console meanwhile.
    s.cloud.lock().unwrap().serve(V1);
    let e = as_agent(&chat, p.writing()).await.unwrap_err();
    assert_eq!(e.code, "MOVED_ON");
    assert!(e.message.contains("#41"), "{}", e.message);
}

// ------------------------------------------------------------- told as it is

#[tokio::test]
async fn what_became_of_it_is_kept_as_it_is_known() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let outcome = |s: &Setup| s.handoff(&id).live.acts.last().unwrap().clone();
    // The call was cut before anything was sent, and after.
    drop(ask(&s, &chat, &id, back_to_v1()).await.unwrap());
    assert_eq!(outcome(&s).outcome, ActOutcome::NotSent);
    lose_one(&s, &chat, &id, back_to_v1()).await;
    assert_eq!(outcome(&s).outcome, ActOutcome::Unknown);
    // The answer said no.
    let p = ask(&s, &chat, &id, back_to_v1()).await.unwrap();
    as_agent(&chat, p.writing()).await.unwrap();
    p.refused();
    p.ended(Err(&CloudError::new(
        "FORBIDDEN",
        "Your role can't do that.",
    )));
    let a = outcome(&s);
    assert_eq!(
        (a.outcome, a.note.as_deref(), a.undo.as_deref()),
        // It changed nothing: going "back" from it would take back somebody else's version.
        (ActOutcome::NotSent, Some("Your role can't do that."), None)
    );
    // Half of it happened.
    let p = ask(&s, &chat, &id, back_to_v1()).await.unwrap();
    as_agent(&chat, p.writing()).await.unwrap();
    p.landed("Pull request #3 is merged into main.");
    p.refused();
    p.ended(Err(&CloudError::new(
        "HANDOFF_ENDED",
        "This hand-off has ended.",
    )));
    let a = outcome(&s);
    assert_eq!(a.outcome, ActOutcome::Sent);
    assert!(
        a.note
            .unwrap()
            .starts_with("Pull request #3 is merged into main.")
    );
}

#[tokio::test]
async fn a_restart_in_the_middle_is_said_and_still_counts() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let v2 = s.v2.clone();
    found_ready(&s, &id, &v2);
    for _ in 0..3 {
        let p = ask(&s, &chat, &id, deploy_of(&v2)).await.unwrap();
        as_agent(&chat, p.writing()).await.unwrap();
        // The process is gone: nothing of the permit runs. What is on disk says it was being sent.
        s.h.ctx.store.update(|st| {
            let a = st.handoffs[0].live.acts.last_mut().unwrap();
            a.id = format!("{}-gone", a.id);
        });
        drop(p);
    }
    recover(&s.h.ctx);
    let acts = s.handoff(&id).live.acts;
    assert!(acts.iter().all(|a| a.outcome == ActOutcome::Unknown));
    assert!(acts[0].note.as_deref().unwrap().contains("stopped while"));
    assert_eq!(code(&s, &chat, &id, deploy_of(&v2)).await, "ASK_THE_PERSON");
    // Its reach, its chat and its acts are on disk: a new worker decides the same.
    let kept = serde_json::to_string(&s.handoff(&id)).unwrap();
    let back: Handoff = serde_json::from_str(&kept).unwrap();
    assert_eq!(back, s.handoff(&id));
}

#[tokio::test]
async fn what_it_says_is_kept_without_a_secret_and_on_one_line() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let mut a = back_to_v1();
    a.why = Some(format!(
        "The key {SECRET}\nbroke\u{7} it. {}",
        "x".repeat(900)
    ));
    drop(ask(&s, &chat, &id, a).await.unwrap());
    let why = s.handoff(&id).live.acts[0].why.clone();
    assert!(!why.contains(SECRET) && !why.contains('\n') && !why.contains('\u{7}'));
    assert!(why.len() <= 260, "{}", why.len());
}

#[tokio::test]
async fn a_copy_on_another_branch_is_not_its_own() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let ws = s.handoff(&id).workspace_path;
    git(std::path::Path::new(&ws), &["checkout", "-qb", "elsewhere"]);
    assert_eq!(code(&s, &chat, &id, back_to_v1()).await, "WRONG_WORKTREE");
}
