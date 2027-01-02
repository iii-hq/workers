//! The real fx, Goose and Kilo with the worker's relay and a gateway on a free loopback port.
#[path = "asking.rs"]
mod asking;
#[path = "profiles.rs"]
mod profiles;
#[path = "streams.rs"]
mod streams;

use std::convert::Infallible;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use super::*;
use acp_client::manager::ManagerOptions;
use acp_client::runtime::SESSION_SCOPE;
use hyper::body::{Body as _, Incoming};
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use reqwest::Body;
use tokio::net::TcpListener;

const MODELS: [(&str, &str); 3] = [
    ("chat", "other"),
    ("responses", "openai"),
    ("messages", "anthropic"),
];
const LIMIT: &str = "Today's test allowance has been spent.";

#[derive(Default)]
struct Gateway {
    lists: Vec<String>,
    posts: Vec<(String, Value)>,
    spent: bool,
}
type Shared = Arc<Mutex<Gateway>>;

fn models(query: &str) -> Value {
    let mut models = MODELS.to_vec();
    if std::env::var("REAL_AGENT").is_ok_and(|agent| profiles::entry(&agent).is_some()) {
        models.push(("pictures/one", "other"));
    }
    let rows: Vec<_> = models.iter().map(|(id, owner)| {
        let picture = *id=="pictures/one";
        let reads = if picture {json!(["text","image"])} else {json!(["text"])};
        let window = if std::env::var("REAL_AGENT").as_deref()==Ok("gemini"){1_048_576}else if picture {96000} else {128000};
        if query.starts_with("client_version=") {
            json!({"slug":id,"context_window":window,"max_tokens":8192,"visibility":"list","input_modalities":reads,"default_reasoning_level":"low"})
        } else if query == "limit=1000" {
            json!({"id":id,"owned_by":owner,"display_name":id})
        } else {
            json!({"id":id,"reasoning_efforts":[{"value":"low"},{"value":"high"}]})
        }
    }).collect();
    if query.starts_with("client_version=") {
        json!({"models":rows})
    } else {
        json!({"data":rows})
    }
}

async fn reply(state: Shared, req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
    let (head, mut body) = req.into_parts();
    let path = head.uri.path();
    let mut bytes = Vec::new();
    while let Some(frame) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
        if let Ok(data) = frame.unwrap().into_data() {
            bytes.extend_from_slice(&data);
        }
    }
    let mut state = state.lock().unwrap();
    let key = std::env::var("TOLD_GATEWAY_KEY").unwrap();
    if path.starts_with("/v1beta/models/") {
        assert_eq!(head.headers["x-goog-api-key"].to_str().unwrap(), key);
        assert!(!head.headers.contains_key("authorization"));
    } else if head.method == Method::POST
        && path.starts_with("/v1/messages")
        && (matches!(std::env::var("REAL_AGENT").as_deref(), Ok("kilo" | "goose"))
            || head.headers.contains_key("x-api-key"))
    {
        assert_eq!(head.headers["x-api-key"].to_str().unwrap(), key);
        assert!(!head.headers.contains_key("authorization"));
    } else {
        assert_eq!(
            head.headers["authorization"].to_str().unwrap(),
            format!("Bearer {key}")
        );
        assert!(!head.headers.contains_key("x-api-key"));
    }
    let response = Response::builder();
    if head.method == Method::GET {
        assert_eq!(path, "/v1/models");
        let query = head.uri.query().unwrap_or_default();
        state.lists.push(query.into());
        return Ok(response
            .header("content-type", "application/json")
            .body(Body::from(models(query).to_string()))
            .unwrap());
    }
    assert_eq!(head.method, Method::POST);
    let request: Value = serde_json::from_slice(&bytes).unwrap();
    state.posts.push((path.to_string(), request.clone()));
    if state.spent {
        let error = json!({"error":{"message":LIMIT}});
        return Ok(response
            .status(429)
            .header("retry-after", "36000")
            .header("content-type", "application/json")
            .body(Body::from(error.to_string()))
            .unwrap());
    }
    let (mime, answer) = if path.starts_with("/v1beta/models/") {
        streams::gemini(path, &request)
    } else {
        streams::answer(path, &request)
    };
    Ok(response
        .header("content-type", mime)
        .body(Body::from(answer))
        .unwrap())
}

