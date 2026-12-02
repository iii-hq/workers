//! The configuration entry (iii-config-client) against a fake engine that
//! plays the configuration worker.

mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use provider_antigravity::configuration::{CONFIG_FN_ID, config_id, watch_config};
use serde_json::{Value, json};
use support::{Engine, Reply};

/// The configuration worker: `ensure` and `get` fail the given number of
/// times (as a timeout would), then answer; every call is timed.
#[derive(Default)]
struct Configuration {
    stored: Value,
    ensure_failures: usize,
    get_failures: usize,
    calls: Vec<(String, Instant)>,
}

fn answers(
    configuration: Arc<Mutex<Configuration>>,
) -> impl FnMut(&str, &Value) -> Option<Reply> + Send + 'static {
    move |function_id, _data| {
        let mut configuration = configuration.lock().unwrap();
        configuration
            .calls
            .push((function_id.to_string(), Instant::now()));
        let timeout =
            || Err(json!({ "code": "TIMEOUT", "message": "invocation timed out after 5000ms" }));
        match function_id {
            "configuration::ensure" if configuration.ensure_failures > 0 => {
                configuration.ensure_failures -= 1;
                Some(timeout())
            }
            "configuration::ensure" => Some(Ok(json!({ "action": "seeded" }))),
            "configuration::get" if configuration.get_failures > 0 => {
                configuration.get_failures -= 1;
                Some(timeout())
            }
            "configuration::get" => Some(Ok(json!({ "value": configuration.stored }))),
            _ => None,
        }
    }
}

type Applied = Arc<Mutex<Vec<String>>>;

async fn watched(configuration: &Arc<Mutex<Configuration>>) -> (Engine, Applied) {
    let engine = Engine::start(answers(configuration.clone())).await;
    let applied: Applied = Arc::default();
    let record = applied.clone();
    watch_config(Arc::new(engine.worker()), move |value| {
        record.lock().unwrap().push(value)
    })
    .await;
    (engine, applied)
}

