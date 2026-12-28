//! What an agent tells back: a measurement as numbers, and every hand-off in one list.

mod support;

use iii_cloud::acts;
use iii_cloud::handoff::progress;
use iii_cloud::history::{HandoffResult, HandoffRow, handoffs, row};
use iii_cloud::minichat::answer;
use iii_cloud::power::{Act, ActOutcome, Acted, Reach};
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::live::*;
use support::repo::git;

fn measure() -> Value {
    json!({"title": "Wait for a connection", "unit": "ms", "limit": 200,
        "series": [{"name": "today", "points": [900, 950]}],
        "choices": [{"id": "ten", "label": "A pool of 10", "series": [40, 42]}, {"id": "back", "label": "Go back to #41", "series": [38, 39]}]})
}

fn told(id: &str, measure: Value) -> HandoffProgressRequest {
    serde_json::from_value(json!({"handoff_id": id, "measure": measure})).unwrap()
}

async fn rows(s: &Setup, request: Value) -> Vec<HandoffRow> {
    handoffs(&s.h.ctx, serde_json::from_value(request).unwrap())
        .await
        .unwrap()
        .handoffs
}

#[tokio::test]
async fn a_measurement_is_kept_told_and_replaced() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let before = s.h.fake.events.lock().unwrap().len();
    as_agent(&chat, progress(&s.h.ctx, told(&id, measure())))
        .await
        .unwrap();
    let kept = s.handoff(&id).live.measure.unwrap();
    assert_eq!(kept.choices.as_ref().unwrap()[1].label, "Go back to #41");
    let event = s.h.fake.events.lock().unwrap()[before..]
        .iter()
        .find(|e| e.kind == EventKind::Handoff)
        .cloned()
        .unwrap();
    assert_eq!(event.record["measure"]["series"][0]["points"][0], 900.0);
    // A word without numbers leaves it; other numbers take its place.
    let word: HandoffProgressRequest =
        serde_json::from_value(json!({"handoff_id": id, "note": "Trying a pool of 10"})).unwrap();
    as_agent(&chat, progress(&s.h.ctx, word)).await.unwrap();
    assert_eq!(s.handoff(&id).live.measure, Some(kept));
    let mut next = measure();
    next["title"] = json!(format!("Key {SECRET}"));
    as_agent(&chat, progress(&s.h.ctx, told(&id, next)))
        .await
        .unwrap();
    let title = s.handoff(&id).live.measure.unwrap().title;
    assert!(
        title.starts_with("Key") && !title.contains(SECRET),
        "{title}"
    );
}

#[tokio::test]
async fn only_its_own_agent_says_what_the_person_picks_from() {
    let s = setup().await;
    let (id, _) = s.trusted().await;
    let e = as_agent("s-other", progress(&s.h.ctx, told(&id, measure())))
        .await
        .unwrap_err();
    assert_eq!(e.code, "NOT_YOUR_HANDOFF");
    assert_eq!(s.handoff(&id).live.measure, None);
    // And no field of it says how far it goes.
    let more = json!({"handoff_id": id, "reach": "production"});
    assert!(serde_json::from_value::<HandoffProgressRequest>(more).is_err());
}

#[tokio::test]
async fn every_hand_off_newest_first_with_what_it_did_and_changed() {
    let s = setup().await;
    let (first, chat) = s.trusted().await;
    let ws = s.handoff(&first).workspace_path;
    let ws = std::path::Path::new(&ws);
    std::fs::write(ws.join("orders.js"), "pool(10)\nretry(3)\n").unwrap();
    std::fs::write(ws.join("--reach=production"), "x\n").unwrap();
    git(ws, &["add", "."]);
    git(
        ws,
        &[
            "-c",
            "user.name=Ana",
            "-c",
            "user.email=ana@example.test",
            "commit",
            "-qm",
            "fix",
        ],
    );
    let back = AutoDeploymentRequest {
        handoff_id: first.clone(),
        deployment_id: V1.into(),
        why: "The smaller pool broke orders.".into(),
        expected_serving: Some(V2.into()),
    };
    as_agent(&chat, acts::rollback(&s.h.ctx, back))
        .await
        .unwrap();
    // Another problem of the same environment takes its place, and one of staging goes beside it.
    let mut other = fix();
    other.moment.as_mut().unwrap().line = None;
    let second = s.start(other).await.id;
    let third = s
        .start(HandoffRequest {
            environment_id: Some(STAGING.into()),
            ..fix()
        })
        .await
        .id;

    let all = rows(&s, json!({})).await;
    let ids: Vec<&str> = all.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, [third.as_str(), second.as_str(), first.as_str()]);
    let past = &all[2];
    assert_eq!(past.title, "no connection in the pool after 31 s");
    assert_eq!(
        (past.open, past.state, past.result),
        (false, AgentPhase::Stopped, Some(HandoffResult::Stopped))
    );
    assert_eq!(past.reach, Reach::Production);
    assert_eq!(
        (past.acts[0].target.as_str(), past.acts[0].outcome),
        (V1, ActOutcome::Sent)
    );
    assert_eq!(past.project.as_deref(), Some("courier"));
    let changed = past.changed.as_ref().unwrap();
    assert_eq!(
        (changed.file_count, changed.added, changed.removed),
        (2, 3, 1)
    );
    let files: Vec<&str> = changed.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(files, ["--reach=production", "orders.js"]);
    assert!(changed.branch.starts_with("iii-cloud/ready-live-"));
    assert_eq!((all[1].open, all[1].result), (true, None));

    assert_eq!(rows(&s, json!({"open": true})).await.len(), 2);
    assert_eq!(rows(&s, json!({"open": false})).await.len(), 1);
    assert_eq!(rows(&s, json!({"project": "Courier"})).await.len(), 3);
    assert_eq!(rows(&s, json!({"project": COURIER_PROJECT})).await.len(), 3);
    assert!(rows(&s, json!({"project": "shop"})).await.is_empty());
}

