//! A live fix about a moment (`environment_id` and `moment`: the app's) and the fixes that iii cloud and the machines page
//! begin (`target`), in one environment at once. Neither stops, joins, replaces, counts or stands for the other.

mod support;

use iii_cloud::minichat::send;
use iii_cloud::power::Reach;
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::fixes::*;
use support::live::*;

async fn fix_of(s: &Setup, id: &str) -> Option<FixStatus> {
    let all = iii_cloud::fix::list(&s.h.ctx).await;
    all.into_iter().find(|f| f.handoff_id == id)
}

async fn rows(s: &Setup) -> Vec<iii_cloud::history::HandoffRow> {
    let all = HandoffsRequest::default();
    as_person(iii_cloud::history::handoffs(&s.h.ctx, all))
        .await
        .unwrap()
        .handoffs
}

#[tokio::test]
async fn a_live_fix_begins_beside_a_fix_at_work_and_leaves_it_alone() {
    let s = world().await;
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();
    let was = s.handoff(&ours.id);
    let live = s.start(fix()).await;

    assert!(!live.reused);
    assert_ne!(live.id, ours.id);
    assert_ne!(live.session_id, ours.session_id);
    assert_eq!(here(&s), [ours.id.clone(), live.id.clone()]);
    assert_eq!(s.calls("harness::stop"), Vec::<Value>::new());
    let now = s.handoff(&ours.id);
    assert_eq!(
        (&now.workspace_path, &now.branch, &now.deployment_id),
        (&was.workspace_path, &was.branch, &was.deployment_id)
    );
    assert_ne!(now.agent.state, AgentPhase::Stopped);
    let beside = s.handoff(&live.id);
    assert_ne!(beside.workspace_path, now.workspace_path);
    assert_ne!(beside.branch, now.branch);
    // Pressed again, each is itself.
    assert_eq!(s.start(fix()).await.id, live.id);
    let again = asked(&s, in_line(&s, FAILED)).await.unwrap();
    assert_eq!((again.id, again.reused), (ours.id, true));
    assert_eq!(here(&s).len(), 2);
}

#[tokio::test]
async fn a_fix_begins_beside_a_live_fix_and_leaves_it_alone() {
    let s = world().await;
    let live = s.start(fix()).await;
    let sent = s.sent().len();
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();

    assert!(!ours.reused && !ours.waits);
    assert_eq!(here(&s), [live.id.clone(), ours.id.clone()]);
    assert_eq!(s.calls("harness::stop"), Vec::<Value>::new());
    // It has a chat of its own: nothing went into the live fix's.
    let new = &s.sent()[sent..];
    assert!(
        new.iter()
            .all(|m| m.get("session_id").is_none_or(Value::is_null)),
        "{new:?}"
    );
    assert_ne!(ours.session_id, live.session_id);
    // The live fix is still the one its person started, and may be stopped alone.
    s.stop(&live.id).await;
    assert_eq!(s.handoff(&live.id).agent.state, AgentPhase::Stopped);
    assert_ne!(s.handoff(&ours.id).agent.state, AgentPhase::Stopped);
}

