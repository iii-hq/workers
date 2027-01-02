//! Real agents in their own gateway homes. Run only the selected profile.
use super::*;

const PIXEL: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC";

pub(super) fn entry(agent: &str) -> Option<Value> {
    Some(match agent {
        "qwen" => json!({"command":"qwen","args":["--acp","--experimental-skills"]}),
        "kimi" => json!({"command":"kimi","args":["acp"]}),
        "vibe" => json!({"command":"vibe-acp","args":[]}),
        "gemini" => json!({"command":"gemini","args":["--acp"]}),
        "cline" => json!({"command":"cline","args":["--acp"]}),
        "copilot" => json!({"command":"copilot","args":["--acp"]}),
        "omp" => json!({"command":"omp","args":["acp"]}),
        "fast-agent" => json!({"command":"fast-agent-acp","args":["-x"]}),
        _ => return None,
    })
}

async fn message(
    real: &Real,
    session: &str,
    turn: &str,
    id: &str,
    picture: bool,
    effort: bool,
) -> Value {
    let mut words = pi_rpc::words(if turn == "marker" {
        "run the marker"
    } else {
        turn
    });
    if picture {
        words["content"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"image","mime":"image/png","data":PIXEL}));
    }
    let mut pick = json!({"model":format!("iii-gateway/{id}"), "message":words});
    if effort {
        pick["reasoning_effort"] = json!("high");
    }
    real.s.turn(session, turn, pick).await.unwrap();
    real.s.completed(session, turn).await
}

#[tokio::test]
#[ignore = "tests/real-profiles.sh pinned or latest with the name of an agent"]
async fn gateway_profile() {
    let agent = std::env::var("REAL_AGENT").unwrap();
    if entry(&agent).is_none() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let state = Shared::default();
    let server = tokio::spawn(serve(listener, state.clone()));
    let real = boot(&agent, url, Some(Duration::from_secs(2))).await;
    let s = &real.s;
    let listed = s.manager.models("fake").await.unwrap();
    let row = |id: &str| {
        listed["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == format!("iii-gateway/{id}"))
            .unwrap_or_else(|| panic!("{agent} left out {id}: {listed}"))
    };
    if agent == "copilot" {
        assert_eq!(row("messages")["reasoning_efforts"], json!([]));
        for id in ["chat", "responses"] {
            assert!(
                row(id)["reasoning_efforts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["effort"] == "high"),
                "missing high effort for copilot {id}"
            );
        }
    }
    let gemini = agent == "gemini";
    let vision = agent != "cline";
    if matches!(agent.as_str(), "copilot" | "omp" | "fast-agent") {
        assert!(
            row("chat")["reasoning_efforts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|e| matches!(e["effort"].as_str(), Some("low" | "high")))
        );
    } else {
        assert_eq!(row("chat")["supports_thinking"], vision && !gemini);
    }
    assert_eq!(row("pictures/one")["supports_vision"], vision);
    assert_eq!(row("chat")["supports_vision"], false);
    assert_eq!(
        row("chat")["context_window"],
        if gemini { 1_048_576 } else { 128000 }
    );
    assert_eq!(
        row("pictures/one")["context_window"],
        if gemini { 1_048_576 } else { 96000 }
    );
    for mode in ["manual", "auto"] {
        real.on(mode);
        if asking::follows_chat(&agent) {
            let done = message(&real, mode, "allowed", "chat", false, false).await;
            assert_eq!(done["status"], "completed", "{done}");
            continue;
        }
        let done = message(&real, mode, "blocked", "chat", false, false).await;
        assert_eq!(done["status"], "failed", "{done}");
        assert!(done["reason"].as_str().unwrap().contains("Full"));
        assert!(state.lock().unwrap().posts.is_empty());
    }
    real.on("full");
    for (turn, id, path, picture) in [
        ("first", "chat", "/v1/chat/completions", true),
        ("idle", "chat", "/v1/chat/completions", false),
        ("look", "pictures/one", "/v1/chat/completions", true),
        ("switch", "responses", "/v1/responses", false),
        ("other", "messages", "/v1/messages", false),
        ("marker", "chat", "/v1/chat/completions", false),
    ] {
        if turn == "idle" {
            eventually("the agent stopped after idle", || async {
                s.manager
                    .list()
                    .await
                    .agents
                    .iter()
                    .any(|a| a.agent == "fake" && a.live_sessions == 0)
            })
            .await;
        }
        let effort = row(id)["reasoning_efforts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effort"] == "high");
        let before = state.lock().unwrap().posts.len();
        let done = message(&real, "chat", turn, id, picture, effort).await;
        assert_eq!(done["status"], "completed", "{agent} {turn}: {done}");
        let gateway = state.lock().unwrap();
        let posts = &gateway.posts[before..];
        if agent == "omp" && turn == "first" {
            // Neither a title nor a thinking probe should need another request.
            assert!(
                posts.iter().all(|(_, b)| streams::has_tools(b)),
                "omp made a request without tools, paths and keys {:?}",
                posts
                    .iter()
                    .filter(|(_, b)| !streams::has_tools(b))
                    .map(|(path, b)| (path, b.as_object().unwrap().keys().collect::<Vec<_>>()))
                    .collect::<Vec<_>>()
            );
        }
        let body = posts
            .iter()
            .find_map(|(at, b)| {
                let requested = if gemini {
                    at.as_str() == format!("/v1beta/models/{id}:streamGenerateContent")
                } else {
                    at == path && b["model"] == id
                };
                (requested && streams::has_tools(b)).then_some(b)
            })
            .unwrap_or_else(|| panic!("{agent} did not ask {id} at {path} on {turn}"));
        if picture {
            // omp enlarges a picture this small, so its data is another one.
            let sent = if agent == "omp" { "data:image/" } else { PIXEL };
            assert_eq!(
                body.to_string().contains(sent),
                vision && id == "pictures/one",
                "{agent} {id} {turn}"
            );
        }
        if effort {
            assert!(
                [
                    "/reasoning_effort",
                    "/reasoning/effort",
                    "/output_config/effort"
                ]
                .iter()
                .any(|p| body.pointer(p).and_then(Value::as_str) == Some("high")),
                "missing effort for {agent} {id}, request keys {:?}",
                body.as_object().unwrap().keys().collect::<Vec<_>>()
            );
        }
        if turn == "idle" {
            assert!(
                if gemini {
                    let messages = body["contents"].as_array().unwrap();
                    messages.iter().any(|m| {
                        m["role"] == "model" && m["parts"].to_string().contains("Chat answered.")
                    }) && messages.last().unwrap().to_string().contains("idle")
                } else {
                    has_previous_answer(body)
                },
                "{agent} lost the answer on restart"
            );
        }
        if turn == "marker" {
            assert!(made(s.folder.path()));
            assert!(posts.iter().any(|(_, b)| {
                if gemini {
                    return b["contents"].to_string().contains("functionResponse");
                }
                b["messages"]
                    .as_array()
                    .is_some_and(|messages| messages.iter().any(|m| m["role"] == "tool"))
            }));
            assert!(
                json!(s.host.transcript("chat"))
                    .to_string()
                    .contains("Chat answered.")
            );
        }
    }
    state.lock().unwrap().spent = true;
    let done = message(&real, "chat", "limit", "chat", false, false).await;
    assert_eq!(done["status"], "failed", "{done}");
    let reason = done["reason"].as_str().unwrap();
    assert!(reason.contains(LIMIT) && reason.contains("GMT"), "{reason}");
    s.manager.shutdown().await;
    server.abort();
}
