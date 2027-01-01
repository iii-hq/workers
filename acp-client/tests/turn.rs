#![cfg(feature = "test-fixtures")]
//! `acp-<key>::harness::turn` against the fake ACP agent: the first message,
//! the options it applies, what the prompt carries, and how each failure
//! ends the turn.

mod support;

use acp_client::handoff::{Omitted, range_hint};
use acp_client::probe::initialize_params;
use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use acp_client::turn::{iii_cli_note, iii_cli_note_before_context, iii_cli_system_prompt};
use serde_json::{Value, json};
use support::{HANG, Started, boot, boot_with, eventually, fast_run, path_folder, raw_question};

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn thought(text: &str) -> Value {
    json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}})
}

fn usage(used: u64, size: u64) -> Value {
    json!({"sessionUpdate": "usage_update", "used": used, "size": size})
}

fn says(text: &str) -> Value {
    json!({"prompts": [{"updates": [msg(text)]}]})
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|f| f["method"] == method)
        .map(|f| f["params"].clone())
        .collect()
}

async fn state(s: &Started) -> Value {
    let described = s.host.invoke("acp-fake::harness::describe", json!({}));
    described.await.unwrap()["state"].clone()
}

fn reason(report: &Value) -> &str {
    report["reason"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn the_first_message_streams_thinking_text_a_tool_call_and_reports_completed() {
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "kind": "execute", "title": "Run ls", "rawInput": {"command": "ls"}, "status": "pending"});
    let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "a.txt"}}]});
    let updates = [
        thought("Thinking"),
        msg("Hel"),
        msg("lo"),
        call,
        done,
        msg("Done"),
        usage(1200, 200000),
    ];
    let script = json!({"prompts": [{"updates": updates, "stop_reason": "end_turn"}]});
    let s = boot(script, json!({}), fast_run()).await;

    assert_eq!(
        s.turn("s1", "t1", json!({})).await.unwrap(),
        json!({"accepted": true})
    );
    let completed = s.completed("s1", "t1").await;
    assert_eq!(
        completed,
        json!({"session_id": "s1", "turn_id": "t1", "kind": "completed", "status": "completed",
               "context": {"used": 1200, "size": 200000}})
    );

    assert_eq!(logged(&s, "initialize"), [initialize_params()]);
    let folder = s.folder.path().to_str().unwrap();
    assert_eq!(
        logged(&s, "session/new"),
        [json!({"cwd": folder, "mcpServers": []})]
    );
    assert_eq!(
        logged(&s, "session/prompt"),
        [json!({"sessionId": "fake-1", "prompt": [{"type": "text", "text": "hi"}]})]
    );

    let entries = s.host.transcript("s1");
    let ids: Vec<&str> = entries.iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["e_t1_1_assistant", "e_t1_c1", "e_t1_2_assistant"]);
    let first = &entries[0]["message"];
    assert_eq!(
        first["content"],
        json!([
            {"type": "thinking", "text": "Thinking"},
            {"type": "text", "text": "Hello"},
            {"type": "function_call", "id": "c1", "function_id": "agent::execute",
             "arguments": {"title": "Run ls", "kind": "execute", "input": {"command": "ls"}}},
        ])
    );
    assert_eq!(first["stop_reason"], "function_call");
    assert_eq!(first["agent"], "acp-fake");
    assert_eq!(first["provider"], "acp-fake");
    assert_eq!(first["model"], "fake-smart");
    let result = &entries[1]["message"];
    assert_eq!(result["role"], "function_result");
    assert_eq!(
        result["content"],
        json!([{"type": "text", "text": "a.txt"}])
    );
    let last = &entries[2]["message"];
    assert_eq!(last["content"], json!([{"type": "text", "text": "Done"}]));
    assert_eq!(last["stop_reason"], "end");

    eventually("the session row is cleared", || async {
        let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap_or_default();
        row["acp_session_id"] == "fake-1"
            && row.get("turn_id").is_none()
            && row.get("report").is_none()
    })
    .await;
}

