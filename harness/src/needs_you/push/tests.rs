//! The push rules on a paused clock, with a recording sink in place of
//! `push-client::send`.

use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::needs_you::NeedsYou;

#[derive(Default)]
struct Recording {
    absent: AtomicBool,
    fail: AtomicBool,
    sent: StdMutex<Vec<Value>>,
}

#[async_trait]
impl Sink for Recording {
    async fn present(&self) -> bool {
        !self.absent.load(Ordering::SeqCst)
    }

    async fn send(&self, request: Value) -> Result<(), String> {
        if self.fail.load(Ordering::SeqCst) {
            return Err("push-client::send timed out".into());
        }
        self.sent.lock().unwrap().push(request);
        Ok(())
    }
}

impl Recording {
    fn take(&self) -> Vec<Value> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }
}

const BOOT_MS: i64 = 1_765_630_000_000;

fn item(id: &str, root: &str, since_ms: i64) -> Item {
    serde_json::from_value(json!({
        "id": id, "revision": 0, "kind": "permission",
        "session_id": root, "root_session_id": root,
        "ref": {"question_id": id}, "since_ms": since_ms, "harness": "claude-code",
        "title": "Pricing page review", "summary": format!("Run {id}"), "risk": "normal",
        "quick": {
            "allow": {"function_id": "harness::ask::answer", "payload": {"session_id": root, "question_id": id, "answers": [{"header": "Permission", "choice": "Allow once"}], "dismissed": false}},
            "deny": {"function_id": "harness::ask::answer", "payload": {"session_id": root, "question_id": id, "answers": [{"header": "Permission", "choice": "Deny"}], "dismissed": false}}
        }
    }))
    .unwrap()
}

fn setup() -> (NeedsYou, Arc<Recording>) {
    let index = NeedsYou::default();
    let sink = Arc::new(Recording::default());
    index.push.attach(sink.clone(), BOOT_MS);
    (index, sink)
}

fn set(index: &NeedsYou, item: Item) {
    let id = item.id.clone();
    if let Some(event) = index.apply(&id, Some(item)) {
        index.push.note(&event, index);
    }
}

fn clear(index: &NeedsYou, id: &str) {
    if let Some(event) = index.apply(id, None) {
        index.push.note(&event, index);
    }
}

async fn wait(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

// Prevents: a push for every card the person answers on the device in use
// (contract §9.1: an item cleared within 2 s notifies nobody).
#[tokio::test(start_paused = true)]
async fn an_item_answered_within_the_hold_notifies_nobody() {
    let (index, sink) = setup();
    set(&index, item("ny_a", "ses_root", BOOT_MS + 10));
    wait(1_500).await;
    clear(&index, "ny_a");
    wait(10_000).await;
    assert!(sink.take().is_empty());
    assert_eq!(index.push.trees(), 0, "nothing left behind");
}

// Prevents: a notification before the hold, a missing alert after it, or
// the payload missing what the extension needs (§10.2, §8.2).
#[tokio::test(start_paused = true)]
async fn an_item_is_pushed_once_its_hold_passes() {
    let (index, sink) = setup();
    set(&index, item("ny_a", "ses_root", BOOT_MS + 10));
    wait(1_900).await;
    assert!(sink.take().is_empty(), "held for 2 s");
    wait(200).await;
    let sent = sink.take();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0],
        json!({
            "collapse": "ses_root", "kind": "alert", "ttl_s": 3600,
            "payload": {
                "item": {"id": "ny_a", "kind": "permission", "session_id": "ses_root",
                    "root_session_id": "ses_root", "title": "Pricing page review",
                    "summary": "Run ny_a", "risk": "normal", "count": 1},
                "quick": item("ny_a", "ses_root", 0).quick,
            }
        })
    );

    // The same item again changes nothing; answering it clears.
    set(&index, item("ny_a", "ses_root", BOOT_MS + 10));
    wait(5_000).await;
    assert!(sink.take().is_empty());
    clear(&index, "ny_a");
    wait(2_100).await;
    assert_eq!(
        sink.take(),
        vec![
            json!({"collapse": "ses_root", "kind": "clear", "ttl_s": 600,
            "payload": {"item": {"root_session_id": "ses_root", "count": 0}}})
        ]
    );
    wait(5_000).await;
    assert!(sink.take().is_empty());
    assert_eq!(index.push.trees(), 0);
}

// Prevents: one buzz per sub-agent request when a tree asks many things at
// once (D31: one notification per conversation tree).
#[tokio::test(start_paused = true)]
async fn a_burst_in_one_tree_is_one_alert_with_a_count() {
    let (index, sink) = setup();
    set(&index, item("ny_a", "ses_root", BOOT_MS + 10));
    wait(1_000).await;
    set(&index, item("ny_b", "ses_root", BOOT_MS + 20));
    wait(500).await;
    set(&index, item("ny_c", "ses_root", BOOT_MS + 30));
    // Another tree is another notification.
    set(&index, item("ny_x", "ses_other", BOOT_MS + 40));
    wait(1_000).await;
    assert!(sink.take().is_empty(), "the first is held for the others");
    wait(1_600).await;
    let sent = sink.take();
    assert_eq!(sent.len(), 2, "{sent:#?}");
    let root = sent.iter().find(|s| s["collapse"] == "ses_root").unwrap();
    assert_eq!(root["kind"], "alert");
    assert_eq!(root["payload"]["item"]["id"], "ny_a", "the oldest leads");
    assert_eq!(root["payload"]["item"]["count"], 3);
    assert!(
        root["payload"].get("quick").is_none(),
        "no actions on a count"
    );
    let other = sent.iter().find(|s| s["collapse"] == "ses_other").unwrap();
    assert_eq!(other["payload"]["item"]["count"], 1);

    // Answering one while others remain: a silent update.
    clear(&index, "ny_a");
    wait(2_100).await;
    let sent = sink.take();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["kind"], "update");
    assert_eq!(sent[0]["payload"]["item"]["id"], "ny_b");
    assert_eq!(sent[0]["payload"]["item"]["count"], 2);

    // A new item while the notification shows: alert again.
    set(&index, item("ny_d", "ses_root", BOOT_MS + 50));
    wait(2_100).await;
    let sent = sink.take();
    assert_eq!(sent[0]["kind"], "alert");
    assert_eq!(sent[0]["payload"]["item"]["count"], 3);
}

