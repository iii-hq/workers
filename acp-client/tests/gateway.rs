#![cfg(all(feature = "test-fixtures", unix))]
//! OpenCode 2, Kilo, fx, Goose and pi start with the models of a gateway of the person's, and
//! nothing else about them changes.

#[path = "gateway/asking.rs"]
mod asking;
#[path = "gateway/fx.rs"]
mod fx;
#[path = "gateway/goose.rs"]
mod goose;
#[path = "gateway/kilo.rs"]
mod kilo;
mod support;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use acp_client::config::RawConfig;
use acp_client::runtime::RunTimings;
use serde_json::{Value, json};
use support::fake_agent::{Scripted, as_program};
use support::pi_rpc::{only_pi, start};
use support::{Started, boot_with, eventually, fast_run};

const GATE: &str = "approval::get-settings";
const SETTINGS: &str = "OPENCODE_CONFIG_CONTENT";
const WORD: &str = "III_GATEWAY_WORD";
/// Cargo sets it for every test: it stands for the variable with the key.
const KEY_ENV: &str = "CARGO_PKG_NAME";
const KEY: &str = "acp-client";
const ASTRA: &str = "iii-gateway/gpt-6.3-astra";

fn gateway() -> Value {
    gateway_while(Arc::new(AtomicBool::new(true)))
}

/// A gateway with a model to chat with and one for pictures. It answers as
/// long as the test runs, while it is `up`.
fn gateway_while(up: Arc<AtomicBool>) -> Value {
    gateway_models(up, false)
}

fn gateway_models(up: Arc<AtomicBool>, multiple: bool) -> Value {
    gateway_reply(up, multiple, None)
}

fn gateway_reply(up: Arc<AtomicBool>, multiple: bool, used: Option<Arc<AtomicUsize>>) -> Value {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let model = |id: &str, visibility: &str| {
            json!({"slug": id, "display_name": id, "visibility": visibility, "context_window": 272_000,
                "max_tokens": 128_000, "input_modalities": ["text"], "default_reasoning_level": "low"})
        };
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            if !up.load(Ordering::SeqCst) {
                continue;
            }
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut lines = (&mut reader).lines();
            let head: Vec<String> = lines
                .by_ref()
                .map_while(Result::ok)
                .take_while(|l| !l.is_empty())
                .collect();
            let head = head.join("\n").to_ascii_lowercase();
            assert!(head.contains("authorization: bearer acp-client"), "{head}");
            if head.starts_with("post ")
                && let Some(count) = &used
            {
                use std::io::Read;
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0);
                reader.read_exact(&mut vec![0; length]).unwrap();
                count.fetch_add(1, Ordering::SeqCst);
                let body = r#"{"error":{"message":"The daily allowance is used up."}}"#;
                write!(stream,
                    "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 36000\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                ).unwrap();
                continue;
            }
            let mut body = match head.contains("client_version=") {
                true => {
                    json!({"models": [model("gpt-6.3-astra", "list"), model("gpt-image", "hide")]})
                }
                false => json!({"data": [{"id": "gpt-6.3-astra", "owned_by": "openai",
                    "reasoning_efforts": [{"value": "low"}, {"value": "high"}]}]}),
            };
            if multiple {
                for (id, owner) in [("anthropic/m", "anthropic"), ("chat/m", "another")] {
                    if let Some(list) = body["models"].as_array_mut() {
                        list.push(model(id, "list"));
                    } else {
                        body["data"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!({"id":id,"owned_by":owner}));
                    }
                }
            }
            let body = body.to_string();
            let length = body.len();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
            )
            .unwrap();
        }
    });
    json!({"url": url, "key_env": KEY_ENV})
}

fn rule(action: &str, effect: &str) -> Value {
    json!({"action": action, "resource": "*", "effect": effect})
}