#[tokio::test]
async fn a_shell_command_that_reports_its_output_only_in_meta_shows_it() {
    // pi-acp's live frames for one `ls`: a terminal item, then the output and
    // the exit only in `_meta`.
    let info = json!({"terminal_info": {"terminal_id": "b1", "cwd": "/work"}});
    let output = json!({"terminal_output": {"terminal_id": "b1", "data": "a.txt\n"}});
    let exit = json!({"terminal_exit": {"terminal_id": "b1", "exit_code": 0, "signal": null}});
    let update = |status: &str, meta: Value| json!({"sessionUpdate": "tool_call_update", "toolCallId": "b1", "status": status, "_meta": meta});
    let updates = [
        json!({"sessionUpdate": "tool_call", "toolCallId": "b1", "title": "bash", "kind": "execute",
               "status": "pending", "content": [{"type": "terminal", "terminalId": "b1"}], "_meta": info}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "b1", "title": "ls", "kind": "execute",
               "status": "in_progress", "locations": []}),
        update("in_progress", json!({})),
        update("in_progress", output),
        update("completed", exit),
        msg("Done"),
    ];
    let script = json!({"prompts": [{"updates": updates, "stop_reason": "end_turn"}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;

    let entries = s.host.transcript("s1");
    let ids: Vec<&str> = entries.iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["e_t1_1_assistant", "e_t1_b1", "e_t1_2_assistant"]);
    assert_eq!(
        entries[0]["message"]["content"][0]["arguments"],
        json!({"title": "ls", "kind": "execute", "locations": [], "progress": "a.txt\n"})
    );
    assert_eq!(
        entries[1]["message"]["content"],
        json!([{"type": "text", "text": "a.txt\n"}])
    );
}

#[tokio::test]
async fn usage_is_reported_as_progress() {
    // The delay lets the progress report go out while the prompt still runs.
    let script = json!({"prompts": [{"delay_ms": 50, "updates": [usage(10, 1000), msg("ok")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let kinds: Vec<Value> = s
        .host
        .reports("s1")
        .iter()
        .map(|r| r["kind"].clone())
        .collect();
    assert_eq!(kinds, ["progress", "completed"]);
    assert_eq!(
        s.host.reports("s1")[0],
        json!({"session_id": "s1", "turn_id": "t1", "kind": "progress", "context": {"used": 10, "size": 1000}})
    );
}

fn commands(names: &[&str]) -> Value {
    let list: Vec<Value> = names
        .iter()
        .map(|n| json!({"name": n, "description": n.to_uppercase()}))
        .collect();
    json!({"sessionUpdate": "available_commands_update", "availableCommands": list})
}

async fn command_names(s: &Started) -> Value {
    let answer = s.host.invoke("acp-fake::harness::commands", json!({}));
    let answer = answer.await.unwrap();
    answer["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].clone())
        .collect()
}

#[tokio::test]
async fn the_slash_commands_follow_the_agents_updates_in_a_turn_and_between_turns() {
    let script = json!({"prompts": [
        {"updates": [commands(&["review"]), msg("ok")], "later_delay_ms": 300, "later": [commands(&["review", "init"])]},
    ]});
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(command_names(&s).await, json!([]));
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert_eq!(command_names(&s).await, json!(["review"]));
    eventually("the update between turns is cached", || async {
        command_names(&s).await == json!(["review", "init"])
    })
    .await;
}

#[tokio::test]
async fn the_prompt_lists_attached_files_after_the_text_and_takes_images_when_the_agent_does() {
    // A PNG signature, as standard base64.
    let png = "iVBORw0KGgo=";
    let file = json!({"type": "file", "attachment_id": "a1", "name": "n.txt", "mime": "text/plain", "size": 3});
    let mixed = json!({"message": {"role": "user", "timestamp": 0, "content": [
        {"type": "text", "text": "look"},
        file,
        {"type": "image", "mime": "image/png", "data": png},
    ]}});
    let text = json!({"type": "text", "text": "look"});
    let image = json!({"type": "image", "mimeType": "image/png", "data": png});
    let fetched = json!({"attachment": {"attachment_id": "a1", "name": "n.txt", "mime": "text/plain", "size": 3}, "data": "YWJj"});

    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.host.answer("session::get-attachment", fetched.clone());
    s.turn("s1", "t1", mixed.clone()).await.unwrap();
    s.completed("s1", "t1").await;
    let only_file = json!({"message": {"role": "user", "timestamp": 0, "content": [file]}});
    s.turn("s1", "t2", only_file).await.unwrap();
    s.completed("s1", "t2").await;
    let prompts: Vec<Value> = logged(&s, "session/prompt")
        .iter()
        .map(|p| p["prompt"].clone())
        .collect();
    let paths = |listing: &Value| -> Vec<std::path::PathBuf> {
        let listing = listing["text"].as_str().unwrap();
        let lines = listing.strip_prefix("Attached files:\n").unwrap();
        lines.lines().map(std::path::PathBuf::from).collect()
    };
    let [first_text, listing, first_image] = prompts[0].as_array().unwrap().as_slice() else {
        panic!("{}", prompts[0]);
    };
    assert_eq!((first_text, first_image), (&text, &image));
    let written = paths(listing);
    assert_eq!(written.len(), 2, "{listing}");
    assert_eq!(written[0].file_name().unwrap(), "n.txt");
    assert_eq!(written[1].file_name().unwrap(), "image-1.png");
    assert_eq!(std::fs::read(&written[0]).unwrap(), b"abc");
    assert_eq!(std::fs::read(&written[1]).unwrap(), b"\x89PNG\r\n\x1a\n");
    assert!(written[0].starts_with(s.uploads.path().join("iii/acp/uploads")));
    let [only] = prompts[1].as_array().unwrap().as_slice() else {
        panic!("{}", prompts[1]);
    };
    assert_eq!(paths(only)[0].file_name().unwrap(), "n.txt");
    assert_ne!(
        paths(only)[0].parent(),
        written[0].parent(),
        "a folder per turn"
    );

    // An agent that does not take images gets the picture's path alone.
    let no_images = json!({"answers": {"initialize": {"result": {"protocolVersion": 1, "agentCapabilities": {}}}}});
    let s = boot(no_images, json!({}), fast_run()).await;
    s.host.answer("session::get-attachment", fetched);
    s.turn("s1", "t1", mixed).await.unwrap();
    s.completed("s1", "t1").await;
    let prompt = logged(&s, "session/prompt")[0]["prompt"].clone();
    let [first_text, listing] = prompt.as_array().unwrap().as_slice() else {
        panic!("{prompt}");
    };
    assert_eq!(first_text, &text);
    assert_eq!(paths(listing)[1].file_name().unwrap(), "image-1.png");
}

#[tokio::test]
async fn model_effort_and_mode_are_applied_only_when_they_differ() {
    let s = boot(says("ok"), json!({"mode": "auto"}), fast_run()).await;
    let options = json!({"model": "fake-fast", "thinking_level": "medium"});
    s.turn("s1", "t1", options).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [
            json!({"sessionId": "fake-1", "configId": "model", "value": "fake-fast"}),
            json!({"sessionId": "fake-1", "configId": "mode", "value": "auto"}),
        ]
    );
    let methods = s.methods();
    let set = methods
        .iter()
        .position(|m| m == "session/set_config_option")
        .unwrap();
    let prompt = methods.iter().position(|m| m == "session/prompt").unwrap();
    assert!(set < prompt, "{methods:?}");
    assert_eq!(s.host.transcript("s1")[0]["message"]["model"], "fake-fast");
}

#[tokio::test]
async fn legacy_models_and_modes_use_set_model_and_set_mode() {
    let session = json!({
        "sessionId": "leg-1",
        "models": {"availableModels": [{"modelId": "m1", "name": "One"}, {"modelId": "m2", "name": "Two"}], "currentModelId": "m1"},
        "modes": {"availableModes": [{"id": "default", "name": "Default"}, {"id": "auto", "name": "Auto"}], "currentModeId": "default"},
    });
    let script = json!({"answers": {"session/new": {"result": session}}, "prompts": [{"updates": [msg("ok")]}]});
    let s = boot(script, json!({"mode": "auto"}), fast_run()).await;
    s.turn("s1", "t1", json!({"model": "m2"})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        logged(&s, "session/set_model"),
        [json!({"sessionId": "leg-1", "modelId": "m2"})]
    );
    assert_eq!(
        logged(&s, "session/set_mode"),
        [json!({"sessionId": "leg-1", "modeId": "auto"})]
    );
    assert!(logged(&s, "session/set_config_option").is_empty());
    assert_eq!(s.host.transcript("s1")[0]["message"]["model"], "m2");
}

fn select(id: &str, current: &str, values: &[&str]) -> Value {
    let options: Vec<Value> = values
        .iter()
        .map(|v| json!({"value": v, "name": v}))
        .collect();
    json!({"id": id, "name": id, "category": id, "type": "select", "currentValue": current, "options": options})
}

fn set_config_answers(options: Value) -> Value {
    json!({
        "answers": {"session/set_config_option": {"result": {"configOptions": options}}},
        "prompts": [{"updates": [msg("ok")]}],
    })
}

#[tokio::test]
async fn the_option_answer_is_kept_before_the_next_option() {
    let options = json!([
        select("model", "fake-fast", &["fake-fast", "fake-smart"]),
        select("thought_level", "medium", &["low", "medium", "high", "max"]),
        select("mode", "default", &["default", "auto"]),
    ]);
    let s = boot(set_config_answers(options), json!({}), fast_run()).await;
    let turn = json!({"model": "fake-fast", "thinking_level": "max"});
    s.turn("s1", "t1", turn).await.unwrap();
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "completed", "{completed}");
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [
            json!({"sessionId": "fake-1", "configId": "model", "value": "fake-fast"}),
            json!({"sessionId": "fake-1", "configId": "thought_level", "value": "max"}),
        ]
    );
    assert_eq!(s.host.transcript("s1")[0]["message"]["model"], "fake-fast");
    let effort = s.manager.cache("fake").await.unwrap().effort().unwrap();
    assert!(effort.values.iter().any(|(v, _)| v == "max"), "{effort:?}");
    // The fake answers the effort call with the same list, effort still
    // `medium`: the cache holds what the agent's last answer says.
    assert_eq!(effort.current.as_deref(), Some("medium"));
}

#[tokio::test]
async fn a_thinking_select_is_the_effort_only_with_effort_levels() {
    for (values, set) in [
        (&["auto", "on", "off"][..], false),
        (&["off", "low", "high"], true),
    ] {
        let session = json!({"sessionId": "fake-1", "configOptions": [
            select("model", "fake-smart", &["fake-fast", "fake-smart"]),
            select("thinking", values[0], values),
        ]});
        let script = json!({"answers": {"session/new": {"result": session}},
            "prompts": [{"updates": [msg("ok")]}]});
        let s = boot(script, json!({}), fast_run()).await;
        s.turn("s1", "t1", json!({"thinking_level": "high"}))
            .await
            .unwrap();
        let completed = s.completed("s1", "t1").await;
        assert_eq!(completed["status"], "completed", "{values:?} {completed}");
        let expected: Vec<Value> = set
            .then(|| json!({"sessionId": "fake-1", "configId": "thinking", "value": "high"}))
            .into_iter()
            .collect();
        assert_eq!(
            logged(&s, "session/set_config_option"),
            expected,
            "{values:?}"
        );
    }
}

#[tokio::test]
async fn a_value_the_agent_answers_otherwise_is_asked_again_next_turn() {
    let options = json!([
        select("model", "fake-smart", &["fake-fast", "fake-smart"]),
        select("thought_level", "medium", &["low", "medium", "high", "max"]),
        select("mode", "default", &["default", "auto"]),
    ]);
    let s = boot(set_config_answers(options), json!({}), fast_run()).await;
    let turn = json!({"model": "fake-fast", "thinking_level": "max"});
    s.turn("s1", "t1", turn).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    // The transcript shows what the agent says it runs, not what was asked.
    assert_eq!(s.host.transcript("s1")[0]["message"]["model"], "fake-smart");
    // The same process: only the effort differs from the agent's answer.
    let turn = json!({"model": "fake-smart", "thinking_level": "max"});
    s.turn("s1", "t2", turn).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    let model = json!({"sessionId": "fake-1", "configId": "model", "value": "fake-fast"});
    let effort = json!({"sessionId": "fake-1", "configId": "thought_level", "value": "max"});
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [model, effort.clone(), effort]
    );
}

#[tokio::test]
async fn an_empty_option_answer_records_the_requested_value() {
    let s = boot(set_config_answers(json!([])), json!({}), fast_run()).await;
    let turn = json!({"model": "fake-fast", "thinking_level": "high"});
    s.turn("s1", "t1", turn).await.unwrap();
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "completed", "{completed}");
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [
            json!({"sessionId": "fake-1", "configId": "model", "value": "fake-fast"}),
            json!({"sessionId": "fake-1", "configId": "thought_level", "value": "high"}),
        ]
    );
    assert_eq!(s.host.transcript("s1")[0]["message"]["model"], "fake-fast");
}

#[tokio::test]
async fn a_set_model_answer_with_options_counts_too() {
    let session = json!({
        "sessionId": "leg-1",
        "models": {"availableModels": [{"modelId": "m1", "name": "One"}, {"modelId": "m2", "name": "Two"}], "currentModelId": "m1"},
        "modes": {"availableModes": [{"id": "default", "name": "Default"}, {"id": "auto", "name": "Auto"}], "currentModeId": "default"},
    });
    let options = json!([
        select("model", "m2", &["m1", "m2"]),
        select("thought_level", "medium", &["low", "medium", "high"]),
    ]);
    let script = json!({
        "answers": {
            "session/new": {"result": session},
            "session/set_model": {"result": {"configOptions": options}},
        },
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    let turn = json!({"model": "m2", "thinking_level": "high"});
    s.turn("s1", "t1", turn).await.unwrap();
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "completed", "{completed}");
    assert_eq!(
        logged(&s, "session/set_model"),
        [json!({"sessionId": "leg-1", "modelId": "m2"})]
    );
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [json!({"sessionId": "leg-1", "configId": "thought_level", "value": "high"})]
    );
}

#[tokio::test]
async fn a_mode_the_agent_does_not_offer_fails_the_turn() {
    let s = boot(says("ok"), json!({"mode": "yolo"}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert!(
        reason(&completed).contains("no mode \"yolo\""),
        "{completed}"
    );
    assert!(reason(&completed).contains("default, auto"), "{completed}");
    assert!(!s.methods().contains(&"session/prompt".to_string()));
}

#[tokio::test]
async fn a_turn_with_no_folder_fails() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({"cwd": null})).await.unwrap();
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert!(reason(&completed).contains("no folder"), "{completed}");
    let entries = s.host.transcript("s1");
    assert_eq!(entries[0]["message"]["stop_reason"], "error");
    assert_eq!(
        entries[0]["message"]["content"][0]["text"],
        reason(&completed)
    );
}

#[tokio::test]
async fn a_folder_that_no_longer_exists_fails_naming_it() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let gone = tempfile::tempdir().unwrap();
    let path = gone.path().to_str().unwrap().to_string();
    drop(gone);
    s.turn("s1", "t1", json!({"cwd": path})).await.unwrap();
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert!(reason(&completed).contains(&path), "{completed}");
    assert!(
        !reason(&completed).contains("was not found on the worker's PATH"),
        "{completed}"
    );
    assert!(!s.methods().contains(&"initialize".to_string()));
    assert_eq!(state(&s).await, "ready");
}

