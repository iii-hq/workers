#![cfg(feature = "test-fixtures")]
//! The options of a model: the `option_descriptors` of its row, and the
//! `model_options` a turn brings, beside the chat's `options::set`.

mod support;

use acp_client::options::SCOPE;
use serde_json::{Value, json};
use support::{Started, boot, boot_with, boot_with_options, eventually, fast_run};

const MODELS: &str = "acp-fake::harness::models";
const SET: &str = "acp-fake::harness::options::set";
const GET: &str = "acp-fake::harness::options::get";

fn select(id: &str, category: &str, current: &str, values: &[&str]) -> Value {
    let options: Vec<Value> = (values.iter())
        .map(|v| json!({"value": v, "name": v}))
        .collect();
    json!({"id": id, "name": id, "category": category, "type": "select", "currentValue": current, "options": options})
}

/// The options in `model`: an effort of `efforts`, a switch `fast`, a mode.
fn options(model: &str, effort: &str, efforts: &[&str]) -> Value {
    json!([
        select("model", "model", model, &["big", "small"]),
        select("level", "thought_level", effort, efforts),
        {"id": "fast", "name": "Fast", "type": "boolean", "currentValue": false},
        select("mode", "mode", "default", &["default", "auto"]),
    ])
}

fn script() -> Value {
    let session =
        json!({"sessionId": "fake-1", "configOptions": options("big", "low", &["low", "max"])});
    let says =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "ok"}});
    json!({"answers": {"session/new": {"result": session}}, "prompts": [{"updates": [says]}]})
}

async fn run(s: &Started, turn: &str, extra: Value) -> Value {
    s.turn("s1", turn, extra).await.unwrap();
    s.completed("s1", turn).await
}

fn picked(list: Value) -> Value {
    json!({ "model_options": list })
}

/// Each option set since the probe, as (id, value).
fn sets(s: &Started) -> Vec<(Value, Value)> {
    let log = s.log().into_iter();
    log.filter(|f| f["method"] == "session/set_config_option")
        .map(|f| {
            (
                f["params"]["configId"].clone(),
                f["params"]["value"].clone(),
            )
        })
        .collect()
}

fn notices(s: &Started) -> Vec<String> {
    let entries = s.host.transcript("s1").into_iter();
    entries
        .filter(|e| e["custom"]["data"]["reason"] == "model_options")
        .map(|e| {
            let message = &e["custom"]["data"]["message"];
            message.as_str().unwrap().to_string()
        })
        .collect()
}

async fn set(s: &Started, id: &str, value: Value) {
    let payload = json!({"session_id": "s1", "id": id, "value": value});
    s.host.invoke(SET, payload).await.unwrap();
}

/// The ids of the descriptors of `model`, and the levels of its effort.
async fn row(s: &Started, model: &str) -> (Vec<Value>, Vec<Value>) {
    let models = s.host.invoke(MODELS, json!({})).await.unwrap();
    let rows = models["models"].as_array().unwrap();
    let row = rows.iter().find(|r| r["id"] == model).unwrap();
    let list = row["option_descriptors"].as_array().unwrap().clone();
    let effort = list.iter().find(|d| d["role"] == "reasoning");
    let levels = effort.and_then(|d| d["options"].as_array());
    let id = |v: &Value| v["id"].clone();
    (
        list.iter().map(id).collect(),
        levels.into_iter().flatten().map(id).collect(),
    )
}

#[tokio::test]
async fn both_ways_to_pick_write_one_record_and_the_newer_wins() {
    let s = boot(script(), json!({}), fast_run()).await;
    // The agent calls it `fast`; a model's list, `fastMode`.
    let list = json!([{"id": "effort", "value": "max"}, {"id": "fastMode", "value": true}]);
    // Over the older field.
    let mut first = picked(list.clone());
    first["thinking_level"] = json!("low");
    assert_eq!(run(&s, "t1", first).await["status"], "completed");
    let mut want = vec![(json!("level"), json!("max")), (json!("fast"), json!(true))];
    assert_eq!(sets(&s), want);
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["values"], json!({"fast": true}));
    assert_eq!(record["waiting"], json!([]));

    // The same list with the next message sets nothing.
    assert_eq!(
        run(&s, "t2", picked(list.clone())).await["status"],
        "completed"
    );
    assert_eq!(sets(&s), want);

    // Set in the chat's options: newer than the list that comes again.
    set(&s, "fast", json!(false)).await;
    run(&s, "t3", picked(list.clone())).await;
    want.push((json!("fast"), json!(false)));
    assert_eq!(sets(&s), want);

    // Changed in the list: newer again. An empty one resets all.
    set(&s, "fast", json!(true)).await;
    run(&s, "t4", picked(json!([{"id": "effort", "value": "max"}]))).await;
    assert_eq!(sets(&s), want);
    run(&s, "t5", picked(json!([]))).await;
    want.push((json!("level"), json!("low")));
    assert_eq!(sets(&s), want);
    assert!(notices(&s).is_empty(), "{:?}", notices(&s));
}

