use super::*;
use std::sync::Mutex;
use tokio::time::advance;

const SOURCE: &str = "containers:
  ade: {worker: 'package://ade', version: 2.0.0}
  ide: {worker: 'package://ide', version: 3.0.0}
  other: {worker: 'path://../acp-client/iii.toml', start_after: [ide]}
  tail: {worker: 'package://example.org/harness', start_after: [other]}
";

struct Fake {
    file: Mutex<String>,
    answer: Mutex<Value>,
    looks: Mutex<Vec<Value>>,
    calls: Mutex<Vec<(&'static str, Value)>>,
    refuse: bool,
    accepted: bool,
    result: Mutex<Value>,
    unanswered: Mutex<u32>,
    second: Option<Notify>,
}

#[async_trait]
impl Backend for Fake {
    async fn file(&self) -> Result<File, String> {
        Ok(File {
            path: "project.yaml".into(),
            source: self.file.lock().unwrap().clone(),
        })
    }

    async fn preview(&self, input: &Value) -> Result<Preview, String> {
        let second = {
            let mut looks = self.looks.lock().unwrap();
            looks.push(input.clone());
            looks.len() == 2
        };
        if second && let Some(wait) = &self.second {
            wait.notified().await;
        }
        serde_json::from_value(self.answer.lock().unwrap().clone()).map_err(|e| e.to_string())
    }

    async fn compose(
        &self,
        function: &'static str,
        payload: Value,
        _: u64,
    ) -> Result<Value, String> {
        self.calls.lock().unwrap().push((function, payload));
        if self.refuse {
            return Err("Compose refused.".into());
        }
        if function == "compose::operation" {
            let mut unanswered = self.unanswered.lock().unwrap();
            if *unanswered > 0 {
                *unanswered -= 1;
                return Err("No answer.".into());
            }
            return Ok(self.result.lock().unwrap().clone());
        }
        if self.accepted {
            return Ok(json!({"operation_id":"op","status":"accepted"}));
        }
        Ok(json!({"status":"ok"}))
    }