#[tokio::test]
async fn not_signed_in_fails_with_the_agents_sign_in_text_until_it_works() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    assert_eq!(state(&s).await, "ready");
    let auth = json!({"code": -32000, "message": "Authentication required"});
    s.agent
        .rewrite(json!({"answers": {"session/new": {"error": auth}}}));
    s.turn("s1", "t1", json!({})).await.unwrap();
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(completed["error_kind"], "auth_required");
    let entry = &s.host.transcript("s1")[0]["message"];
    assert_eq!(
        entry["content"],
        json!([{"type": "text", "text": "Sign in from this harness's settings (Run `fake login` in the terminal)"}])
    );
    assert_eq!(entry["stop_reason"], "error");
    assert_eq!(state(&s).await, "sign_in");

    s.agent.rewrite(says("ok"));
    s.turn("s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert_eq!(state(&s).await, "ready");
}

#[tokio::test]
async fn a_sign_in_failure_names_the_agents_terminal_command() {
    let script = json!({"answers": {
        "initialize": {"result": {
            "protocolVersion": 1,
            "agentCapabilities": {"sessionCapabilities": {"close": {}}},
            "authMethods": [{"id": "login", "name": "Log in", "type": "terminal", "args": ["--cli", "login"]}],
        }},
        "session/new": {"error": {"code": -32000, "message": "Authentication required"}},
    }});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["error_kind"], "auth_required");
    let described = s.host.invoke("acp-fake::harness::describe", json!({}));
    let detail = described.await.unwrap()["detail"].clone();
    let entry = s.host.transcript("s1")[0]["message"].clone();
    let run = if cfg!(unix) {
        "Sign in from this harness's settings, or run `"
    } else {
        "Run `"
    };
    for text in [&entry["content"][0]["text"], &detail] {
        let text = text.as_str().unwrap_or_default();
        assert!(text.starts_with(run), "text: {text}");
        assert!(
            text.ends_with(" --cli login` in a terminal"),
            "text: {text}"
        );
    }
}