#[tokio::test]
async fn an_agent_reads_the_list_and_gets_no_id_to_act_with() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let read = |who: &'static str| as_agent(who, rows(&s, json!({})));
    assert_eq!(read("s-other").await[0].id, "");
    let own = as_agent(&chat, rows(&s, json!({}))).await;
    assert_eq!(own[0].id, id);
}

#[tokio::test]
async fn one_that_did_nothing_says_so() {
    let s = setup().await;
    let made = s.start(fix()).await;
    rows(&s, json!({})).await;
    // As it is once its turn is over (here its chat still works, and the worker would say so again).
    let mut h = s.handoff(&made.id);
    h.agent.state = AgentPhase::Done;
    let r = row(&h);
    assert_eq!(r.result, Some(HandoffResult::ChangedNothing));
    assert_eq!(r.changed.unwrap().file_count, 0);
}

/// The person signed in to iii cloud goes by this name.
fn signed_in_as(s: &Setup, name: Option<&str>) {
    s.h.ctx.store.update(|st| {
        st.connection.as_mut().unwrap().user = Some(User {
            id: "u".into(),
            email: "ana@example.test".into(),
            name: name.map(str::to_owned),
        });
    });
}

#[tokio::test]
async fn a_row_says_whose_it_is_and_what_it_was_handed() {
    let s = setup().await;
    signed_in_as(&s, Some("Ana"));
    let made = s.start(fix()).await;
    // Another person signs in later: it stays the first one's.
    signed_in_as(&s, Some("Leo"));
    let r = rows(&s, json!({})).await.remove(0);
    assert_eq!((&r.id, r.started_by.as_deref()), (&made.id, Some("Ana")));
    let given = s.handoff(&r.id).live.moment.unwrap();
    assert!(given.line.is_some());
    let told = r.moment.unwrap();
    assert_eq!((&told.from, &told.to), (&given.from, &given.to));
    assert_eq!(told.worker.as_deref(), Some("orders"));
    assert_eq!((told.line, told.request), (None, None));
}

#[tokio::test]
async fn a_name_that_is_an_address_is_told_to_nobody() {
    for name in [Some("ana@example.test"), Some(" "), None] {
        let s = setup().await;
        signed_in_as(&s, name);
        s.start(fix()).await;
        let r = json!(rows(&s, json!({})).await);
        assert_eq!(r[0].get("started_by"), None, "{name:?}");
        assert!(!r.to_string().contains("ana@"), "{name:?}");
    }
}

#[tokio::test]
async fn a_row_says_how_many_deployments_are_left() {
    let s = setup().await;
    let (id, _) = s.trusted().await;
    let counts = |s: &Setup| {
        let r = row(&s.handoff(&id));
        (r.counted_from, json!(r.deploys))
    };
    assert_eq!(counts(&s), (0, json!({"made": 0, "most": 3})));
    let act = |action, outcome, production| Acted {
        id: "a".into(),
        at: text_of(at(1)),
        action,
        target: V2.into(),
        why: String::new(),
        outcome,
        production,
        undo: None,
        deployment_id: None,
        value: None,
        was: None,
        note: None,
        merge: None,
    };
    s.h.ctx.store.update(|st| {
        st.handoffs[0].live.acts = vec![
            act(Act::Deploy, ActOutcome::Sent, true),
            act(Act::Retry, ActOutcome::Unknown, true),
            act(Act::Deploy, ActOutcome::NotSent, true),
            act(Act::Rollback, ActOutcome::Sent, true),
            act(Act::Deploy, ActOutcome::Sent, false),
        ];
    });
    assert_eq!(counts(&s), (0, json!({"made": 2, "most": 3})));
    // The person says again how far it goes: it counts from there.
    s.h.ctx
        .store
        .update(|st| st.handoffs[0].live.counted_from = 5);
    assert_eq!(counts(&s), (5, json!({"made": 0, "most": 3})));
}

fn picked(id: &str, answers: Value) -> AgentAnswerRequest {
    serde_json::from_value(json!({"question_id": "q1", "handoff_id": id, "environment_id": COURIER, "answers": answers})).unwrap()
}