/// OpenCode 2, which lists its own rules and then ours after them, and takes
/// the gateway's model.
fn opencode_2() -> Value {
    let agents = |rules: &[Value]| {
        json!([{"id": "build", "mode": "primary", "permissions": rules}]).to_string()
    };
    let own = vec![rule("*", "allow")];
    let looks = [
        "read",
        "glob",
        "grep",
        "question",
        "skill",
        "subagent",
        "execute",
        "todowrite",
        "opencode_list_mcp_resources",
    ];
    let mut given = [own.clone(), vec![rule("*", "ask")]].concat();
    given.extend(looks.map(|look| rule(look, "allow")));
    let models =
        json!([{"value": "own/m", "name": "Own"}, {"value": ASTRA, "name": "GPT 6.3 Astra"}]);
    json!({
        "prints": {"--version": "2.6.7", "debug agents --standalone": agents(&own)},
        "prints_given": {"--version": "2.6.7", "debug agents --standalone": agents(&given)},
        "answers": {
            "initialize": {"result": {"protocolVersion": 1, "agentCapabilities": {},
                "agentInfo": {"name": "OpenCode", "version": "2.6.7"}}},
            "session/new": {"result": {"sessionId": "fake-1", "configOptions": [
                {"id": "model", "name": "Model", "category": "model", "type": "select",
                    "currentValue": "own/m", "options": models}]}},
        },
        "prompts": [{"updates": [{"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "ok"}}]}],
    })
}

async fn opencode(script: Value, top: Value, chat: &str) -> (tempfile::TempDir, Started) {
    opencode_for(script, top, chat, fast_run()).await
}

async fn opencode_for(
    script: Value,
    top: Value,
    chat: &str,
    run: RunTimings,
) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("opencode");
    entry["args"] = json!(["acp"]);
    let mut settings = json!({"auto_allow": "chat", "protocol_v2": false});
    settings
        .as_object_mut()
        .unwrap()
        .extend(top.as_object().unwrap().clone());
    let s = boot_with(script, entry, settings, run, None).await;
    let mode = json!({"settings": {"mode": chat}, "source": "stored"});
    s.host.answer_with(GATE, move |_| Ok(mode.clone()));
    (dir, s)
}

async fn run(s: &Started) -> Value {
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await
}

/// The environment of the chat's own process.
fn chat_env(s: &Started) -> Value {
    let mut envs = s.agent.envs().into_iter();
    envs.rfind(|env| env["III_SESSION_ID"] == "s1")
        .expect("a process for the chat")
}

/// It has a word for the worker's relay, and the gateway's key nowhere.
fn has_a_word_and_no_key(env: &Value) {
    assert!(env[WORD].as_str().unwrap().starts_with("iii-"), "{env}");
    let values = env.as_object().unwrap().values();
    assert!(values.into_iter().all(|value| value != KEY), "{env}");
    let given = settings(env);
    let ours = &given["providers"]["iii-gateway"];
    let asked = ours["settings"]["baseURL"].as_str().unwrap();
    assert!(asked.starts_with("http://127.0.0.1:"), "{asked}");
    assert!(!env[SETTINGS].as_str().unwrap().contains(KEY), "{env}");
}

fn settings(env: &Value) -> Value {
    serde_json::from_str(env[SETTINGS].as_str().unwrap()).unwrap()
}

// Prevents: the list of models taken for the rules, so that a chat on Manual
// would run everything unasked.
#[tokio::test]
async fn a_chat_that_asks_still_asks_with_the_gateways_models() {
    for chat in ["manual", "auto"] {
        let (_dir, s) = opencode(opencode_2(), json!({"gateway": gateway()}), chat).await;
        assert_eq!(run(&s).await["status"], "completed");
        let env = chat_env(&s);
        let given = settings(&env);
        let rules = given["agents"]["build"]["permissions"].as_array().unwrap();
        assert_eq!(rules.first(), Some(&rule("*", "ask")), "{chat}");
        let models = given["providers"]["iii-gateway"]["models"]
            .as_object()
            .unwrap();
        assert_eq!(models.keys().collect::<Vec<_>>(), ["gpt-6.3-astra"]);
        has_a_word_and_no_key(&env);
    }
}

// Prevents: a chat on Manual without its rules, with an OpenCode that leaves
// all settings out because of one provider it can't read.
#[tokio::test]
async fn rules_that_the_models_would_undo_go_alone() {
    let mut script = opencode_2();
    let none = json!([]).to_string();
    for listed in [
        &script["prints"]["debug agents --standalone"].clone(),
        &json!(none),
    ] {
        script["prints_gateway"] = json!({"--version": "2.6.7"});
        script["prints_gateway"]["debug agents --standalone"] = listed.clone();
        let top = json!({"gateway": gateway()});
        let (_dir, s) = opencode(script.clone(), top, "manual").await;
        assert_eq!(run(&s).await["status"], "completed");
        let env = chat_env(&s);
        let given = settings(&env);
        let rules = given["agents"]["build"]["permissions"].as_array().unwrap();
        assert_eq!(rules.first(), Some(&rule("*", "ask")));
        assert!(given.get("providers").is_none(), "{given}");
        assert!(env.get(WORD).is_none(), "{env}");
    }
}

/// The functions that take the caller's own conversation.
fn functions() -> Value {
    json!({"functions": [{"function_id": "board::ticket::move", "namespace": "default",
        "metadata": {"caller_session_field": "session_id"}}]})
}

// Prevents: one of the two that add to an agent's environment losing what the
// other put there.
#[tokio::test]
async fn the_models_and_whose_conversation_it_is_both_arrive() {
    let whose = |said: &Value| -> Value { serde_json::from_str(said.as_str().unwrap()).unwrap() };
    let own = json!({"default": {"board::ticket::move": {"session_id": "s1"}}});
    for server in [false, true] {
        let top = json!({"gateway": gateway(), "opencode_server": server});
        let (_dir, s) = opencode(opencode_2(), top, "full").await;
        s.host.answer("engine::functions::list", functions());
        assert_eq!(run(&s).await["status"], "completed");
        if server {
            // What the model's commands get.
            let path = "/api/session/ses_chat/environment";
            let told = s.log().into_iter().find(|f| f["method"] == path).unwrap();
            assert_eq!(whose(&told["params"]["whose"]), own);
            has_a_word_and_no_key(&chat_env(&s));
        } else {
            let env = chat_env(&s);
            assert_eq!(whose(&env["III_CALL_DEFAULTS"]), own);
            assert!(settings(&env)["providers"]["iii-gateway"].is_object());
        }
        s.manager.shutdown().await;
    }
}

// Prevents: an agent that is given an address and a word which lead nowhere, or
// which go on leading there when the person has taken the gateway away.
#[tokio::test]
async fn a_chat_reaches_the_gateway_through_the_worker_while_it_is_set() {
    let (_dir, s) = opencode(opencode_2(), json!({"gateway": gateway()}), "full").await;
    assert_eq!(run(&s).await["status"], "completed");
    let env = chat_env(&s);
    let base = settings(&env)["providers"]["iii-gateway"]["settings"]["baseURL"].clone();
    let url = format!("{}/responses", base.as_str().unwrap());
    let word = env[WORD].as_str().unwrap().to_string();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let status = async || {
        let asked = client.post(&url).bearer_auth(&word).send().await;
        asked.unwrap().status().as_u16()
    };
    // The gateway above looks for the key.
    assert_eq!(status().await, 200);
    let mut config = s.config.clone();
    config.as_object_mut().unwrap().remove("gateway");
    s.manager.apply_config(RawConfig::from_value(&config)).await;
    assert_eq!(status().await, 403);
    s.manager.shutdown().await;
    eventually("the word ends with the process", || async {
        status().await == 401
    })
    .await;
}

#[tokio::test]
async fn a_chat_on_full_gets_the_models_and_no_rules() {
    let (_dir, s) = opencode(opencode_2(), json!({"gateway": gateway()}), "full").await;
    assert_eq!(run(&s).await["status"], "completed");
    let given = settings(&chat_env(&s));
    assert!(given.get("agents").is_none(), "{given}");
    assert!(given["providers"]["iii-gateway"].is_object());
}

// Prevents: the models taken for "this chat asks" by the server's side, and
// the word in what the model runs.
#[tokio::test]
async fn opencodes_server_keeps_the_word_from_the_commands() {
    let top = json!({"gateway": gateway(), "opencode_server": true});
    let (_dir, s) = opencode(opencode_2(), top, "full").await;
    assert_eq!(run(&s).await["status"], "completed");
    let environment = s
        .log()
        .into_iter()
        .find(|f| f["method"] == "/api/session/ses_chat/environment");
    let names = environment.expect("the server is told")["params"]["names"].clone();
    let has = |name: &str| names.as_array().unwrap().contains(&json!(name));
    assert!(has("PATH") && !has(WORD) && !has(SETTINGS));
    s.manager.shutdown().await;
}

#[tokio::test]
async fn opencode_1_and_a_gateway_that_is_gone_change_nothing() {
    let mut old = opencode_2();
    old["prints"] = json!({"--version": "1.19.6"});
    let gone = json!({"url": "http://127.0.0.1:9", "key_env": KEY_ENV});
    let no_key = json!({"url": "http://127.0.0.1:9", "key_env": "NOBODY_HAS_SET_THIS"});
    for (script, gateway) in [
        (old, gateway()),
        (opencode_2(), gone),
        (opencode_2(), no_key),
    ] {
        let (_dir, s) = opencode(script, json!({"gateway": gateway}), "full").await;
        assert_eq!(run(&s).await["status"], "completed");
        let env = chat_env(&s);
        assert!(
            env.get(SETTINGS).is_none() && env.get(WORD).is_none(),
            "{env}"
        );
    }
}

#[tokio::test]
async fn the_picker_shows_the_window_the_gateway_told() {
    let (_dir, s) = opencode(opencode_2(), json!({"gateway": gateway()}), "full").await;
    let listed = s
        .host
        .invoke("acp-fake::harness::models", json!({}))
        .await
        .unwrap();
    let window = |id: &str| {
        let mut rows = listed["models"].as_array().unwrap().iter();
        rows.find(|row| row["id"] == id).unwrap()["context_window"].clone()
    };
    assert_eq!(window(ASTRA), 272_000);
    // Nobody told that one's.
    assert_eq!(window("own/m"), Value::Null);
}

#[tokio::test]
async fn a_gateway_set_later_starts_the_agent_again_for_its_models() {
    let (_dir, s) = opencode(opencode_2(), json!({}), "full").await;
    let given = |s: &Started| s.agent.envs().iter().any(|env| env.get(SETTINGS).is_some());
    assert!(!given(&s));
    let mut config = s.config.clone();
    config["gateway"] = gateway();
    s.manager.apply_config(RawConfig::from_value(&config)).await;
    eventually("a probe with the models", || async { given(&s) }).await;
}

// Prevents: a computer that starts the worker before its gateway showing none of
// its models until somebody checks the agent by hand.
#[tokio::test]
async fn a_gateway_that_comes_back_brings_its_models_at_the_next_recheck() {
    let up = Arc::new(AtomicBool::new(false));
    let top = json!({"gateway": gateway_while(up.clone())});
    let (_dir, s) = opencode(opencode_2(), top, "full").await;
    let given = |s: &Started| s.agent.envs().iter().any(|env| env.get(SETTINGS).is_some());
    let starts = s.agent.envs().len();
    s.manager.recheck().await;
    assert_eq!(s.agent.envs().len(), starts, "it is still gone");
    assert!(!given(&s));
    up.store(true, Ordering::SeqCst);
    s.manager.recheck().await;
    assert!(given(&s));
    // Once is enough.
    let starts = s.agent.envs().len();
    s.manager.recheck().await;
    assert_eq!(s.agent.envs().len(), starts);
}

// Prevents: a chat that got the models taking the agent off the list of those
// whose picker still lacks them.
#[tokio::test]
async fn a_chat_that_got_the_models_leaves_the_picker_its_probe() {
    let up = Arc::new(AtomicBool::new(false));
    let top = json!({"gateway": gateway_while(up.clone())});
    let idle = Duration::from_secs(1);
    let timings = RunTimings {
        idle: Some(idle),
        ..fast_run()
    };
    let (_dir, s) = opencode_for(opencode_2(), top, "full", timings).await;
    let starts = |s: &Started, chat: bool| {
        let envs = s.agent.envs().into_iter();
        let given = envs.filter(|env| env.get(SETTINGS).is_some());
        given
            .filter(|env| (env["III_SESSION_ID"] == "s1") == chat)
            .count()
    };
    assert_eq!(run(&s).await["status"], "completed");
    assert_eq!((starts(&s, true), starts(&s, false)), (0, 0));
    // The gateway is back, and the chat's process still there: no probe yet.
    up.store(true, Ordering::SeqCst);
    s.manager.recheck().await;
    assert_eq!(starts(&s, false), 0);
    tokio::time::sleep(idle * 2).await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    eventually("the chat starts with the models", || async {
        starts(&s, true) == 1
    })
    .await;
    tokio::time::sleep(idle * 2).await;
    s.manager.recheck().await;
    assert!(starts(&s, false) > 0, "the picker's probe");
}

#[tokio::test]
async fn pi_starts_with_the_models_beside_its_own_folder() {
    let model = json!({"id": "one", "name": "one", "provider": "own", "reasoning": false, "contextWindow": 8192});
    let agent = Scripted::new(json!({"prints": {"--version": "1.12.0"}, "pi": {
        "get_state": {"data": {"sessionId": "fake-1", "sessionFile": "/made up/s.jsonl", "messageCount": 0,
            "isStreaming": false, "isCompacting": false, "pendingMessageCount": 0, "thinkingLevel": "off", "model": model}},
        "get_available_models": {"data": {"models": [model]}},
        "get_commands": {"data": {"commands": []}},
    }}));
    agent.wrapper(agent.dir.path(), "pi");
    let mut options = support::options(fast_run(), None);
    options.paths.worker = Some(agent.dir.path().display().to_string());
    let s = start(agent, only_pi(options)).await;
    let mut config = s.config.clone();
    config["gateway"] = gateway();
    s.manager.apply_config(RawConfig::from_value(&config)).await;
    let started = |s: &Started| {
        let mut envs = s.agent.envs().into_iter();
        envs.find(|env| env.get("III_PI_MODELS").is_some())
    };
    eventually("a probe with the models", || async {
        started(&s).is_some()
    })
    .await;
    let env = started(&s).unwrap();
    let values = env.as_object().unwrap().values();
    assert!(values.into_iter().all(|value| value != KEY), "{env}");
    assert!(env.get("PI_CODING_AGENT_DIR").is_none());
    eventually("pi's arguments", || async {
        let log = s.agent.log().into_iter();
        let mut args = log.filter_map(|f| f["args"].as_array().cloned());
        args.any(|args| {
            args.contains(&json!("--extension")) && args.contains(&env["III_PI_GATEWAY"])
        })
    })
    .await;
}

/// The agent is still waiting when the gateway says to come back in ten hours.
#[tokio::test]
async fn a_long_wait_ends_the_turn_with_the_gateways_words_and_time() {
    let mut script = opencode_2();
    script["prompts"] = json!([{"then":"stall"}]);
    script["answers"]["session/new"]["result"]["configOptions"][0]["currentValue"] = json!(ASTRA);
    let count = Arc::new(AtomicUsize::new(0));
    let gate = gateway_reply(Arc::new(AtomicBool::new(true)), false, Some(count.clone()));
    let (_dir, s) = opencode(script, json!({"gateway":gate}), "full").await;
    s.turn("s1", "t1", json!({"model":ASTRA})).await.unwrap();
    eventually("the agent got the prompt", || async {
        s.log().iter().any(|f| f["method"] == "session/prompt")
    })
    .await;
    let env = chat_env(&s);
    let given = settings(&env);
    let base = given["providers"]["iii-gateway"]["settings"]["baseURL"]
        .as_str()
        .unwrap();
    let word = env[WORD].as_str().unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let ask = || {
        client
            .post(format!("{base}/responses"))
            .bearer_auth(word)
            .json(&json!({"model":"gpt-6.3-astra"}))
            .send()
    };
    let _ = ask().await;
    let report = tokio::time::timeout(Duration::from_secs(5), s.completed("s1", "t1"))
        .await
        .unwrap();
    assert_eq!(report["status"], "failed");
    let reason = report["reason"].as_str().unwrap();
    assert!(
        reason.contains("The daily allowance is used up.") && reason.contains("GMT"),
        "{reason}"
    );
    assert!(
        s.host
            .transcript("s1")
            .iter()
            .any(|e| e.to_string().contains("The daily allowance is used up."))
    );
    assert_eq!(ask().await.unwrap().status(), 401);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    s.manager.shutdown().await;
}

// Explicit Permission requests settings take precedence even in a Full chat.
#[tokio::test]
async fn a_full_only_profile_needs_permission_requests_to_follow_the_chat() {
    let (dir, mut entry) = as_program("gemini");
    entry["name"] = json!("Gemini CLI");
    entry["args"] = json!(["--acp"]);
    let script = json!({"answers":{
        "initialize":{"result":{"protocolVersion":1,"agentCapabilities":{}}},
        "session/new":{"result":{"sessionId":"one"}}
    }});
    let top = json!({"gateway":gateway(),"auto_allow":true,"protocol_v2":false});
    let mut options = support::options(fast_run(), None);
    let profiles = dir.path().join("profiles");
    options.gateway_profiles = Some(profiles.clone());
    let s = support::boot_with_options(script, entry, top, options).await;
    s.host
        .answer(GATE, json!({"settings":{"mode":"full"},"source":"stored"}));
    s.turn("chat", "first", json!({"model":ASTRA}))
        .await
        .unwrap();
    let done = s.completed("chat", "first").await;
    assert_eq!(done["status"], "failed");
    assert_eq!(
        done["reason"],
        "Gemini CLI uses a gateway model only in a chat on Full, and only while “Permission requests” of ACP agents follows the chat."
    );
    assert!(!profiles.exists());
    assert!(s.log().is_empty());
    s.manager.shutdown().await;
}