/// The line waits for its own agent, never for the live fix.
#[tokio::test]
async fn the_line_does_not_count_the_live_fix() {
    let s = world().await;
    let first = asked(&s, in_line(&s, FAILED)).await.unwrap();
    let live = s.start(fix()).await;
    let second = asked(&s, in_line(&s, FAILED_TOO)).await.unwrap();
    assert!(second.waits);
    assert_eq!(
        second.waits_for.map(|w| w.handoff_id),
        Some(first.id.clone())
    );
    let queue = |s: &Setup| s.h.ctx.store.read(|s| s.fix_queue.len());
    assert_eq!(queue(&s), 1);
    // The live fix ends: it is not its turn.
    is(&s, &live.id, |h| h.agent.state = AgentPhase::Done);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(queue(&s), 1);
    // The first of the line ends: it is, with the live fix still there.
    is(&s, &live.id, |h| h.agent.state = AgentPhase::Working);
    s.stop(&first.id).await;
    for _ in 0..200 {
        if queue(&s) == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(here(&s), [live.id, second.id]);
}

#[tokio::test]
async fn a_ready_fix_and_one_that_asks_outlive_a_live_fix() {
    let s = world().await;
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();
    is_ready(&s, &ours.id).await;
    assert_eq!(fix_of(&s, &ours.id).await.unwrap().state, FixState::Ready);
    s.start(fix()).await;
    let ready = fix_of(&s, &ours.id).await.expect("the ready fix");
    assert_eq!(ready.state, FixState::Ready);
    assert!(ready.check_id.is_some(), "its press is there");

    let s = world().await;
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();
    nobody_reads_the_chats(&s).await;
    is(&s, &ours.id, |h| {
        h.agent.state = AgentPhase::WaitingForYou;
        h.agent.question = Some("Drop the table?".into());
    });
    s.start(fix()).await;
    let asks = s.handoff(&ours.id);
    assert_eq!(asks.agent.question.as_deref(), Some("Drop the table?"));
    assert_eq!(asks.agent.state, AgentPhase::WaitingForYou);
}

/// What was changed for its moment is live: it is looked at for as long as it takes, whatever begins in the line.
#[tokio::test]
async fn a_live_fix_that_is_watched_is_still_there_after_a_fix_begins() {
    let s = world().await;
    let live = s.start(fix()).await;
    is(&s, &live.id, |h| h.agent.state = AgentPhase::Done);
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();
    assert_eq!(here(&s), [live.id.clone(), ours.id.clone()]);
    let past = s.h.ctx.store.read(|s| s.past_handoffs.len());
    assert_eq!(past, 0);
}

#[tokio::test]
async fn a_deploy_fix_without_a_target_never_takes_the_chat_of_another_failure() {
    let s = world().await;
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();
    is(&s, &ours.id, |h| h.agent.state = AgentPhase::Working);
    let sent = s.sent().len();
    let other = asked(&s, of_the_app(FAILED_TOO)).await.unwrap_err();
    assert_eq!(other.code, "AGENT_BUSY");
    assert_eq!(s.sent().len(), sent, "nothing went into its chat");
    assert_eq!(s.handoff(&ours.id).deployment_id.as_deref(), Some(FAILED));
    // The same failure is the same fix, at work and ready.
    let same = asked(&s, of_the_app(FAILED)).await.unwrap();
    assert_eq!((&same.id, same.reused), (&ours.id, true));
    is_ready(&s, &ours.id).await;
    let same = asked(&s, of_the_app(FAILED)).await.unwrap();
    assert_eq!((&same.id, same.reused), (&ours.id, true));
    assert_eq!(here(&s), [ours.id]);
}

/// `iii-cloud::handoffs` has every one: at work, ready while another works, and the ones another took the place of.
#[tokio::test]
async fn every_fix_is_in_the_list_by_its_name() {
    let s = world().await;
    let first = asked(&s, in_line(&s, FAILED)).await.unwrap();
    is_ready(&s, &first.id).await;
    let second = asked(&s, in_line(&s, FAILED_TOO)).await.unwrap();
    assert!(!second.waits);
    let live = s.start(fix()).await;
    let kept = s.h.ctx.store.read(|s| s.ready_fixes.len());
    assert_eq!(kept, 1);
    let all = rows(&s).await;
    let of = |id: &str| {
        let mut of = all.iter().filter(|r| r.id == id);
        let row = of
            .next()
            .unwrap_or_else(|| panic!("{id} is not in {all:#?}"));
        assert!(of.next().is_none(), "{id} twice");
        row
    };
    for (id, title) in [
        (&first.id, "Fix #43 · production"),
        (&second.id, "Fix #44 · production"),
    ] {
        let row = of(id);
        assert_eq!(row.title, title);
        assert_eq!(row.project.as_deref(), Some("courier"));
        assert_eq!(row.repository.as_deref(), Some("acme/courier"));
        assert_eq!(row.cloud_project_id.as_deref(), Some(COURIER_PROJECT));
    }
    assert_eq!(
        of(&first.id).changed.as_ref().map(|c| c.file_count),
        Some(1)
    );
    assert!(of(&live.id).open);

    // One that ended with nothing to deploy leaves its row when the next one begins.
    s.stop(&second.id).await;
    let third = asked(&s, in_line(&s, FAILED_TOO)).await.unwrap();
    assert_ne!(third.id, second.id);
    let past = s.h.ctx.store.read(|s| s.past_handoffs.clone());
    let ids: Vec<&str> = past.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, [second.id.as_str()]);
    assert_eq!(past[0].title, "Fix #44 · production");
    assert_eq!(rows(&s).await.len(), 4);
}

/// The person's words go to the agent whose chat they wrote in.
#[tokio::test]
async fn words_go_to_the_hand_off_the_page_names() {
    let s = world().await;
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();
    let live = s.start(fix()).await;
    for made in [&ours, &live] {
        let words = AgentSendRequest {
            text: "What did you find?".into(),
            handoff_id: Some(made.id.clone()),
            intent: None,
            context: None,
            environment_id: Some(COURIER.into()),
        };
        let sent = send(&s.h.ctx, words).await.unwrap();
        assert_eq!(Some(sent.session_id), made.session_id);
    }
}

/// A screen that shows one agent for the environment shows the one that needs somebody, or that works.
#[tokio::test]
async fn an_environment_shows_the_one_at_work_or_that_asks() {
    let s = world().await;
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();
    let live = s.start(fix()).await;
    let shown = || {
        s.h.ctx
            .store
            .read(|s| s.shown(COURIER).map(|h| h.id.clone()))
    };
    assert_eq!(shown(), Some(ours.id.clone()));
    is_ready(&s, &ours.id).await;
    assert_eq!(shown(), Some(live.id.clone()));
    is(&s, &live.id, |h| h.agent.state = AgentPhase::Stopped);
    // Neither works: the newest.
    assert_eq!(shown(), Some(live.id));
}

