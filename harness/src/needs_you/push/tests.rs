//! The push rules on a paused clock (one test on real threads), with a
//! recording sink in place of `push-client::send` and a memory store in
//! place of `harness_needs_you_push`.

use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::*;
use crate::needs_you::NeedsYou;

#[derive(Default)]
struct Recording {
    absent: AtomicBool,
    fail: AtomicBool,
    /// Sends that failed.
    failed: AtomicUsize,
    sent: StdMutex<Vec<Value>>,
}

#[async_trait]
impl Sink for Recording {
    async fn present(&self) -> bool {
        !self.absent.load(Ordering::SeqCst)
    }

    async fn send(&self, request: Value) -> Result<(), String> {
        if self.fail.load(Ordering::SeqCst) {
            self.failed.fetch_add(1, Ordering::SeqCst);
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

/// `harness_needs_you_push` in memory; `broken` fails every read.
#[derive(Default)]
struct Kept {
    broken: AtomicBool,
    rows: StdMutex<HashMap<String, Shown>>,
}

#[async_trait]
impl ShownStore for Kept {
    async fn load(&self) -> Result<Vec<(String, Shown)>, String> {
        if self.broken.load(Ordering::SeqCst) {
            return Err("state unavailable".into());
        }
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .map(|(root, shown)| (root.clone(), shown.clone()))
            .collect())
    }

    async fn save(&self, root: &str, shown: Option<&Shown>) -> Result<(), String> {
        let mut rows = self.rows.lock().unwrap();
        match shown {
            Some(shown) => rows.insert(root.to_string(), shown.clone()),
            None => rows.remove(root),
        };
        Ok(())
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

async fn setup() -> (NeedsYou, Arc<Recording>) {
    let (index, sink, _) = setup_with(Arc::new(Kept::default()), Arc::default()).await;
    (index, sink)
}

async fn setup_with(
    kept: Arc<Kept>,
    sink: Arc<Recording>,
) -> (NeedsYou, Arc<Recording>, Arc<Kept>) {
    let index = NeedsYou::default();
    index
        .push
        .attach(&index, sink.clone(), kept.clone(), BOOT_MS)
        .await;
    (index, sink, kept)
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
    let (index, sink) = setup().await;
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
    let (index, sink) = setup().await;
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
    let (index, sink) = setup().await;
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
    let (index, sink) = setup().await;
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
// may show, when what it showed can't be read.
#[tokio::test(start_paused = true)]
async fn items_from_before_the_boot_come_back_silently_without_the_record() {
    let kept = Arc::new(Kept::default());
    kept.broken.store(true, Ordering::SeqCst);
    let (index, sink, _) = setup_with(kept, Arc::default()).await;
    set(&index, item("ny_old", "ses_root", BOOT_MS - 60_000));
    wait(2_100).await;
    let sent = sink.take();
    assert_eq!(sent[0]["kind"], "update");
}

// Prevents: a restarted harness alerting again for what the phone shows,
// staying silent about what it never showed, or leaving a notification up
// for a tree answered while it was down (review item 10).
#[tokio::test(start_paused = true)]
async fn a_restart_resumes_from_what_the_notifications_showed() {
    let (before, sink, kept) = setup_with(Arc::default(), Arc::default()).await;
    set(&before, item("ny_a", "ses_shown", BOOT_MS - 9_000));
    set(&before, item("ny_b", "ses_gone", BOOT_MS - 9_000));
    wait(2_100).await;
    assert_eq!(sink.take().len(), 2);
    assert_eq!(kept.rows.lock().unwrap().len(), 2, "kept per tree");
    assert!(
        !serde_json::to_string(kept.rows.lock().unwrap().get("ses_shown").unwrap())
            .unwrap()
            .contains("Run ny_a"),
        "a digest, not the text"
    );

    // Restart: ses_shown's item is still there, ses_gone's was answered
    // meanwhile, and ses_new has one the harness never pushed.
    let sink = Arc::new(Recording::default());
    let (after, sink, kept) = setup_with(kept, sink).await;
    set(&after, item("ny_a", "ses_shown", BOOT_MS - 9_000));
    set(&after, item("ny_n", "ses_new", BOOT_MS - 5_000));
    wait(2_100).await;
    let sent = sink.take();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert_eq!(
        (sent[0]["collapse"].as_str(), sent[0]["kind"].as_str()),
        (Some("ses_new"), Some("alert")),
        "never shown, so an alert though it is older than the boot"
    );
    wait(13_000).await;
    let sent = sink.take();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert_eq!(
        (sent[0]["collapse"].as_str(), sent[0]["kind"].as_str()),
        (Some("ses_gone"), Some("clear")),
        "once the index settled"
    );
    let rows = kept.rows.lock().unwrap();
    assert!(rows.contains_key("ses_shown") && rows.contains_key("ses_new"));
    assert!(!rows.contains_key("ses_gone"), "forgotten once cleared");
}

// Prevents: an engine without push-client getting calls it can't answer,
// or items waiting for the next change once it appears (review item 10).
#[tokio::test(start_paused = true)]
async fn nothing_is_called_without_push_client_and_its_arrival_pushes() {
    let sink = Arc::new(Recording::default());
    sink.absent.store(true, Ordering::SeqCst);
    let (index, sink, _) = setup_with(Arc::default(), sink).await;
    set(&index, item("ny_a", "ses_root", BOOT_MS + 10));
    set(&index, item("ny_x", "ses_other", BOOT_MS + 20));
    wait(10_000).await;
    assert!(sink.take().is_empty());

    sink.absent.store(false, Ordering::SeqCst);
    wait(2_100).await;
    let mut sent: Vec<(String, String)> = sink
        .take()
        .iter()
        .map(|s| {
            (
                s["collapse"].as_str().unwrap().into(),
                s["kind"].as_str().unwrap().into(),
            )
        })
        .collect();
    sent.sort();
    assert_eq!(
        sent,
        [
            ("ses_other".to_string(), "alert".to_string()),
            ("ses_root".to_string(), "alert".to_string())
        ]
    );
}

// Prevents: a failed send leaving the notification wrong until the next
// change (review item 5): retried 1 s, 2 s, 4 s, ... until it goes.
#[tokio::test(start_paused = true)]
async fn a_failed_send_is_retried_with_backoff() {
    let (index, sink) = setup().await;
    sink.fail.store(true, Ordering::SeqCst);
    set(&index, item("ny_a", "ses_root", BOOT_MS + 10));
    wait(2_100).await;
    assert_eq!(sink.failed.load(Ordering::SeqCst), 1);
    wait(1_000).await;
    assert_eq!(sink.failed.load(Ordering::SeqCst), 2, "1 s later");
    wait(2_000).await;
    assert_eq!(sink.failed.load(Ordering::SeqCst), 3, "2 s later");
    wait(3_900).await;
    assert_eq!(sink.failed.load(Ordering::SeqCst), 3, "not before 4 s");
    sink.fail.store(false, Ordering::SeqCst);
    wait(200).await;
    let sent = sink.take();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["kind"], "alert");
    wait(60_000).await;
    assert!(sink.take().is_empty(), "no more once it went");

    // A change while backing off tries at once.
    sink.fail.store(true, Ordering::SeqCst);
    clear(&index, "ny_a");
    wait(2_100).await;
    let failed = sink.failed.load(Ordering::SeqCst);
    wait(60_000).await;
    assert!(
        sink.failed.load(Ordering::SeqCst) > failed + 3,
        "still retrying"
    );
    sink.fail.store(false, Ordering::SeqCst);
    set(&index, item("ny_b", "ses_root", BOOT_MS + 20));
    wait(2_100).await;
    let sent = sink.take();
    assert!(!sent.is_empty(), "the change did not wait for the backoff");
}

// Prevents: retrying a push forever after it lost its point.
#[tokio::test(start_paused = true)]
async fn retries_stop_at_the_push_ttl() {
    let (index, sink) = setup().await;
    set(&index, item("ny_a", "ses_root", BOOT_MS + 10));
    wait(2_100).await;
    assert_eq!(sink.take().len(), 1);
    sink.fail.store(true, Ordering::SeqCst);
    clear(&index, "ny_a");
    // A clear lives 10 minutes: retries (backoff capped at 5 min) stop then.
    wait(601_000 + 2_000).await;
    let failed = sink.failed.load(Ordering::SeqCst);
    assert!(failed >= 9, "{failed}");
    wait(3_600_000).await;
    assert_eq!(sink.failed.load(Ordering::SeqCst), failed, "gave up");
    assert_eq!(index.push.trees(), 1, "what is shown is still known");
}

// Prevents: the newest item lost when it lands while a flush has read the
// index but not decided yet (review item 4), on real threads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_landing_mid_flush_is_pushed() {
    let (index, sink) = setup().await;
    index.push.set_timing(Timing {
        hold: Duration::from_millis(40),
        coalesce_max: Duration::from_millis(80),
        retry_min: Duration::from_millis(20),
        retry_max: Duration::from_millis(100),
        watch_every: Duration::from_secs(60),
        boot_settle: Duration::from_millis(100),
    });
    let late = index.clone();
    let runtime = tokio::runtime::Handle::current();
    index.push.set_after_read(Box::new(move || {
        let late = late.clone();
        let runtime = runtime.clone();
        // Another thread commits a change inside the window, and is done
        // before the flush decides.
        std::thread::spawn(move || {
            let _entered = runtime.enter();
            set(&late, item("ny_b", "ses_root", BOOT_MS + 20));
        })
        .join()
        .unwrap();
    }));
    set(&index, item("ny_a", "ses_root", BOOT_MS + 10));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut seen = Vec::new();
    while std::time::Instant::now() < deadline {
        seen.extend(sink.take());
        if seen.iter().any(|s| s["payload"]["item"]["count"] == 2) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        seen.iter().any(|s| s["payload"]["item"]["count"] == 2),
        "the item that landed mid-flush was never pushed: {seen:#?}"
    );
}

// Prevents: a stale notification in a tree the item left.
#[tokio::test(start_paused = true)]
async fn an_item_that_moves_tree_leaves_the_old_one() {
    let (index, sink) = setup().await;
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
    // Prevents: actions on a high-risk item whatever set them (review
    // item 11): its quick is set, its risk is high.
    let mut high = lone;
    high.risk = super::super::Risk::High;
    assert!(high.quick.is_some());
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
