//! The choice belongs to the agent. Each version keeps its own evidence.

use super::*;

/// A restart and an idempotent click must not replace the original caller.
#[tokio::test]
async fn automatic_versions_keep_the_yes_to_the_switch() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    switch(&worker, false).await;
    let by = InvocationCtx {
        function_id: "acp-client::registry::updates".into(),
        invocation_id: "i-1".into(),
        caller: Some(Caller {
            worker_id: Some("c-1".into()),
            worker_name: Some("ade".into()),
            function_id: Some("ade::click".into()),
            ..Caller::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    scope(by, switch(&worker, true)).await;
    let yes = row(&worker).await.updates_agreed.unwrap();
    assert_eq!(yes.worker.as_deref(), Some("ade"));
    assert_eq!(yes.connection.as_deref(), Some("c-1"));
    assert_eq!(yes.function.as_deref(), Some("ade::click"));
    assert!(yes.at_ms > 0);
    let worker = desk.restart(worker).await;
    switch(&worker, true).await;
    assert_eq!(row(&worker).await.updates_agreed.as_ref(), Some(&yes));
    for (day, version) in [(0, "1.1.0"), (4, "1.2.0")] {
        worker.probe("reg-made-up").await.unwrap();
        desk.releases(version);
        worker.check_updates_at(day * DAY).await;
        worker.check_updates_at((day + 3) * DAY).await;
        let now = row(&worker).await.now.unwrap();
        assert_eq!(now.version, version);
        assert_eq!(now.agreed.as_ref(), Some(&yes));
        assert!(now.taken.is_none());
    }
    switch(&worker, false).await;
    let worker = desk.restart(worker).await;
    let agent = row(&worker).await;
    assert!(agent.updates_agreed.is_none());
    assert_eq!(agent.now.unwrap().agreed.as_ref(), Some(&yes));
    assert_eq!(agent.before.unwrap().agreed.as_ref(), Some(&yes));
}

/// Older switches keep their value without attributing them to a later caller.
#[tokio::test]
async fn an_older_switch_has_no_record_of_who_enabled_it() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    worker.shutdown().await;
    let mut saved = desk.host.state_value(RECORD, "agents").unwrap();
    saved["made-up"]["updates"]
        .as_object_mut()
        .unwrap()
        .remove("agreed");
    desk.host.set_state_value(RECORD, "agents", saved);
    let worker = desk.worker().await;
    let agent = row(&worker).await;
    assert!(agent.update_by_itself);
    assert!(agent.updates_agreed.is_none());
}

/// Neither browser read depends on being able to store the observation.
#[tokio::test]
async fn failed_note_writes_leave_both_list_and_page_readable() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    desk.releases("1.1.0");
    worker.check_updates_at(0).await;
    desk.publisher.now.lock().unwrap().1.push(b'\n');
    desk.host.fail_state(STORE, RECORD, None, 1);
    let list = worker.registry_list(request(json!({}))).await.unwrap();
    assert_eq!(list.agents[0].version, "1.1.0");
    assert!(row(&worker).await.update_note.is_none());
    desk.host.fail_state(STORE, RECORD, None, 1);
    let page = worker
        .registry_show(request(json!({"id":"made-up"})))
        .await
        .unwrap();
    assert_eq!(page.version, "1.1.0");
    assert!(page.refusal.is_none());
    assert!(row(&worker).await.update_note.is_none());
    worker.registry_list(request(json!({}))).await.unwrap();
    assert!(row(&worker).await.update_note.unwrap().contains("checksum"));
}

/// The manual choice of a new publisher becomes the source for future checks.
#[tokio::test]
async fn a_manual_source_change_keeps_the_switch_and_changes_the_comparison() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    let yes = row(&worker).await.updates_agreed;
    let new = json!({"archive":"https://other.example/made-up"});
    *desk.publisher.change.lock().unwrap() = new.clone();
    update(&desk, &worker, "1.1.0").await;
    see(&worker).await;
    let agent = row(&worker).await;
    assert!(agent.update_by_itself);
    assert_eq!(agent.updates_agreed, yes);
    worker.probe("reg-made-up").await.unwrap();
    desk.releases("1.2.0");
    *desk.publisher.change.lock().unwrap() = Value::Null;
    worker.check_updates_at(0).await;
    worker.check_updates_at(3 * DAY).await;
    assert_eq!(row(&worker).await.now.unwrap().version, "1.1.0");
    *desk.publisher.change.lock().unwrap() = new;
    desk.releases("1.2.1");
    worker.check_updates_at(4 * DAY).await;
    worker.check_updates_at(7 * DAY).await;
    let now = row(&worker).await.now.unwrap();
    assert_eq!(now.version, "1.2.1");
    assert_eq!(now.address, "https://other.example/made-up");
    assert_eq!(now.agreed, yes);
}
