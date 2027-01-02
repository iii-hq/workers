//! A probe or a previous turn cannot confirm the mode for this prompt.
use super::*;

fn options(program: &str, current: &str) -> Value {
    let (model, mode) = match program {
        "qwen" => ("gpt-6.3-astra(openai-responses)", "default"),
        "vibe-acp" => ("gpt-6.3-astra", "ask"),
        _ => unreachable!(),
    };
    json!({"sessionId":"one","configOptions":[
        {"id":"model","category":"model","type":"select","name":"Model",
         "currentValue":model,"options":[{"value":model,"name":model}]},
        {"id":"mode","category":"mode","type":"select","name":"Mode",
         "currentValue":current,"options":[{"value":mode,"name":mode},{"value":"other","name":"Other"}]}
    ]})
}

fn script(open: Value, changes: Value) -> Value {
    json!({"log_args":true,"answers":{
        "initialize":{"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}},
        "session/new":{"result":open},
        "session/load":{"result":open},
        "session/set_config_option":changes
    },"prompts":[{"updates":[{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}]}]})
}

async fn agent(program: &str, initial: Value) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program(program);
    if matches!(program, "qwen" | "cline") {
        entry["args"] = json!(["--acp"]);
    }
    let top = json!({"gateway":gateway(),"auto_allow":"chat","protocol_v2":false});
    let s = boot_with(initial, entry, top, fast_run(), None).await;
    (dir, s)
}

async fn send(s: &Started, turn: &str, chat: &str) -> Value {
    s.host
        .answer(GATE, json!({"settings":{"mode":chat},"source":"stored"}));
    s.turn("chat", turn, json!({"model":ASTRA})).await.unwrap();
    s.completed("chat", turn).await
}

fn settings(s: &Started) -> Vec<Value> {
    s.log()
        .iter()
        .filter(|f| f["method"] == "session/set_config_option")
        .map(|f| f["params"]["value"].clone())
        .collect()
}

fn prompts(s: &Started) -> usize {
    s.methods()
        .iter()
        .filter(|m| *m == "session/prompt")
        .count()
}

#[tokio::test]
async fn a_resumed_session_must_report_the_asking_mode_again() {
    for (program, mode) in [("qwen", "default"), ("vibe-acp", "ask")] {
        let before = options(program, "other");
        let after = options(program, mode);
        let (_dir, s) = agent(program, script(before.clone(), json!({"result":after}))).await;
        let full = send(&s, "first", "full").await;
        assert_eq!(full["status"], "completed", "{full}");
        assert!(!s.methods().iter().any(|m| m == "session/set_config_option"));
        s.agent
            .rewrite(script(before.clone(), json!({"result":before})));
        let end = send(&s, "next", "manual").await;
        assert!(s.methods().iter().any(|m| m == "session/load"), "{end}");
        assert_eq!(end["status"], "failed", "{end}");
        assert!(end["reason"].as_str().unwrap().contains(mode), "{end}");
        assert_eq!(prompts(&s), 1);
        if program == "qwen" {
            let launches: Vec<_> = s
                .log()
                .into_iter()
                .filter_map(|frame| frame.get("args").cloned())
                .collect();
            assert_eq!(
                launches,
                [
                    json!(["--acp"]),
                    json!(["--acp", "--approval-mode", "default"])
                ]
            );
        } else {
            let launches = s.agent.envs();
            let mut turns = launches.iter().rev();
            assert_eq!(turns.next().unwrap()["VIBE_DEFAULT_APPROVAL_POLICY"], "ask");
            assert!(
                turns
                    .next()
                    .unwrap()
                    .get("VIBE_DEFAULT_APPROVAL_POLICY")
                    .is_none()
            );
        }
        s.manager.shutdown().await;
    }
}

#[tokio::test]
async fn a_terminal_change_cannot_leave_the_next_message_in_another_mode() {
    for (program, mode) in [("qwen", "default"), ("vibe-acp", "ask")] {
        let asking = options(program, mode);
        let changed = options(program, "other");
        let changes = json!([{"result":asking},{"result":changed}]);
        let (_dir, s) = agent(program, script(asking, changes)).await;
        let first = send(&s, "first", "auto").await;
        assert_eq!(first["status"], "completed", "{first}");
        let end = send(&s, "next", "auto").await;
        assert_eq!(end["status"], "failed", "{end}");
        assert_eq!(prompts(&s), 1);
        let writes = settings(&s);
        assert_eq!(writes, [mode, mode]);
        s.manager.shutdown().await;
    }
}

#[tokio::test]
async fn neither_a_missing_choice_nor_an_empty_answer_confirms_the_mode() {
    for (program, mode) in [("qwen", "default"), ("vibe-acp", "ask")] {
        for missing in [true, false] {
            let mut open = options(program, mode);
            if missing {
                open["configOptions"][1]["options"]
                    .as_array_mut()
                    .unwrap()
                    .remove(0);
            }
            let (_dir, s) = agent(program, script(open, json!({"result":{}}))).await;
            let end = send(&s, "no", "manual").await;
            assert_eq!(end["status"], "failed", "{end}");
            assert!(end["reason"].as_str().unwrap().contains(mode), "{end}");
            assert_eq!(prompts(&s), 0);
            s.manager.shutdown().await;
        }
    }
}

