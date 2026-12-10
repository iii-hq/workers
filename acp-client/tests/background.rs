#![cfg(all(unix, feature = "test-fixtures"))]
//! Claude Code's background shells and monitors, tracked: the tool-call
//! updates of a real Claude Code 2.1.333 conversation (recorded through
//! acp-client, `tests/fixtures/background`) replayed by the fake agent, and
//! the `.output` files that conversation left, written as Claude Code writes
//! them, in the tasks folder Claude Code would use for the fake agent's
//! session.

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use acp_client::background::{
    self, EPOCH_SCOPE, ListRequest, MAX_LIVE, ON_CHANGED_FN, REV_BITS, ReadRequest, SCOPE,
    STEER_METHOD, StopRequest, TEXT_CAP, shape,
};
use acp_client::config::RawConfig;
use acp_client::runtime::RunTimings;
use serde_json::{Value, json};
use support::{Started, boot, eventually, fast_run};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/background");
const TICK: &str = "bpn6s5zzb";
const MONITOR: &str = "b835g81ao";

/// The recorded updates of `scenes`, in order, with `{TASKS}` set to `tasks`.
fn scenes(names: &[&str], tasks: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(format!("{FIXTURES}/claude-2.1.333.json")).unwrap();
    let text = text.replace("{TASKS}", tasks.to_str().unwrap());
    let recorded: Value = serde_json::from_str(&text).unwrap();
    names
        .iter()
        .flat_map(|name| recorded["scenes"][*name].as_array().unwrap().clone())
        .collect()
}

/// The `.output` file `id` the real conversation left.
fn recorded_output(id: &str) -> Vec<u8> {
    std::fs::read(format!("{FIXTURES}/{id}.output")).unwrap()
}

fn append(path: &Path, data: &[u8]) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(data).unwrap();
}

/// The fake agent with its `TMPDIR` in a temp folder, and the tasks folder
/// Claude Code would write its files to for the turn's session (`fake-1`).
struct Bed {
    s: Started,
    tasks: PathBuf,
    _tmp: tempfile::TempDir,
}

impl Bed {
    fn file(&self, id: &str) -> PathBuf {
        self.tasks.join(format!("{id}.output"))
    }
}

/// `script` is given the tasks folder; the turn's process reads it.
async fn bed(run: RunTimings, script: impl FnOnce(&Path) -> Value) -> Bed {
    let tmp = tempfile::tempdir().unwrap();
    let env = json!({"env": {"TMPDIR": tmp.path().to_str().unwrap()}});
    let s = boot(json!({}), env, run).await;
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let folder = s.folder.path().to_str().unwrap();
    let tasks = tmp
        .path()
        .join(format!("claude-{uid}"))
        .join(background::project_dir_name(folder))
        .join("fake-1")
        .join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    s.agent.rewrite(script(&tasks));
    Bed {
        s,
        tasks,
        _tmp: tmp,
    }
}

/// A turn that replays `updates`.
fn turn_of(updates: Vec<Value>) -> Value {
    json!({"prompts": [{"updates": updates}]})
}

/// A Bash call's updates as Claude Code sends them: opened, its input, the
/// hook's `toolResponse` when given, and its result.
fn bash(call: &str, input: Value, hook: Option<Value>, output: &str) -> Vec<Value> {
    let meta = json!({"claudeCode": {"toolName": "Bash"}});
    let mut updates = vec![
        json!({"sessionUpdate": "tool_call", "toolCallId": call, "status": "pending", "title": "Terminal", "kind": "execute", "rawInput": {}, "_meta": meta}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "rawInput": input, "_meta": meta}),
    ];
    if let Some(response) = hook {
        updates.push(json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "_meta": {"claudeCode": {"toolName": "Bash", "toolResponse": response}}}));
    }
    updates.push(json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "completed", "rawOutput": output, "_meta": meta}));
    updates
}

/// A TaskStop call for `task`: opened with its input, then `result` when
/// given (`Err` is a failed call).
fn task_stop(call: &str, task: &str, result: Option<Result<&str, &str>>) -> Vec<Value> {
    let meta = json!({"claudeCode": {"toolName": "TaskStop"}});
    let mut updates = vec![
        json!({"sessionUpdate": "tool_call", "toolCallId": call, "status": "pending", "title": "TaskStop", "kind": "other", "rawInput": {}, "_meta": meta}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "rawInput": {"task_id": task}, "_meta": meta}),
    ];
    match result {
        Some(Ok(text)) => updates.push(json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "completed", "rawOutput": text, "_meta": meta})),
        Some(Err(text)) => updates.push(json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "failed", "rawOutput": text, "_meta": meta})),
        None => {}
    }
    updates
}

async fn list(s: &Started, all: bool) -> Vec<Value> {
    list_in(s, "s1", all).await
}

/// `list` on `session`: the conversation's, or a sub-agent's.
async fn list_in(s: &Started, session: &str, all: bool) -> Vec<Value> {
    let answer = list_answer(s, session, all).await;
    answer["items"].as_array().unwrap().clone()
}

async fn list_answer(s: &Started, session: &str, all: bool) -> Value {
    let req = ListRequest {
        session_id: session.into(),
        all,
    };
    s.manager.background_list(req).await.unwrap()
}

async fn item(s: &Started, id: &str) -> Option<Value> {
    list(s, true).await.into_iter().find(|i| i["id"] == id)
}

async fn state_of(s: &Started, id: &str) -> Option<String> {
    item(s, id)
        .await
        .and_then(|i| i["state"].as_str().map(str::to_string))
}

async fn read(s: &Started, id: &str, after: Option<u64>) -> Result<Value, String> {
    read_in(s, "s1", id, after).await
}

async fn read_in(
    s: &Started,
    session: &str,
    id: &str,
    after: Option<u64>,
) -> Result<Value, String> {
    let req = ReadRequest {
        session_id: session.into(),
        id: id.into(),
        after,
        limit: None,
    };
    s.manager.background_read(req).await
}

async fn stop(s: &Started, id: &str) -> Result<Value, String> {
    stop_in(s, "s1", id).await
}

