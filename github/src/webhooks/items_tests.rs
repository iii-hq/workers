//! `items` in what an observer gets, whatever its policy.
use super::lifecycle_tests::MockBus;
use super::notifications::{NotificationEvent, NotificationPolicy, NotificationProfile};
use super::*;

/// A worker whose `w1` has one observer, with this profile.
async fn watched(dir: &Path, bus: MockBus, profile: NotificationProfile) -> Service {
    let mut s = tests::service(dir).await;
    s.bus = Some(bus);
    tests::seed(&s);
    let filter = EventFilter {
        notifications: Some(NotificationPolicy {
            profile,
            ..Default::default()
        }),
        watch_id: Some("w1".into()),
        ..Default::default()
    };
    change(&s, |d| {
        let id = "s".to_string();
        let topic = Default::default();
        d.subscribers
            .insert(id.clone(), Subscriber { id, topic, filter });
    });
    s
}
fn change(s: &Service, f: impl FnOnce(&mut Data)) {
    let change = |d: &mut Data| {
        f(d);
        Ok(())
    };
    s.store().unwrap().change(change).unwrap();
}
fn persist(s: &Service, category: Category, kind: &str, entity: &str) {
    change(s, |d| {
        let w = d.watches.get_mut("w1").unwrap();
        if category == Category::Ci {
            let failed = json!({ "name": entity, "sha": "current", "status": "completed",
                "conclusion": "failure", "attempt": 1, "updated_at": "2026-01-01T00:00:00Z" });
            let failed = serde_json::from_value(failed).unwrap();
            w.snapshot.ci.insert(format!("check_run:{entity}"), failed);
        }
        let mut event = normalize::make_event(w, category, kind, entity, 1, false);
        event.detail.actor = Some("reviewer".into());
        event.detail.body = Some(format!("about {entity}"));
        normalize::persist_event_with_policy(d, event, entity, &NotificationPolicy::default());
    });
}
fn comment(s: &Service, entity: &str) {
    persist(s, Category::Comments, "issue_comment:created", entity);
}
/// Delivers what waits, whatever its quiet time.
async fn deliver(s: &Service) -> Result<()> {
    change(s, |d| {
        for job in d.jobs.values_mut() {
            if let Job::ReviewNotify { due_at, .. } = job {
                *due_at = 0;
            }
        }
    });
    let jobs = s.store().unwrap().read().unwrap().jobs;
    for id in jobs.keys() {
        s.process(id).await?;
    }
    Ok(())
}
/// What was delivered, and that the function hands it on as it is.
fn told(s: &Service) -> Vec<Value> {
    let calls = s.bus.as_ref().unwrap().calls().into_iter();
    let told = calls.filter(|c| c.function == ON_EVENT_FN);
    told.map(|call| {
        let event: NotificationEvent = serde_json::from_value(call.payload.clone()).unwrap();
        assert_eq!(serde_json::to_value(event).unwrap(), call.payload);
        call.payload
    })
    .collect()
}

#[tokio::test]
async fn an_event_about_one_change_lists_it_beside_the_fields_it_had() {
    use NotificationProfile::{AgentActionable, All, ReviewAssistant};
    for (profile, kind) in [
        (All, "issue_comment:created"),
        (ReviewAssistant, "issue_comment:created"),
        (AgentActionable, "digest"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = watched(dir.path(), MockBus::agreeing(), profile).await;
        comment(&s, "7");
        deliver(&s).await.unwrap();
        let told = told(&s);
        assert_eq!(told.len(), 1, "{profile:?}");
        let event = &told[0];
        assert_eq!(event["kind"], kind);
        assert_eq!(event["category"], "comments");
        assert_eq!(event["items"].as_array().unwrap().len(), 1, "{event}");
        let item = &event["items"][0];
        assert_eq!(item["kind"], "issue_comment:created");
        assert_eq!(item["event_id"], event["event_id"]);
        assert_eq!(item["detail"]["body"], "about 7");
        s.iii.shutdown_async().await;
    }
}

#[tokio::test]
async fn the_last_event_says_why_whatever_the_policy() {
    use NotificationProfile::{AgentActionable, All, ReviewAssistant};
    for profile in [All, ReviewAssistant, AgentActionable] {
        let dir = tempfile::tempdir().unwrap();
        let s = watched(dir.path(), MockBus::agreeing(), profile).await;
        comment(&s, "7");
        deliver(&s).await.unwrap();
        change(&s, |d| {
            let w = d.watches.get_mut("w1").unwrap();
            w.snapshot.merged = true;
            let merged = normalize::state_event(w);
            let policy = NotificationPolicy::default();
            normalize::persist_event_with_policy(d, merged, "over", &policy);
        });
        deliver(&s).await.unwrap();
        let told = told(&s);
        assert_eq!(told.len(), 2, "{profile:?}");
        assert!(told[0].get("stopped_because").is_none());
        assert_eq!(told[1]["final_event"], true);
        assert_eq!(told[1]["stopped_because"], "done");
        assert_eq!(told[1]["items"][0]["kind"], "merged");
        s.iii.shutdown_async().await;
    }
}

#[tokio::test]
async fn failures_told_together_are_an_item_each() {
    let dir = tempfile::tempdir().unwrap();
    let profile = NotificationProfile::ReviewAssistant;
    let s = watched(dir.path(), MockBus::agreeing(), profile).await;
    for entity in ["1", "2"] {
        persist(&s, Category::Ci, "check_run:completed", entity);
    }
    deliver(&s).await.unwrap();
    let told = told(&s);
    assert_eq!(told.len(), 1);
    let (items, failures) = (&told[0]["items"], &told[0]["failures"]);
    assert_eq!(items.as_array().unwrap().len(), 2, "{items}");
    assert_ne!(items[0]["event_id"], items[1]["event_id"]);
    for n in 0..2 {
        assert_eq!(items[n]["kind"], "ci.failed");
        assert_eq!(items[n]["event_id"], failures[n]["event_id"]);
        assert_eq!(items[n]["failure"], failures[n]);
    }
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn an_event_that_grew_before_it_came_again_keeps_the_ids_of_its_items() {
    let dir = tempfile::tempdir().unwrap();
    let bus = MockBus::default();
    bus.reply(ON_EVENT_FN, Err(Failure::Disabled));
    bus.reply(ON_EVENT_FN, Ok(Value::Null));
    let s = watched(dir.path(), bus, NotificationProfile::AgentActionable).await;
    comment(&s, "7");
    assert!(deliver(&s).await.is_err());
    comment(&s, "8");
    deliver(&s).await.unwrap();
    let told = told(&s);
    let (first, again) = (&told[0]["items"], &told[1]["items"]);
    assert_eq!(first.as_array().unwrap().len(), 1);
    assert_eq!(again.as_array().unwrap().len(), 2);
    assert_eq!(first[0], again[0]);
    assert_ne!(again[0]["event_id"], again[1]["event_id"]);
    s.iii.shutdown_async().await;
}
