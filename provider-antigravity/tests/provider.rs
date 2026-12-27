//! The provider end to end against the fake agy (tests/fixtures, run with
//! node): router frames, status, registration through a fake engine.

mod support;

use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use iii_sdk::IIIClient;
use llm_router::types::events::ErrorKind;
use llm_router::types::messages::AssistantMessage;
use provider_antigravity::acp::TurnEvent;
use provider_antigravity::antigravity::{INSTALL_COMMAND, TurnOptions, TurnResult};
use provider_antigravity::host;
use provider_antigravity::provider::Provider;
use regex::Regex;
use serde_json::{Value, json};
use support::*;
use tokio::sync::watch;

fn agent_call() -> Value {
    json!({
        "name": "agent_call",
        "description": "Call any iii function.",
        "parameters": { "type": "object", "properties": { "function": { "type": "string" }, "payload": { "type": "object" } } },
    })
}

fn workers_list() -> Value {
    json!({ "name": "engine::workers::list", "description": "List workers.", "parameters": null })
}

/// The fake agy's default answer: how it was launched, as JSON text.
fn report(sink: &Recorder) -> Value {
    serde_json::from_str(&sink.text()).unwrap()
}

fn matches(pattern: &str, text: &Value) -> bool {
    Regex::new(pattern)
        .unwrap()
        .is_match(text.as_str().unwrap_or_default())
}

/// A provider registered on a fake engine that plays llm-router and state.
struct Bus {
    engine: Engine,
    router: Arc<Mutex<Router>>,
    provider: Arc<Provider>,
    bin: Arc<RwLock<String>>,
}

impl Bus {
    async fn start(bin: &str) -> Self {
        let bus = Self::unregistered(bin).await;
        bus.provider.register();
        bus
    }

    async fn unregistered(bin: &str) -> Self {
        let router = Arc::new(Mutex::new(Router::default()));
        let engine = Engine::start(router_answers(router.clone())).await;
        let bin = shared(bin);
        let provider = Provider::new(engine.worker(), agent(&bin));
        Self {
            engine,
            router,
            provider,
            bin,
        }
    }

    fn registrations(&self) -> Vec<Value> {
        self.router.lock().unwrap().registrations.clone()
    }