async fn applied_twice(applied: &Applied) {
    for _ in 0..200 {
        if applied.lock().unwrap().len() >= 2 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("not applied twice: {:?}", applied.lock().unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_whose_reload_fails_is_retried_until_it_applies() {
    let configuration = Arc::new(Mutex::new(Configuration {
        stored: json!({ "agy_bin": "/opt/agy" }),
        ..Configuration::default()
    }));
    let (engine, applied) = watched(&configuration).await;
    applied_twice(&applied).await;
    {
        let mut configuration = configuration.lock().unwrap();
        configuration.stored = json!({ "agy_bin": "/new/agy" });
        configuration.get_failures = 3; // one whole fetch, with iii-config-client's own retries
    }
    assert_eq!(
        engine.invoke(CONFIG_FN_ID, json!({})).await,
        Ok(json!({ "ok": true }))
    );
    assert_eq!(
        applied.lock().unwrap().last().map(String::as_str),
        Some("/new/agy")
    );
}

fn is_reload_function(frame: &Value) -> bool {
    frame["type"] == "registerfunction" && frame["id"] == CONFIG_FN_ID
}

#[tokio::test(flavor = "multi_thread")]
async fn watch_config_creates_the_entry_applies_the_stored_value_and_reloads_on_every_save() {
    let configuration = Arc::new(Mutex::new(Configuration {
        stored: json!({ "agy_bin": "/opt/agy" }),
        ..Configuration::default()
    }));
    let (engine, applied) = watched(&configuration).await;

    let calls = engine.calls("configuration::");
    let ensure = &calls[0];
    assert_eq!(ensure["function_id"], "configuration::ensure");
    assert_eq!(ensure["namespace"], "default");
    let entry = &ensure["data"];
    assert_eq!(entry["id"], config_id());
    assert_eq!(entry["name"], "Antigravity");
    assert_eq!(
        entry["metadata"],
        json!({ "ui_form": "provider-antigravity" })
    );
    assert_eq!(entry["initial_value"], json!({ "agy_bin": "" }));
    assert_eq!(entry["schema"]["additionalProperties"], false);
    assert_eq!(entry["schema"]["properties"]["agy_bin"]["type"], "string");
    assert_eq!(entry["schema"]["properties"]["agy_bin"]["pattern"], "^$|^/");
    let get = &calls[1];
    assert_eq!(get["function_id"], "configuration::get");
    assert_eq!(get["namespace"], "default");
    assert_eq!(get["data"]["id"], config_id());
    // The Rust port reads once more right after the observer binds (iii-config-client), off the boot path.
    applied_twice(&applied).await;
    assert_eq!(*applied.lock().unwrap(), ["/opt/agy", "/opt/agy"]);

    let observed = engine
        .wait_for(|frame| {
            frame["type"] == "observe"
                && frame["source"]["function_id"] == "configuration::on-updated"
        })
        .await;
    assert_eq!(
        observed["source"]["filters"],
        json!({ "input.id": { "$eq": config_id() }, "input.event_type": { "$eq": "configuration:updated" } })
    );
    assert_eq!(observed["source"]["capture"], json!(["output"]));
    assert_eq!(observed["target"]["function_id"], CONFIG_FN_ID);

    configuration.lock().unwrap().stored = json!({ "agy_bin": "" });
    // iii-config-client acknowledges with {ok: true} (the TS handler returned null).
    assert_eq!(
        engine.invoke(CONFIG_FN_ID, json!({})).await,
        Ok(json!({ "ok": true }))
    );
    assert_eq!(applied.lock().unwrap().last().map(String::as_str), Some(""));
}

#[tokio::test(flavor = "multi_thread")]
async fn watch_config_runs_on_the_defaults_while_configuration_does_not_answer_and_retries_with_backoff()
 {
    // iii-config-client tries each call 3 times per attempt: two failed ensure
    // attempts, then one where get fails, then both answer.
    let configuration = Arc::new(Mutex::new(Configuration {
        stored: json!({ "agy_bin": "/opt/agy" }),
        ensure_failures: 6,
        get_failures: 3,
        ..Configuration::default()
    }));
    let (engine, applied) = watched(&configuration).await;
    assert!(applied.lock().unwrap().is_empty());
    assert!(!engine.frames().iter().any(is_reload_function));

    engine.wait_for(is_reload_function).await;
    let calls = configuration.lock().unwrap().calls.clone();
    let names: Vec<&str> = calls
        .iter()
        .map(|(name, _)| name.trim_start_matches("configuration::"))
        .collect();
    let attempts = [
        &["ensure", "ensure", "ensure"][..],
        &["ensure", "ensure", "ensure"],
        &["ensure", "get", "get", "get"],
        &["ensure", "get"],
    ];
    assert_eq!(names[..12], attempts.concat()[..], "{names:?}");
    // 1 s, 2 s, then 4 s between the attempts.
    let mut next = 0;
    let starts: Vec<usize> = attempts
        .iter()
        .map(|attempt| {
            let start = next;
            next += attempt.len();
            start
        })
        .collect();
    for (index, delay) in [(1, 1_000), (2, 2_000), (3, 4_000)] {
        let gap = calls[starts[index]].1 - calls[starts[index] - 1].1;
        let delay = Duration::from_millis(delay);
        assert!(
            gap >= delay && gap < delay + Duration::from_secs(1),
            "attempt {index} after {gap:?}"
        );
    }
    engine
        .wait_for(|frame| {
            frame["type"] == "observe"
                && frame["source"]["function_id"] == "configuration::on-updated"
        })
        .await;
    let observers = engine
        .observed()
        .into_iter()
        .filter(|(source, _)| source["function_id"] == "configuration::on-updated")
        .count();
    assert_eq!(observers, 1);
    assert_eq!(
        applied.lock().unwrap().first().map(String::as_str),
        Some("/opt/agy")
    );
}