#[tokio::test]
async fn an_unknown_option_is_told_once_and_a_wrong_value_fails_the_turn() {
    let s = boot(script(), json!({}), fast_run()).await;
    let list = json!([{"id": "nope", "value": "x"}]);
    for turn in ["t1", "t2"] {
        assert_eq!(
            run(&s, turn, picked(list.clone())).await["status"],
            "completed"
        );
    }
    assert_eq!(
        notices(&s),
        ["Fake has no option \"nope\" for this model, so it was ignored."]
    );
    let prompts = || {
        s.methods()
            .iter()
            .filter(|m| *m == "session/prompt")
            .count()
    };
    assert_eq!(prompts(), 2);
    for (turn, id, value, reason) in [
        (
            "t3",
            "effort",
            json!("ultra"),
            "Fake has no effort level \"ultra\". It offers: low, max.",
        ),
        (
            "t4",
            "fast",
            json!("on"),
            "Fake's Fast is on or off: send true or false.",
        ),
    ] {
        let failed = run(&s, turn, picked(json!([{"id": id, "value": value}]))).await;
        assert_eq!(
            (&failed["status"], &failed["reason"]),
            (&json!("failed"), &json!(reason))
        );
    }
    assert_eq!(prompts(), 2);
    assert!(sets(&s).is_empty());
}

// Prevents: a model or an effort the agent got since its probe showing only
// after a chat ran in it, and a failed look taking a working agent away.
#[tokio::test]
async fn what_the_agent_gets_meanwhile_shows_without_a_chat() {
    let mut script = script();
    script["delete"] = json!(true);
    let options = acp_client::manager::ManagerOptions {
        lists_fresh: Some(std::time::Duration::ZERO),
        ..support::options(fast_run(), None)
    };
    let s = boot_with_options(script.clone(), json!({}), json!({}), options).await;
    let old = script["answers"]["session/new"]["result"]["configOptions"].clone();
    let mut new = options_with_a_new_model(&old);
    new[1] = select("level", "thought_level", "low", &["low", "warp"]);
    script["answers"]["session/new"]["result"]["configOptions"] = new;
    s.agent.rewrite(script);
    let shows = || async {
        let models = s.host.invoke(MODELS, json!({})).await.unwrap();
        let rows = models["models"].as_array().unwrap();
        let novel = rows.iter().any(|row| row["id"] == "novel");
        let warp = |row: &Value| row["reasoning_efforts"][1]["effort"] == "warp";
        novel && rows.iter().all(warp)
    };
    eventually("the new model and level show", shows).await;

    // It fails now: what is known stays, and the agent stays ready.
    let broken = json!({"error": {"code": -32603, "message": "broken"}});
    s.agent
        .rewrite(json!({"delete": true, "answers": {"initialize": broken}}));
    let looked_at = || async { s.manager.cache("fake").await.unwrap().probed_at_ms };
    // One look runs at a time: the first to end may have begun before the
    // change, the second began after it.
    let mut last = looked_at().await;
    for look in ["a look ended", "a look that fails ended"] {
        let ended = || async {
            assert!(shows().await);
            looked_at().await > last
        };
        eventually(look, ended).await;
        last = looked_at().await;
    }
    let cache = s.manager.cache("fake").await.unwrap();
    assert_eq!(cache.status, acp_client::cache::ProbeStatus::Ready);
    assert!(shows().await);
}

/// `options` with the model `novel` beside the others.
fn options_with_a_new_model(options: &Value) -> Value {
    let mut options = options.clone();
    options[0] = select("model", "model", "big", &["big", "small", "novel"]);
    options
}