// Prevents: a tree that keeps asking never notifying (the coalescing wait
// is capped).
#[tokio::test(start_paused = true)]
async fn a_steady_stream_still_pushes_within_the_cap() {
    let (index, sink) = setup();
    for n in 0..8 {
        set(&index, item(&format!("ny_{n}"), "ses_root", BOOT_MS + n));
        wait(900).await;
        if n == 4 {
            // 4.5 s in: the first push went out at the 4 s cap.
            let sent = sink.take();
            assert_eq!(sent.len(), 1, "{sent:#?}");
            assert_eq!(sent[0]["kind"], "alert");
        }
    }
    wait(10_000).await;
    let sent = sink.take();
    assert!(!sent.is_empty());
    assert_eq!(sent.last().unwrap()["payload"]["item"]["count"], 8);
}

// Prevents: a harness restart buzzing the person again for what the phone
// already shows.
#[tokio::test(start_paused = true)]
async fn items_from_before_the_boot_come_back_silently() {
    let (index, sink) = setup();
    set(&index, item("ny_old", "ses_root", BOOT_MS - 60_000));
    wait(2_100).await;
    let sent = sink.take();
    assert_eq!(sent[0]["kind"], "update");
}

// Prevents: an engine without push-client getting calls it can't answer,
// or a failed send blocking the next one.
#[tokio::test(start_paused = true)]
async fn nothing_is_called_without_push_client_and_failures_retry_later() {
    let (index, sink) = setup();
    sink.absent.store(true, Ordering::SeqCst);
    set(&index, item("ny_a", "ses_root", BOOT_MS + 10));
    wait(3_000).await;
    assert!(sink.take().is_empty());

    sink.absent.store(false, Ordering::SeqCst);
    sink.fail.store(true, Ordering::SeqCst);
    set(&index, item("ny_b", "ses_root", BOOT_MS + 20));
    wait(3_000).await;
    assert!(sink.take().is_empty());

    sink.fail.store(false, Ordering::SeqCst);
    set(&index, item("ny_c", "ses_root", BOOT_MS + 30));
    wait(3_000).await;
    let sent = sink.take();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["kind"], "alert");
    assert_eq!(sent[0]["payload"]["item"]["count"], 3);
}

// Prevents: a stale notification in a tree the item left.
#[tokio::test(start_paused = true)]
async fn an_item_that_moves_tree_leaves_the_old_one() {
    let (index, sink) = setup();
    set(&index, item("ny_a", "ses_child", BOOT_MS + 10));
    wait(2_100).await;
    assert_eq!(sink.take()[0]["collapse"], "ses_child");
    let mut moved = item("ny_a", "ses_root", BOOT_MS + 10);
    moved.session_id = "ses_child".into();
    set(&index, moved);
    wait(2_100).await;
    let sent = sink.take();
    let kinds: Vec<(&str, &str)> = sent
        .iter()
        .map(|s| (s["collapse"].as_str().unwrap(), s["kind"].as_str().unwrap()))
        .collect();
    assert!(kinds.contains(&("ses_child", "clear")), "{kinds:?}");
    assert!(kinds.contains(&("ses_root", "alert")), "{kinds:?}");
}

// Prevents: a notification action that runs a call the app must refuse,
// or actions on a high-risk card.
#[test]
fn quick_only_for_a_lone_item_with_allowed_calls() {
    let lone = item("ny_a", "ses_root", 0);
    assert!(payload(&lone, 1).get("quick").is_some());
    assert!(payload(&lone, 2).get("quick").is_none());
    let mut odd = lone.clone();
    odd.quick.as_mut().unwrap().allow.function_id = "shell::exec".into();
    assert!(payload(&odd, 1).get("quick").is_none());
    let mut high = lone;
    high.risk = super::super::Risk::High;
    high.quick = None;
    let shown = payload(&high, 1);
    assert_eq!(shown["item"]["risk"], "high");
    assert!(shown.get("quick").is_none());
}

// Prevents: calls to push-client::send on an engine that has no
// push-client (or before discovery has read the registry).
#[tokio::test]
async fn the_bus_sink_is_present_only_when_the_registry_lists_send() {
    use crate::clients::FunctionDescriptor;
    let functions = crate::discovery::new_cell();
    let sink = BusSink {
        iii: Arc::new(IIIClient::new("ws://127.0.0.1:0")),
        functions: functions.clone(),
    };
    assert!(!sink.present().await, "an empty registry");
    let descriptor = |id: &str| FunctionDescriptor {
        function_id: id.into(),
        namespace: "default".into(),
        description: None,
        parameters: None,
    };
    *functions.write().await = Arc::new(crate::discovery::snapshot_of(vec![descriptor(
        "push-client::devices::list",
    )]));
    assert!(!sink.present().await);
    *functions.write().await = Arc::new(crate::discovery::snapshot_of(vec![descriptor(SEND_FN)]));
    assert!(sink.present().await);
}