    fn changed(&self) {}
}

fn fake() -> Fake {
    Fake {
        file: Mutex::new(SOURCE.into()),
        answer: Mutex::new(json!({"chats":[{"effect":"goes_on"}], "commands":2, "terminals":1})),
        looks: Mutex::default(),
        calls: Mutex::default(),
        refuse: false,
        accepted: false,
        result: Mutex::new(json!({"status":"running"})),
        unanswered: Mutex::default(),
        second: None,
    }
}

fn restart() -> Request {
    serde_json::from_value(json!({"operation":"restart","workers":["ide"]})).unwrap()
}

fn update() -> Request {
    serde_json::from_value(
        json!({"operation":"set-versions","workers":["ade","ide"],"versions":{
            "ade":{"package":"ade","version":"1.0.0"},
            "ide":{"package":"ide","version":"2.0.0-next.1"}
        }}),
    )
    .unwrap()
}

async fn tick(seconds: u64) {
    tokio::task::yield_now().await;
    advance(Duration::from_secs(seconds)).await;
    tokio::task::yield_now().await;
}

// Prevents event bursts from releasing twice or cutting the two seconds short.
#[tokio::test(start_paused = true)]
async fn waits_for_two_clear_looks_and_runs_once() {
    let backend = Arc::new(fake());
    let queue = Queue::new(backend.clone());
    let clear = backend.answer.lock().unwrap().clone();
    backend.answer.lock().unwrap()["chats"] =
        json!([{"effect":"ends","waiting":"ask"},{"effect":"call_cut"},{"effect":"goes_on"}]);
    queue.start(restart()).await.unwrap();
    tick(30).await;
    let counts = queue.get().unwrap().counts.unwrap();
    assert_eq!(
        (
            counts.chats,
            counts.waiting,
            counts.commands,
            counts.terminals
        ),
        (2, 1, 2, 1)
    );
    assert!(
        queue
            .start(update())
            .await
            .err()
            .unwrap()
            .contains("restart ide")
    );
    *backend.answer.lock().unwrap() = clear;
    queue.recheck();
    tick(1).await;
    queue.recheck();
    queue.recheck();
    tick(0).await;
    assert!(backend.calls.lock().unwrap().is_empty());
    tick(1).await;
    tick(60).await;
    assert!(queue.get().is_none());
    assert_eq!(
        *backend.calls.lock().unwrap(),
        [(
            "compose::restart",
            json!({"file":"project.yaml","container":"ide"})
        )]
    );
}

// Prevents a queued follow-up turn from being cut off by the first clear answer.
#[tokio::test(start_paused = true)]
async fn another_turn_resets_the_two_looks() {
    let backend = Arc::new(fake());
    let queue = Queue::new(backend.clone());
    queue.start(restart()).await.unwrap();
    tick(1).await;
    backend.answer.lock().unwrap()["chats"] = json!([{"effect":"call_cut"}]);
    tick(1).await;
    assert_eq!(queue.get().unwrap().counts.unwrap().chats, 1);
    backend.answer.lock().unwrap()["chats"] = json!([]);
    queue.recheck();
    tick(1).await;
    assert!(backend.calls.lock().unwrap().is_empty());
    tick(1).await;
    assert!(queue.get().is_none());
}

// Prevents a late preview from reviving a cancelled or forgotten request.
#[tokio::test(start_paused = true)]
async fn cancel_and_shutdown_during_the_second_read() {
    for shutdown in [false, true] {
        let backend = Arc::new(Fake {
            second: Some(Notify::new()),
            ..fake()
        });
        let queue = Queue::new(backend.clone());
        queue.start(restart()).await.unwrap();
        tick(2).await;
        assert_eq!(backend.looks.lock().unwrap().len(), 2);
        if shutdown {
            queue.shutdown();
            assert!(queue.start(restart()).await.is_err());
        } else {
            queue.control(None, false).unwrap();
        }
        backend.second.as_ref().unwrap().notify_one();
        tick(60).await;
        assert!(backend.calls.lock().unwrap().is_empty());
        assert!(queue.get().is_none());
    }
}

// Prevents a timeout, a partial read or an endless chat from releasing a change or blocking the controls.
#[tokio::test(start_paused = true)]
async fn no_deadline_and_now_can_override_the_wait() {
    let backend = Arc::new(fake());
    let queue = Queue::new(backend.clone());
    let request = queue.start(restart()).await.unwrap();
    backend.answer.lock().unwrap()["unread"] = json!(["terminals"]);
    tick(30).await;
    assert!(queue.get().unwrap().counts.unwrap().unread);
    *backend.answer.lock().unwrap() = Value::Null;
    tick(30).await;
    assert!(queue.get().unwrap().counts.unwrap().unread);
    *backend.answer.lock().unwrap() =
        json!({"chats":[{"effect":"may_end"}],"commands":0,"terminals":0});
    for _ in 0..10 {
        tick(86_400).await;
        assert_eq!(queue.get().unwrap().counts.unwrap().chats, 1);
    }
    assert!(backend.calls.lock().unwrap().is_empty());
    assert!(queue.control(Some("stale"), true).is_err());
    queue.control(Some(&request.id), true).unwrap();
    assert!(queue.control(None, true).is_err());
    tick(0).await;
    assert_eq!(backend.calls.lock().unwrap().len(), 1);
}

// Prevents a refusal from being submitted again on the next event or timer.
#[tokio::test(start_paused = true)]
async fn a_failure_stays_visible_until_dismissed() {
    let backend = Arc::new(Fake {
        refuse: true,
        ..fake()
    });
    let queue = Queue::new(backend.clone());
    queue.start(restart()).await.unwrap();
    tick(2).await;
    queue.recheck();
    tick(60).await;
    assert_eq!(
        queue.get().unwrap().error.as_deref(),
        Some("Compose refused.")
    );
    assert!(queue.control(None, true).is_err());
    assert_eq!(backend.calls.lock().unwrap().len(), 1);
    queue.control(None, false).unwrap();
    assert!(queue.get().is_none());
    for status in ["failed", "cancelled", "unexpected"] {
        assert!(outcome(&json!({"status":status})).is_err());
    }
}

// Prevents a later failure of an accepted update from looking like success or causing another add.
#[tokio::test(start_paused = true)]
async fn an_accepted_update_can_fail_later() {
    let backend = Arc::new(Fake {
        accepted: true,
        ..fake()
    });
    let queue = Queue::new(backend.clone());
    queue.start(update()).await.unwrap();
    tick(2).await;
    assert!(matches!(queue.get().unwrap().phase, queue::Phase::Running));
    assert!(queue.control(None, true).is_err());
    *backend.result.lock().unwrap() = json!({"status":"failed"});
    queue.recheck();
    tick(0).await;
    tick(60).await;
    assert!(matches!(queue.get().unwrap().phase, queue::Phase::Failed));
    let calls = backend.calls.lock().unwrap();
    assert_eq!(
        calls.iter().map(|c| c.0).collect::<Vec<_>>(),
        ["compose::add", "compose::operation", "compose::operation"]
    );
    assert_eq!(calls[1].1, json!({"operation_id":"op"}));
}

// Prevents a slow answer during an install from reading as a failed update, and a lost daemon from leaving the line forever.
#[tokio::test(start_paused = true)]
async fn two_missed_answers_are_not_a_failure_and_three_are() {
    for (missed, failed) in [(2, false), (3, true)] {
        let backend = Arc::new(Fake {
            accepted: true,
            ..fake()
        });
        *backend.unanswered.lock().unwrap() = missed;
        *backend.result.lock().unwrap() = json!({"status":"succeeded"});
        let queue = Queue::new(backend.clone());
        queue.start(update()).await.unwrap();
        tick(2).await;
        for _ in 0..3 {
            tick(30).await;
        }
        assert_eq!(queue.get().is_some(), failed);
        assert_eq!(
            backend
                .calls
                .lock()
                .unwrap()
                .iter()
                .filter(|c| c.0 == "compose::add")
                .count(),
            1
        );
    }
}

// Prevents a version moving while we wait or leaving another submission for a replaced ADE.
#[tokio::test(start_paused = true)]
async fn older_versions_and_ade_last_in_one_handoff() {
    let backend = Arc::new(fake());
    let queue = Queue::new(backend.clone());
    queue.start(update()).await.unwrap();
    tick(2).await;
    assert!(queue.get().is_none());
    assert_eq!(
        *backend.calls.lock().unwrap(),
        [(
            "compose::add",
            json!({"file":"project.yaml","workers":[
                {"worker":"package://ide","version":"2.0.0-next.1"},
                {"worker":"package://ade","version":"1.0.0"}
            ]})
        )]
    );
}

// Prevents Now or the automatic run from applying a stale choice to a different declaration.
#[tokio::test(start_paused = true)]
async fn checks_the_file_again_even_for_now() {
    for (source, reason) in [
        (format!("{SOURCE}# changed\n"), "changed"),
        (
            SOURCE.replace("package://ide", "package://else/ide"),
            "same declared package",
        ),
        (SOURCE.replace("  ide:", "  gone:"), "isn't declared"),
    ] {
        for now in [true, false] {
            let backend = Arc::new(fake());
            let queue = Queue::new(backend.clone());
            queue.start(update()).await.unwrap();
            *backend.file.lock().unwrap() = source.clone();
            if now {
                queue.control(None, true).unwrap();
            }
            tick(2).await;
            assert!(queue.get().unwrap().error.unwrap().contains(reason));
            assert!(backend.calls.lock().unwrap().is_empty());
        }
    }
}

// Prevents stopping a dependency without checking the chats of its dependents.
#[tokio::test(start_paused = true)]
async fn a_stop_checks_aliases_and_transitive_dependents() {
    let backend = Arc::new(fake());
    let queue = Queue::new(backend.clone());
    let mut stop = restart();
    stop.operation = plan::Operation::Stop;
    queue.start(stop).await.unwrap();
    tick(2).await;
    assert_eq!(
        backend.looks.lock().unwrap()[0],
        json!({"workers":["acp-client","harness","ide","other","tail"],"stop":true})
    );
    assert_eq!(
        backend.calls.lock().unwrap()[0],
        (
            "compose::down",
            json!({"file":"project.yaml","container":"ide"})
        )
    );
}

// Prevents conversation calls, arbitrary edits, selectors and additions from being queued.
#[tokio::test]
async fn only_exact_declared_packages_and_unmarked_calls() {
    assert!(person(None).is_ok());
    for mark in [json!("s1"), json!(false), Value::Null] {
        assert!(person(Some(json!({"__harness_session":mark}))).is_err());
    }
    for field in ["file", "run", "environment", "worker", "script"] {
        let mut input = serde_json::to_value(restart()).unwrap();
        input[field] = json!("other");
        assert!(serde_json::from_value::<Request>(input).is_err());
    }
    let queue = Queue::new(Arc::new(fake()));
    for version in ["next", "latest", "*", "^1.2.0", "1.2"] {
        let mut request = update();
        request.versions.get_mut("ide").unwrap().version = version.into();
        assert!(queue.start(request).await.is_err());
    }
    for names in [
        vec![],
        vec!["new"],
        vec!["ide", "ide"],
        vec!["ide", "other"],
    ] {
        let mut request = restart();
        request.workers = names.into_iter().map(String::from).collect();
        assert!(queue.start(request).await.is_err());
    }
}