async fn serve(listener: TcpListener, state: Shared) {
    while let Ok((socket, _)) = listener.accept().await {
        let shared = state.clone();
        tokio::spawn(async move {
            let service = hyper::service::service_fn(move |req| reply(shared.clone(), req));
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(socket), service)
                .await;
        });
    }
}

async fn boot(agent: &str, url: String, idle: Option<Duration>) -> Real {
    let folders = tempfile::tempdir().unwrap();
    let entry = if let Some(profile) = profiles::entry(agent) {
        profile
    } else if agent == "kilo" {
        kilo_entry()
    } else if agent == "goose" {
        goose::gateway_entry(folders.path())
    } else {
        // Check the boundary before replacing this script with the actual program.
        let script = support::fake_shell(
            folders.path(),
            r#"
test -z "${TOLD_GATEWAY_KEY+x}" || exit 21
if [ -n "${FX_PROVIDER:-}" ]; then
  case "$III_GATEWAY_WORD" in iii-*) ;; *) exit 22 ;; esac
  [ "$FX_PERMISSION_MODE" = ask ] || exit 23
fi
exec fx "$@"
"#,
        );
        let fx = folders.path().join("fx");
        std::fs::rename(script, &fx).unwrap();
        json!({"command":fx,"args":["acp"]})
    };
    let top = json!({"auto_allow":"chat","login_shell_path":false,"gateway":{"url":url,"key_env":"TOLD_GATEWAY_KEY"}});
    let mut options = ManagerOptions {
        gateway_profiles: Some(folders.path().join("profiles")),
        ..Default::default()
    };
    options.run.idle = idle;
    let s = boot_with_options(json!({}), entry, top, options).await;
    ask_open_echo(&s.host);
    Real {
        s,
        agent: agent.into(),
        folders,
    }
}

async fn send(real: &Real, session: &str, turn: &str, id: &str, words: &str) {
    let extra = json!({"model":format!("iii-gateway/{id}"),"reasoning_effort":"high","message":pi_rpc::words(words)});
    real.s.turn(session, turn, extra).await.unwrap();
}

#[tokio::test]
#[ignore = "needs a real program: tests/real-agents.sh pinned fx or latest fx"]
async fn fx_uses_the_gateway_connections_in_one_session() {
    if !matches!(
        std::env::var("REAL_CASE").as_deref(),
        Ok("fx-0.0.21" | "fx-latest")
    ) {
        return;
    }
    let (real, state, server) = start("fx").await;
    connections(&real, &state).await;
    let s = &real.s;
    send(&real, "tool", "run", "chat", "run the marker").await;
    eventually("fx asks before the shell", || async {
        !real.cards("tool").is_empty() || real.end("tool", "run").is_some()
    })
    .await;
    let card = real.cards("tool").into_iter().next().expect("a shell card");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!made(s.folder.path()));
    assert!(real.answer("tool", "run", &card, true).await.contains(MAKE));
    assert_eq!(s.completed("tool", "run").await["status"], "completed");
    assert!(made(s.folder.path()));

    real.on("full");
    let before = state.lock().unwrap().posts.len();
    send(&real, "full", "blocked", "chat", "hello").await;
    let stopped = s.completed("full", "blocked").await;
    assert_eq!(stopped["status"], "failed");
    assert_eq!(
        stopped["reason"],
        "To use a gateway model with fx, set the chat to Manual and fx to ask."
    );
    assert_eq!(state.lock().unwrap().posts.len(), before);
    real.on("manual");
    state.lock().unwrap().spent = true;
    send(&real, "limit", "spent", "chat", "today").await;
    eventually("the gateway received the last prompt", || async {
        state.lock().unwrap().posts.len() > before || real.end("limit", "spent").is_some()
    })
    .await;
    let done = tokio::time::timeout(Duration::from_secs(10), s.completed("limit", "spent"))
        .await
        .unwrap();
    assert_eq!(done["status"], "failed");
    let reason = done["reason"].as_str().unwrap();
    assert!(reason.contains(LIMIT) && reason.contains("GMT"), "{reason}");
    assert!(
        json!(s.host.transcript("limit"))
            .to_string()
            .contains(LIMIT)
    );
    assert_eq!(state.lock().unwrap().posts.len(), before + 1);
    real.saved_nothing();
    s.manager.shutdown().await;
    server.abort();
}