#[tokio::test]
async fn a_row_says_which_option_of_its_question_was_answered() {
    let s = setup().await;
    let (id, _) = s.trusted().await;
    s.h.fake
        .on("harness::ask::answer", |_| Ok(json!({"ok": true})));
    let ten = format!("A pool of 10 {SECRET}");
    let asks = json!({"entries": [{"question_id": "q1", "questions": [{"header": "Pick", "question": "Which pool?",
        "multi_select": true, "options": [{"label": ten}, {"label": "Go back to #41"}]}]}]});
    s.h.fake.on("harness::ask::list", move |_| Ok(asks.clone()));
    assert_eq!(row(&s.handoff(&id)).answered, None);
    let ten = json!([{"header": "Pick", "choices": [ten], "other": "and watch it"}]);
    answer(&s.h.ctx, picked(&id, ten)).await.unwrap();
    let r = row(&s.handoff(&id));
    let told = r.answered.unwrap();
    assert_eq!(told.question_id, "q1");
    let one = &told.answers[0];
    assert_eq!(
        (one.question.as_str(), one.own_words, one.skipped),
        ("Which pool?", true, false)
    );
    assert!(one.picked[0].starts_with("A pool of 10"));
    let whole = json!(one).to_string();
    assert!(
        !whole.contains(SECRET) && !whole.contains("watch"),
        "{whole}"
    );
}

/// The harness took no answer: nothing was answered.
#[tokio::test]
async fn an_answer_that_was_not_taken_is_not_told() {
    let s = setup().await;
    let (id, _) = s.trusted().await;
    s.h.fake.on("harness::ask::answer", |_| {
        Err(iii_cloud::error::CloudError::new(
            "ENGINE_CALL_FAILED",
            "no",
        ))
    });
    s.chats.lock().unwrap().question = Some("Which pool?".into());
    let own = json!([{"header": "Pick", "other": "A pool of 10"}]);
    let e = answer(&s.h.ctx, picked(&id, own)).await.unwrap_err();
    assert_eq!(e.code, "ENGINE_CALL_FAILED");
    assert_eq!(s.handoff(&id).live.answered, None);
}

/// Answered in the chat itself, or on a phone: the worker reads it from the harness.
#[tokio::test]
async fn what_was_answered_elsewhere_is_told_too() {
    let s = setup().await;
    let (id, _) = s.trusted().await;
    let wait = async |what: &str, is: &dyn Fn(&Handoff) -> bool| {
        for _ in 0..1500 {
            if is(&s.handoff(&id)) {
                return s.handoff(&id);
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("never {what}: {:?}", s.handoff(&id).agent);
    };
    s.chats.lock().unwrap().question = Some("Which pool?".into());
    wait("asked", &|h| h.agent.question.is_some()).await;
    // It asks another at once: the first is gone without a moment in between.
    let entry = |q: &str, state: &str, outcome: Value, at: Option<i64>, choice: &str| {
        let mut e = json!({"question_id": q, "state": state, "outcome": outcome,
            "questions": [{"header": "Pick", "question": format!("Question {q}")}],
            "answers": [{"header": "Pick", "choice": choice}]});
        if let Some(at) = at {
            e["settled_at"] = json!(at);
        }
        e
    };
    let next = json!({"question_id": "q9", "questions": [{"header": "Pick", "question": "And the orders?"}]});
    let past = [
        entry("q0", "answered", json!("answered"), Some(1_000), "Old"),
        entry(
            "q2",
            "answered",
            json!("answered"),
            Some(1_798_000_000_000),
            "Go back to #41",
        ),
        entry(
            "q3",
            "expired",
            json!("expired_default"),
            Some(1_798_000_000_001),
            "Wait",
        ),
        entry(
            "q4",
            "dismissed",
            json!("dismissed"),
            Some(1_798_000_000_002),
            "No",
        ),
        entry("q5", "answering", Value::Null, None, "No"),
    ];
    s.h.fake.on("harness::ask::list", move |r| {
        Ok(match r["state"].as_str() {
            Some("open") => json!({"entries": [next]}),
            _ => json!({"entries": past}),
        })
    });
    let h = wait("answered", &|h| h.live.answered.is_some()).await;
    let told = row(&h).answered.unwrap();
    assert_eq!(told.question_id, "q2");
    assert_eq!(told.answers[0].picked, ["Go back to #41"]);
    assert!(told.at.starts_with("2026-12-23T"), "{}", told.at);
}

/// Rows of hand-offs that ended before are kept on the disk as they were.
#[tokio::test]
async fn a_row_kept_before_these_fields_is_still_read() {
    let s = setup().await;
    signed_in_as(&s, Some("Ana"));
    let made = s.start(fix()).await;
    let mut old = json!(row(&s.handoff(&made.id)));
    for field in ["started_by", "moment", "counted_from", "deploys"] {
        assert!(old.as_object_mut().unwrap().remove(field).is_some());
    }
    let read: HandoffRow = serde_json::from_value(old).unwrap();
    assert_eq!((read.started_by, read.deploys), (None, None));
}
