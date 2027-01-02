//! Real agents in their own gateway homes. Run only the selected profile.
use super::*;

const PIXEL: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC";

pub(super) fn entry(agent: &str) -> Option<Value> {
    Some(match agent {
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
    assert!(entry(&agent).is_some(), "Unknown gateway profile {agent}");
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
    let vision = row("pictures/one")["supports_vision"].as_bool().unwrap();
    assert!(
        row("chat")["reasoning_efforts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| matches!(e["effort"].as_str(), Some("low" | "high")))
    );
    assert!(vision, "{agent} did not offer pictures");
    assert_eq!(row("chat")["supports_vision"], false);
    assert_eq!(row("chat")["context_window"], 128000);
    assert_eq!(row("pictures/one")["context_window"], 96000);
    for mode in ["manual", "auto"] {
        real.on(mode);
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
            // A thinking capability probe is an additional, tool-free request.
            assert!(
                posts.iter().all(|(_, b)| streams::has_tools(b)),
                "omp made an extra request"
            );
        }
        let body = posts
            .iter()
            .find_map(|(at, b)| {
                (at == path && streams::has_tools(b) && b["model"] == id).then_some(b)
            })
            .unwrap_or_else(|| panic!("{agent} did not ask {id} at {path} on {turn}"));
        if picture {
            assert_eq!(
                body.to_string().contains(PIXEL),
                vision && id == "pictures/one"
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
                "missing effort for {agent} {id}"
            );
        }
        if turn == "idle" {
            assert!(
                has_previous_answer(body),
                "{agent} lost the answer on restart"
            );
        }
        if turn == "marker" {
            assert!(made(s.folder.path()));
            assert!(posts.iter().any(|(_, b)| {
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