async fn stop_in(s: &Started, session: &str, id: &str) -> Result<Value, String> {
    let req = StopRequest {
        session_id: session.into(),
        id: id.into(),
    };
    s.manager.background_stop(req).await
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// `answer` fits `schema`, schemars 0.8's output (`definitions`, `$ref`,
/// `anyOf`, `oneOf`, `allOf`): its type and enum value, every key it has a
/// property, every required key there, all the way down.
fn fits(root: &Value, schema: &Value, answer: &Value) -> Result<(), String> {
    if let Some(reference) = schema["$ref"].as_str() {
        let name = reference.trim_start_matches("#/definitions/");
        return fits(root, &root["definitions"][name], answer);
    }
    for part in schema["allOf"].as_array().into_iter().flatten() {
        fits(root, part, answer)?;
    }
    for key in ["anyOf", "oneOf"] {
        let Some(any) = schema[key].as_array() else {
            continue;
        };
        let errors: Vec<String> = any
            .iter()
            .filter_map(|part| fits(root, part, answer).err())
            .collect();
        if errors.len() == any.len() {
            return Err(format!("{answer} fits none of {key}: {errors:?}"));
        }
    }
    let types: Vec<&str> = match &schema["type"] {
        Value::String(one) => vec![one.as_str()],
        Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let typed = |kind: &str| match kind {
        "null" => answer.is_null(),
        "boolean" => answer.is_boolean(),
        "integer" => answer.is_i64() || answer.is_u64(),
        "number" => answer.is_number(),
        "string" => answer.is_string(),
        "array" => answer.is_array(),
        "object" => answer.is_object(),
        _ => false,
    };
    if !types.is_empty() && !types.iter().any(|kind| typed(kind)) {
        return Err(format!("{answer} is not {types:?}"));
    }
    if let Some(values) = schema["enum"].as_array()
        && !values.contains(answer)
    {
        return Err(format!("{answer} is not one of {values:?}"));
    }
    if let (Some(properties), Some(object)) = (schema["properties"].as_object(), answer.as_object())
    {
        for (key, value) in object {
            let Some(property) = properties.get(key) else {
                return Err(format!("{key} is no property of the schema"));
            };
            fits(root, property, value).map_err(|error| format!("{key}: {error}"))?;
        }
        for key in schema["required"].as_array().into_iter().flatten() {
            let key = key.as_str().unwrap();
            if !object.contains_key(key) {
                return Err(format!("{key} is missing from {answer}"));
            }
        }
    }
    if let (Some(items), Some(array)) = (schema.get("items"), answer.as_array()) {
        for value in array {
            fits(root, items, value)?;
        }
    }
    Ok(())
}

/// Panics unless `answer` fits the schema the function registers.
fn assert_fits(schema: &Value, answer: &Value) {
    if let Err(error) = fits(schema, schema, answer) {
        panic!("{error}");
    }
}

fn assert_notices_fit(s: &Started) {
    let schema = background::format::<shape::Notice>();
    for notice in notices(s) {
        assert_fits(&schema, &notice);
    }
}

/// The payloads of `acp-client::background::on-changed` so far.
fn notices(s: &Started) -> Vec<Value> {
    s.host
        .calls()
        .into_iter()
        .filter(|(id, _)| id == ON_CHANGED_FN)
        .map(|(_, payload)| payload)
        .collect()
}

fn last_state_notice(s: &Started, id: &str) -> Option<Value> {
    notices(s)
        .into_iter()
        .rfind(|n| n["id"] == id && n["change"] == "state")
}

fn steers(s: &Started) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|f| f["method"] == STEER_METHOD)
        .map(|f| f["params"].clone())
        .collect()
}

async fn run_turn(s: &Started, turn: &str) {
    s.turn("s1", turn, json!({})).await.unwrap();
    s.completed("s1", turn).await;
}

async fn until_state(s: &Started, id: &str, state: &str) {
    eventually(&format!("{id} is {state}"), || async {
        state_of(s, id).await.as_deref() == Some(state)
    })
    .await;
}

