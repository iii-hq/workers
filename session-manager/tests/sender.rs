//! A message's `sender` (who sent it, when not a person at this chat) reaches
//! every reader of the message, and changes nothing that reads `origin`.

use std::sync::Arc;

use serde_json::{Value, json};

use session_manager::config::WorkerConfig;
use session_manager::service::SessionService;
use session_manager::store::{FsStore, SessionStore};
use session_manager::types::SessionEntry;

fn service(dir: &std::path::Path) -> SessionService {
    let store = Arc::new(FsStore::new(dir).expect("open FsStore"));
    SessionService::new(store, &WorkerConfig::default())
}

fn req<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("request")
}

fn sender() -> Value {
    json!({ "kind": "session", "session_id": "s_other", "title": "Fix login bug" })
}

fn user(text: &str) -> Value {
    json!({ "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": 1 })
}

async fn chat(service: &SessionService) -> String {
    let (created, _) = service.create(req(json!({}))).await.unwrap();
    created.session_id
}

#[tokio::test]
async fn a_sender_reaches_every_reader_and_survives_an_update() {
    let dir = tempfile::tempdir().unwrap();
    let service = service(dir.path());
    let id = chat(&service).await;
    let (_, events) = service
        .append(
            req(
                json!({ "session_id": id, "entry_id": "e_1", "message": user("walrus"),
                        "sender": sender() }),
            ),
            true,
        )
        .await
        .unwrap();
    let event = events[0].payload();
    assert_eq!(event["sender"], sender());
    assert!(event.get("origin").is_none(), "a sender is no origin");

    service
        .update_message(
            req(json!({ "session_id": id, "entry_id": "e_1",
                        "content": [{ "type": "text", "text": "walrus two" }] })),
            false,
        )
        .await
        .unwrap();

    let one = json!({ "session_id": id });
    let (messages, _) = service.messages(req(one.clone())).await.unwrap();
    let tail = service.messages_tail(req(one)).await.unwrap();
    let range = service
        .messages_range(req(json!({ "session_id": id, "entry_ids": ["e_1"] })))
        .await
        .unwrap();
    for (reader, page) in [
        ("messages", serde_json::to_value(messages).unwrap()),
        ("messages-tail", serde_json::to_value(tail).unwrap()),
        ("messages-range", serde_json::to_value(range).unwrap()),
    ] {
        assert_eq!(page["messages"][0]["sender"], sender(), "{reader}");
        assert!(page["messages"][0].get("origin").is_none(), "{reader}");
    }
    let entry = service
        .get_message(req(json!({ "session_id": id, "entry_id": "e_1" })))
        .await
        .unwrap();
    let entry = serde_json::to_value(entry).unwrap();
    assert_eq!(entry["entry"]["sender"], sender());
    assert_eq!(entry["entry"]["revision"], 1);

    let (usage, _) = service
        .messages(req(json!({ "session_id": id, "content": "usage" })))
        .await
        .unwrap();
    let usage = serde_json::to_value(usage).unwrap();
    assert!(usage["messages"][0].get("sender").is_none());

    let (fork, _) = service
        .fork(req(json!({ "session_id": id, "entry_id": "e_1" })))
        .await
        .unwrap();
    let (copied, _) = service
        .messages(req(json!({ "session_id": fork.session_id })))
        .await
        .unwrap();
    let copied = serde_json::to_value(copied).unwrap();
    assert_eq!(copied["messages"][0]["sender"], sender());
}

