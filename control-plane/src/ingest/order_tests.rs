//! Events reach the control plane in any order (the engine runs the
//! observers' calls concurrently): each record and each attention item keeps
//! its own order, and a late event is not a repeat. Self-contained: only
//! `apply_event` and the tables.

use iii_activity::{
    ActivityRecord, AttentionRecord, AttentionSeverity, AttentionState, ObservedState,
};

use super::*;

fn store() -> Store {
    let store = Store::open_in_memory().unwrap();
    store
        .with_conn(|c| {
            c.execute(
                "INSERT INTO providers (namespace, provider, instance_id, instance_started_at, last_seq, status)
                 VALUES ('default', 'shell', 'i1', 10, 1, 'connected')",
                [],
            )
            .map(|_| ())
        })
        .unwrap();
    store
}

fn upsert_event(seq: u64, id: &str, state: ObservedState) -> ProviderEvent {
    let mut record = ActivityRecord::new("default", "shell", "shell.job", id, id);
    record.observed_state = state;
    record.revision = seq;
    record.instance_id = "i1".into();
    ProviderEvent {
        instance_id: "i1".into(),
        instance_started_at: 10,
        seq,
        at: 0,
        op: EventOp::Upsert,
        activity: Some(record),
        activity_id: None,
        attention: None,
        attention_id: None,
    }
}

fn attention_event(op: EventOp, seq: u64, id: &str) -> ProviderEvent {
    let item = AttentionRecord {
        id: id.into(),
        activity_id: None,
        project_id: None,
        source: "shell".into(),
        kind: "approval".into(),
        severity: AttentionSeverity::Warning,
        title: "t".into(),
        description: String::new(),
        subject: None,
        actions: vec![],
        state: AttentionState::Open,
        created_at: 1,
        resolved_at: None,
        resolved_by: None,
    };
    ProviderEvent {
        instance_id: "i1".into(),
        instance_started_at: 10,
        seq,
        at: 0,
        attention: matches!(op, EventOp::AttentionSet).then_some(item),
        attention_id: matches!(op, EventOp::AttentionClear).then(|| id.to_owned()),
        activity: None,
        activity_id: None,
        op,
    }
}

fn apply(store: &Store, event: &ProviderEvent) -> Applied {
    apply_event(store, "default", "shell", event, 1).unwrap()
}

fn open_items(store: &Store) -> Vec<String> {
    store
        .with_conn(|c| {
            let mut s = c.prepare("SELECT id FROM attention WHERE state = 'open' ORDER BY id")?;
            s.query_map([], |r| r.get(0))?.collect()
        })
        .unwrap()
}

fn state_of(store: &Store, external: &str) -> String {
    store
        .with_conn(|c| {
            c.query_row(
                "SELECT observed_state FROM activities WHERE external_id = ?1",
                [external],
                |r| r.get(0),
            )
        })
        .unwrap_or_default()
}

#[test]
fn a_late_set_does_not_reopen_what_a_newer_clear_closed() {
    let store = store();
    // Set 5 and clear 9 arrive as 9 then 5.
    apply(&store, &attention_event(EventOp::AttentionClear, 9, "x"));
    apply(&store, &attention_event(EventOp::AttentionSet, 5, "x"));
    assert!(open_items(&store).is_empty());
    // In order, an item stays open until its clear.
    apply(&store, &attention_event(EventOp::AttentionSet, 6, "y"));
    apply(&store, &attention_event(EventOp::AttentionSet, 8, "z"));
    apply(&store, &attention_event(EventOp::AttentionClear, 7, "y"));
    assert_eq!(open_items(&store), vec!["z".to_string()]);
}

#[test]
fn an_event_below_the_newest_seen_is_applied_and_the_newer_record_stands() {
    let store = store();
    apply(&store, &upsert_event(12, "m", ObservedState::Running));
    let older = apply(&store, &upsert_event(11, "n", ObservedState::Pending));
    assert_eq!(
        older.changed, 1,
        "an event below the newest seq seen is not a repeat"
    );
    assert_eq!(state_of(&store, "n"), "pending");
    // Two upserts of one activity, the newer first.
    apply(&store, &upsert_event(14, "k", ObservedState::Completed));
    apply(&store, &upsert_event(13, "k", ObservedState::Running));
    assert_eq!(state_of(&store, "k"), "completed");
    // A real repeat is still dropped.
    let again = apply(&store, &upsert_event(14, "k", ObservedState::Completed));
    assert_eq!(again.changed, 0);
}

#[test]
fn the_providers_own_close_never_erases_who_answered() {
    let store = store();
    apply(&store, &attention_event(EventOp::AttentionSet, 5, "x"));
    // The control plane closed it when the person answered (attention::respond).
    store
        .with_conn(|c| {
            c.execute(
                "UPDATE attention SET state = 'dismissed', resolved_by = '{\"origin\":\"channel\"}' WHERE id = 'x'",
                [],
            )
        })
        .unwrap();
    // Then the provider's close arrives, as a set of a closed item, then a clear.
    let mut closed = attention_event(EventOp::AttentionSet, 6, "x");
    if let Some(item) = closed.attention.as_mut() {
        item.state = AttentionState::Resolved;
    }
    apply(&store, &closed);
    apply(&store, &attention_event(EventOp::AttentionClear, 7, "x"));
    let (state, by): (String, Option<String>) = store
        .with_conn(|c| {
            c.query_row(
                "SELECT state, resolved_by FROM attention WHERE id = 'x'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
        .unwrap();
    assert_eq!(state, "dismissed");
    assert_eq!(by.as_deref(), Some("{\"origin\":\"channel\"}"));
}