#[tokio::test]
async fn a_real_turns_shell_and_monitor_are_followed_to_their_endings() {
    let b = bed(fast_run(), |tasks| {
        turn_of(scenes(&["t1_shell", "t2_monitor"], tasks))
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;

    let before = now();
    let answer = list_answer(s, "s1", false).await;
    assert_fits(&background::format::<shape::ListAnswer>(), &answer);
    let server = answer["now_ms"].as_u64().unwrap();
    assert!(server >= before && server <= now(), "the server's clock");
    let items = answer["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 2, "{items:?}");
    let (shell, monitor) = (&items[0], &items[1]);
    assert_eq!(shell["id"], TICK);
    assert_eq!(shell["transcript_session_id"], "s1");
    assert!(shell.get("subagent_session_id").is_none());
    assert_eq!(shell["kind"], "shell");
    assert_eq!(shell["n"], 1);
    assert_eq!(shell["tool_call_id"], "toolu_01Xv8fwCk5H2sqXkQbk6Fw5v");
    assert_eq!(
        shell["command"],
        "for i in $(seq 1 20); do echo tick $i; sleep 3; done"
    );
    assert_eq!(shell["description"], "Executa contagem em segundo plano");
    assert_eq!(shell["state"], "running");
    assert_eq!(shell["bytes"], 0);
    let started = shell["started_at_ms"].as_u64().unwrap();
    assert_eq!(
        shell["deadline_ms"].as_u64().unwrap(),
        started + 30 * 60 * 1000
    );
    assert_eq!(monitor["id"], MONITOR);
    assert_eq!(monitor["kind"], "monitor");
    assert_eq!(monitor["n"], 1);
    assert_eq!(monitor["event_count"], 0);
    let started = monitor["started_at_ms"].as_u64().unwrap();
    assert_eq!(monitor["deadline_ms"].as_u64().unwrap(), started + 60_000);

    // The tick loop's file, as the real conversation wrote it, in two parts.
    let tick = recorded_output(TICK);
    append(&b.file(TICK), &tick[..14]);
    eventually("the first ticks are read", || async {
        item(s, TICK)
            .await
            .is_some_and(|i| i["last_line"] == "tick 2")
    })
    .await;
    assert_eq!(item(s, TICK).await.unwrap()["bytes"], 14);
    append(&b.file(TICK), &tick[14..]);
    until_state(s, TICK, "stopped").await;
    let shell = item(s, TICK).await.unwrap();
    assert_eq!(shell["last_line"], "tick 10");
    assert!(shell.get("exit_code").is_none(), "{shell}");
    // Its `[killed]` came with no stop seen in these scenes, long before its
    // deadline: nothing says why.
    assert!(shell["stopped_by"].is_null(), "{shell}");
    assert!(shell["ended_at_ms"].as_u64().is_some());
    let text: String = (1..=10).map(|i| format!("tick {i}\n")).collect();
    assert_eq!(shell["bytes"], text.len());
    let out = read(s, TICK, None).await.unwrap();
    assert_eq!(out["text"], text);
    assert_eq!(
        (out["from"].as_u64(), out["next"].as_u64()),
        (Some(0), Some(text.len() as u64))
    );
    assert_eq!(
        (out["more"].as_bool(), out["truncated"].as_bool()),
        (Some(false), Some(false))
    );
    let out = read(s, TICK, Some(7)).await.unwrap();
    assert_eq!(out["text"], &text[7..]);
    assert_fits(&background::format::<shape::ReadAnswer>(), &out);

    // The monitor's file: its lines are events, then it exits 0.
    append(&b.file(MONITOR), &recorded_output(MONITOR));
    until_state(s, MONITOR, "exited").await;
    let monitor = item(s, MONITOR).await.unwrap();
    assert_eq!(monitor["exit_code"], 0);
    assert_eq!(monitor["event_count"], 3);
    assert_eq!(monitor["last_line"], "event 3");
    let out = read(s, MONITOR, Some(1)).await.unwrap();
    let lines: Vec<&str> = out["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["line"].as_str().unwrap())
        .collect();
    assert_eq!(lines, ["event 2", "event 3"]);
    assert_eq!(out["next"], 3);
    assert_fits(&background::format::<shape::ReadAnswer>(), &out);
    // A cursor past every event: nothing after it, and nothing dropped.
    let past = read(s, MONITOR, Some(u64::MAX)).await.unwrap();
    assert_eq!(past["events"], json!([]));
    assert_eq!(
        (past["truncated"].as_bool(), past["more"].as_bool()),
        (Some(false), Some(false))
    );
    let ended = list_answer(s, "s1", true).await;
    assert_fits(&background::format::<shape::ListAnswer>(), &ended);
    assert_notices_fit(s);

    // The notices: each item added, the output, the events and the endings.
    let notices = notices(s);
    let of = |id: &str, change: &str| {
        notices
            .iter()
            .filter(|n| n["id"] == id && n["change"] == change)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(of(TICK, "added").len(), 1);
    assert_eq!(of(MONITOR, "added").len(), 1);
    assert!(notices.iter().all(|n| n["session_id"] == "s1"));
    assert!(notices.iter().all(|n| {
        let at = n["now_ms"].as_u64().unwrap();
        at >= n["started_at_ms"].as_u64().unwrap() && at <= now()
    }));
    assert!(!of(TICK, "output").is_empty());
    let ended = of(MONITOR, "state");
    assert_eq!(ended.last().unwrap()["state"], "exited");
    let events: Vec<Value> = of(MONITOR, "events")
        .iter()
        .chain(&ended)
        .flat_map(|n| n["events"].as_array().cloned().unwrap_or_default())
        .map(|e| e["line"].clone())
        .collect();
    assert_eq!(events, ["event 1", "event 2", "event 3"]);

    // The outcomes are kept, without the output.
    let kept = s.host.state_value(SCOPE, "s1").unwrap();
    let states: Vec<(&str, &str)> = kept["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["id"].as_str().unwrap(), i["state"].as_str().unwrap()))
        .collect();
    assert_eq!(states, [(TICK, "stopped"), (MONITOR, "exited")]);
}

#[tokio::test]
async fn shells_a_steer_moved_and_a_taskstop_ended_are_read_as_the_real_run_left_them() {
    let b = bed(fast_run(), |tasks| {
        turn_of(scenes(&["t3_shell_and_foreground", "t4_steered"], tasks))
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;

    let items = list(s, true).await;
    let rows: Vec<(&str, u64, &str)> = items
        .iter()
        .map(|i| {
            (
                i["id"].as_str().unwrap(),
                i["n"].as_u64().unwrap(),
                i["state"].as_str().unwrap(),
            )
        })
        .collect();
    // The foreground `sleep 15` and the two `cat` calls are no items.
    assert_eq!(
        rows,
        [
            ("b7i3yk0v8", 1, "running"),
            ("b6v21932z", 2, "running"),
            ("bf7ub5vs7", 3, "stopped"),
            ("bkwix5n7o", 4, "running"),
        ]
    );
    let moved = &items[3];
    assert_eq!(moved["command"], "sleep 20; echo slept");
    assert_eq!(moved["tool_call_id"], "toolu_01SqTK1VtqYDSqVVczQiXxzY");
    // It was no background call: its 2 min foreground timeout is no deadline.
    let started = moved["started_at_ms"].as_u64().unwrap();
    assert_eq!(
        moved["deadline_ms"].as_u64().unwrap(),
        started + 30 * 60 * 1000
    );

    for id in ["b7i3yk0v8", "bkwix5n7o", "bf7ub5vs7"] {
        append(&b.file(id), &recorded_output(id));
    }
    until_state(s, "bkwix5n7o", "exited").await;
    until_state(s, "b7i3yk0v8", "exited").await;
    let out = read(s, "bkwix5n7o", None).await.unwrap();
    assert_eq!(out["text"], "slept\n");
    assert_eq!(out["exit_code"], 0);
    let out = read(s, "b7i3yk0v8", None).await.unwrap();
    assert_eq!(
        (out["text"].as_str(), out["next"].as_u64()),
        (Some(""), Some(0))
    );
    // TaskStop ended it first; its `[killed]` changes nothing.
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(state_of(s, "bf7ub5vs7").await.as_deref(), Some("stopped"));
    assert_eq!(item(s, "bf7ub5vs7").await.unwrap()["stopped_by"], "agent");
    assert!(
        item(s, "bkwix5n7o")
            .await
            .unwrap()
            .get("stopped_by")
            .is_none()
    );
    assert_eq!(state_of(s, "b6v21932z").await.as_deref(), Some("running"));
}

#[tokio::test]
async fn stop_with_no_turn_running_asks_for_a_short_turn() {
    let b = bed(fast_run(), |tasks| {
        json!({
            "prompts": [{"updates": scenes(&["t1_shell"], tasks)}],
            "answers": {STEER_METHOD: {"result": {"outcome": "startedNewTurn"}}},
            "after": {STEER_METHOD: scenes(&["s1_stop_idle"], tasks)},
        })
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    append(&b.file(TICK), b"tick 1\n");

    let answer = stop(s, TICK).await.unwrap();
    assert_eq!(
        answer,
        json!({"id": TICK, "state": "stopping", "via": "turn"})
    );
    assert_fits(&background::format::<shape::StopAnswer>(), &answer);
    let steer = steers(s);
    assert_eq!(steer.len(), 1);
    assert_eq!(steer[0]["sessionId"], "fake-1");
    let text = background::stop_text(TICK, "Executa contagem em segundo plano");
    assert_eq!(steer[0]["prompt"], json!([{"type": "text", "text": text}]));
    assert!(
        steer[0].get("_meta").is_none(),
        "no opt-in: an idle agent starts a turn"
    );
    // TaskStop's hook, sent after the answer, ends it.
    until_state(s, TICK, "stopped").await;
    let notices = notices(s);
    let states: Vec<&str> = notices
        .iter()
        .filter(|n| n["id"] == TICK && n["change"] == "state")
        .map(|n| n["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["stopping", "stopped"]);
    assert_eq!(item(s, TICK).await.unwrap()["stopped_by"], "user");
    assert_eq!(read(s, TICK, None).await.unwrap()["stopped_by"], "user");
    let ended = last_state_notice(s, TICK).unwrap();
    assert_eq!(ended["stopped_by"], "user");
    let stopping = notices.iter().find(|n| n["state"] == "stopping").unwrap();
    assert!(stopping["stop_requested_at_ms"].as_u64().is_some());
    assert_notices_fit(s);

    // An ended item, and an unknown one, cannot be stopped.
    let error = stop(s, TICK).await.unwrap_err();
    assert!(error.contains("already ended (stopped)"), "{error}");
    let error = stop(s, "b00000000").await.unwrap_err();
    assert!(error.contains("no background task b00000000"), "{error}");
    assert_eq!(steers(s).len(), 1);
}

#[tokio::test]
async fn stop_while_a_tool_call_runs_waits_for_it_to_end() {
    let b = bed(fast_run(), |tasks| {
        // A foreground call opens first and ends after the shell started, as a
        // steer would move it to the background (W1-P2).
        let foreground = json!({
            "sessionUpdate": "tool_call", "toolCallId": "toolu_fg", "status": "pending",
            "title": "Terminal", "kind": "execute", "rawInput": {},
            "_meta": {"claudeCode": {"toolName": "Bash"}},
        });
        let ended = json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "toolu_fg", "status": "completed",
            "rawOutput": "slept", "_meta": {"claudeCode": {"toolName": "Bash"}},
        });
        let mut updates = vec![foreground];
        updates.extend(scenes(&["t1_shell"], tasks));
        updates.push(
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "."}}),
        );
        updates.push(ended);
        json!({
            "prompts": [{"updates": updates, "delay_ms": 250}],
            "answers": {STEER_METHOD: {"result": {"outcome": "injected"}}},
            "after": {STEER_METHOD: scenes(&["s1_stop_idle"], tasks)},
        })
    })
    .await;
    let s = &b.s;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the shell is listed", || async {
        item(s, TICK).await.is_some()
    })
    .await;
    let answer = stop(s, TICK).await.unwrap();
    assert_eq!(answer["via"], "after_call");
    assert_eq!(state_of(s, TICK).await.as_deref(), Some("stopping"));
    assert!(steers(s).is_empty(), "no steer while the call runs");
    // A second stop while the first is on its way changes nothing.
    assert_eq!(stop(s, TICK).await.unwrap()["via"], "pending");
    eventually("the steer goes once the call ended", || async {
        !steers(s).is_empty()
    })
    .await;
    until_state(s, TICK, "stopped").await;
    s.completed("s1", "t1").await;
    assert_eq!(steers(s).len(), 1);
}

#[tokio::test]
async fn a_failed_steer_gives_the_item_back_as_running() {
    let b = bed(fast_run(), |tasks| {
        json!({
            "prompts": [{"updates": scenes(&["t1_shell"], tasks)}],
            "answers": {STEER_METHOD: {"error": {"code": -32601, "message": "Method not found"}}},
        })
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    let error = stop(s, TICK).await.unwrap_err();
    assert!(error.contains("Method not found"), "{error}");
    assert_eq!(state_of(s, TICK).await.as_deref(), Some("running"));
    eventually("the notice says it runs again", || async {
        last_state_notice(s, TICK).is_some_and(|n| n["state"] == "running")
    })
    .await;
    let back = last_state_notice(s, TICK).unwrap();
    let why = back["stop_error"].as_str().unwrap().to_string();
    assert!(why.contains("Method not found"), "{why}");
    // `stopping`, then `running` ms later: `rev` orders them where `now_ms`
    // may tie, and `list` and `read` give the last one's.
    let told: Vec<Value> = notices(s)
        .into_iter()
        .filter(|n| n["id"] == TICK && n["change"] == "state")
        .collect();
    let states: Vec<(&str, u64)> = told
        .iter()
        .map(|n| (n["state"].as_str().unwrap(), n["rev"].as_u64().unwrap()))
        .collect();
    assert_eq!(states.len(), 2, "{states:?}");
    assert_eq!((states[0].0, states[1].0), ("stopping", "running"));
    assert!(states[0].1 < states[1].1, "{states:?}");
    assert!(told[0]["now_ms"].as_u64() <= told[1]["now_ms"].as_u64());
    assert_eq!(item(s, TICK).await.unwrap()["rev"], states[1].1);
    assert_eq!(read(s, TICK, None).await.unwrap()["rev"], states[1].1);
    // `list` and `read` carry it until the state changes again.
    assert_eq!(item(s, TICK).await.unwrap()["stop_error"], why.as_str());
    assert_eq!(
        read(s, TICK, None).await.unwrap()["stop_error"],
        why.as_str()
    );
    append(&b.file(TICK), b"\n[exited with code 0]\n");
    until_state(s, TICK, "exited").await;
    assert!(item(s, TICK).await.unwrap().get("stop_error").is_none());
    assert!(
        last_state_notice(s, TICK)
            .unwrap()
            .get("stop_error")
            .is_none()
    );
}

#[tokio::test]
async fn a_taskstop_that_fails_gives_the_item_back_with_the_reason() {
    // The worker's stop reaches the agent, whose TaskStop then fails.
    let b = bed(fast_run(), |tasks| {
        let failed = task_stop(
            "toolu_stop",
            TICK,
            Some(Err("No task found with ID: bpn6s5zzb")),
        );
        json!({
            "prompts": [{"updates": scenes(&["t1_shell"], tasks)}],
            "answers": {STEER_METHOD: {"result": {"outcome": "startedNewTurn"}}},
            "after": {STEER_METHOD: failed},
        })
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    assert_eq!(stop(s, TICK).await.unwrap()["via"], "turn");
    eventually("the item runs again", || async {
        last_state_notice(s, TICK).is_some_and(|n| n["state"] == "running")
    })
    .await;
    let back = last_state_notice(s, TICK).unwrap();
    assert_eq!(
        back["stop_error"],
        "TaskStop failed: No task found with ID: bpn6s5zzb"
    );
    assert_eq!(state_of(s, TICK).await.as_deref(), Some("running"));
    let listed = item(s, TICK).await.unwrap();
    assert_eq!(listed["stop_error"], back["stop_error"]);
    assert_fits(
        &background::format::<shape::ListAnswer>(),
        &list_answer(s, "s1", true).await,
    );
    assert_notices_fit(s);
    // A new stop is sent again, not answered `pending`, and the old error
    // goes. The fake agent fails every TaskStop, so the item may be given
    // back again by the time it is listed: its notices tell the order.
    let told = notices(s).len();
    assert_eq!(stop(s, TICK).await.unwrap()["via"], "turn");
    assert_eq!(steers(s).len(), 2);
    eventually("the second stop is told", || async {
        notices(s).len() > told
    })
    .await;
    let again = notices(s)
        .into_iter()
        .skip(told)
        .find(|n| n["id"] == TICK && n["change"] == "state")
        .unwrap();
    assert_eq!(again["state"], "stopping");
    assert!(again.get("stop_error").is_none(), "{again}");
}

#[tokio::test]
async fn a_stop_while_the_agents_own_taskstop_runs_is_sent_too() {
    // The agent began a TaskStop by itself, with no result yet.
    let b = bed(fast_run(), |tasks| {
        let mut updates = scenes(&["t1_shell"], tasks);
        updates.extend(task_stop("toolu_own", TICK, None));
        json!({
            "prompts": [{"updates": updates}],
            "answers": {STEER_METHOD: {"result": {"outcome": "startedNewTurn"}}},
        })
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    assert_eq!(state_of(s, TICK).await.as_deref(), Some("stopping"));
    let answer = stop(s, TICK).await.unwrap();
    assert_eq!(answer["via"], "turn");
    assert_eq!(steers(s).len(), 1);
}

#[tokio::test]
async fn a_running_shell_holds_off_the_idle_stop_until_it_ends() {
    let run = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let b = bed(run, |tasks| turn_of(scenes(&["t1_shell"], tasks))).await;
    let s = &b.s;
    run_turn(s, "t1").await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 1);
    assert!(!s.methods().contains(&"session/close".to_string()));

    append(&b.file(TICK), b"done\n\n[exited with code 3]\n");
    until_state(s, TICK, "exited").await;
    assert_eq!(item(s, TICK).await.unwrap()["exit_code"], 3);
    eventually("the idle stop comes once the shell ended", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
}

#[tokio::test]
async fn an_ending_written_by_the_command_itself_does_not_end_it() {
    let run = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let b = bed(run, |tasks| turn_of(scenes(&["t1_shell"], tasks))).await;
    let s = &b.s;
    run_turn(s, "t1").await;
    // `sh -c 'echo "[killed]"; sleep 600'`
    append(&b.file(TICK), b"[killed]\n");
    eventually("the line is read", || async {
        item(s, TICK)
            .await
            .is_some_and(|i| i["last_line"] == "[killed]")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(state_of(s, TICK).await.as_deref(), Some("running"));
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 1);
}

#[tokio::test]
async fn a_fifo_by_the_outputs_name_blocks_nothing() {
    let b = bed(fast_run(), |tasks| {
        turn_of(scenes(&["t1_shell", "t2_monitor"], tasks))
    })
    .await;
    let s = &b.s;
    let name = std::ffi::CString::new(b.file(TICK).to_str().unwrap()).unwrap();
    // SAFETY: a valid path, a plain mode.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    run_turn(s, "t1").await;
    // The monitor next to it is still read, and the shell is not.
    append(&b.file(MONITOR), &recorded_output(MONITOR));
    until_state(s, MONITOR, "exited").await;
    let out = tokio::time::timeout(Duration::from_secs(2), read(s, TICK, None))
        .await
        .expect("read does not block")
        .unwrap();
    assert_eq!(
        (out["text"].as_str(), out["next"].as_u64()),
        (Some(""), Some(0))
    );
    assert_eq!(state_of(s, TICK).await.as_deref(), Some("running"));
}

#[tokio::test]
async fn a_path_outside_the_sessions_tasks_folder_is_not_read() {
    let outside = tempfile::tempdir().unwrap();
    let elsewhere = outside.path().join("fake-1").join("tasks");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let named = elsewhere.clone();
    let b = bed(fast_run(), move |_| turn_of(scenes(&["t1_shell"], &named))).await;
    let s = &b.s;
    append(&elsewhere.join(format!("{TICK}.output")), b"secret\n");
    run_turn(s, "t1").await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let shell = item(s, TICK).await.unwrap();
    assert_eq!(
        (shell["bytes"].as_u64(), shell.get("last_line")),
        (Some(0), None)
    );
    // The session's own folder is read.
    append(&b.file(TICK), b"tick 1\n");
    eventually("the tasks folder's file is read", || async {
        item(s, TICK)
            .await
            .is_some_and(|i| i["last_line"] == "tick 1")
    })
    .await;
}

#[tokio::test]
async fn a_foreground_commands_output_that_reads_like_the_notice_is_no_item() {
    let b = bed(fast_run(), |tasks| {
        let text = format!(
            "Command running in background with ID: b99999999. Output is being written to: {}/b99999999.output.",
            tasks.display()
        );
        let input = json!({"command": "cat notes.txt", "description": "Show notes"});
        turn_of(bash("toolu_cat", input, None, &text))
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    assert!(list(s, true).await.is_empty());
    assert!(notices(s).is_empty());
}

#[tokio::test]
async fn task_ids_that_are_no_file_names_are_ignored() {
    let b = bed(fast_run(), |_| {
        let input = json!({"command": "sleep 9", "run_in_background": true});
        let hook = json!({"stdout": "", "backgroundTaskId": "../../../etc/passwd"});
        turn_of(bash(
            "toolu_bad",
            input,
            Some(hook),
            "Command running in background with ID: b1/x.",
        ))
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    let items = list(s, true).await;
    // The hook's id is refused; the text's id stops at the `/`.
    let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["b1"]);
}

#[tokio::test]
async fn at_most_64_tasks_are_followed_at_once_and_long_texts_are_cut() {
    let b = bed(fast_run(), |_| {
        let long = "x".repeat(5000);
        let updates: Vec<Value> = (0..MAX_LIVE + 2)
            .flat_map(|n| {
                let id = format!("b{n:08}");
                let input =
                    json!({"command": long, "description": long, "run_in_background": true});
                let hook = json!({"stdout": "", "backgroundTaskId": id});
                bash(&format!("toolu_{n}"), input, Some(hook), "")
            })
            .collect();
        turn_of(updates)
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    let items = list(s, false).await;
    assert_eq!(items.len(), MAX_LIVE);
    assert_eq!(items[0]["id"], "b00000000");
    assert_eq!(items.last().unwrap()["id"], format!("b{:08}", MAX_LIVE - 1));
    let command = items[0]["command"].as_str().unwrap();
    assert!(
        command.len() <= TEXT_CAP && command.ends_with('…'),
        "{}",
        command.len()
    );
    let description = items[0]["description"].as_str().unwrap();
    assert!(description.len() <= TEXT_CAP);
    // Notices carry the cut texts too.
    let added = notices(s)
        .into_iter()
        .find(|n| n["change"] == "added")
        .unwrap();
    assert!(added["command"].as_str().unwrap().len() <= TEXT_CAP);
}

#[tokio::test]
async fn items_still_running_are_lost_when_their_agent_process_goes() {
    let b = bed(fast_run(), |tasks| {
        turn_of(scenes(&["t1_shell", "t2_monitor"], tasks))
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    append(&b.file(TICK), b"tick 1\n");
    append(&b.file(MONITOR), b"event 1\n");

    // The agent is removed: its process stops, and what it ran is lost.
    let raw = RawConfig::from_value(&json!({"agents": {}, "auto_allow": false}));
    s.manager.apply_config(raw).await;
    eventually("the kept items are lost", || async {
        s.host.state_value(SCOPE, "s1").is_some_and(|v| {
            v["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|i| i["state"] == "lost")
        })
    })
    .await;
    // The worker forgot the conversation: list answers from the store.
    let items = list(s, true).await;
    assert_eq!(items.len(), 2);
    assert!(
        items
            .iter()
            .all(|i| i["state"] == "lost" && i["ended_at_ms"].is_u64())
    );
    // The last read before the end got what the files held.
    let lost: Vec<Value> = notices(s)
        .into_iter()
        .filter(|n| n["change"] == "state" && n["state"] == "lost")
        .collect();
    assert_eq!(lost.len(), 2);
    let tick = lost.iter().find(|n| n["id"] == TICK).unwrap();
    assert_eq!(tick["last_line"], "tick 1");
    // The store keeps the rev of the last change, for after a restart.
    let kept = list(s, true).await;
    let kept = kept.iter().find(|i| i["id"] == TICK).unwrap();
    assert_eq!(kept["rev"], tick["rev"]);
    let added = notices(s)
        .into_iter()
        .find(|n| n["id"] == TICK && n["change"] == "added")
        .unwrap();
    assert!(added["rev"].as_u64() < tick["rev"].as_u64());
    let error = read(s, TICK, None).await.unwrap_err();
    assert!(error.contains("no background task"), "{error}");
}

#[tokio::test]
async fn a_monitor_with_no_path_named_is_found_by_claude_codes_formula() {
    let b = bed(fast_run(), |tasks| turn_of(scenes(&["t2_monitor"], tasks))).await;
    let s = &b.s;
    run_turn(s, "t1").await;
    append(&b.file(MONITOR), b"event 1\n[stderr] warn\n");
    eventually("the events are read", || async {
        item(s, MONITOR)
            .await
            .is_some_and(|i| i["event_count"] == 2)
    })
    .await;
    let out = read(s, MONITOR, None).await.unwrap();
    assert_eq!(
        out["events"],
        json!([
            {"seq": 1, "at_ms": out["events"][0]["at_ms"], "line": "event 1"},
            {"seq": 2, "at_ms": out["events"][1]["at_ms"], "line": "warn", "stderr": true},
        ])
    );
}

#[tokio::test]
async fn the_boot_sweep_ends_the_items_a_stopped_worker_left_running() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let item = |id: &str, state: &str| json!({"id": id, "kind": "shell", "n": 1, "tool_call_id": "c", "state": state, "started_at_ms": 5, "bytes": 0, "rev": 7});
    let kept = json!({"session_id": "s1", "items": [item("b1", "running"), item("b2", "exited"), item("b3", "stopping")]});
    s.host.set_state_value(SCOPE, "s1", kept);
    s.manager.boot_sweep().await;
    let states = || {
        let kept = s.host.state_value(SCOPE, "s1").unwrap();
        let states: Vec<String> = kept["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["state"].as_str().unwrap().to_string())
            .collect();
        states
    };
    eventually("the sweep settles the store", || async {
        states() == ["lost", "exited", "lost"]
    })
    .await;
    let kept = s.host.state_value(SCOPE, "s1").unwrap();
    assert!(kept["items"][0]["ended_at_ms"].is_u64());
    // A change after a restart orders after every rev an earlier worker
    // gave: this worker's revs start at its epoch.
    let revs: Vec<u64> = kept["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["rev"].as_u64().unwrap())
        .collect();
    let epoch = s.host.state_value(EPOCH_SCOPE, "epoch").unwrap()["epoch"]
        .as_u64()
        .unwrap();
    let base = epoch << REV_BITS;
    assert_eq!(revs, [base + 1, 7, base + 1]);
    // `list` without `all` shows what ended in the last minute.
    let items = list(&s, false).await;
    let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["b1", "b3"]);
    // An open client is told: one `state` notice per item the sweep ended.
    eventually("the sweep's notices", || async { notices(&s).len() == 2 }).await;
    let notices = notices(&s);
    let told: Vec<(&str, &str, &str)> = notices
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap(),
                n["change"].as_str().unwrap(),
                n["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(told, [("b1", "state", "lost"), ("b3", "state", "lost")]);
    assert_notices_fit(&s);
    assert!(notices.iter().all(|n| n["session_id"] == "s1"
        && n["rev"] == base + 1
        && n["transcript_session_id"] == "s1"
        && n["now_ms"].is_u64()
        && n["ended_at_ms"].is_u64()));
}

#[tokio::test]
async fn a_kill_near_the_deadline_is_the_timeout_and_an_early_one_says_nothing() {
    let b = bed(fast_run(), |_| {
        let shell = |n: u32, timeout: u64| {
            let input =
                json!({"command": "sleep 600", "run_in_background": true, "timeout": timeout});
            let hook = json!({"stdout": "", "backgroundTaskId": format!("b{n}")});
            bash(&format!("toolu_{n}"), input, Some(hook), "")
        };
        let mut updates = shell(1, 1_000);
        updates.extend(shell(2, 600_000));
        turn_of(updates)
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    append(&b.file("b1"), b"\n[killed]\n");
    append(&b.file("b2"), b"\n[killed]\n");
    until_state(s, "b1", "stopped").await;
    until_state(s, "b2", "stopped").await;
    assert_eq!(item(s, "b1").await.unwrap()["stopped_by"], "timeout");
    let early = item(s, "b2").await.unwrap();
    assert!(early["stopped_by"].is_null(), "{early}");
}

#[tokio::test]
async fn a_sub_agents_items_are_found_from_its_own_transcript() {
    let child = "agent-1";
    let b = bed(fast_run(), move |_| {
        let input =
            json!({"command": "sleep 600", "description": "Wait", "run_in_background": true});
        let hook = json!({"stdout": "", "backgroundTaskId": "b7"});
        let mut updates: Vec<Value> = bash("toolu_sub", input, Some(hook), "")
            .into_iter()
            .map(|mut u| {
                u["session"] = json!(child);
                u
            })
            .collect();
        let input = json!({"command": "sleep 600", "run_in_background": true});
        let hook = json!({"stdout": "", "backgroundTaskId": "b8"});
        updates.extend(bash("toolu_own", input, Some(hook), ""));
        json!({
            "prompts": [{"updates": updates}],
            "answers": {STEER_METHOD: {"result": {"outcome": "injected"}}},
        })
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    let sub = acp_client::subagents::child_session_id("s1", child);

    // The conversation lists both; each names its transcript.
    let items = list(s, false).await;
    let rows: Vec<(&str, &str)> = items
        .iter()
        .map(|i| {
            (
                i["id"].as_str().unwrap(),
                i["transcript_session_id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(rows, [("b7", sub.as_str()), ("b8", "s1")]);
    assert_eq!(items[0]["subagent_session_id"], sub.as_str());
    assert_eq!(items[0]["tool_call_id"], "toolu_sub");
    // The sub-agent's session lists its own only, and reads and stops it.
    let own = list_in(s, &sub, false).await;
    let ids: Vec<&str> = own.iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["b7"]);
    append(&b.file("b7"), b"waiting\n");
    eventually("its output is read", || async {
        read_in(s, &sub, "b7", Some(0))
            .await
            .is_ok_and(|r| r["text"] == "waiting\n")
    })
    .await;
    let error = read_in(s, &sub, "b8", None).await.unwrap_err();
    assert!(error.contains("no background task b8"), "{error}");
    let error = stop_in(s, &sub, "b8").await.unwrap_err();
    assert!(error.contains("no background task b8"), "{error}");
    assert_eq!(stop_in(s, &sub, "b7").await.unwrap()["state"], "stopping");
    // Its notices name the conversation and the transcript.
    let added = notices(s)
        .into_iter()
        .find(|n| n["id"] == "b7" && n["change"] == "added")
        .unwrap();
    assert_eq!(
        (
            added["session_id"].as_str(),
            added["transcript_session_id"].as_str()
        ),
        (Some("s1"), Some(sub.as_str()))
    );
    // A session nobody knows has nothing.
    assert!(list_in(s, "s_unknown", true).await.is_empty());

    // Once the worker forgets the conversation, the store still leads there.
    let raw = RawConfig::from_value(&json!({"agents": {}, "auto_allow": false}));
    s.manager.apply_config(raw).await;
    eventually("the items are lost", || async {
        list_in(s, &sub, true)
            .await
            .first()
            .is_some_and(|i| i["state"] == "lost")
    })
    .await;
    let kept = list_in(s, &sub, true).await;
    let ids: Vec<&str> = kept.iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["b7"]);
    assert_eq!(list_in(s, "s1", true).await.len(), 2);
}

/// A background Bash call `call` of `session` (a sub-agent's id, or `None`
/// for the conversation's own), task `task`, running `command`.
fn shell_in(session: Option<&str>, call: &str, task: &str, command: &str) -> Vec<Value> {
    let input = json!({"command": command, "run_in_background": true});
    let hook = json!({"stdout": "", "backgroundTaskId": task});
    bash(call, input, Some(hook), "")
        .into_iter()
        .map(|mut u| {
            if let Some(session) = session {
                u["session"] = json!(session);
            }
            u
        })
        .collect()
}

/// A stored item as an earlier worker kept it.
fn kept_item(id: &str, state: &str, rev: u64) -> Value {
    json!({"id": id, "kind": "shell", "n": 1, "tool_call_id": "c", "state": state, "started_at_ms": 5, "ended_at_ms": 6, "bytes": 0, "rev": rev})
}

/// The ids of the items the store keeps for `session`, sorted.
fn kept_ids(s: &Started, session: &str) -> Vec<String> {
    let mut ids: Vec<String> = s
        .host
        .state_value(SCOPE, session)
        .map(|v| {
            v["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["id"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    ids
}

/// The state the store keeps for item `id` of `session`.
fn kept_state(s: &Started, session: &str, id: &str) -> Option<String> {
    let kept = s.host.state_value(SCOPE, session)?;
    let item = kept["items"].as_array()?.iter().find(|i| i["id"] == id)?;
    item["state"].as_str().map(str::to_string)
}

#[tokio::test]
async fn a_sub_agents_call_with_the_conversations_call_id_is_another_call() {
    // ACP call ids are unique within a session only: the conversation and
    // a sub-agent may both have `toolu_same`, interleaved.
    let child = "agent-1";
    let b = bed(fast_run(), move |_| {
        let theirs = shell_in(Some(child), "toolu_same", "b7", "sleep 601");
        let ours = shell_in(None, "toolu_same", "b8", "sleep 602");
        let mut updates = Vec::new();
        for (a, b) in theirs.into_iter().zip(ours) {
            updates.push(a);
            updates.push(b);
        }
        turn_of(updates)
    })
    .await;
    let s = &b.s;
    run_turn(s, "t1").await;
    let sub = acp_client::subagents::child_session_id("s1", child);
    let items = list(s, false).await;
    let rows: Vec<(&str, &str, &str)> = items
        .iter()
        .map(|i| {
            (
                i["id"].as_str().unwrap(),
                i["transcript_session_id"].as_str().unwrap(),
                i["command"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [("b7", sub.as_str(), "sleep 601"), ("b8", "s1", "sleep 602")]
    );
}

#[tokio::test]
async fn a_failed_read_of_the_store_is_tried_again_and_never_written_over() {
    let b = bed(fast_run(), |_| {
        turn_of(shell_in(None, "toolu_1", "b8", "sleep 600"))
    })
    .await;
    let s = &b.s;
    let kept = json!({"session_id": "s1", "items": [kept_item("b1", "exited", 3)]});
    s.host.set_state_value(SCOPE, "s1", kept.clone());
    s.host.fail_state("state::get", SCOPE, Some("s1"), 1);
    run_turn(s, "t1").await;
    // The item is followed, but the store it could not read keeps its own.
    assert_eq!(state_of(s, "b8").await.as_deref(), Some("running"));
    assert_eq!(s.host.state_value(SCOPE, "s1"), Some(kept));
    // `list` with `all` reads it again: both are there, and kept.
    let mut ids: Vec<String> = list(s, true)
        .await
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    assert_eq!(ids, ["b1", "b8"]);
    eventually("the store keeps both", || async {
        kept_ids(s, "s1") == ["b1", "b8"]
    })
    .await;
}

#[tokio::test]
async fn a_failed_store_read_is_tried_again_by_the_poller() {
    let b = bed(fast_run(), |_| {
        turn_of(shell_in(None, "toolu_1", "b8", "sleep 600"))
    })
    .await;
    let s = &b.s;
    let kept = json!({"session_id": "s1", "items": [kept_item("b1", "exited", 3)]});
    s.host.set_state_value(SCOPE, "s1", kept);
    s.host.fail_state("state::get", SCOPE, Some("s1"), 1);
    run_turn(s, "t1").await;
    eventually("the store keeps both", || async {
        kept_ids(s, "s1") == ["b1", "b8"]
    })
    .await;
}

#[tokio::test]
async fn a_sub_agents_link_that_failed_to_be_kept_is_written_again() {
    let child = "agent-1";
    let b = bed(fast_run(), move |_| {
        json!({"prompts": [
            {"updates": shell_in(Some(child), "toolu_1", "b7", "sleep 601")},
            {"updates": shell_in(Some(child), "toolu_2", "b9", "sleep 602")},
        ]})
    })
    .await;
    let s = &b.s;
    let sub = acp_client::subagents::child_session_id("s1", child);
    s.host.fail_state("state::set", SCOPE, Some(&sub), 1);
    run_turn(s, "t1").await;
    // The writer handles the link before the conversation's own write, so
    // once that holds b7 the link's failure was handled.
    eventually("the conversation's write holds b7", || async {
        kept_ids(s, "s1") == ["b7"]
    })
    .await;
    assert_eq!(s.host.state_value(SCOPE, &sub), None);
    run_turn(s, "t2").await;
    eventually("the link is kept", || async {
        s.host.state_value(SCOPE, &sub) == Some(json!({"session_id": sub, "root_session_id": "s1"}))
    })
    .await;
}

#[tokio::test]
async fn revs_after_a_restart_order_after_every_rev_an_earlier_worker_gave() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    // An earlier worker, its clock ahead: its revs are above this one's
    // minutes.
    let minutes = now() / 60_000;
    let earlier = minutes + 100;
    let top = (earlier << REV_BITS) + 1_000;
    s.host
        .set_state_value(EPOCH_SCOPE, "epoch", json!({"epoch": earlier}));
    let kept = json!({"session_id": "s1", "items": [kept_item("b1", "running", top)]});
    s.host.set_state_value(SCOPE, "s1", kept);
    s.manager.boot_sweep().await;
    eventually("the sweep ends it", || async {
        s.host.state_value(SCOPE, "s1").unwrap()["items"][0]["state"] == "lost"
    })
    .await;
    let rev = s.host.state_value(SCOPE, "s1").unwrap()["items"][0]["rev"]
        .as_u64()
        .unwrap();
    assert_eq!(rev, ((earlier + 1) << REV_BITS) + 1);
    assert!(rev > top);
    assert_eq!(
        s.host.state_value(EPOCH_SCOPE, "epoch"),
        Some(json!({"epoch": earlier + 1}))
    );
}

#[tokio::test]
async fn the_sweep_tells_nothing_until_this_worker_has_an_epoch() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    // The last worker started this minute and told b1 up to rev `seen`,
    // though the store has an older one.
    let epoch = now() / 60_000;
    let seen = (epoch << REV_BITS) + 3;
    s.host
        .set_state_value(EPOCH_SCOPE, "epoch", json!({"epoch": epoch}));
    let kept = json!({"session_id": "s1", "items": [kept_item("b1", "running", seen - 2)]});
    s.host.set_state_value(SCOPE, "s1", kept);
    s.host
        .fail_state("state::get", EPOCH_SCOPE, Some("epoch"), 1);
    s.manager.boot_sweep().await;
    eventually("the sweep ends it", || async {
        kept_state(&s, "s1", "b1").as_deref() == Some("lost")
    })
    .await;
    // Its revs are from the epoch it then reserved, above what was seen.
    let base = (epoch + 1) << REV_BITS;
    let rev = s.host.state_value(SCOPE, "s1").unwrap()["items"][0]["rev"]
        .as_u64()
        .unwrap();
    assert_eq!(rev, base + 1);
    assert!(rev > seen);
    assert_eq!(
        s.host.state_value(EPOCH_SCOPE, "epoch"),
        Some(json!({"epoch": epoch + 1}))
    );
    eventually("b1 is told", || async { !notices(&s).is_empty() }).await;
    assert!(notices(&s).iter().all(|n| n["rev"].as_u64() > Some(seen)));
}

#[tokio::test]
async fn a_turn_tells_nothing_until_this_worker_has_an_epoch() {
    let b = bed(fast_run(), |_| {
        turn_of(shell_in(None, "toolu_1", "b8", "sleep 600"))
    })
    .await;
    let s = &b.s;
    let epoch = now() / 60_000;
    s.host
        .set_state_value(EPOCH_SCOPE, "epoch", json!({"epoch": epoch}));
    s.host
        .fail_state("state::get", EPOCH_SCOPE, Some("epoch"), 1_000);
    run_turn(s, "t1").await;
    // Followed, but neither told nor kept before the epoch is reserved, the
    // poller's tries included (a default list reads nothing again).
    let running: Vec<Value> = list(s, false).await;
    assert_eq!(running.len(), 1);
    assert_eq!(running[0]["state"], "running");
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert!(notices(s).is_empty());
    assert_eq!(s.host.state_value(SCOPE, "s1"), None);
    // Once the epoch can be read, the poller reads the store again: then b8
    // is told and kept, with a rev of the new epoch.
    s.host.clear_faults();
    eventually("b8 is told", || async { !notices(s).is_empty() }).await;
    let base = (epoch + 1) << REV_BITS;
    assert!(notices(s).iter().all(|n| n["rev"].as_u64() > Some(base)));
    eventually("b8 is kept", || async { kept_ids(s, "s1") == ["b8"] }).await;
    assert_notices_fit(s);
}

#[tokio::test]
async fn a_list_from_the_store_with_no_epoch_asks_again_while_an_item_runs_there() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let kept = json!({"session_id": "s1", "items": [kept_item("b1", "running", 3)]});
    s.host.set_state_value(SCOPE, "s1", kept);
    s.host
        .fail_state("state::get", EPOCH_SCOPE, Some("epoch"), 1);
    let req = || ListRequest {
        session_id: "s1".into(),
        all: true,
    };
    let error = s.manager.background_list(req()).await.unwrap_err();
    assert!(error.contains("try again"), "{error}");
    // Then it is settled: lost.
    let answer = s.manager.background_list(req()).await.unwrap();
    assert_eq!(answer["items"][0]["state"], "lost");
    // With nothing running there, the items as kept, epoch or not.
    let s = boot(json!({}), json!({}), fast_run()).await;
    let kept = json!({"session_id": "s1", "items": [kept_item("b2", "exited", 3)]});
    s.host.set_state_value(SCOPE, "s1", kept);
    s.host
        .fail_state("state::get", EPOCH_SCOPE, Some("epoch"), 1);
    let answer = s.manager.background_list(req()).await.unwrap();
    assert_eq!(answer["items"][0]["rev"], 3);
}

#[tokio::test]
async fn the_default_list_shows_what_the_store_had_end_in_the_last_minute() {
    let b = bed(fast_run(), |_| {
        turn_of(shell_in(None, "toolu_1", "b8", "sleep 600"))
    })
    .await;
    let s = &b.s;
    let mut recent = kept_item("b1", "lost", 3);
    recent["ended_at_ms"] = json!(now() - 10_000);
    let kept = json!({"session_id": "s1", "items": [recent, kept_item("b2", "exited", 3)]});
    s.host.set_state_value(SCOPE, "s1", kept);
    let ids = |items: Vec<Value>| {
        let mut ids: Vec<String> = items
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    };
    // From the store, before the conversation runs, and once it runs.
    assert_eq!(ids(list(s, false).await), ["b1"]);
    run_turn(s, "t1").await;
    assert_eq!(ids(list(s, false).await), ["b1", "b8"]);
    assert_eq!(ids(list(s, true).await), ["b1", "b2", "b8"]);
}

#[tokio::test]
async fn a_rejected_store_write_is_tried_again_with_no_later_change() {
    let b = bed(fast_run(), |_| {
        turn_of(shell_in(None, "toolu_1", "b8", "sleep 600"))
    })
    .await;
    let s = &b.s;
    s.host.fail_state("state::set", SCOPE, Some("s1"), 1);
    run_turn(s, "t1").await;
    eventually("b8 is kept", || async { kept_ids(s, "s1") == ["b8"] }).await;
}

#[tokio::test]
async fn the_boot_sweep_does_not_hold_up_the_boot_nor_write_over_a_turn() {
    let b = bed(fast_run(), |_| {
        turn_of(shell_in(None, "toolu_1", "b8", "sleep 600"))
    })
    .await;
    let s = &b.s;
    let kept = json!({"session_id": "s1", "items": [kept_item("b1", "running", 3)]});
    s.host.set_state_value(SCOPE, "s1", kept);
    s.host
        .delay_state("state::list", SCOPE, Duration::from_secs(2), 1);
    let started = std::time::Instant::now();
    s.manager.boot_sweep().await;
    assert!(started.elapsed() < Duration::from_secs(1));
    // A turn of that conversation meanwhile reads the store itself.
    run_turn(s, "t1").await;
    eventually("the turn's read ends b1", || async {
        kept_ids(s, "s1") == ["b1", "b8"] && kept_state(s, "s1", "b1").as_deref() == Some("lost")
    })
    .await;
    // Once the sweep ran, the store still holds both, b8 still runs (the
    // sweep left the conversation to the turn), and b1 was told once.
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(kept_ids(s, "s1"), ["b1", "b8"]);
    assert_eq!(kept_state(s, "s1", "b8").as_deref(), Some("running"));
    let told = notices(s)
        .iter()
        .filter(|n| n["id"] == "b1" && n["change"] == "state")
        .count();
    assert_eq!(told, 1);
    assert_notices_fit(s);
}

#[test]
fn the_registered_schemas_are_typed_and_refuse_what_no_answer_carries() {
    let list = background::format::<shape::ListAnswer>();
    let read = background::format::<shape::ReadAnswer>();
    let stop = background::format::<shape::StopAnswer>();
    let notice = background::format::<shape::Notice>();
    for schema in [&list, &read, &stop, &notice] {
        assert!(
            ["type", "anyOf"]
                .iter()
                .any(|key| schema.get(*key).is_some()),
            "untyped: {schema}"
        );
    }
    let item = json!({"id": "b1", "kind": "shell", "n": 1, "tool_call_id": "c", "transcript_session_id": "s1", "state": "exited", "exit_code": null, "started_at_ms": 5, "bytes": 0, "rev": 2});
    assert_fits(&list, &json!({"items": [item], "now_ms": 9}));
    let refused = [
        json!({"items": [], "now_ms": 9, "extra": 1}),
        json!({"items": [{"state": "running"}], "now_ms": 9}),
        json!({"items": [dict(&item, "state", json!("gone"))], "now_ms": 9}),
        json!({"items": [dict(&item, "stopped_by", json!("someone"))], "now_ms": 9}),
        json!({"items": [dict(&item, "rev", json!("2"))], "now_ms": 9}),
    ];
    for answer in refused {
        assert!(fits(&list, &list, &answer).is_err(), "{answer}");
    }
    let shell = json!({"id": "b1", "kind": "shell", "state": "running", "rev": 1, "output_gen": 0, "from": 0, "next": 4, "text": "abc\n", "more": false, "truncated": false});
    assert_fits(&read, &shell);
    assert!(fits(&read, &read, &dict(&shell, "events", json!([]))).is_err());
    let stopping = json!({"id": "b1", "state": "stopping", "via": "after_call"});
    assert_fits(&stop, &stopping);
    assert!(fits(&stop, &stop, &dict(&stopping, "via", json!("later"))).is_err());
    let added = dict(
        &dict(
            &dict(&item, "session_id", json!("s1")),
            "change",
            json!("added"),
        ),
        "now_ms",
        json!(9),
    );
    assert_fits(&notice, &added);
    assert!(fits(&notice, &notice, &dict(&added, "change", json!("moved"))).is_err());
}

/// `value` with `key` set to `to`.
fn dict(value: &Value, key: &str, to: Value) -> Value {
    let mut value = value.clone();
    value[key] = to;
    value
}