/// Prevents: a reader, a fork or an update that loses the device a message was
/// written on, or one that takes it for a sender or an origin.
#[tokio::test]
async fn the_device_it_was_written_on_reaches_every_reader() {
    let dir = tempfile::tempdir().unwrap();
    let service = service(dir.path());
    let id = chat(&service).await;
    let from = json!({ "device": { "name": "Studio Mac", "form": "computer" },
        "system": "macOS", "app": "iii in Chrome", "later": { "kept": true } });
    let append = json!({ "session_id": id, "entry_id": "e_1", "message": user("walrus"),
        "from": from });
    let (_, events) = service.append(req(append), true).await.unwrap();
    assert_eq!(events[0].payload()["from"], from);
    let update = json!({ "session_id": id, "entry_id": "e_1",
        "content": [{ "type": "text", "text": "walrus two" }] });
    service.update_message(req(update), false).await.unwrap();
    let (fork, _) = service
        .fork(req(json!({ "session_id": id, "entry_id": "e_1" })))
        .await
        .unwrap();
    for id in [&id, &fork.session_id] {
        let one = json!({ "session_id": id });
        let (messages, _) = service.messages(req(one.clone())).await.unwrap();
        let tail = service.messages_tail(req(one)).await.unwrap();
        for page in [
            serde_json::to_value(messages).unwrap(),
            serde_json::to_value(tail).unwrap(),
        ] {
            let item = &page["messages"][0];
            assert_eq!(item["from"], from);
            assert!(item.get("sender").is_none() && item.get("origin").is_none());
        }
    }
    let usage = json!({ "session_id": id, "content": "usage" });
    let (usage, _) = service.messages(req(usage)).await.unwrap();
    let usage = serde_json::to_value(usage).unwrap();
    assert!(usage["messages"][0].get("from").is_none());
    let found = service.search(req(json!({ "query": "Studio" }))).await;
    assert!(found.unwrap().results.is_empty(), "a device is no words");
}

/// Search reads a user message without an `origin` as the person's words: one
/// another chat sent is found just the same, with and without a filter.
#[tokio::test]
async fn a_message_with_a_sender_is_searched_like_one_without() {
    let dir = tempfile::tempdir().unwrap();
    let service = service(dir.path());
    let mut found = Vec::new();
    for sender in [None, Some(sender())] {
        let id = chat(&service).await;
        let mut append =
            json!({ "session_id": id, "entry_id": "e_1", "message": user("walrus tusks") });
        if let Some(sender) = sender {
            append["sender"] = sender;
        }
        service.append(req(append), false).await.unwrap();
        let answer = json!({ "role": "assistant", "content": [{ "type": "text", "text": "ok" }],
            "stop_reason": "end", "model": "m", "provider": "p", "timestamp": 2 });
        service
            .append(
                req(json!({ "session_id": id, "message": answer,
                            "origin": { "memory_bank": "notes" } })),
                false,
            )
            .await
            .unwrap();
        found.push(id);
    }
    found.sort();
    for origin in [json!(null), json!({ "memory_bank": "notes" })] {
        let hits = service
            .search(req(json!({ "query": "walrus", "origin": origin })))
            .await
            .unwrap();
        let hits = hits.results.into_iter();
        let mut ids: Vec<String> = hits.map(|hit| hit.session_id).collect();
        ids.sort();
        assert_eq!(ids, found, "origin filter {origin}");
    }
}

/// A kind this worker does not know is stored and handed out whole, and an
/// entry written before the field reads as it did.
#[tokio::test]
async fn an_unknown_kind_and_an_old_entry_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::new(dir.path()).unwrap();
    let guest = json!({ "kind": "guest", "name": "Ada", "seat": { "row": 2 } });
    let entry = json!({ "kind": "message", "id": "e_1", "parent_id": null, "timestamp": 1,
        "revision": 0, "sender": guest, "message": user("hi") });
    let read: SessionEntry = serde_json::from_value(entry.clone()).unwrap();
    let meta = json!({ "session_id": "s_1", "title": "t", "description": "", "status": "idle",
        "created_at": 1, "updated_at": 1, "message_count": 0 });
    store.put_meta(&req(meta)).await.unwrap();
    store.put_entry("s_1", &read).await.unwrap();
    drop(store);
    let reopened = FsStore::new(dir.path()).unwrap();
    let stored = reopened.get_entry("s_1", "e_1").await.unwrap().unwrap();
    assert_eq!(serde_json::to_value(stored).unwrap(), entry);

    let old = json!({ "kind": "message", "id": "e_2", "parent_id": "e_1", "timestamp": 1,
        "revision": 0, "message": user("hi") });
    let read: SessionEntry = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), old);
}