// A session can announce a mode change after taking the first prompt.
#[tokio::test]
async fn a_reported_mode_change_is_replaced_before_the_next_prompt() {
    for (program, mode) in [("qwen", "default"), ("vibe-acp", "ask")] {
        let asking = options(program, mode);
        let mut initial = script(options(program, "other"), json!({"result":asking}));
        initial["prompts"][0]["updates"]
            .as_array_mut()
            .unwrap()
            .push(json!({"sessionUpdate":"current_mode_update","currentModeId":"other"}));
        let (_dir, s) = agent(program, initial).await;
        for (turn, chat) in [("first", "manual"), ("next", "auto")] {
            let end = send(&s, turn, chat).await;
            assert_eq!(end["status"], "completed", "{end}");
        }
        let order: Vec<_> = s
            .methods()
            .into_iter()
            .filter(|m| matches!(m.as_str(), "session/set_config_option" | "session/prompt"))
            .collect();
        assert_eq!(
            order,
            [
                "session/set_config_option",
                "session/prompt",
                "session/set_config_option",
                "session/prompt"
            ]
        );
        s.manager.shutdown().await;
    }
}

#[tokio::test]
async fn the_view_shows_the_required_mode_and_a_conflicting_pick_stops_the_message() {
    for (program, mode) in [("qwen", "default"), ("vibe-acp", "ask")] {
        let mut open = options(program, "plan");
        open["configOptions"][1]["options"][1]["value"] = json!("plan");
        let initial = script(open.clone(), json!({"result":open}));
        let (_dir, s) = agent(program, initial).await;
        s.host.answer(
            GATE,
            json!({"settings":{"mode":"manual"},"source":"stored"}),
        );
        let view = s
            .host
            .invoke(
                "acp-fake::harness::options::get",
                json!({"session_id":"chat","model":ASTRA}),
            )
            .await
            .unwrap();
        assert_eq!(view["mode_follows"], true, "{view}");
        assert_eq!(view["options"][0]["value"], mode, "{view}");
        s.host
            .invoke(
                "acp-fake::harness::options::set",
                json!({"session_id":"chat","model":ASTRA,"id":"mode","value":"plan"}),
            )
            .await
            .unwrap();
        let end = send(&s, "blocked", "manual").await;
        assert_eq!(end["status"], "failed", "{end}");
        assert!(end["reason"].as_str().unwrap().contains(mode), "{end}");
        assert_eq!(prompts(&s), 0);
        s.manager.shutdown().await;
    }
}

fn cline(mode: &str, on: bool) -> Value {
    json!({"sessionId":"one","configOptions":[
        {"id":"mode","category":"mode","type":"select","currentValue":mode,
         "options":[{"value":"act","name":"Act"},{"value":"plan","name":"Plan"}]},
        {"id":"auto_approve","type":"boolean","currentValue":on}
    ]})
}

#[tokio::test]
async fn cline_must_still_have_auto_approve_off_after_setting_act() {
    for on in [true, false] {
        let changes = json!([{"result":cline("act", false)},{"result":cline("act", on)}]);
        let (_dir, s) = agent("cline", script(cline("act", true), changes)).await;
        s.host.answer(
            GATE,
            json!({"settings":{"mode":"manual"},"source":"stored"}),
        );
        let view = s
            .host
            .invoke(
                "acp-fake::harness::options::get",
                json!({"session_id":"chat"}),
            )
            .await
            .unwrap();
        assert_eq!(view["options"][1]["id"], "auto_approve", "{view}");
        assert_eq!(view["options"][1]["value"], false, "{view}");
        s.turn("chat", "first", json!({})).await.unwrap();
        let end = s.completed("chat", "first").await;
        assert_eq!(
            end["status"],
            if on { "failed" } else { "completed" },
            "{end}"
        );
        assert_eq!(prompts(&s), usize::from(!on));
        assert!(
            s.log()
                .iter()
                .any(|frame| frame["args"] == json!(["--acp", "--auto-approve", "false"]))
        );
        let writes = settings(&s);
        assert_eq!(writes, [json!(false), json!("act")]);
        s.manager.shutdown().await;
    }
}

#[tokio::test]
async fn a_gateway_pick_still_needs_permission_requests_to_follow_the_chat() {
    let (_dir, mut entry) = as_program("qwen");
    entry["args"] = json!(["--acp"]);
    let open = options("qwen", "default");
    let initial = script(open.clone(), json!({"result":open}));
    let top = json!({"gateway":gateway(),"auto_allow":true,"protocol_v2":false});
    let s = boot_with(initial, entry, top, fast_run(), None).await;
    let end = send(&s, "blocked", "full").await;
    assert_eq!(end["status"], "failed", "{end}");
    assert!(end["reason"].as_str().unwrap().contains("follow the chat"));
    assert_eq!(prompts(&s), 0);
    s.manager.shutdown().await;
}

// An automatic mode change must neither select Plan nor silently replace a person's pick.
#[tokio::test]
async fn a_picked_cline_plan_must_be_confirmed_before_the_prompt() {
    for chat in ["manual", "auto"] {
        let act = cline("act", false);
        let plan = cline("plan", false);
        let replies = json!([{"result":act},{"result":plan},{"result":plan},{"result":act}]);
        let (_dir, s) = agent("cline", script(act, replies)).await;
        s.host
            .answer(GATE, json!({"settings":{"mode":chat},"source":"stored"}));
        s.host
            .invoke(
                "acp-fake::harness::options::set",
                json!({"session_id":"chat","id":"mode","value":"plan"}),
            )
            .await
            .unwrap();
        for (turn, status) in [("first", "completed"), ("lost", "failed")] {
            s.turn("chat", turn, json!({})).await.unwrap();
            let end = s.completed("chat", turn).await;
            assert_eq!(end["status"], status, "{end}");
        }
        assert_eq!(prompts(&s), 1);
        let writes = settings(&s);
        assert_eq!(
            writes,
            [json!(false), json!("plan"), json!(false), json!("plan")]
        );
        s.manager.shutdown().await;
    }
}