/// Its agent gets a pull request ready and the person presses "Deploy the fix": no screen gives it production.
#[tokio::test]
async fn a_fix_with_a_target_is_never_given_production() {
    let s = world().await;
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();
    let live = s.start(fix()).await;

    let refused = as_person(says(&s.h.ctx, to(&ours.id, Reach::Production))).await;
    let error = refused.unwrap_err();
    assert_eq!(error.code, "CHAT_CANT_ACT");
    assert!(
        error
            .message
            .contains("goes live when you press \"Deploy the fix\""),
        "{}",
        error.message
    );
    let now = s.handoff(&ours.id);
    assert_eq!(
        (now.live.reach, now.live.given.is_empty(), now.fix.is_some()),
        (None, true, true)
    );
    // The app's button on that failure, with production: the fix that is there, as far as it goes.
    let pressed = HandoffRequest {
        environment_id: Some(COURIER.into()),
        reach: Some(Reach::Production),
        ..of_the_app(FAILED)
    };
    let there = asked(&s, pressed).await.unwrap();
    assert_eq!((&there.id, there.reused), (&ours.id, true));
    assert_eq!((there.reach, there.confirm), (None, None));
    let note = there.reach_note.unwrap();
    assert!(note.contains("Deploy the fix"), "{note}");
    assert_eq!(s.handoff(&ours.id).live.reach, None);

    // The live fix beside it takes it, as it always did.
    let given = as_person(says(&s.h.ctx, to(&live.id, Reach::Production))).await;
    assert_eq!(given.unwrap().reach, Reach::Production);
}

/// The person has it only look, and go on: it deploys nothing by itself after that either.
#[tokio::test]
async fn a_fix_with_a_target_is_paused_and_goes_on_as_it_was() {
    let s = world().await;
    nobody_reads_the_chats(&s).await;
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();
    let id = &ours.id;
    is(&s, id, |h| {
        h.agent.intent = Intent::Fix;
        h.agent.state = AgentPhase::Working;
        h.fix.as_mut().unwrap().study = None;
    });
    let before = s.sent().len();
    let says_so = |reach| as_person(says(&s.h.ctx, to(id, reach)));
    says_so(Reach::Look).await.unwrap();
    let paused = s.handoff(id);
    assert_eq!(
        (paused.live.reach, paused.agent.intent),
        (Some(Reach::Look), Intent::Investigate)
    );

    assert_eq!(says_so(Reach::Prepare).await.unwrap().reach, Reach::Prepare);
    let on = s.handoff(id);
    assert_eq!((on.live.reach, on.agent.intent), (None, Intent::Fix));
    let told: Vec<String> = s.sent()[before..]
        .iter()
        .map(|m| m["message"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[0].contains("nothing else"), "{}", told[0]);
    assert!(
        told[1].contains("Deploy the fix") && !told[1].contains("deploy what is not production"),
        "{}",
        told[1]
    );

    // Its chat is the one the worker opened: no page names another.
    let another = HandoffBindRequest {
        handoff_id: id.clone(),
        session_id: "another-chat".into(),
    };
    let bound = as_person(iii_cloud::handoff::bind(&s.h.ctx, another)).await;
    assert_eq!(bound.unwrap_err().code, "ALREADY_BOUND");
    assert_eq!(s.handoff(id).agent.session_id, ours.session_id);
}

/// Told to only look before it said what it found, it does not begin to change things when it says it.
#[tokio::test]
async fn a_fix_told_to_only_look_waits_with_what_it_found() {
    let s = world().await;
    let ours = asked(&s, in_line(&s, FAILED)).await.unwrap();
    let id = &ours.id;
    let before = s.sent().len();
    as_person(says(&s.h.ctx, to(id, Reach::Look)))
        .await
        .unwrap();
    let turn = s.handoff(id).fix.unwrap().study.unwrap().turn_id;
    s.h.fake.on("harness::status", move |_| {
        Ok(json!({"status": "completed", "turn_id": turn, "result": {
            "cause": "The script is gone.", "cause_found": true, "plan": "Point it at the new one.", "risks": [],
        }}))
    });
    s.chats.lock().unwrap().status = "done".into();
    let found = || s.handoff(id).fix.unwrap().cause_found == Some(true);
    for _ in 0..200 {
        if found() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(found(), "{:?}", s.handoff(id).agent);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(s.sent().len(), before);
    assert_ne!(s.handoff(id).agent.intent, Intent::Fix);

    as_person(says(&s.h.ctx, to(id, Reach::Prepare)))
        .await
        .unwrap();
    for _ in 0..200 {
        if s.handoff(id).agent.intent == Intent::Fix {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let now = s.handoff(id);
    assert_eq!((now.agent.intent, now.live.reach), (Intent::Fix, None));
    let sent = &s.sent()[before..];
    assert_eq!(sent.len(), 1, "{sent:?}");
    let message = sent[0]["message"].as_str().unwrap();
    assert!(message.contains("Go on with your plan"));
    assert!(message.contains("what you changed"));
    // The last words of an agent that found no risk said so, in the words of this very order (R7).
    let last = message.split("Your last words").nth(1).unwrap();
    assert!(last.contains("If you found none, leave risks out of it altogether"));
    for echoed in [
        "gave orders",
        "secret",
        "deleted",
        "nothing in what you read",
    ] {
        assert!(!last.contains(echoed), "{echoed}: {last}");
    }
}
