//! What an agent tells back: a measurement as numbers, and every hand-off in one list.

mod support;

use iii_cloud::acts;
use iii_cloud::handoff::progress;
use iii_cloud::history::{HandoffResult, HandoffRow, handoffs, row};
use iii_cloud::power::{ActOutcome, Reach};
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