    async fn status(&self) -> Value {
        self.engine
            .invoke("provider::antigravity::status", json!({}))
            .await
            .unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn registers_with_a_static_catalog_and_persists_the_router_token() {
    let bus = Bus::start(&fake_agy()).await;
    bus.provider.refresh().await;
    let declaration = bus.registrations().last().cloned().unwrap();
    assert_eq!(declaration["id"], "antigravity");
    assert_eq!(declaration["worker_id"], "provider-antigravity");
    assert_eq!(declaration["credential_optional"], true);
    let models = declaration["models"].as_array().unwrap();
    let ids: Vec<&str> = models
        .iter()
        .map(|model| model["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "antigravity/default",
            "antigravity/fake-pro",
            "antigravity/fake-flash"
        ]
    );
    assert!(
        models
            .iter()
            .all(|model| model["provider"] == "antigravity" && model["supports_tools"] == true)
    );
    let (default, pro, flash) = (&models[0], &models[1], &models[2]);
    assert_eq!(pro["display_name"], "Fake Pro");
    assert_eq!(
        pro["reasoning_efforts"],
        json!([{ "effort": "low" }, { "effort": "high" }])
    );
    assert_eq!(pro["supports_thinking"], true);
    assert_eq!(pro["supports_thinking_off"], false);
    assert_eq!(flash["supports_thinking"], false);
    assert!(flash["reasoning_efforts"].is_null());
    assert!(
        models.iter().all(|model| model["supports_vision"] == true),
        "agy default and fake models read images"
    );
    assert_eq!(
        default["context_window"], 1_048_576,
        "agy starts on gemini-4-neon"
    );
    assert_eq!(
        default["input_limit"],
        1_048_576 - 64_000 - 20_000,
        "room for the output and agy's own prompt"
    );
    assert_eq!(
        pro["context_window"], 131_072,
        "an unknown family gets the smallest window seen"
    );
    assert_eq!(pro["input_limit"], 131_072 - 64_000 - 20_000);
    let token = bus
        .router
        .lock()
        .unwrap()
        .state
        .get("provider-antigravity/registration_token")
        .cloned();
    assert_eq!(token, Some(json!("tok-1")));
    bus.provider.refresh().await;
    assert_eq!(bus.registrations().last().unwrap()["token"], "tok-1");
    let ready = bus
        .engine
        .wait_for(|frame| {
            frame["type"] == "observe" && frame["source"]["function_id"] == "router::on-ready"
        })
        .await;
    assert_eq!(ready["source"]["capture"], json!(["output"]));
    assert_eq!(
        ready["target"]["function_id"],
        "provider::antigravity::on_router_ready"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn streams_a_successful_turn_as_router_frames_with_usage() {
    let sink = turn(json!({
        "model": "antigravity/fake-pro",
        "messages": user_turn("hi there"),
        "system_prompt": "Be brief.",
        "resolution_key": "r1",
    }))
    .await;
    assert_eq!(
        sink.types(),
        [
            "ping",
            "start",
            "text_start",
            "text_delta",
            "text_delta",
            "text_end",
            "usage",
            "stop",
            "done"
        ]
    );
    let report = report(&sink);
    assert_eq!(
        report["args"].as_array().unwrap()[..2],
        [json!("acp"), json!("--disable-telemetry")]
    );
    assert_eq!(
        report["modelId"], "fake-pro-high",
        "no thinking_level: the family default effort"
    );
    assert_eq!(
        report["hooks"], true,
        "deny-all hook must be in the agy workspace"
    );
    assert_eq!(report["iiiEnv"], json!([]), "III_* must not reach agy");
    assert!(matches(
        r"^<conversation>\n\[user\]\nhi there\n</conversation>$",
        &report["prompt"]
    ));
    let append = &report["meta"]["antigravity"]["systemPrompt"]["append"];
    assert!(matches("You are the model behind an API", append));
    assert!(matches("You have no tools", append));
    assert!(matches(r"Be brief\.$", append));
    assert_eq!(
        report["mcpServers"],
        json!([]),
        "no functions offered: no MCP stub"
    );
    assert_eq!(
        report["extraBlocks"],
        json!([]),
        "no images: the conversation is the only block"
    );
    let done = sink.last();
    assert_eq!(done["type"], "done");
    let message = &done["message"];
    assert_eq!(message["stop_reason"], "end");
    assert_eq!(message["provider"], "antigravity");
    assert_eq!(message["model"], "antigravity/fake-pro");
    assert_eq!(message["content"][0]["text"], sink.text());
    assert_eq!(
        message["usage"],
        json!({ "input": 100, "output": 20, "cache_read": 50, "reasoning": 5 })
    );
    assert!(message["timestamp"].is_i64());
    assert!(sink.closed());
}

#[tokio::test(flavor = "multi_thread")]
async fn thinking_level_picks_the_agy_variant_of_the_family_and_an_effort_it_lacks_falls_back() {
    async fn model(thinking_level: &str) -> Value {
        let fields = json!({ "model": "antigravity/fake-pro", "thinking_level": thinking_level, "messages": user_turn("x") });
        report(&*turn(fields).await)["modelId"].clone()
    }
    assert_eq!(model("low").await, "fake-pro-low");
    assert_eq!(model("xhigh").await, "fake-pro-high");
    assert_eq!(model("medium").await, "fake-pro-high");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_default_model_skips_session_set_model_so_agy_keeps_its_own_config() {
    let sink = turn(json!({ "messages": user_turn("x") })).await;
    assert_eq!(report(&sink)["modelId"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn offered_functions_become_tools_of_the_iii_mcp_stub_with_bus_ids_encoded() {
    let sink =
        turn(json!({ "messages": user_turn("x"), "tools": [agent_call(), workers_list()] })).await;
    let report = report(&sink);
    assert_eq!(report["mcpServers"], json!(["iii"]));
    assert_eq!(
        report["tools"],
        json!([
            { "name": "agent_call", "description": "Call any iii function.", "inputSchema": agent_call()["parameters"] },
            { "name": "engine__workers__list", "description": "List workers.", "inputSchema": { "type": "object", "properties": {} } },
        ])
    );
    assert!(matches(
        "tools of the `iii` MCP server",
        &report["meta"]["antigravity"]["systemPrompt"]["append"]
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn blocked_calls_to_offered_functions_become_native_function_calls_and_end_the_turn_early() {
    let started = Instant::now();
    let sink = turn(
        json!({ "messages": user_turn("SCENARIO:call"), "tools": [agent_call(), workers_list()] }),
    )
    .await;
    assert!(
        started.elapsed() < Duration::from_millis(1_500),
        "the turn is cancelled right after the calls, not answered"
    );
    assert_eq!(
        sink.types(),
        [
            "ping",
            "start",
            "text_start",
            "text_delta",
            "text_end",
            "functioncall_start",
            "functioncall_delta",
            "functioncall_end",
            "functioncall_start",
            "functioncall_delta",
            "functioncall_end",
            "usage",
            "stop",
            "done",
        ]
    );
    assert_eq!(
        sink.text(),
        "Vou listar.",
        "the step reacting to the block is dropped"
    );
    let done = &sink.last()["message"];
    assert_eq!(done["stop_reason"], "function_call");
    let (first, second) = (&done["content"][1], &done["content"][2]);
    assert_eq!(first["function_id"], "agent_call");
    assert_eq!(
        first["arguments"],
        json!({ "function": "engine::workers::list", "payload": {} }),
        "agy toolSummary is stripped"
    );
    assert!(matches("^call_", &first["id"]));
    assert_eq!(second["function_id"], "engine::workers::list");
    assert_eq!(second["arguments"], json!({}));
    let delta = sink
        .frames()
        .into_iter()
        .find(|frame| frame["type"] == "functioncall_delta")
        .unwrap();
    assert_eq!(delta["id"], first["id"]);
    let arguments: Value = serde_json::from_str(delta["delta"].as_str().unwrap()).unwrap();
    assert_eq!(arguments, first["arguments"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn functions_whose_ids_encode_alike_get_distinct_mcp_names_and_each_call_reaches_its_own() {
    let clash = json!({ "name": "engine__workers__list", "description": "Not the bus id.", "parameters": null });
    let tools = json!([agent_call(), workers_list(), clash]);
    let declared = report(&*turn(json!({ "messages": user_turn("x"), "tools": tools })).await);
    let names: Vec<&Value> = declared["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| &tool["name"])
        .collect();
    assert_eq!(
        names,
        [
            "agent_call",
            "engine__workers__list",
            "engine__workers__list_2"
        ]
    );
    // The fake agy calls both names: each maps back to the function that took it.
    let sink = turn(json!({ "messages": user_turn("SCENARIO:clashcall"), "tools": tools })).await;
    let done = &sink.last()["message"];
    assert_eq!(done["content"][0]["function_id"], "engine::workers::list");
    assert_eq!(done["content"][1]["function_id"], "engine__workers__list");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_summary_the_function_declares_reaches_the_caller() {
    let mut declares = agent_call();
    declares["parameters"]["properties"]["toolSummary"] = json!({ "type": "string" });
    let sink = turn(
        json!({ "messages": user_turn("SCENARIO:call"), "tools": [declares, workers_list()] }),
    )
    .await;
    let done = &sink.last()["message"];
    assert_eq!(
        done["content"][1]["arguments"]["toolSummary"],
        "List workers"
    );
    assert_eq!(
        done["content"][2]["arguments"],
        json!({}),
        "still stripped where undeclared"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_whose_name_and_input_come_in_separate_updates_is_still_a_function_call() {
    let sink =
        turn(json!({ "messages": user_turn("SCENARIO:splitcall"), "tools": [agent_call()] })).await;
    let done = &sink.last()["message"];
    assert_eq!(done["stop_reason"], "function_call");
    assert_eq!(done["content"][0]["function_id"], "agent_call");
    assert_eq!(
        done["content"][0]["arguments"],
        json!({ "function": "engine::workers::list", "payload": {} })
    );
    assert_eq!(done["warnings"], Value::Null, "{done}");
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_are_delivered_even_when_agy_never_settles_after_the_cancel() {
    let ended = tokio::time::timeout(
        Duration::from_secs(10),
        turn(json!({ "messages": user_turn("SCENARIO:deafcall"), "tools": [agent_call()] })),
    )
    .await;
    let sink = ended.expect("the turn ends without agy's answer to session/cancel");
    let done = &sink.last()["message"];
    assert_eq!(done["stop_reason"], "function_call");
    assert_eq!(done["content"][0]["function_id"], "agent_call");
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_are_delivered_when_agy_closes_its_stdout_on_the_cancel_and_lives_on() {
    let ended = tokio::time::timeout(
        Duration::from_secs(10),
        turn(json!({ "messages": user_turn("SCENARIO:mutecall"), "tools": [agent_call()] })),
    )
    .await;
    let sink = ended.expect("the cancel's deadline still holds once agy's stdout is closed");
    let done = &sink.last()["message"];
    assert_eq!(done["stop_reason"], "function_call");
    assert_eq!(done["content"][0]["function_id"], "agent_call");
}

#[tokio::test(flavor = "multi_thread")]
async fn updates_about_a_call_already_made_do_not_hold_the_batch_open() {
    let started = Instant::now();
    let sink =
        turn(json!({ "messages": user_turn("SCENARIO:chattycall"), "tools": [agent_call()] }))
            .await;
    // Held open, the batch would last agy's 3 s of updates; 2.5 s leaves room for the spawn under load.
    assert!(
        started.elapsed() < Duration::from_millis(2_500),
        "the batch ends 300 ms after the call: {:?}",
        started.elapsed()
    );
    assert_eq!(sink.last()["message"]["stop_reason"], "function_call");
}

#[tokio::test(flavor = "multi_thread")]
async fn agy_built_in_tools_stay_blocked_permission_requests_are_refused_and_reported() {
    let sink =
        turn(json!({ "messages": user_turn("SCENARIO:builtin"), "tools": [agent_call()] })).await;
    let done = &sink.last()["message"];
    assert_eq!(done["stop_reason"], "end");
    assert!(matches("run_command, write_to_file", &done["warnings"][0]));
    // Text before and after a blocked attempt comes from separate agent steps: separate blocks.
    assert_eq!(
        done["content"],
        json!([{ "type": "text", "text": "Let me check." }, { "type": "text", "text": "permission:deny" }])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_already_made_survive_a_failure_of_the_step_after_them() {
    let sink =
        turn(json!({ "messages": user_turn("SCENARIO:callthenerror"), "tools": [agent_call()] }))
            .await;
    assert!(!sink.types().iter().any(|kind| kind == "error"));
    let done = &sink.last()["message"];
    assert_eq!(done["stop_reason"], "function_call");
    assert_eq!(done["content"][0]["function_id"], "agent_call");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agy_records_of_the_throwaway_session_are_removed_after_the_turn() {
    let home = temp_dir("provider-antigravity-data");
    let data = home.join("data");
    let own = "11111111-2222-4333-8444-555555555555"; // the fake agent's session id
    let other = "99999999-2222-4333-8444-555555555555";
    for id in [own, other] {
        std::fs::create_dir_all(data.join("brain").join(id)).unwrap();
        std::fs::create_dir_all(data.join("conversations")).unwrap();
        std::fs::create_dir_all(data.join("annotations")).unwrap();
        std::fs::write(data.join("conversations").join(format!("{id}.db")), "x").unwrap();
        std::fs::write(data.join("annotations").join(format!("{id}.pbtxt")), "x").unwrap();
    }
    let agent = provider_antigravity::antigravity::Antigravity::with_dirs(
        shared(&fake_agy()),
        home,
        data.clone(),
    );
    let provider = Provider::new(iii_sdk::IIIClient::new(NOWHERE), agent);
    provider
        .stream_to(
            input(json!({ "messages": user_turn("x") })),
            Recorder::new(),
        )
        .await;
    assert!(
        !data
            .join("conversations")
            .join(format!("{own}.db"))
            .exists()
    );
    assert!(!data.join("brain").join(own).exists());
    assert!(
        !data
            .join("annotations")
            .join(format!("{own}.pbtxt"))
            .exists()
    );
    assert!(
        data.join("conversations")
            .join(format!("{other}.db"))
            .exists(),
        "other sessions are left alone"
    );
    assert!(data.join("brain").join(other).exists());
    std::fs::remove_dir_all(data.parent().unwrap()).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_thoughts_stream_as_a_thinking_block_ahead_of_the_text() {
    let sink = turn(json!({ "messages": user_turn("SCENARIO:thought") })).await;
    assert_eq!(
        sink.types()[1..8],
        [
            "start",
            "thinking_start",
            "thinking_delta",
            "thinking_end",
            "text_start",
            "text_delta",
            "text_end"
        ]
    );
    assert_eq!(
        sink.last()["message"]["content"],
        json!([{ "type": "thinking", "text": "Weighing it." }, { "type": "text", "text": "Done." }])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn max_tokens_ends_the_turn_with_stop_reason_length() {
    let sink = turn(json!({ "messages": user_turn("SCENARIO:maxtokens") })).await;
    assert_eq!(sink.last()["message"]["stop_reason"], "length");
}

/// `status` once the quota reading it starts has landed.
async fn status_with_quota(provider: &Arc<Provider>) -> Value {
    for _ in 0..200 {
        let status = serde_json::to_value(provider.status().await).unwrap();
        if !status["quota"].is_null() {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the quota was never read");
}

fn retryable(error: &Value) -> bool {
    serde_json::from_value::<AssistantMessage>(error.clone())
        .unwrap()
        .error_is_retryable()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quota_error_is_one_rate_limited_error_frame_marked_as_a_usage_limit_and_reads_the_quota()
{
    // Notes each `agy usage` it is asked for.
    let bin = script(&format!(
        "if [ \"$1\" = usage ]; then touch \"$0.usage\"; fi\n{}",
        exec_fake_agy()
    ));
    let sink = Recorder::new();
    offline_provider(&bin)
        .stream_to(
            input(json!({ "messages": user_turn("SCENARIO:quota") })),
            sink.clone(),
        )
        .await;
    assert_eq!(sink.types(), ["ping", "error"]);
    let error = &sink.last()["error"];
    assert_eq!(error["error_kind"], "rate_limited");
    assert_eq!(
        error["error_details"],
        json!({ "usage_limit": true }),
        "no quota reading yet: no window or reset"
    );
    assert!(matches(
        r"^Antigravity usage limit reached \(Gemini Models\)\. \(agy: Individual quota reached",
        &error["error_message"]
    ));
    assert!(!retryable(error), "the router must not retry a usage limit");
    let usage = format!("{bin}.usage");
    for _ in 0..200 {
        if Path::new(&usage).exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the quota error did not start a quota read");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quota_error_after_a_quota_reading_carries_the_spent_window_and_its_reset() {
    // The Gemini five-hour limit is spent until an hour from now; the default model is Gemini.
    let bin = script(&format!(
        "export FAKE_AGY_USAGE=exhausted\n{}",
        exec_fake_agy()
    ));
    let provider = offline_provider(&bin);
    let spent = status_with_quota(&provider).await["quota"]["groups"][0]["buckets"][1].clone();
    assert_eq!(spent["id"], "gemini-5h");
    assert_eq!(spent["remaining_fraction"], 0.0);
    let sink = Recorder::new();
    provider
        .stream_to(
            input(json!({ "messages": user_turn("SCENARIO:quota") })),
            sink.clone(),
        )
        .await;
    assert_eq!(sink.types(), ["ping", "error"]);
    let error = &sink.last()["error"];
    assert_eq!(error["error_kind"], "rate_limited");
    assert_eq!(
        error["error_details"],
        json!({ "usage_limit": true, "window": "five_hour", "resets_at_ms": spent["resets_at_ms"] })
    );
    let message = error["error_message"].as_str().unwrap();
    assert!(
        message.starts_with("Antigravity usage limit reached (Gemini Models). Resets at "),
        "{message}"
    );
    assert!(
        message.ends_with("(agy: Individual quota reached. Please upgrade your subscription.)"),
        "{message}"
    );
    assert!(!retryable(error));
}

#[tokio::test(flavor = "multi_thread")]
async fn status_reads_the_quota_in_the_background_per_model_group_for_the_current_binary_only() {
    let bin = shared(&fake_agy());
    let provider = Provider::new(IIIClient::new(NOWHERE), agent(&bin));
    let quota = status_with_quota(&provider).await["quota"].clone();
    assert_eq!(quota["bin"], fake_agy());
    assert_eq!(quota["error"], Value::Null);
    let names: Vec<&Value> = quota["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| &group["name"])
        .collect();
    assert_eq!(
        names,
        [&json!("Gemini Models"), &json!("Claude and GPT models")]
    );
    assert_eq!(
        quota["groups"][1]["buckets"],
        json!([
            { "id": "3p-weekly", "window": "week", "remaining_fraction": quota["groups"][1]["buckets"][0]["remaining_fraction"], "resets_at_ms": 1_796_405_545_000_u64 },
            { "id": "3p-5h", "window": "five_hour", "remaining_fraction": 1.0, "resets_at_ms": null },
        ])
    );
    // A new binary whose `agy usage` never answers: the old binary's reading is not its quota.
    let stalled = stalled("usage");
    *bin.write().unwrap() = stalled.clone();
    let status = serde_json::to_value(provider.status().await).unwrap();
    assert_eq!(status["quota"], Value::Null);
    provider.close().await; // stops the stalled read
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_quota_read_is_an_error_on_the_reading_and_status_still_answers() {
    let bin = fake_agy_signed_out();
    let status = status_with_quota(&offline_provider(&bin)).await;
    let quota = &status["quota"];
    assert_eq!(quota["groups"], json!([]));
    let error = quota["error"].as_str().unwrap();
    assert!(
        error.contains("Please sign in to view account usage"),
        "{error}"
    );
    assert!(
        error.contains(&format!("not signed in on {}. Run `{bin} login`", host())),
        "{error}"
    );
    assert_eq!(status["host"], host());
    assert_eq!(status["binary"]["version"], "9.9.9");
}

#[tokio::test(flavor = "multi_thread")]
async fn check_again_reads_a_failed_quota_again_at_once() {
    // Signed out until `<script>.in` exists: the same binary, signed in meanwhile.
    let signed_out = fake_agy_signed_out().replace('\'', r"'\''");
    let bin = script(&format!(
        "[ -e \"$0.in\" ] || exec node '{signed_out}' \"$@\"\n{}",
        exec_fake_agy()
    ));
    let bus = Bus::start(&bin).await;
    let failed = status_with_quota(&bus.provider).await["quota"].clone();
    assert!(failed["error"].is_string(), "{failed:#}");
    std::fs::write(format!("{bin}.in"), "").unwrap();
    let refreshed = bus
        .engine
        .invoke("provider::antigravity::refresh_models", json!({}))
        .await;
    assert_eq!(refreshed, Ok(json!({ "count": 3 })));
    // `status` alone waits out a failed reading for 5 minutes: only Check again reads it again.
    for _ in 0..200 {
        let quota = bus.status().await["quota"].clone();
        if quota["error"].is_null() {
            assert_eq!(quota["groups"].as_array().unwrap().len(), 2, "{quota:#}");
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("Check again kept the failed quota reading");
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_stops_an_agy_usage_in_flight() {
    let bin = stalled("usage");
    let provider = offline_provider(&bin);
    provider.status().await;
    let pid = stalled_pid(&bin).await;
    provider.close().await;
    assert!(gone(pid).await, "agy usage outlived the worker's shutdown");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_token_write_keeps_the_minted_token_for_the_next_register() {
    // No register(): its background declare would race this test for the failing write.
    let bus = Bus::unregistered(&fake_agy()).await;
    bus.router.lock().unwrap().failing_writes = 1;
    // The first attempt fails on the write; the loop retries it.
    bus.provider.refresh().await;
    let registrations = bus.registrations();
    assert_eq!(registrations.len(), 2, "{registrations:#?}");
    assert!(registrations[0].get("token").is_none());
    assert_eq!(registrations[1]["token"], "tok-1");
    let token = bus
        .router
        .lock()
        .unwrap()
        .state
        .get("provider-antigravity/registration_token")
        .cloned();
    assert_eq!(token, Some(json!("tok-1")));
}

/// A stream left running on `provider`, `SCENARIO:hang`: agy answers once, then waits.
async fn hanging(
    provider: &Arc<Provider>,
    resolution_key: Option<&str>,
) -> (Arc<Recorder>, tokio::task::JoinHandle<()>) {
    let sink = Recorder::new();
    let mut fields = json!({ "messages": user_turn("SCENARIO:hang") });
    if let Some(key) = resolution_key {
        fields["resolution_key"] = json!(key);
    }
    let running = tokio::spawn({
        let (provider, sink) = (provider.clone(), sink.clone());
        async move { provider.stream_to(input(fields), sink).await }
    });
    sink.wait_for_text().await;
    (sink, running)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_shutdown_ends_a_running_turn_as_a_retryable_error_not_a_user_cancel() {
    let provider = offline_provider(&fake_agy());
    let (sink, running) = hanging(&provider, None).await;
    provider.close().await;
    running.await.unwrap();
    assert_eq!(sink.last()["type"], "error");
    assert_eq!(sink.last()["error"]["error_kind"], "transient");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_abort_before_agy_starts_never_spawns_it() {
    // A missing binary: had agy been spawned, the turn would fail instead of ending aborted.
    let agent = support::agent(&shared("/nonexistent/agy"));
    let (abort, cancel) = watch::channel(false);
    let options = TurnOptions {
        model: "default".into(),
        effort: None,
        system_prompt: String::new(),
        prompt: provider_antigravity::prompt::render_prompt(&[]),
        tools: Vec::new(),
        cancel,
    };
    let mut ignore = |_| {};
    let (result, ()) = tokio::join!(agent.run("/nonexistent/agy", options, &mut ignore), async {
        abort.send_replace(true); // lands while the workspace is being written
    });
    assert_eq!(result, Ok(TurnResult::Aborted));
}

fn turn_options(model: &str, cancel: watch::Receiver<bool>) -> TurnOptions {
    TurnOptions {
        model: model.into(),
        effort: None,
        system_prompt: String::new(),
        prompt: provider_antigravity::prompt::render_prompt(&[]),
        tools: Vec::new(),
        cancel,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_abort_during_the_first_turns_model_listing_ends_the_turn_and_the_listing() {
    let bin = stalled("models");
    let agent = support::agent(&shared(&bin));
    let (abort, cancel) = watch::channel(false);
    let mut ignore = |_| {};
    let started = Instant::now();
    let (result, pid) = tokio::join!(
        agent.run(&bin, turn_options("x", cancel), &mut ignore),
        async {
            let pid = stalled_pid(&bin).await;
            abort.send_replace(true);
            pid
        }
    );
    assert_eq!(result, Ok(TurnResult::Aborted));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    assert!(gone(pid).await, "agy models outlived the aborted turn");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_abort_while_a_signed_out_agy_is_asked_its_version_ends_the_turn_aborted() {
    let bin = script(&format!(
        r#"case "$1" in
--version) echo $$ > "$0.pid"; exec sleep 30;;
models) printf 'fake-pro\tFake Pro\n';;
*) exec node '{}' "$@";;
esac"#,
        fake_agy_signed_out()
    ));
    let agent = support::agent(&shared(&bin));
    let (abort, cancel) = watch::channel(false);
    let mut ignore = |_| {};
    let (result, pid) = tokio::join!(
        agent.run(&bin, turn_options("default", cancel), &mut ignore),
        async {
            let pid = stalled_pid(&bin).await;
            abort.send_replace(true);
            pid
        }
    );
    assert_eq!(result, Ok(TurnResult::Aborted));
    assert!(gone(pid).await, "agy --version outlived the aborted turn");
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_stops_an_agy_models_in_flight() {
    let bin = stalled("models");
    let provider = offline_provider(&bin);
    provider.redeclare();
    let pid = stalled_pid(&bin).await;
    provider.close().await;
    assert!(gone(pid).await, "agy models outlived the worker's shutdown");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_on_a_new_agy_path_maps_the_model_with_that_binarys_catalog() {
    let bin = shared(&fake_agy());
    let agent = support::agent(&bin);
    agent.list_models(&fake_agy()).await.unwrap(); // fake-pro, in low and high
    // The new binary lists fake-pro with no effort variants.
    let other = script(&format!(
        "if [ \"$1\" = models ]; then printf 'fake-pro\\tFake Pro\\n'; exit 0; fi\n{}",
        exec_fake_agy()
    ));
    *bin.write().unwrap() = other.clone();
    let (_abort, cancel) = watch::channel(false);
    let mut text = String::new();
    let result = agent
        .run(&other, turn_options("fake-pro", cancel), &mut |event| {
            if let TurnEvent::Text(delta) = event {
                text.push_str(&delta);
            }
        })
        .await;
    assert!(matches!(result, Ok(TurnResult::Ok { .. })), "{result:?}");
    let report: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["modelId"], "fake-pro");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_first_listing_fails_a_turn_on_a_family_instead_of_sending_agy_an_unmapped_id() {
    // agy runs turns but cannot list its models (here: signed out).
    let bin = script(&format!(
        "if [ \"$1\" = models ]; then echo 'Please sign in to view available models.' >&2; exit 1; fi\n{}",
        exec_fake_agy()
    ));
    let agent = support::agent(&shared(&bin));
    let run = |model: &str| {
        let (_abort, cancel) = watch::channel(false);
        let options = turn_options(model, cancel);
        let agent = &agent;
        let bin = bin.clone();
        async move { agent.run(&bin, options, &mut |_| {}).await }
    };
    let failed = run("fake-pro").await;
    assert!(
        matches!(&failed, Ok(TurnResult::Failed { kind: ErrorKind::AuthExpired, message }) if message.contains("Please sign in")),
        "{failed:?}"
    );
    // Neither the default model nor an exact agy id needs the catalog.
    for model in ["default", "fake-pro-low"] {
        let result = run(model).await;
        assert!(
            matches!(result, Ok(TurnResult::Ok { .. })),
            "{model}: {result:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_before_the_answer_is_transient() {
    let sink = turn(json!({ "messages": user_turn("SCENARIO:crash") })).await;
    let error = &sink.last()["error"];
    assert_eq!(error["error_kind"], "transient");
    assert!(matches("panic", &error["error_message"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn router_abort_by_resolution_key_stops_agy_and_ends_the_turn_aborted() {
    let bus = Bus::start(&fake_agy()).await;
    let (sink, running) = hanging(&bus.provider, Some("r-hang")).await;
    let abort = |request_id: &str| {
        bus.engine.invoke(
            "provider::antigravity::abort",
            json!({ "request_id": request_id }),
        )
    };
    assert_eq!(abort("r-hang").await, Ok(json!({ "aborted": true })));
    running.await.unwrap();
    assert_eq!(sink.last()["type"], "done");
    assert_eq!(sink.last()["message"]["stop_reason"], "aborted");
    assert_eq!(abort("r-hang").await, Ok(json!({ "aborted": false })));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_router_abort_stays_a_user_cancel_when_the_worker_shuts_down_while_agy_settles() {
    let bus = Bus::start(&fake_agy()).await;
    let sink = Recorder::new();
    let fields =
        json!({ "messages": user_turn("SCENARIO:stubborn"), "resolution_key": "r-stubborn" });
    let running = tokio::spawn({
        let (provider, sink) = (bus.provider.clone(), sink.clone());
        async move { provider.stream_to(input(fields), sink).await }
    });
    sink.wait_for_text().await;
    let aborted = bus
        .engine
        .invoke(
            "provider::antigravity::abort",
            json!({ "request_id": "r-stubborn" }),
        )
        .await;
    assert_eq!(aborted, Ok(json!({ "aborted": true })));
    // agy ignores SIGTERM: the turn is still in the kill's grace period when the shutdown lands.
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(!running.is_finished());
    bus.provider.close().await;
    running.await.unwrap();
    assert_eq!(sink.last()["type"], "done");
    assert_eq!(sink.last()["message"]["stop_reason"], "aborted");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_router_abort_still_reaches_a_retry_once_the_attempt_it_replaced_ended() {
    // The router keeps resolution_key across attempts, so a retry can overlap the attempt it replaces.
    let bus = Bus::start(&fake_agy()).await;
    let (first, first_running) = hanging(&bus.provider, Some("r-retry")).await;
    let (second, second_running) = hanging(&bus.provider, Some("r-retry")).await;
    first.hang_up();
    first_running.await.unwrap();
    let aborted = bus
        .engine
        .invoke(
            "provider::antigravity::abort",
            json!({ "request_id": "r-retry" }),
        )
        .await;
    assert_eq!(aborted, Ok(json!({ "aborted": true })));
    second_running.await.unwrap();
    assert_eq!(second.last()["message"]["stop_reason"], "aborted");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_channel_stops_agy_without_waiting_for_the_next_ping() {
    let provider = offline_provider(&fake_agy());
    let (sink, running) = hanging(&provider, None).await;
    let written = sink.frames().len();
    sink.hang_up();
    // The keep-alive ping is 25s away: only the channel's closed flag can end the turn this soon.
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("agy is stopped once the channel is closed")
        .unwrap();
    // One failed write is noticed; nothing is written after it.
    assert_eq!(sink.frames().len(), written + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_local_only_call_is_refused_before_agy_is_looked_for() {
    let sink = Recorder::new();
    offline_provider("/nonexistent/agy")
        .stream_to(
            input(json!({ "messages": user_turn("x"), "local_only": true })),
            sink.clone(),
        )
        .await;
    let error = &sink.last()["error"];
    assert_eq!(error["error_kind"], "permanent");
    let message = error["error_message"].as_str().unwrap();
    assert!(message.starts_with("provider/not_local"), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_binary_is_a_permanent_error_that_says_how_to_install_agy_on_this_host() {
    let sink = Recorder::new();
    offline_provider("/nonexistent/agy")
        .stream_to(input(json!({ "messages": user_turn("x") })), sink.clone())
        .await;
    let error = &sink.last()["error"];
    assert_eq!(error["error_kind"], "permanent");
    let message = error["error_message"].as_str().unwrap();
    assert!(
        message.contains("not found (/nonexistent/agy)"),
        "{message}"
    );
    assert!(
        message.starts_with(&format!(
            "The Antigravity CLI is not installed on {} ",
            host()
        )),
        "{message}"
    );
    assert!(
        message.contains(&format!("`{INSTALL_COMMAND}`")),
        "{message}"
    );
    assert!(message.contains("Settings > Antigravity"), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_agy_fails_a_turn_as_auth_expired_with_the_sign_in_command_for_this_host() {
    let bin = fake_agy_signed_out();
    let sink = Recorder::new();
    offline_provider(&bin)
        .stream_to(input(json!({ "messages": user_turn("x") })), sink.clone())
        .await;
    let error = &sink.last()["error"];
    assert_eq!(error["error_kind"], "auth_expired");
    let message = error["error_message"].as_str().unwrap();
    let expected = format!(
        "The Antigravity CLI is not signed in on {}. Run `{bin} login`",
        host()
    );
    assert!(message.starts_with(&expected), "{message}");
    assert!(
        message.contains("Please sign in"),
        "agy's own text stays as the detail"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_signed_out_agy_is_to_be_updated_first() {
    let bin = script(&format!(
        "[ \"$1\" = --version ] && echo 1.5.22 && exit\nexec node '{}' \"$@\"",
        fake_agy_signed_out()
    ));
    let sink = Recorder::new();
    let provider = offline_provider(&bin);
    provider
        .stream_to(input(json!({ "messages": user_turn("x") })), sink.clone())
        .await;
    let command = format!("{bin} update && {bin} login");
    let message = sink.last()["error"]["error_message"].to_string();
    assert!(message.contains(&format!("Run `{command}`")), "{message}");
    let status = serde_json::to_value(provider.status().await).unwrap();
    assert_eq!(status["login"]["command"], command);
}

#[tokio::test(flavor = "multi_thread")]
async fn status_reports_the_host_binary_sign_in_models_and_registration() {
    let bin = fake_agy();
    let bus = Bus::start(&bin).await;
    bus.provider.refresh().await;
    let status = bus.status().await;
    assert_eq!(status["host"], host());
    assert_eq!(
        status["binary"],
        json!({ "path": bin, "source": "setting", "version": "9.9.9", "error": null })
    );
    assert_eq!(status["signed_in"], true);
    assert_eq!(status["models"]["count"], 3);
    assert_eq!(status["models"]["error"], Value::Null);
    assert_eq!(status["registered"], true);
    assert_eq!(status["last_turn_error"], Value::Null);
    assert_eq!(status["login"]["command"], format!("{bin} login"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_agy_still_registers_the_default_model_and_reads_as_signed_out() {
    let bin = fake_agy_signed_out();
    let bus = Bus::start(&bin).await;
    bus.provider.refresh().await;
    let models = bus.registrations().last().unwrap()["models"].clone();
    assert_eq!(models.as_array().unwrap().len(), 1);
    assert_eq!(models[0]["id"], "antigravity/default");
    let status = bus.status().await;
    assert_eq!(status["signed_in"], false);
    assert_eq!(status["models"]["error_kind"], "auth_expired");
    let error = status["models"]["error"].as_str().unwrap();
    assert!(error.contains("Please sign in"), "{error}");
    assert!(
        error.contains(&format!("not signed in on {}. Run `{bin} login`", host())),
        "{error}"
    );
    assert_eq!(status["models"]["count"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn status_with_a_missing_binary_reports_it_and_leaves_sign_in_unknown() {
    let bus = Bus::start("/nonexistent/agy").await;
    bus.provider.refresh().await;
    let status = bus.status().await;
    assert!(matches(
        r"not found \(/nonexistent/agy\)",
        &status["binary"]["error"]
    ));
    assert_eq!(status["binary"]["version"], Value::Null);
    assert_eq!(status["signed_in"], Value::Null);
    assert_eq!(status["models"]["error_kind"], "permanent");
    assert!(matches("not installed on", &status["models"]["error"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_is_judged_only_by_what_the_binary_now_set_did() {
    let bin = fake_agy();
    let bus = Bus::start(&bin).await;
    bus.provider.refresh().await; // listed: signed in
    // A turn on another, signed-out binary ends after that listing.
    *bus.bin.write().unwrap() = fake_agy_signed_out();
    bus.provider
        .stream_to(
            input(json!({ "messages": user_turn("x") })),
            Recorder::new(),
        )
        .await;
    assert_eq!(bus.status().await["signed_in"], false);
    *bus.bin.write().unwrap() = bin;
    let status = bus.status().await;
    assert_eq!(status["signed_in"], true, "{status:#}");
    assert_eq!(
        status["last_turn_error"]["kind"], "auth_expired",
        "the last turn error is still shown"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_agy_path_applies_on_refresh_models_with_no_restart() {
    let bus = Bus::start("/nonexistent/agy").await;
    bus.provider.refresh().await;
    let before = bus.registrations().len();
    let bin = fake_agy();
    *bus.bin.write().unwrap() = bin.clone();
    let refreshed = bus
        .engine
        .invoke("provider::antigravity::refresh_models", json!({}))
        .await;
    assert_eq!(refreshed, Ok(json!({ "count": 3 })));
    assert_eq!(bus.registrations().len(), before + 1);
    assert_eq!(bus.status().await["binary"]["path"], bin);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_turn_error_is_kept_until_a_turn_succeeds() {
    let provider = offline_provider(&fake_agy());
    let run = |text: &str| {
        provider.stream_to(
            input(json!({ "messages": user_turn(text) })),
            Recorder::new(),
        )
    };
    let last_turn_error = || async {
        serde_json::to_value(provider.status().await).unwrap()["last_turn_error"].clone()
    };
    run("SCENARIO:quota").await;
    let failed = last_turn_error().await;
    assert_eq!(failed["kind"], "rate_limited");
    assert!(matches("(?i)quota", &failed["message"]));
    run("x").await;
    assert_eq!(last_turn_error().await, Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_input_is_refused_as_a_permanent_bad_request() {
    // The Rust port refuses it on the bus (provider/invalid_request) instead of an error frame.
    let bus = Bus::start(&fake_agy()).await;
    let payload = json!({
        "writer_ref": { "channel_id": "ch", "access_key": "k", "direction": "write" },
        "model": "antigravity/default",
        "messages": "nope",
    });
    let refused = bus
        .engine
        .invoke("provider::antigravity::stream", payload)
        .await
        .unwrap_err();
    assert_eq!(refused["code"], "provider/invalid_request", "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_per_turn_workspace_is_removed_after_the_turn() {
    let sink = turn(json!({ "messages": user_turn("SCENARIO:echo") })).await;
    let cwd = report(&sink)["cwd"].as_str().unwrap().to_string();
    assert!(!std::path::Path::new(&cwd).exists(), "{cwd}");
}

#[tokio::test(flavor = "multi_thread")]
async fn images_reach_the_agent_as_acp_image_blocks_after_the_conversation() {
    let messages = json!([{
        "role": "user",
        "content": [
            { "type": "text", "text": "what is this?" },
            { "type": "image", "mime": "image/png", "data": "iVBO" },
        ],
        "timestamp": 1,
    }]);
    let report = report(&*turn(json!({ "messages": messages })).await);
    assert!(matches(
        r"\[user\]\nwhat is this\?\n\[image 1\]",
        &report["prompt"]
    ));
    assert_eq!(
        report["extraBlocks"],
        json!([{ "type": "text", "text": "[image 1]" }, { "type": "image", "mimeType": "image/png", "data": "iVBO" }])
    );
}