#[tokio::test]
#[ignore = "needs a real program: tests/real-agents.sh pinned kilo or latest kilo"]
async fn kilo_uses_the_gateway_connections_in_one_session() {
    if std::env::var("REAL_AGENT").as_deref() != Ok("kilo") {
        return;
    }
    let own = kilo_settings();
    let (real, state, server) = start("kilo").await;
    connections(&real, &state).await;
    real.s.manager.shutdown().await;
    server.abort();
    assert_eq!(kilo_settings(), own);
}

async fn start(agent: &str) -> (Real, Shared, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let state = Shared::default();
    let server = tokio::spawn(serve(listener, state.clone()));
    let real = boot(agent, url, Some(Duration::from_secs(2))).await;
    let s = &real.s;
    real.on("manual");
    let listed = s.manager.models("fake").await.unwrap();
    let rows = listed["models"].as_array().unwrap();
    for (id, _) in MODELS {
        let row = rows
            .iter()
            .find(|r| r["id"] == format!("iii-gateway/{id}"))
            .unwrap_or_else(|| panic!("missing {id}: {listed}"));
        assert_eq!(row["context_window"], 128000);
        // Kilo lists the efforts only after selecting the model.
        if agent == "kilo" {
            continue;
        }
        let levels: Vec<_> = row["reasoning_efforts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["effort"].as_str().unwrap())
            .collect();
        if agent == "goose" {
            assert!(levels.iter().all(|e| matches!(*e, "low" | "high")));
        } else {
            assert_eq!(levels, ["low", "high"]);
        }
    }
    let queries = state.lock().unwrap().lists.clone();
    assert!(
        queries.iter().any(|q| q.starts_with("client_version="))
            && queries.iter().any(String::is_empty)
            && queries.iter().any(|q| q == "limit=1000")
    );
    if agent == "fx" {
        let profile = real.folders.path().join("profiles/fx/fake/settings.json");
        let text = std::fs::read_to_string(profile).unwrap();
        assert!(!text.contains(&std::env::var("TOLD_GATEWAY_KEY").unwrap()));
        assert!(text.contains("III_GATEWAY_WORD"));
    }
    (real, state, server)
}

// Goose also sends the user's words without tools to name the session.
// Either request can arrive first.
fn turn_request<'a>(posts: &'a [(String, Value)], path: &str, agent: &str) -> Option<&'a Value> {
    posts.iter().find_map(|(at, body)| {
        (at == path && (agent != "goose" || streams::has_tools(body))).then_some(body)
    })
}

fn has_previous_answer(body: &Value) -> bool {
    let mut messages = body["messages"].as_array().unwrap().iter();
    messages
        .any(|m| m["role"] == "assistant" && m["content"].to_string().contains("Chat answered."))
        && messages.any(|m| m["role"] == "user" && m["content"].to_string().contains("idle"))
}

#[test]
fn goose_names_the_session_and_sends_the_conversation_in_either_order() {
    let path = "/v1/chat/completions";
    let title = json!({"stream":true,"messages":[{"role":"user","content":"write settings: /test/config.yaml"}]});
    assert!(!streams::answer(path, &title).1.contains("tool_calls"));
    let turn = json!({"tools":[{"type":"function"}],"messages":[
        {"role":"assistant","content":"Chat answered."},{"role":"user","content":"idle"}
    ]});
    let mut posts = vec![(path.to_owned(), title)];
    assert!(turn_request(&posts, path, "goose").is_none());
    posts.push((path.to_owned(), turn));
    assert!(has_previous_answer(
        turn_request(&posts, path, "goose").unwrap()
    ));
    posts.reverse();
    assert!(has_previous_answer(
        turn_request(&posts, path, "goose").unwrap()
    ));
    posts[0].1["messages"][0]["role"] = json!("user");
    assert!(!has_previous_answer(
        turn_request(&posts, path, "goose").unwrap()
    ));
}

