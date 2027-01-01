//! Check what the fake state worker holds at the instant of each event.

use super::*;

fn listening() -> Desk {
    let desk = Desk::new();
    let host = Arc::downgrade(&desk.host);
    desk.host
        .answer_with("acp-client::registry::on-changed", move |event| {
            if event["kind"] == "stored" {
                let saved = host
                    .upgrade()
                    .unwrap()
                    .state_value(RECORD, "agents")
                    .unwrap();
                if event["change"] == "removed" {
                    assert_eq!(saved, json!({}));
                } else {
                    assert_eq!(saved["made-up"]["revision"], event["event_id"]);
                }
            }
            Ok(event.clone())
        });
    desk
}

fn changes(desk: &Desk) -> Vec<String> {
    let mut changes = Vec::new();
    let mut ids = std::collections::HashSet::new();
    for (function, payload) in desk.host.calls() {
        if function != "acp-client::registry::on-changed" {
            continue;
        }
        assert_eq!(payload["id"], "made-up");
        let event_id = payload["event_id"].as_str().unwrap();
        assert!(!event_id.is_empty() && ids.insert(event_id.to_owned()));
        if payload["kind"] == "step" {
            continue;
        }
        assert_eq!(payload["kind"], "stored");
        changes.push(payload["change"].as_str().unwrap().to_owned());
    }
    changes
}

#[tokio::test]
async fn a_new_version_waits_then_takes_over_and_can_be_removed() {
    let desk = listening();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    assert_eq!(changes(&desk), ["waiting"]);
    see(&worker).await;
    let seen = json!({"id":"made-up", "fingerprint":standing(&worker).fingerprint});
    worker.registry_seen(request(seen)).await.unwrap();
    remove(&worker).await.unwrap();
    assert_eq!(changes(&desk), ["waiting", "seen", "removed"]);
}

#[tokio::test]
async fn only_a_changed_switch_or_candidate_is_told() {
    let desk = listening();
    let worker = installed(&desk).await;
    switch(&worker, true).await;
    worker.check_updates_at(0).await;
    assert_eq!(changes(&desk), ["waiting", "seen", "updates"]);
    desk.releases("1.1.0");
    worker.check_updates_at(DAY).await;
    worker.check_updates_at(2 * DAY).await;
    assert_eq!(changes(&desk), ["waiting", "seen", "updates", "candidate"]);
    desk.publisher.now.lock().unwrap().1.push(b'\n');
    worker.registry_list(request(json!({}))).await.unwrap();
    assert_eq!(
        changes(&desk),
        ["waiting", "seen", "updates", "candidate", "candidate"]
    );
}

#[tokio::test]
async fn an_automatic_update_and_each_later_return_are_told_once() {
    let desk = listening();
    let worker = installed(&desk).await;
    desk.releases("1.1.0");
    worker.check_updates_at(0).await;
    worker.check_updates_at(3 * DAY).await;
    let worker = desk.restart(worker).await;
    for _ in 0..3 {
        go_back(&worker).await;
    }
    assert_eq!(
        changes(&desk),
        [
            "waiting",
            "seen",
            "updates",
            "candidate",
            "updated",
            "back",
            "back",
            "back"
        ]
    );
}

#[tokio::test]
async fn a_failed_start_is_told_when_updates_turn_off() {
    let desk = listening();
    let worker = installed(&desk).await;
    *desk.publisher.now.lock().unwrap() = ("1.0.1".into(), b"#!/bin/sh\nexit 3\n".to_vec());
    worker.check_updates_at(0).await;
    worker.check_updates_at(3 * DAY).await;
    worker.check_updates_at(4 * DAY).await;
    assert_eq!(
        changes(&desk),
        ["waiting", "seen", "updates", "candidate", "update_failed"]
    );
}

#[tokio::test]
async fn a_refused_write_tells_nobody() {
    let desk = listening();
    let worker = installed(&desk).await;
    desk.host.fail_flush_after(1);
    remove(&worker).await.unwrap_err();
    assert_eq!(changes(&desk), ["waiting", "seen", "updates"]);
}