// `warp` is a level nobody knows: it is sent because the model lists it.
// Prevents: a chat that fails after it moved to a model without its level.
#[tokio::test]
async fn a_level_nobody_knows_is_sent_and_left_behind_with_its_model() {
    let warp = json!([{"id": "effort", "value": "warp"}]);
    for (older, list) in [
        (false, picked(warp)),
        (true, json!({"reasoning_effort": "warp"})),
    ] {
        let mut script = script();
        script["answers"]["session/new"]["result"]["configOptions"] =
            options("big", "low", &["low", "warp"]);
        let s = boot(script.clone(), json!({}), fast_run()).await;
        assert_eq!(run(&s, "t1", list.clone()).await["status"], "completed");
        assert_eq!(sets(&s), [(json!("level"), json!("warp"))]);

        script["answers"]["session/set_config_option"] =
            json!({"result": {"configOptions": options("small", "low", &["low"])}});
        let s = boot(script, json!({}), fast_run()).await;
        let mut moved = list;
        moved["model"] = json!("small");
        for turn in ["t1", "t2"] {
            let done = run(&s, turn, moved.clone()).await;
            assert_eq!(done["status"], "completed", "{done}");
        }
        assert_eq!(sets(&s), [(json!("model"), json!("small"))]);
        let told = notices(&s);
        // An older client names it anew with each message.
        assert_eq!(told.len(), if older { 2 } else { 1 }, "{told:?}");
        assert!(
            told[0].starts_with("Fake has no effort level \"warp\" for this model"),
            "{told:?}"
        );
    }
}

// Prevents: a send that loosens what the agent may do, or a list that turns
// the cards of a chat off by leaving its mode out.
#[tokio::test]
async fn a_mode_is_picked_and_dropped_only_in_the_chats_options() {
    let top = json!({"auto_allow": true});
    let s = boot_with(script(), json!({}), top, fast_run(), None).await;
    let auto = picked(json!([{"id": "mode", "value": "auto"}]));
    let failed = run(&s, "t1", auto).await;
    assert_eq!(
        failed["reason"],
        "Fake's mode is not set with a message: pick \"auto\" in the chat's options."
    );
    assert!(sets(&s).is_empty());
    assert!(!s.methods().contains(&"session/prompt".to_string()));
    let view = s
        .host
        .invoke(GET, json!({"session_id": "s1"}))
        .await
        .unwrap();
    assert_eq!(view["asks"], false);

    set(&s, "mode", json!("auto")).await;
    run(&s, "t2", picked(json!([]))).await;
    assert_eq!(sets(&s), [(json!("mode"), json!("auto"))]);
    let view = s
        .host
        .invoke(GET, json!({"session_id": "s1"}))
        .await
        .unwrap();
    assert_eq!(view["asks"], true);
}

#[tokio::test]
async fn a_turn_with_no_list_leaves_the_record_alone() {
    let s = boot(script(), json!({}), fast_run()).await;
    run(&s, "t1", json!({"thinking_level": "max"})).await;
    assert_eq!(sets(&s), [(json!("level"), json!("max"))]);
    assert_eq!(s.host.state_value(SCOPE, "s1"), None);
}

// Prevents: the effort of an earlier list coming back after an older client
// named another.
#[tokio::test]
async fn an_older_clients_effort_is_the_one_that_stays() {
    let s = boot(script(), json!({}), fast_run()).await;
    run(&s, "t1", picked(json!([{"id": "effort", "value": "max"}]))).await;
    run(&s, "t2", json!({"thinking_level": "low"})).await;
    run(&s, "t3", json!({})).await;
    let want = [
        (json!("level"), json!("max")),
        (json!("level"), json!("low")),
    ];
    assert_eq!(sets(&s), want);
}

// Prevents: `max` from an older client lost, or its Default taken for a level.
#[tokio::test]
async fn a_named_effort_and_default_need_no_list() {
    let s = boot(script(), json!({}), fast_run()).await;
    let default = picked(json!([{"id": "effort", "value": "default"}]));
    let mut want = Vec::new();
    for (turn, options, set) in [
        (
            "t1",
            json!({"thinking_level": "low", "reasoning_effort": "max"}),
            "max",
        ),
        ("t2", json!({"reasoning_effort": "default"}), "low"),
        (
            "t3",
            picked(json!([{"id": "effort", "value": "max"}])),
            "max",
        ),
        ("t4", default, "low"),
    ] {
        assert_eq!(
            run(&s, turn, options).await["status"],
            "completed",
            "{turn}"
        );
        want.push((json!("level"), json!(set)));
        assert_eq!(sets(&s), want, "{turn}");
    }
    assert!(notices(&s).is_empty(), "{:?}", notices(&s));
}