async fn connections(real: &Real, state: &Shared) {
    let s = &real.s;
    let session = || s.host.state_value(SESSION_SCOPE, "chat").unwrap()["acp_session_id"].clone();
    let mut saved = None;
    for (turn, id, path, effort, answer) in [
        (
            "first",
            "chat",
            "/v1/chat/completions",
            "/reasoning_effort",
            "Chat answered.",
        ),
        (
            "idle",
            "chat",
            "/v1/chat/completions",
            "/reasoning_effort",
            "Chat answered.",
        ),
        (
            "switch",
            "responses",
            "/v1/responses",
            "/reasoning/effort",
            "Responses answered.",
        ),
        (
            "other",
            "messages",
            "/v1/messages",
            "/output_config/effort",
            "Messages answered.",
        ),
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
            if real.agent == "goose" {
                let config = real.folders.path().join("profiles/goose/fake/config");
                std::fs::write(config.join("config.yaml"), "previous_setting: true\n").unwrap();
                std::fs::write(config.join("permission.yaml"), "previous_permission: {}\n")
                    .unwrap();
            }
        }
        let before = state.lock().unwrap().posts.len();
        if real.agent == "goose" {
            let pick = json!({"model":format!("iii-gateway/{id}"),"message":pi_rpc::words(turn)});
            s.turn("chat", turn, pick).await.unwrap();
        } else {
            send(real, "chat", turn, id, turn).await;
        }
        let done = s.completed("chat", turn).await;
        assert_eq!(done["status"], "completed", "{turn}: {done}");
        let now = session();
        assert!(now.as_str().is_some_and(|v| !v.is_empty()));
        assert_eq!(*saved.get_or_insert(now.clone()), now);
        let shown = json!(s.host.transcript("chat")).to_string();
        assert!(
            shown.contains(answer) && !shown.contains("no_resume"),
            "{turn}: {shown}"
        );
        let gateway = state.lock().unwrap();
        let posts = &gateway.posts[before..];
        let body = turn_request(posts, path, &real.agent)
            .unwrap_or_else(|| panic!("no {path} turn request on {turn}"));
        assert_eq!(body["model"], id);
        if real.agent == "goose" {
            for (actual, sent) in posts {
                if sent["model"] == id && !actual.ends_with("/count_tokens") {
                    assert_eq!(actual, path);
                }
            }
        } else {
            assert_eq!(body.pointer(effort).and_then(Value::as_str), Some("high"));
        }
        if turn == "idle" {
            if real.agent == "goose" {
                let config = real.folders.path().join("profiles/goose/fake/config");
                assert!(
                    !std::fs::read_to_string(config.join("config.yaml"))
                        .unwrap()
                        .contains("previous_setting")
                );
                assert!(
                    !std::fs::read_to_string(config.join("permission.yaml"))
                        .unwrap_or_default()
                        .contains("previous_permission")
                );
                assert!(
                    has_previous_answer(body),
                    "Goose's idle turn lost the first reply"
                );
            } else {
                assert!(body["messages"].to_string().contains("Chat answered."));
            }
        }
    }
}

#[tokio::test]
#[ignore = "needs a real program: tests/real-agents.sh pinned goose or latest goose"]
async fn goose_switches_gateway_connections_and_checks_its_settings() {
    if std::env::var("REAL_AGENT").as_deref() != Ok("goose") {
        return;
    }
    let (real, state, server) = start("goose").await;
    let folder = real.s.folder.path();
    std::fs::write(folder.join(".goosehints"), "remember goose project hints").unwrap();
    std::fs::write(folder.join("AGENTS.md"), "remember project instructions").unwrap();
    connections(&real, &state).await;
    let posted = json!(state.lock().unwrap().posts).to_string();
    assert!(posted.contains("remember goose project hints"));
    assert!(posted.contains("remember project instructions"));
    goose::check_settings(&real).await;
    real.s.manager.shutdown().await;
    server.abort();
}

#[tokio::test]
#[ignore = "needs a real program: tests/real-agents.sh pinned goose or latest goose"]
async fn goose_continues_while_another_chat_refreshes_the_same_profile() {
    if std::env::var("REAL_AGENT").as_deref() != Ok("goose") {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(serve(listener, Shared::default()));
    let real = boot("goose", url, None).await;
    real.on("manual");
    goose::shared_profile(&real).await;
    real.s.manager.shutdown().await;
    server.abort();
}
