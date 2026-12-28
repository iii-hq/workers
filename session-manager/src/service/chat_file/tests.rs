use std::sync::atomic::{AtomicI64, Ordering};

use serde_json::{Value, json};

use super::*;
use crate::store::FsStore;

const HOUR: i64 = 60 * 60 * 1000;

#[derive(Default)]
struct HandClock(AtomicI64);

impl Clock for HandClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// One engine's session-manager: its folder, its clock and its service.
struct Place {
    dir: tempfile::TempDir,
    clock: Arc<HandClock>,
    service: SessionService,
}

impl Place {
    fn new(now: i64) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let clock = Arc::new(HandClock(AtomicI64::new(now)));
        let service = service_on(dir.path(), &clock);
        Self {
            dir,
            clock,
            service,
        }
    }

    /// The worker starts again on the same folder.
    fn restart(&mut self) {
        self.service = service_on(self.dir.path(), &self.clock);
    }

    /// Every file under the store's folder that holds anything.
    fn files(&self) -> Vec<String> {
        fn walk(dir: &std::path::Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).expect("readable") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.push(path.display().to_string());
                }
            }
        }
        let mut out = Vec::new();
        walk(self.dir.path(), &mut out);
        out.sort();
        out
    }

    async fn append(&self, session_id: &str, body: Value) -> String {
        let mut request = json!({ "session_id": session_id });
        for (key, value) in body.as_object().expect("object") {
            request[key] = value.clone();
        }
        self.clock.0.fetch_add(1_000, Ordering::SeqCst);
        let (response, _) = self
            .service
            .append(
                serde_json::from_value(request).expect("append request"),
                true,
            )
            .await
            .expect("append");
        response.entry_id
    }

    async fn say(&self, session_id: &str, role: &str, text: &str) -> String {
        let mut message = json!({
            "role": role,
            "content": [{ "type": "text", "text": text }],
            "timestamp": 5,
        });
        if role == "assistant" {
            message["stop_reason"] = json!("end");
            message["model"] = json!("m");
            message["provider"] = json!("p");
        }
        self.append(session_id, json!({ "message": message })).await
    }

    async fn upload(&self, session_id: &str, name: &str, bytes: &[u8]) -> AttachmentMeta {
        self.service
            .put_attachment(PutAttachmentRequest {
                session_id: session_id.into(),
                name: name.into(),
                mime: "image/png".into(),
                data: BASE64.encode(bytes),
            })
            .await
            .expect("upload")
            .attachment
    }

    async fn say_with_file(&self, session_id: &str, file: &AttachmentMeta) -> String {
        self.append(
            session_id,
            json!({ "message": {
                "role": "user",
                "content": [{ "type": "text", "text": "look" }, file.to_block()],
                "timestamp": 5,
            } }),
        )
        .await
    }

    async fn entries(&self, session_id: &str) -> Vec<Value> {
        let mut entries = self.service.store.list_entries(session_id).await.unwrap();
        entries.sort_by(|a, b| a.id().cmp(b.id()));
        entries
            .iter()
            .map(|e| serde_json::to_value(e).unwrap())
            .collect()
    }

    async fn sessions(&self) -> usize {
        self.service.all_metas().await.unwrap().len()
    }

    /// The parts of an export, read.
    async fn export(&self, session_id: &str) -> Vec<Vec<ChatRecord>> {
        let mut parts = Vec::new();
        let mut cursor = None;
        loop {
            let part = self
                .service
                .export(ExportRequest {
                    session_id: session_id.into(),
                    cursor,
                })
                .await
                .expect("export");
            assert!(part.lines.iter().all(|line| !line.contains('\n')));
            parts.push(
                part.lines
                    .iter()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect(),
            );
            cursor = part.next_cursor;
            if cursor.is_none() {
                return parts;
            }
        }
    }

    async fn import(&self, import_id: &str, parts: &[Vec<ChatRecord>]) -> SessionMeta {
        for (n, records) in parts.iter().enumerate() {
            let (response, events) = self
                .service
                .import(part(import_id, n as u64, records.clone()))
                .await
                .expect("import");
            if n + 1 < parts.len() {
                assert_eq!(response.next_part, Some(n as u64 + 1));
                assert!(response.meta.is_none() && events.is_empty());
                assert!(
                    self.service
                        .get_meta(&response.session_id)
                        .await
                        .unwrap()
                        .is_none(),
                    "nobody sees a chat before its last part"
                );
            } else {
                assert_eq!(events.len(), 1);
                assert!(matches!(events[0].event, SessionEvent::Created(_)));
                return response.meta.expect("whole");
            }
        }
        panic!("the export has no parts");
    }

    async fn refused(&self, request: ImportRequest) -> SessionError {
        self.service.import(request).await.expect_err("refused")
    }
}