// Prevents: an option of the model just picked refused, or not shown, because
// the agent's last session was in a model without it.
#[tokio::test]
async fn an_option_can_be_picked_in_a_model_the_agent_is_not_in() {
    let mut script = script();
    let mut small = options("small", "low", &["low"]);
    small.as_array_mut().unwrap().retain(|o| o["id"] != "fast");
    script["answers"]["session/set_config_option"] = json!({"result": {"configOptions": small}});
    let s = boot(script, json!({}), fast_run()).await;
    let turn = json!({"model": "small"});
    assert_eq!(run(&s, "t1", turn).await["status"], "completed");

    let get = |payload: Value| s.host.invoke(GET, payload);
    let fast = |view: &Value| {
        let rows = view["options"].as_array().unwrap();
        rows.iter().find(|row| row["id"] == "fast").cloned()
    };
    // The agent's last list, as before.
    let last = get(json!({"session_id": "s1"})).await.unwrap();
    assert_eq!((fast(&last), last.get("model")), (None, None));
    let pick = json!({"session_id": "s1", "id": "fast", "value": true});
    let refused = s.host.invoke(SET, pick.clone()).await.unwrap_err();
    assert_eq!(refused, "Fake has no option \"fast\".");

    let big = json!({"session_id": "s1", "model": "big"});
    let view = get(big.clone()).await.unwrap();
    assert_eq!(view["model"], "big");
    assert_eq!(fast(&view).unwrap()["value"], false);
    let in_big = |mut payload: Value| {
        payload["model"] = json!("big");
        payload
    };
    let view = s.host.invoke(SET, in_big(pick.clone())).await.unwrap();
    assert_eq!(fast(&view).unwrap()["value"], true);
    assert_eq!(fast(&get(big).await.unwrap()).unwrap()["value"], true);
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["values"], json!({"fast": true}));
    // One that model lacks is refused as ever.
    let mut small = pick;
    small["model"] = json!("small");
    assert!(s.host.invoke(SET, small).await.is_err());
}

#[tokio::test]
async fn a_row_learns_its_options_with_the_first_turn_in_its_model() {
    let mut script = script();
    script["answers"]["session/set_config_option"] =
        json!({"result": {"configOptions": options("small", "low", &["low"])}});
    let s = boot(script, json!({}), fast_run()).await;
    let ids = |ids: &[&str]| ids.iter().map(|id| json!(id)).collect::<Vec<Value>>();
    let all = ids(&["effort", "fastMode", "mode"]);
    assert_eq!(row(&s, "big").await, (all.clone(), ids(&["low", "max"])));
    assert_eq!(row(&s, "small").await, (ids(&["fastMode", "mode"]), vec![]));
    let turn = json!({"model": "small"});
    assert_eq!(run(&s, "t1", turn).await["status"], "completed");
    assert_eq!(row(&s, "small").await, (all.clone(), ids(&["low"])));
    assert_eq!(row(&s, "big").await, (all, ids(&["low", "max"])));
}

#[tokio::test]
async fn only_codexs_probe_opens_each_model() {
    for (name, opened) in [("@agentclientprotocol/codex-acp", true), ("other", false)] {
        let mut script = script();
        script["answers"]["initialize"] = json!({"result": {"protocolVersion": 1,
            "agentInfo": {"name": name, "version": "1"}, "agentCapabilities": {}}});
        script["answers"]["session/new"]["result"]["configOptions"] =
            options("big", "max", &["low", "max"]);
        script["answers"]["session/set_config_option"] =
            json!({"result": {"configOptions": options("small", "low", &["low"])}});
        let s = boot(script, json!({}), fast_run()).await;
        let log = s.agent.log();
        let set: Vec<&Value> = (log.iter())
            .filter(|f| f["method"] == "session/set_config_option")
            .map(|f| &f["params"]["value"])
            .collect();
        // `small` lacks the first one's effort, so that is put back after it.
        let want: &[&str] = if opened {
            &["small", "big", "max"]
        } else {
            &[]
        };
        assert_eq!(set, want, "{name}");
        assert_eq!(!row(&s, "small").await.1.is_empty(), opened, "{name}");
    }
}

// Prevents: a model whose window nobody sees before the chat has run on it,
// though another chat did.
#[tokio::test]
async fn a_model_shows_the_window_a_turn_on_it_told() {
    let mut script = script();
    let tells = |size: u64| json!({"sessionUpdate": "usage_update", "used": 10, "size": size});
    // The first is still that of the model before.
    let updates = script["prompts"][0]["updates"].as_array_mut().unwrap();
    updates.insert(0, tells(258_400));
    updates.push(tells(950_000));
    let s = boot(script, json!({}), fast_run()).await;
    let ran = run(&s, "t1", json!({})).await;
    assert_eq!(ran["status"], "completed");
    let listed = s.host.invoke(MODELS, json!({})).await.unwrap();
    let window = |id: &str| {
        let mut rows = listed["models"].as_array().unwrap().iter();
        rows.find(|row| row["id"] == id).unwrap()["context_window"].clone()
    };
    assert_eq!(window("big"), 950_000);
    assert_eq!(window("small"), Value::Null);
}