#[tokio::test]
async fn a_missing_command_fails_with_install_text() {
    let s = boot(
        json!({}),
        json!({"command": "/nonexistent/acp-agent"}),
        fast_run(),
    )
    .await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(
        reason(&completed),
        "`/nonexistent/acp-agent` was not found on the worker's PATH."
    );
    assert!(completed.get("error_kind").is_none());
}

#[tokio::test]
async fn turn_tolerates_underscore_keys_and_checks_the_harness() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let accepted = s.turn("s1", "t1", json!({"_caller_worker_id": "w"})).await;
    assert_eq!(accepted.unwrap(), json!({"accepted": true}));
    s.completed("s1", "t1").await;
    let wrong = s.turn("s2", "t1", json!({"harness": "acp-other"})).await;
    assert!(wrong.is_err());
    assert!(s.host.state_value(SESSION_SCOPE, "s2").is_none());
}

#[tokio::test]
async fn a_question_before_the_session_opens_is_cancelled_with_no_card() {
    let script = json!({
        "before": {"session/new": [raw_question("e0", None)]},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let answer = s.log().into_iter().find(|f| f["id"] == "e0");
    let answer = answer.expect("the question was answered");
    assert_eq!(answer["result"], json!({"action": "cancel"}));
    let calls = s.host.calls();
    assert!(!calls.iter().any(|(id, _)| id == "harness::ask::open"));
}

const EMPTY: &str = "e_t1_empty";

fn has_entry(s: &Started, id: &str) -> bool {
    s.host.transcript("s1").iter().any(|e| e["id"] == id)
}

// Prevents: an agent that refuses quietly (an end_turn with nothing said)
// looking like a turn that succeeded with an empty reply.
#[tokio::test]
async fn a_turn_that_ends_with_nothing_written_gets_a_notice_and_completes() {
    let script = json!({"prompts": [{"updates": [usage(0, 1000)], "stop_reason": "end_turn"}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let entries = s.host.transcript("s1");
    let notice = entries.iter().find(|e| e["id"] == EMPTY);
    let notice = notice.unwrap_or_else(|| panic!("no empty-turn notice: {entries:?}"));
    assert_eq!(notice["custom"]["custom_type"], "notice");
    assert_eq!(
        notice["custom"]["data"]["message"],
        "The agent ended the turn without writing anything. Its own log may say why."
    );
}

#[tokio::test]
async fn a_turn_that_wrote_something_or_did_not_end_normally_gets_no_empty_notice() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(!has_entry(&s, EMPTY));

    let script = json!({"prompts": [{"updates": [], "stop_reason": "cancelled"}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(!has_entry(&s, EMPTY));

    let error = json!({"code": -32603, "message": "boom"});
    let script = json!({"prompts": [{"error": error}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "failed");
    assert!(!has_entry(&s, EMPTY));
}

const ENGINE: &str = "ws://127.0.0.1:49999";

fn hi() -> Value {
    json!({"type": "text", "text": "hi"})
}

fn note() -> Value {
    json!({"type": "text", "text": iii_cli_note(fast_run().turn_idle.unwrap(), None)})
}

fn prompts(s: &Started) -> Vec<Value> {
    logged(s, "session/prompt")
        .into_iter()
        .map(|p| p["prompt"].clone())
        .collect()
}

/// The fake agent with only `path` on its PATH, `top` in the configuration,
/// on a worker that connected to `engine`.
async fn boot_iii(path: &tempfile::TempDir, top: Value, engine: Option<&str>) -> Started {
    let entry = json!({"env": {"PATH": path.path()}});
    boot_with(says("ok"), entry, top, fast_run(), engine).await
}

/// The `III_URL` of the agent's `n`-th process; the probe's is the first.
fn iii_url(s: &Started, n: usize) -> Value {
    let envs = s.agent.envs();
    assert!(envs.len() > n, "{} processes started", envs.len());
    envs[n]["III_URL"].clone()
}

#[tokio::test]
async fn the_first_prompt_of_a_new_session_carries_the_iii_note() {
    let path = path_folder(true);
    let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(prompts(&s), [json!([note(), hi()])]);
    // An `iii observe` stays under the turn's 10 s quiet limit.
    let bound =
        "This turn ends when you send nothing for 10000 ms, so keep `--timeout-ms` at most 5000";
    assert!(prompts(&s)[0][0]["text"].as_str().unwrap().contains(bound));
    let note = iii_cli_note(fast_run().turn_idle.unwrap(), None);
    assert!(note.starts_with("[Note from iii, the workspace"));
    let sandbox = "this workspace's engine.\nIt connects to the engine over the local network: if your shell runs in a sandbox, run `iii` with network access.\n- Call a function";
    assert!(note.contains(sandbox), "{note}");
    // The agent is told how to add, remove and restart a worker, that the
    // first two finish in the background, and how to wait for a call.
    for call in [
        "iii call compose::add worker=<name>",
        "iii call compose::remove worker=<name>",
        "iii call compose::restart container=<name>",
        "iii call compose::operation operation_id=<id>",
        "iii observe <function::id> --once --timeout-ms <ms>",
        "If your `iii` has no `observe` command, poll with a pause instead.",
        "call `harness::spawn` with `task`, `model`, `parent_session_id` set to `$III_SESSION_ID` and `display` `{\"name\": \"<two or three words>\"}`",
        "`function_id` `session::on-status-changed` and `filters` `{\"input.session_id\": {\"$eq\": \"<that session>\"}, \"input.previous_status\": {\"$eq\": \"working\"}, \"input.status\": {\"$in\": [\"done\", \"error\"]}}`",
        "when its `report` is `all`",
        "observe it as below now",
        "and `observing` is false; otherwise observe the same way again",
        "iii call harness::status session_id=<that session> verbose=true",
        "a failed turn's reason is in `result_error` and `failure`",
        "use it and remove the observer as below",
        "`iii call harness::unobserve session_id=$III_SESSION_ID id=<its observer_id>`",
    ] {
        assert!(note.contains(call), "{call} is missing from the note");
    }
    // The probe's process and the turn's get the same address.
    assert_eq!(iii_url(&s, 0), ENGINE);
    assert_eq!(iii_url(&s, 1), ENGINE);
    // Only the turn's process serves a session.
    let envs = s.agent.envs();
    assert_eq!(envs[0].get("III_SESSION_ID"), None);
    assert_eq!(envs[0].get("III_HARNESS_ID"), None);
    assert_eq!(envs[1]["III_SESSION_ID"], "s1");
    assert_eq!(envs[1]["III_HARNESS_ID"], "acp-fake");
    let transcript = serde_json::to_string(&s.host.transcript("s1")).unwrap();
    assert!(!transcript.contains("Note from iii"), "{transcript}");
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap_or_default();
    assert!(!row.to_string().contains("Note from iii"), "{row}");
}

/// What `iii call` sends of itself in the agent's `n`-th process.
fn call_defaults(s: &Started, n: usize) -> Value {
    let envs = s.agent.envs();
    let said = envs[n]["III_CALL_DEFAULTS"].as_str().unwrap();
    serde_json::from_str(said).unwrap()
}

fn functions() -> Value {
    let takes = |id: &str| json!({"function_id": id, "namespace": "default", "metadata": {"caller_session_field": "session_id"}});
    json!({"functions": [
        takes("board::ticket::move"), takes("harness::stop"), takes("session::delete"),
        {"function_id": "board::ticket::get", "namespace": "default", "metadata": {}},
    ]})
}

// Prevents: an agent whose tickets no conversation wrote, for it forgot to
// say its own; and a function that speaks of any conversation given this one.
#[tokio::test]
async fn the_functions_that_take_the_callers_conversation_are_given_it() {
    let path = path_folder(true);
    let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
    s.host.answer("engine::functions::list", functions());
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let own = json!({"default": {"board::ticket::move": {"session_id": "s1"}}});
    assert_eq!(call_defaults(&s, 1), own);
    // The probe's process serves none.
    assert_eq!(s.agent.envs()[0].get("III_CALL_DEFAULTS"), None);
}

#[tokio::test]
async fn the_entrys_own_defaults_stay_and_a_late_engine_holds_no_turn_up() {
    let mine = |whose: &str| json!({"default": {"board::ticket::move": {"session_id": whose, "board": "shop"}, "x::y": {"z": 1}}});
    let path = path_folder(true);
    let entry =
        json!({"env": {"PATH": path.path(), "III_CALL_DEFAULTS": mine("another").to_string()}});
    let s = boot_with(says("ok"), entry, json!({}), fast_run(), Some(ENGINE)).await;
    s.host.answer("engine::functions::list", functions());
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    // An entry serves every conversation: it can't say which one this is.
    assert_eq!(call_defaults(&s, 1), mine("s1"));

    // One that wants none says so.
    let entry = json!({"env": {"PATH": path.path(), "III_CALL_DEFAULTS": ""}});
    let s = boot_with(says("ok"), entry, json!({}), fast_run(), Some(ENGINE)).await;
    s.host.answer("engine::functions::list", functions());
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(s.agent.envs()[1]["III_CALL_DEFAULTS"], "");

    let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
    s.host
        .answer_with("engine::functions::list", |_| Err(HANG.into()));
    let before = std::time::Instant::now();
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(
        before.elapsed() < std::time::Duration::from_secs(8),
        "{:?}",
        before.elapsed()
    );
    assert_eq!(s.agent.envs()[1].get("III_CALL_DEFAULTS"), None);
}

/// Whether the fake agent says it takes a client's instructions.
async fn takes_instructions(s: &Started) -> Value {
    let described = s.host.invoke("acp-fake::harness::describe", json!({}));
    described.await.unwrap()["capabilities"]["instructions"].clone()
}

// Prevents: a conversation whose agent never learns what its client says of
// it, or a client told so by an agent that gets no note.
#[tokio::test]
async fn a_clients_instructions_end_the_note() {
    let path = path_folder(true);
    let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
    assert_eq!(takes_instructions(&s).await, true);
    let told = json!({"instructions": "You run the shop's Home."});
    s.turn("s1", "t1", told.clone()).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let first = prompts(&s)[0].clone();
    let note = first[0]["text"].as_str().unwrap();
    let end = "a space as %20.\n\nYou run the shop's Home.\nThe person's message follows.";
    assert!(note.ends_with(end), "{note}");
    assert_eq!(first[1], hi());
    // Once per agent session, as the note.
    s.turn("s1", "t2", told.clone()).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(prompts(&s)[1], json!([hi()]));

    for (on_path, top) in [(true, json!({"iii_cli": false})), (false, json!({}))] {
        let path = path_folder(on_path);
        let s = boot_iii(&path, top, Some(ENGINE)).await;
        assert_eq!(takes_instructions(&s).await, false);
        s.turn("s1", "t1", told.clone()).await.unwrap();
        s.completed("s1", "t1").await;
        assert_eq!(prompts(&s), [json!([hi()])]);
    }
}

// Prevents: the person's words under a record of what was said, which the
// agent would name its session after and take for theirs.
#[tokio::test]
async fn what_was_said_aloud_is_a_block_after_the_persons_message() {
    let path = path_folder(true);
    let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
    let record = "[Said aloud here since the last message you got.]\nSaid aloud: Hi there";
    let told = json!({ "said": record });
    s.turn("s1", "t1", told).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    let said = json!({"type": "text", "text": record});
    let prompts = prompts(&s);
    assert_eq!(prompts[0].as_array().unwrap()[1..], [hi(), said]);
    assert_eq!(prompts[1], json!([hi()]));
    let transcript = serde_json::to_string(&s.host.transcript("s1")).unwrap();
    assert!(!transcript.contains("Said aloud"), "{transcript}");
}

/// The file rule is for every reply, so it follows the sentence that limits
/// the rest to iii. Its link is the form the console opens
/// (`parseMarkdownFileLink`).
fn iii_and_file_rules() -> String {
    let iii =
        "Use these only when the person's request is about iii or needs one of its functions.";
    let files = "In every reply, link each file you name by its absolute path, with the line if you know it, so the person can open it: [retry.ts:47](/abs/path/retry.ts:47), a range as :47-51, a space as %20.";
    format!("{iii}\n{files}")
}

#[test]
fn the_note_says_how_to_link_a_chat() {
    let idle = fast_run().turn_idle.unwrap();
    let rule = r#"@session(id="<its iii session id>"), never by a bare or guessed id"#;
    assert!(iii_cli_note(idle, None).contains(rule));
    let system = iii_cli_system_prompt(idle, None);
    let text = system["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(rule), "{text}");
}

#[test]
fn the_note_says_how_to_write_to_another_agent() {
    let note = iii_cli_note(fast_run().turn_idle.unwrap(), None);
    assert!(
        note.contains(r#"iii call harness::tell --json '{"to": "#),
        "{note}"
    );
}

#[test]
fn the_note_before_the_context_says_what_follows() {
    let idle = fast_run().turn_idle.unwrap();
    let plain = iii_cli_note(idle, None);
    let before = iii_cli_note_before_context(idle, None, None);
    let rules = iii_and_file_rules();
    assert!(
        plain.ends_with(&format!("\n{rules}\nThe person's message follows.")),
        "{plain}"
    );
    let tail = format!(
        "{rules}\nThe earlier part of this conversation follows, then the person's message."
    );
    assert!(before.ends_with(&tail), "{before}");
    assert_eq!(
        plain.rsplit_once('\n').unwrap().0,
        before.rsplit_once('\n').unwrap().0
    );
    let omitted = Omitted {
        count: 7,
        from_entry_id: "e_a".into(),
        to_entry_id: "e_b".into(),
    };
    let hinted = iii_cli_note_before_context(idle, Some(&omitted), None);
    assert!(
        hinted.ends_with(&format!("{}\n{tail}", range_hint(&omitted))),
        "{hinted}"
    );
}

#[tokio::test]
async fn no_note_without_an_engine_url() {
    let path = path_folder(true);
    let s = boot_iii(&path, json!({}), None).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert_eq!(prompts(&s), [json!([hi()])]);
    assert_eq!(iii_url(&s, 1), Value::Null);
}

#[tokio::test]
async fn no_note_when_iii_cli_is_off() {
    let path = path_folder(true);
    let s = boot_iii(&path, json!({"iii_cli": false}), Some(ENGINE)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert_eq!(prompts(&s), [json!([hi()])]);
    assert_eq!(iii_url(&s, 0), Value::Null);
    assert_eq!(iii_url(&s, 1), Value::Null);
}

#[tokio::test]
async fn no_note_when_iii_is_not_on_the_agents_path() {
    let path = path_folder(false);
    let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(prompts(&s), [json!([hi()])]);
    assert_eq!(iii_url(&s, 1), ENGINE);
}

#[tokio::test]
async fn the_second_turn_of_the_same_process_carries_no_note() {
    let path = path_folder(true);
    let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(prompts(&s), [json!([note(), hi()]), json!([hi()])]);
    assert_eq!(
        s.agent.envs().len(),
        2,
        "the probe's process and one turn's"
    );
}

fn says_text(text: &str) -> Value {
    json!({"message": {"role": "user", "timestamp": 0, "content": [{"type": "text", "text": text}]}})
}

#[tokio::test]
async fn a_first_message_that_starts_with_a_slash_keeps_the_note_for_the_next_prompt() {
    let path = path_folder(true);
    let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
    s.turn("s1", "t1", says_text("/review")).await.unwrap();
    s.completed("s1", "t1").await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(
        prompts(&s),
        [
            json!([{"type": "text", "text": "/review"}]),
            json!([note(), hi()])
        ]
    );
}

#[tokio::test]
async fn a_slash_command_after_an_image_keeps_the_note() {
    let path = path_folder(true);
    let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
    let message = json!({"message": {"role": "user", "timestamp": 0, "content": [
        {"type": "image", "mime": "image/png", "data": "iVBOR"},
        {"type": "text", "text": "/review"},
    ]}});
    s.turn("s1", "t1", message).await.unwrap();
    s.completed("s1", "t1").await;
    // The text comes first, so it is still a slash command; "iVBOR" is not
    // whole base64, so the picture could not be written for the agent.
    let image = json!({"type": "image", "mimeType": "image/png", "data": "iVBOR"});
    let listing =
        json!({"type": "text", "text": "Attached files:\nimage-1.png (couldn't be read)"});
    assert_eq!(
        prompts(&s),
        [json!([{"type": "text", "text": "/review"}, listing, image])]
    );
}

#[tokio::test]
async fn a_slash_later_in_the_message_does_not_count() {
    for text in ["hi /review", "  /review"] {
        let path = path_folder(true);
        let s = boot_iii(&path, json!({}), Some(ENGINE)).await;
        s.turn("s1", "t1", says_text(text)).await.unwrap();
        s.completed("s1", "t1").await;
        assert_eq!(
            prompts(&s),
            [json!([note(), {"type": "text", "text": text}])],
            "{text}"
        );
    }
}

fn plan(steps: &[(&str, &str)]) -> Value {
    let entries: Vec<Value> = steps
        .iter()
        .map(
            |(content, status)| json!({"content": content, "priority": "medium", "status": status}),
        )
        .collect();
    json!({"sessionUpdate": "plan", "entries": entries})
}

fn ids(s: &Started) -> Vec<String> {
    let entries = s.host.transcript("s1");
    entries
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect()
}

fn entry_text(s: &Started, id: &str) -> Value {
    let entries = s.host.transcript("s1");
    let entry = entries.iter().find(|e| e["id"] == id);
    let entry = entry.unwrap_or_else(|| panic!("no {id}: {entries:?}"));
    entry["message"]["content"][0]["text"].clone()
}

fn writes_to(s: &Started, function_id: &str, entry_id: &str) -> usize {
    let calls = s.host.calls();
    calls
        .iter()
        .filter(|(id, payload)| id == function_id && payload["entry_id"] == entry_id)
        .count()
}

#[tokio::test]
async fn the_agents_plan_is_one_entry_that_follows_the_latest_plan() {
    let a = plan(&[("Read", "completed"), ("Test", "in_progress")]);
    let b = plan(&[("Read", "completed"), ("Test", "completed")]);
    let updates = [a, msg("Working"), b, msg("Done")];
    let s = boot(
        json!({"prompts": [{"updates": updates}]}),
        json!({}),
        fast_run(),
    )
    .await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        ids(&s),
        ["e_t1_1_assistant", "e_t1_plan_t1", "e_t1_2_assistant"]
    );
    assert_eq!(
        entry_text(&s, "e_t1_plan_t1"),
        "Plan: 2 of 2 done\n[x] Read\n[x] Test"
    );
    assert_eq!(writes_to(&s, "session::append", "e_t1_plan_t1"), 1);
}

#[tokio::test]
async fn a_burst_of_plans_is_written_a_few_times() {
    let updates: Vec<Value> = (1..=100)
        .map(|i| plan(&[(&format!("step {i}"), "pending")]))
        .collect();
    let s = boot(
        json!({"prompts": [{"updates": updates}]}),
        json!({}),
        fast_run(),
    )
    .await;
    let started = std::time::Instant::now();
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    // One rewrite at once, one per stream batch after it, one at the end:
    // bounded by how long the turn took, so a slow machine cannot fail it.
    let batches = started.elapsed().as_millis() / fast_run().stream_batch.as_millis();
    let writes = writes_to(&s, "session::update-message", "e_t1_plan_t1");
    assert!(
        writes as u128 <= 2 + batches,
        "{writes} rewrites in {batches} batches"
    );
    assert!(writes < 99, "{writes} rewrites: one per plan");
    assert_eq!(
        entry_text(&s, "e_t1_plan_t1"),
        "Plan: 0 of 1 done\n[ ] step 100"
    );
}

#[tokio::test]
async fn a_plan_in_each_turn_is_its_own_entry() {
    let first = plan(&[("One", "pending")]);
    let second = plan(&[("Two", "completed")]);
    let script = json!({"prompts": [{"updates": [first]}, {"updates": [second]}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(entry_text(&s, "e_t1_plan_t1"), "Plan: 0 of 1 done\n[ ] One");
    assert_eq!(entry_text(&s, "e_t2_plan_t2"), "Plan: 1 of 1 done\n[x] Two");
}

async fn idle_stopped(s: &Started) {
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
}

/// The titles passed on to the harness, in order.
fn named(s: &Started) -> Vec<Value> {
    (s.host.calls().into_iter())
        .filter(|(id, _)| id == "harness::agent-named")
        .map(|(_, payload)| payload)
        .collect()
}

fn renamed(title: Value) -> Value {
    json!({"sessionUpdate": "session_info_update", "title": title})
}

// Prevents: a Codex conversation called by the cut first message for good,
// with the name Codex gave it dropped wherever it comes: in the turn, after
// it, or as the session is resumed.
#[tokio::test]
async fn the_agents_name_for_the_session_reaches_the_harness() {
    let script = json!({
        "before": {"session/resume": [renamed(json!("While closed"))]},
        "prompts": [{
            "updates": [renamed(json!(null)), renamed(json!("In the turn")), msg("ok")],
            "later_delay_ms": 20,
            "later": [renamed(json!("After it"))],
        }],
    });
    let run = RunTimings {
        idle: Some(std::time::Duration::from_millis(300)),
        ..fast_run()
    };
    let s = boot(script, json!({}), run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let title = |title: &str| json!({"session_id": "s1", "title": title});
    let two = [title("In the turn"), title("After it")];
    eventually("both names", || async { named(&s) == two }).await;
    idle_stopped(&s).await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    let three = [
        title("In the turn"),
        title("After it"),
        title("While closed"),
    ];
    // The resumed agent then gives its first prompt's names again.
    eventually("the third name", || async { named(&s).starts_with(&three) }).await;
}

// Prevents: the note in front of the person's words, which Codex would name
// the conversation after.
#[tokio::test]
async fn an_agent_that_takes_a_system_prompt_gets_the_note_there() {
    let path = path_folder(true);
    let mut script = says("ok");
    script["system_prompt"] = json!(true);
    let entry = json!({"env": {"PATH": path.path()}});
    let run = RunTimings {
        idle: Some(std::time::Duration::from_millis(300)),
        ..fast_run()
    };
    let idle = run.turn_idle.unwrap();
    let s = boot_with(script, entry, json!({}), run, Some(ENGINE)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let system = iii_cli_system_prompt(idle, None);
    let text = system["content"][0]["text"].as_str().unwrap();
    assert!(
        text.ends_with(&format!("\n{}", iii_and_file_rules())),
        "{text}"
    );
    assert_eq!(logged(&s, "session/new")[0]["systemPrompt"], system);
    assert_eq!(prompts(&s), [json!([hi()])]);

    // Resumed in a new process, it is told again.
    idle_stopped(&s).await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(logged(&s, "session/resume")[0]["systemPrompt"], system);
    assert_eq!(prompts(&s), [json!([hi()]), json!([hi()])]);

    // With what its client says now.
    idle_stopped(&s).await;
    let told = json!({"instructions": "You run the shop's Home."});
    s.turn("s1", "t3", told).await.unwrap();
    s.completed("s1", "t3").await;
    let with = iii_cli_system_prompt(idle, Some("You run the shop's Home."));
    assert_eq!(logged(&s, "session/resume")[1]["systemPrompt"], with);
}

/// Antigravity sends a new call per revision. Neither its calls nor their
/// id-only completions should leave extra cards beside the checklist.
#[cfg(unix)]
#[tokio::test]
async fn antigravity_updates_one_checklist_as_its_steps_change() {
    let (_dir, agent) = support::fake_agent::as_program("agy");
    let updates = json!([
        {"sessionUpdate":"tool_call","toolCallId":"a","title":"Run update_steps","kind":"other",
         "rawInput":{"steps":[{"title":"Read","status":"in_progress"}]}},
        {"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed"},
        {"sessionUpdate":"tool_call","toolCallId":"b","title":"Run update_steps",
         "rawInput":{"steps":[{"title":"Read","status":"done"},{"title":"Write","status":"in_progress"},{"title":"Test"}]}},
        {"sessionUpdate":"tool_call_update","toolCallId":"b","status":"completed"},
        msg("Done")
    ]);
    let s = boot(json!({"prompts":[{"updates":updates}]}), agent, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        ids(&s),
        ["e_t1_1_assistant", "e_t1_plan_t1", "e_t1_2_assistant"]
    );
    assert_eq!(
        entry_text(&s, "e_t1_plan_t1"),
        "Plan: 1 of 3 done\n[x] Read\n[>] Write\n[ ] Test"
    );
}

/// An unfamiliar step, a sub-agent's call or another program's tool must
/// never erase the chat's plan or disappear.
#[cfg(unix)]
#[tokio::test]
async fn only_a_recognized_antigravity_checklist_replaces_a_tool_card() {
    let valid = json!([{"title":"Read","status":"done"}]);
    for (name, id, kind, steps) in [
        (
            "agy",
            "a",
            "other",
            json!([{"title":"Read"}, {"text":"Write"}]),
        ),
        (
            "agy",
            "b",
            "other",
            json!([{"title":"Read", "status":"unknown"}]),
        ),
        ("agy", "c", "execute", valid.clone()),
        (
            "agy",
            "00000000-0000-4000-8000-000000000000:child",
            "other",
            valid.clone(),
        ),
        ("other", "d", "other", valid),
    ] {
        let (_dir, agent) = support::fake_agent::as_program(name);
        let call = json!({"sessionUpdate":"tool_call","toolCallId":id,"title":"Run update_steps",
            "kind":kind,"status":"completed","rawInput":{"steps":steps}});
        let s = boot(
            json!({"prompts":[{"updates":[call,msg("Done")]}]}),
            agent,
            fast_run(),
        )
        .await;
        s.turn("s1", "t1", json!({})).await.unwrap();
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        let rows = s.host.transcript("s1");
        assert_eq!(rows[0]["message"]["content"][0]["id"], id, "{rows:?}");
        assert_eq!(
            rows[0]["message"]["content"][0]["arguments"]["input"]["steps"],
            steps
        );
    }
}