fn service_on(dir: &std::path::Path, clock: &Arc<HandClock>) -> SessionService {
    SessionService::with_parts(
        Arc::new(FsStore::new(dir).expect("store")),
        Arc::new(UuidIds),
        clock.clone(),
        &WorkerConfig::default(),
    )
}

fn part(import_id: &str, part: u64, records: Vec<ChatRecord>) -> ImportRequest {
    let records = records
        .iter()
        .map(|r| serde_json::to_value(r).unwrap())
        .collect();
    raw_part(import_id, part, records)
}

fn raw_part(import_id: &str, part: u64, lines: Vec<Value>) -> ImportRequest {
    ImportRequest {
        import_id: import_id.into(),
        part,
        lines: lines.iter().map(Value::to_string).collect(),
        title: None,
        harness: None,
        metadata: None,
        last: false,
        cancel: false,
    }
}

/// A chat with two branches, a compaction record and a picture, whose
/// metadata ties it to its place.
async fn chat(place: &Place) -> String {
    let (created, _) = place
        .service
        .create(
            serde_json::from_value(json!({
                "title": "Fix the build",
                "description": "why it broke",
                "harness": "claude-code",
                "metadata": {
                    "title_by": "person",
                    "project_id": "p_1",
                    "fs_scope": { "root": "/home/me/repo" },
                    "parent_session_id": "s_above",
                    "spawned_by": "s_above",
                },
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let id = created.session_id;
    let first = place.say(&id, "user", "one").await;
    let picture = place.upload(&id, "shot.png", b"picture").await;
    // Uploaded and never sent: it is no part of the chat.
    place.upload(&id, "not-sent.png", b"private").await;
    place.say(&id, "assistant", "two").await;
    let left = place.say(&id, "user", "a way not taken").await;
    place
        .service
        .set_active_leaf(SetActiveLeafRequest {
            session_id: id.clone(),
            entry_id: first.clone(),
        })
        .await
        .unwrap();
    let with_file = place.say_with_file(&id, &picture).await;
    place
        .append(
            &id,
            json!({ "custom": {
                "custom_type": "compaction",
                "data": { "tail_start_entry_id": with_file, "summary": "short" },
            }, "origin": { "turn_id": "t_1" } }),
        )
        .await;
    place.say(&id, "assistant", "three").await;
    assert_ne!(left, first);
    place
        .service
        .set_draft(SetDraftRequest {
            session_id: id.clone(),
            draft: Some("not sent yet".into()),
            attachment_ids: None,
        })
        .await
        .unwrap();
    id
}

async fn read(place: &Place, session_id: &str) -> Value {
    let request = serde_json::from_value(json!({
        "session_id": session_id, "include_custom": true, "limit": 100
    }))
    .unwrap();
    let (response, _) = place.service.messages(request).await.unwrap();
    serde_json::to_value(response).unwrap()
}

#[tokio::test]
async fn a_chat_arrives_whole_at_another_engine() {
    let here = Place::new(1_000);
    let there = Place::new(9_000_000);
    let id = chat(&here).await;

    let parts = here.export(&id).await;
    let meta = there.import("move-1", &parts).await;

    assert_eq!(
        there.entries(&meta.session_id).await,
        here.entries(&id).await
    );
    assert_eq!(read(&there, &meta.session_id).await, read(&here, &id).await);
    let before = here.service.get_meta(&id).await.unwrap().unwrap();
    assert_ne!(meta.session_id, id);
    assert_eq!(meta.title, "Fix the build");
    assert_eq!(meta.description, "why it broke");
    assert_eq!(meta.harness.as_deref(), Some("claude-code"));
    assert_eq!(meta.created_at, before.created_at);
    assert_eq!(meta.updated_at, 9_000_000);
    assert_eq!(meta.message_count, before.message_count);
    assert_eq!(meta.status, SessionStatus::Idle);
    assert_eq!(meta.draft, None);
    assert_eq!(
        serde_json::to_value(&meta.metadata).unwrap(),
        json!({ "title_by": "person" }),
        "what ties the chat to its old place stays there"
    );

    let files = there
        .service
        .store
        .list_attachments(&meta.session_id)
        .await
        .unwrap();
    assert_eq!(
        files.len(),
        1,
        "an upload no message points at stays behind"
    );
    let (file, bytes) = there
        .service
        .store
        .get_attachment(&meta.session_id, &files[0].attachment_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (file.name.as_str(), bytes.as_slice()),
        ("shot.png", &b"picture"[..])
    );
    assert_eq!(file.session_id, meta.session_id);

    // It can be written to, and survives a restart.
    there.say(&meta.session_id, "user", "go on").await;
    let mut there = there;
    there.restart();
    let messages = read(&there, &meta.session_id).await;
    let last = messages["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(last["message"]["content"][0]["text"], "go on");
}

#[tokio::test]
async fn an_import_on_the_same_engine_is_a_second_chat() {
    let here = Place::new(1_000);
    let id = chat(&here).await;
    let before = here.entries(&id).await;
    let parts = here.export(&id).await;

    let one = here.import("copy-1", &parts).await;
    let two = here.import("copy-2", &parts).await;

    assert_ne!(one.session_id, two.session_id);
    assert_eq!(here.sessions().await, 3);
    here.service
        .delete(DeleteRequest {
            session_id: one.session_id,
        })
        .await
        .unwrap();
    assert_eq!(here.entries(&id).await, before);
    assert_eq!(here.entries(&two.session_id).await, before);
    assert_eq!(read(&here, &two.session_id).await, read(&here, &id).await);
}

#[tokio::test]
async fn a_large_chat_travels_in_parts() {
    let here = Place::new(1_000);
    let there = Place::new(1_000);
    let (created, _) = here
        .service
        .create(serde_json::from_value(json!({ "title": "long" })).unwrap())
        .await
        .unwrap();
    let id = created.session_id;
    let line = "x".repeat(100_000);
    for _ in 0..100 {
        here.say(&id, "user", &line).await;
    }
    let bytes: Vec<u8> = (0..9_000_001u32).map(|n| (n % 251) as u8).collect();
    let file = here.upload(&id, "big.png", &bytes).await;
    here.say_with_file(&id, &file).await;
    // One entry larger than a part.
    here.say(&id, "user", &"y".repeat(PART_BYTES + 1)).await;

    let parts = here.export(&id).await;
    assert!(parts.len() > 5, "{} parts", parts.len());
    for part in &parts {
        let size = serde_json::to_vec(part).unwrap().len();
        let entries = part
            .iter()
            .filter(|r| matches!(r, ChatRecord::Entry { .. }))
            .count();
        assert!(
            size < PART_BYTES + 2 * MIN_PIECE || entries == 1,
            "a part of {size} bytes with {entries} entries"
        );
    }

    let meta = there.import("big", &parts).await;
    assert_eq!(
        there.entries(&meta.session_id).await,
        here.entries(&id).await
    );
    let (_, arrived) = there
        .service
        .store
        .get_attachment(&meta.session_id, &file.attachment_id)
        .await
        .unwrap()
        .unwrap();
    assert!(arrived == bytes, "the file arrives byte for byte");

    // Parts can be cut anywhere, one record each too.
    let single: Vec<Vec<ChatRecord>> = parts.into_iter().flatten().map(|r| vec![r]).collect();
    let again = there.import("big-in-crumbs", &single).await;
    assert_eq!(
        there.entries(&again.session_id).await,
        here.entries(&id).await
    );
}

/// Larger than what is held in memory, so the store stages it.
#[tokio::test]
async fn a_large_file_arrives_or_leaves_nothing() {
    let here = Place::new(1_000);
    let there = Place::new(1_000);
    let id = chat(&here).await;
    let bytes: Vec<u8> = (0..STAGED_ABOVE as u32 + 1)
        .map(|n| (n % 251) as u8)
        .collect();
    let first = here.upload(&id, "log.bin", &bytes).await;
    // A second one of the same name, from before names were numbered.
    let second = AttachmentMeta {
        attachment_id: "a_older".into(),
        ..first.clone()
    };
    here.service
        .store
        .put_attachment(&second, &bytes)
        .await
        .unwrap();
    here.say_with_file(&id, &first).await;
    here.say_with_file(&id, &second).await;
    let records = here.export(&id).await.concat();

    let meta = there.import("whole", std::slice::from_ref(&records)).await;
    let mut files = there
        .service
        .store
        .list_attachments(&meta.session_id)
        .await
        .unwrap();
    files.sort_by(|a, b| a.attachment_id.cmp(&b.attachment_id));
    let large: Vec<_> = files.iter().filter(|f| f.size > STAGED_ABOVE).collect();
    assert_eq!(large.len(), 2);
    for file in large {
        assert_eq!((&*file.name, &file.sha256), ("log.bin", &first.sha256));
        let read = there
            .service
            .store
            .get_attachment(&meta.session_id, &file.attachment_id)
            .await
            .unwrap()
            .unwrap();
        assert!(read.1 == bytes);
    }
    // The first was staged; the second kept its name, for which it fits in
    // memory.
    let staged = there.service.store.list_uploads(None).await.unwrap();
    assert_eq!(staged.len(), 1);
    assert!(staged[0].finished && staged[0].attachment_id == first.attachment_id);
    there
        .service
        .delete(DeleteRequest {
            session_id: meta.session_id,
        })
        .await
        .unwrap();

    // One byte is another one, a piece never comes, somebody gives up.
    let pieces: Vec<usize> = (0..records.len())
        .filter(|&n| {
            matches!(&records[n], ChatRecord::FileBytes { attachment_id, .. }
                if *attachment_id == first.attachment_id)
        })
        .collect();
    assert!(pieces.len() > 1, "it travels in pieces");
    let mut damaged = records.clone();
    if let ChatRecord::FileBytes { data, .. } = &mut damaged[pieces[0]] {
        let mut piece = BASE64.decode(&*data).unwrap();
        piece[7] ^= 1;
        *data = BASE64.encode(piece);
    }
    let error = there.refused(part("damaged", 0, damaged)).await;
    assert!(error.to_string().contains("are damaged"), "{error}");
    assert_eq!(there.files(), Vec::<String>::new());

    let mut short = records.clone();
    short.remove(pieces[1]);
    let error = there.refused(part("short", 0, short)).await;
    assert_eq!(error.code(), "session/invalid_request", "{error}");
    assert_eq!(there.files(), Vec::<String>::new());

    let half = records[..=pieces[0]].to_vec();
    there
        .service
        .import(part("stopped", 0, half))
        .await
        .unwrap();
    let open = there.service.store.list_uploads(None).await.unwrap();
    assert_eq!(open.len(), 1);
    assert!(!open[0].finished && open[0].received > 0);
    let stop = ImportRequest {
        cancel: true,
        ..part("stopped", 0, vec![])
    };
    there.service.import(stop).await.unwrap();
    assert_eq!(there.files(), Vec::<String>::new());
    let open = there.service.store.list_uploads(None).await.unwrap();
    assert!(open.is_empty(), "{open:?}");
}

/// One that `put-attachment` would refuse, sent in parts and saved in pieces.
#[tokio::test]
async fn a_file_only_an_upload_may_bring_travels_too() {
    let small = WorkerConfig {
        max_attachment_bytes: 1024,
        ..WorkerConfig::default()
    };
    let place = || {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(FsStore::new(dir.path()).expect("store"));
        let clock = Arc::new(HandClock(AtomicI64::new(1_000)));
        let service = SessionService::with_parts(store, Arc::new(UuidIds), clock.clone(), &small);
        Place {
            dir,
            clock,
            service,
        }
    };
    let (here, there) = (place(), place());
    let id = chat(&here).await;
    let size = STAGED_ABOVE + 5;
    let bytes: Vec<u8> = (0..size).map(|n| (n % 253) as u8).collect();
    let file = AttachmentMeta {
        attachment_id: "a_film".into(),
        session_id: id.clone(),
        name: "film.mp4".into(),
        mime: "video/mp4".into(),
        size,
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        created_at: 1_000,
    };
    here.service
        .store
        .put_attachment(&file, &bytes)
        .await
        .unwrap();
    here.say_with_file(&id, &file).await;
    let meta = there.import("film", &here.export(&id).await).await;
    let (arrived, read) = there
        .service
        .store
        .get_attachment(&meta.session_id, "a_film")
        .await
        .unwrap()
        .unwrap();
    assert!(read == bytes);
    assert_eq!((&*arrived.name, arrived.sha256), ("film.mp4", file.sha256));
}

/// A browser that parsed the records and wrote them again would round these.
#[tokio::test]
async fn numbers_arrive_digit_by_digit() {
    let here = Place::new(1_000);
    let id = chat(&here).await;
    let details = r#"{"id":9007199254740993,"most":18446744073709551615,"part":0.1}"#;
    here.append(
        &id,
        json!({ "message": {
            "role": "function_result", "function_call_id": "c_1", "function_id": "f::g",
            "content": [], "timestamp": 5,
            "details": serde_json::from_str::<Value>(details).unwrap(),
        } }),
    )
    .await;
    let exported = here
        .service
        .export(ExportRequest {
            session_id: id.clone(),
            cursor: None,
        })
        .await
        .unwrap();
    for number in ["9007199254740993", "18446744073709551615", "0.1"] {
        let held = exported.lines.iter().any(|line| line.contains(number));
        assert!(held, "{number}");
    }
    let request = ImportRequest {
        lines: exported.lines,
        ..part("digits", 0, vec![])
    };
    let (whole, _) = here.service.import(request).await.unwrap();
    assert_eq!(
        here.entries(&whole.session_id).await,
        here.entries(&id).await
    );
}

/// The entries fill a part but for a few bytes, fewer than the line that
/// announces the file.
#[tokio::test]
async fn a_file_at_the_edge_of_a_part_is_announced_once() {
    async fn with_text(length: usize) -> (Place, String) {
        let here = Place::new(1_000);
        let (created, _) = here
            .service
            .create(serde_json::from_value(json!({ "title": "edge" })).unwrap())
            .await
            .unwrap();
        let id = created.session_id;
        let file = here.upload(&id, "edge.png", b"picture").await;
        let message = json!({
            "role": "user",
            "content": [{ "type": "text", "text": "x".repeat(length) }, file.to_block()],
            "timestamp": 5,
        });
        here.append(&id, json!({ "message": message })).await;
        (here, id)
    }
    let first_part = async |place: &Place, id: &str| {
        let request = ExportRequest {
            session_id: id.into(),
            cursor: None,
        };
        place.service.export(request).await.unwrap()
    };
    let (small, id) = with_text(0).await;
    let lines = first_part(&small, &id).await.lines;
    let around_the_text = lines[0].len() + lines[1].len();

    for left in [1, 10, 100] {
        let (here, id) = with_text(PART_BYTES - around_the_text - left).await;
        let lines = first_part(&here, &id).await.lines;
        assert_eq!(lines[0].len() + lines[1].len(), PART_BYTES - left);
        let there = Place::new(1_000);
        let meta = there.import("edge", &here.export(&id).await).await;
        let files = there.service.store.list_attachments(&meta.session_id);
        assert_eq!(files.await.unwrap().len(), 1, "{left} bytes left");
    }
}

#[tokio::test]
async fn an_empty_chat_travels_too() {
    let here = Place::new(1_000);
    let (created, _) = here
        .service
        .create(serde_json::from_value(json!({ "title": "nothing yet" })).unwrap())
        .await
        .unwrap();
    let meta = here
        .import("empty", &here.export(&created.session_id).await)
        .await;
    assert_eq!(
        (meta.title.as_str(), meta.message_count),
        ("nothing yet", 0)
    );
    here.say(&meta.session_id, "user", "hello").await;
}

#[tokio::test]
async fn a_write_during_an_export_asks_to_begin_again() {
    let here = Place::new(1_000);
    let id = chat(&here).await;
    here.say(&id, "user", &"x".repeat(PART_BYTES)).await;
    let first = here
        .service
        .export(ExportRequest {
            session_id: id.clone(),
            cursor: None,
        })
        .await
        .unwrap();
    assert!(first.next_cursor.is_some());
    here.say(&id, "user", "one more").await;
    let error = here
        .service
        .export(ExportRequest {
            session_id: id.clone(),
            cursor: first.next_cursor,
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), "session/changed");
    here.export(&id).await;
}

#[tokio::test]
async fn an_unknown_session_and_a_wrong_cursor_are_refused() {
    let here = Place::new(1_000);
    let id = chat(&here).await;
    let past_the_end = encode_cursor(&ExportCursor {
        log: here.service.log_bytes(&id).await.unwrap(),
        entry: 1_000,
        ..ExportCursor::default()
    });
    for (session_id, cursor, code) in [
        ("s_ghost", None, "session/not_found"),
        (id.as_str(), Some("nonsense"), "session/invalid_cursor"),
        (
            id.as_str(),
            Some(past_the_end.as_str()),
            "session/invalid_cursor",
        ),
    ] {
        let error = here
            .service
            .export(ExportRequest {
                session_id: session_id.into(),
                cursor: cursor.map(str::to_string),
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), code);
    }
}

#[tokio::test]
async fn what_the_store_has_lost_is_named_and_the_rest_travels() {
    let here = Place::new(1_000);
    let there = Place::new(1_000);
    let id = chat(&here).await;
    let sent = here.service.store.list_attachments(&id).await.unwrap();
    let sent = sent.iter().find(|a| a.name == "shot.png").unwrap();
    here.service
        .store
        .delete_attachment(&id, &sent.attachment_id)
        .await
        .unwrap();
    // An entry on another branch whose parent is gone.
    let orphan: SessionEntry = serde_json::from_value(json!({
        "kind": "message", "id": "e_orphan", "parent_id": "e_gone", "timestamp": 1,
        "message": { "role": "user", "content": [], "timestamp": 1 },
    }))
    .unwrap();
    here.service.store.put_entry(&id, &orphan).await.unwrap();

    let parts = here.export(&id).await;
    let Some(ChatRecord::End(end)) = parts.last().unwrap().last() else {
        panic!("no end");
    };
    assert_eq!(end.missing_files, vec![sent.attachment_id.clone()]);
    assert_eq!((end.files, end.missing_entries), (0, 1));
    let meta = there.import("damaged", &parts).await;
    assert_eq!(read(&there, &meta.session_id).await, read(&here, &id).await);
}

#[tokio::test]
async fn a_part_sent_twice_changes_nothing() {
    let here = Place::new(1_000);
    let there = Place::new(1_000);
    let id = chat(&here).await;
    let records = here.export(&id).await.concat();
    let (a, rest) = records.split_at(2);
    let (b, c) = rest.split_at(2);

    let send = |n, records: &[ChatRecord]| there.service.import(part("move", n, records.to_vec()));
    assert_eq!(send(0, a).await.unwrap().0.next_part, Some(1));
    // Part 0 begins again.
    assert_eq!(send(0, a).await.unwrap().0.next_part, Some(1));
    assert_eq!(send(1, b).await.unwrap().0.next_part, Some(2));
    assert_eq!(send(1, b).await.unwrap().0.next_part, Some(2));
    let early = send(3, c).await.unwrap_err();
    assert!(early.to_string().contains("part 2 comes next"), "{early}");
    let (whole, events) = send(2, c).await.unwrap();
    assert_eq!(events.len(), 1);
    // The answer got lost: every part is answered with the finished chat.
    for n in 0..3 {
        let (again, events) = send(n, a).await.unwrap();
        assert_eq!(again.meta, whole.meta);
        assert!(events.is_empty());
    }
    assert_eq!(there.sessions().await, 1);
    assert_eq!(
        there.entries(&whole.session_id).await,
        here.entries(&id).await
    );
}

#[tokio::test]
async fn a_restart_in_the_middle_begins_again_and_leaves_nothing_behind() {
    let here = Place::new(1_000);
    let mut there = Place::new(1_000);
    let id = chat(&here).await;
    let parts = here.export(&id).await;
    let records = parts.concat();
    // One entry the second try does not have.
    let mut first = records[..2].to_vec();
    let stray: SessionEntry = serde_json::from_value(json!({
        "kind": "message", "id": "e_stray", "parent_id": null, "timestamp": 1,
        "message": { "role": "user", "content": [], "timestamp": 1 },
    }))
    .unwrap();
    first.push(ChatRecord::Entry { entry: stray });
    there.service.import(part("move", 0, first)).await.unwrap();

    there.restart();
    assert_eq!(there.sessions().await, 0);
    let error = there.refused(part("move", 1, records[2..].to_vec())).await;
    assert_eq!(error.code(), "session/import_not_started");
    let meta = there.import("move", &parts).await;
    assert_eq!(
        there.entries(&meta.session_id).await,
        here.entries(&id).await
    );
}

#[tokio::test]
async fn a_cancelled_or_forgotten_import_is_removed() {
    let here = Place::new(1_000);
    let there = Place::new(1_000);
    let id = chat(&here).await;
    let records = here.export(&id).await.concat();
    let most = records[..records.len() - 1].to_vec();

    there
        .service
        .import(part("stopped", 0, most.clone()))
        .await
        .unwrap();
    assert!(!there.files().is_empty());
    let stop = ImportRequest {
        cancel: true,
        ..part("stopped", 0, vec![])
    };
    there.service.import(stop).await.unwrap();
    assert_eq!(there.files(), Vec::<String>::new());

    there
        .service
        .import(part("forgotten", 0, most.clone()))
        .await
        .unwrap();
    there.clock.0.fetch_add(2 * HOUR, Ordering::SeqCst);
    let meta = there.import("next", &[records]).await;
    assert_eq!(there.sessions().await, 1);
    let left = there.files();
    assert!(!left.is_empty());
    assert!(
        left.iter().all(|path| path.contains(&meta.session_id)),
        "{left:?}"
    );
    let error = there.refused(part("forgotten", 1, vec![])).await;
    assert_eq!(error.code(), "session/import_not_started");
}

#[tokio::test]
async fn what_is_no_whole_chat_is_refused_and_leaves_nothing() {
    let here = Place::new(1_000);
    let there = Place::new(1_000);
    let id = chat(&here).await;
    let good = here.export(&id).await.concat();
    let find = |wanted: &str| {
        good.iter()
            .position(|r| serde_json::to_value(r).unwrap()["record"] == wanted)
            .unwrap()
    };
    let (entry, file, bytes) = (find("entry"), find("file"), find("file_bytes"));
    let with = |change: &dyn Fn(&mut Vec<Value>)| -> Vec<Value> {
        let mut records: Vec<Value> = good
            .iter()
            .map(|r| serde_json::to_value(r).unwrap())
            .collect();
        change(&mut records);
        records
    };
    let last = good.len() - 1;
    let cases: Vec<(&str, Vec<Value>)> = vec![
        ("does not begin with a chat", vec![]),
        ("does not begin with a chat", with(&|r| drop(r.remove(0)))),
        ("begins twice", with(&|r| r.insert(1, r[0].clone()))),
        (
            "reads up to 1",
            with(&|r| r[0] = json!({ "record": "chat", "format": 2, "new": "shape" })),
        ),
        (
            "line can't be read",
            with(&|r| r.insert(1, json!({ "record": "hologram", "size": 3 }))),
        ),
        (
            "line can't be read",
            with(&|r| r[entry]["entry"]["message"]["role"] = json!("oracle")),
        ),
        ("does not begin with a chat", vec![json!("just text")]),
        ("does not begin with a chat", vec![Value::Null]),
        ("did not come before", with(&|r| drop(r.remove(entry)))),
        (
            "comes twice",
            with(&|r| r.insert(entry + 1, r[entry].clone())),
        ),
        ("entries and", with(&|r| drop(r.remove(bytes - 2)))),
        ("was not announced", with(&|r| drop(r.remove(file)))),
        ("is cut off", with(&|r| drop(r.remove(bytes)))),
        (
            "are damaged",
            with(&|r| r[bytes]["data"] = json!(BASE64.encode(b"pictuRe"))),
        ),
        (
            "another size",
            with(&|r| r[bytes]["data"] = json!(BASE64.encode(b"a longer picture"))),
        ),
        ("is not base64", with(&|r| r[bytes]["data"] = json!("%%"))),
        ("is missing", with(&|r| r[bytes]["offset"] = json!(1))),
        (
            "no usable id",
            with(&|r| r[file]["attachment_id"] = json!("../../x")),
        ),
        (
            "last message is missing",
            with(&|r| r[0]["active_entry_id"] = json!("e_ghost")),
        ),
        ("follows its end", with(&|r| r.push(r[entry].clone()))),
    ];
    assert_eq!(serde_json::to_value(&good[last]).unwrap()["record"], "end");
    for (n, (says, records)) in cases.into_iter().enumerate() {
        // At once, and with the fault in a later part.
        let id = format!("bad-{n}");
        let mut in_parts = vec![raw_part(&id, 0, records.clone())];
        if let Some((first, rest)) = records.split_first()
            && first["format"] == 1
        {
            let begun = raw_part(&format!("{id}-later"), 0, vec![first.clone()]);
            there.service.import(begun).await.unwrap();
            in_parts.push(raw_part(&format!("{id}-later"), 1, rest.to_vec()));
        }
        for request in in_parts {
            let (id, next) = (request.import_id.clone(), request.part + 1);
            let error = there.refused(request).await;
            assert_eq!(error.code(), "session/invalid_request", "{error}");
            assert!(error.to_string().contains(says), "{says:?}: {error}");
            assert_eq!(there.files(), Vec::<String>::new(), "{says}");
            let error = there.refused(raw_part(&id, next, vec![])).await;
            assert_eq!(error.code(), "session/import_not_started");
        }
    }
    assert_eq!(there.sessions().await, 0);
    // Cut off between two records: only the caller knows that nothing follows.
    let cut_off = ImportRequest {
        last: true,
        ..part("cut-off", 0, good[..last].to_vec())
    };
    let error = there.refused(cut_off).await;
    assert!(error.to_string().contains("its end is missing"), "{error}");
    assert_eq!(there.files(), Vec::<String>::new());
    let error = there.refused(part("", 0, good)).await;
    assert_eq!(error.code(), "session/invalid_request");
}

#[tokio::test]
async fn a_file_over_the_limit_and_a_taken_attachment_id_are_refused() {
    let here = Place::new(1_000);
    let id = chat(&here).await;
    let records = here.export(&id).await.concat();
    let there = Place::new(1_000);
    let size = WorkerConfig::default().max_upload_bytes + 1;
    let large = records
        .iter()
        .cloned()
        .map(|record| match record {
            ChatRecord::File(file) => ChatRecord::File(ChatFile { size, ..file }),
            other => other,
        })
        .collect();
    let error = there.refused(part("large", 0, large)).await;
    assert_eq!(error.code(), "session/attachment_too_large");
    // `here` has this attachment id under another name.
    let renamed: Vec<ChatRecord> = records
        .iter()
        .cloned()
        .map(|record| match record {
            ChatRecord::File(file) => ChatRecord::File(ChatFile {
                name: "invoice.pdf".into(),
                ..file
            }),
            other => other,
        })
        .collect();
    let error = here.refused(part("taken", 0, renamed.clone())).await;
    assert!(error.to_string().contains("another file"), "{error}");
    there.import("free", &[renamed]).await;
}

/// While a chat comes in, nobody can make a session of its id and so show the
/// half of it.
#[tokio::test]
async fn a_chat_coming_in_cannot_be_created_from_outside() {
    let here = Place::new(1_000);
    let id = chat(&here).await;
    let records = here.export(&id).await.concat();
    let (begun, _) = here
        .service
        .import(part("move", 0, records[..2].to_vec()))
        .await
        .unwrap();
    let ensure = || {
        let request = json!({ "session_id": begun.session_id });
        here.service
            .ensure(serde_json::from_value(request).unwrap())
    };
    let error = ensure().await.unwrap_err();
    assert!(error.to_string().contains("is being imported"), "{error}");
    here.service
        .import(part("move", 1, records[2..].to_vec()))
        .await
        .unwrap();
    assert!(!ensure().await.unwrap().0.created);
}

#[tokio::test]
async fn the_new_place_can_give_it_a_title_a_harness_and_metadata() {
    let here = Place::new(1_000);
    let id = chat(&here).await;
    let records = here.export(&id).await.concat();
    let request = |metadata: Value| ImportRequest {
        title: Some("Brought over".into()),
        harness: Some("acp-codex".into()),
        metadata: serde_json::from_value(metadata).unwrap(),
        ..part("named", 0, records.clone())
    };
    let error = here.refused(request(json!({ "archived_at": 5 }))).await;
    assert_eq!(error.code(), "session/invalid_request");

    let (response, _) = here
        .service
        .import(request(json!({ "project_id": "p_2", "title_by": "file" })))
        .await
        .unwrap();
    let meta = response.meta.unwrap();
    assert_eq!(meta.title, "Brought over");
    assert_eq!(meta.harness.as_deref(), Some("acp-codex"));
    assert_eq!(
        serde_json::to_value(&meta.metadata).unwrap(),
        json!({ "project_id": "p_2", "title_by": "file" })
    );
}
