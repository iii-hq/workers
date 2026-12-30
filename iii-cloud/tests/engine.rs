//! Through a real engine (`III_ENGINE_BIN`; skipped when unset): the token
//! reaches the vault and nowhere else, `secret::provide` and `connect` refuse
//! observers, and `on-change` reaches an observer with the record.

mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_cloud::config::Config;
use iii_cloud::ctx::{Ctx, IiiPlatform};
use iii_cloud::functions::register_all;
use iii_cloud::store::Store;
use iii_sdk::{Capture, Error, RegisterFunction, Source};
use serde_json::{Value, json};
use support::real_engine::{RealEngine, call};
use support::screens::{press, register, screen};
use tokio::sync::RwLock;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "iiia_engine-test-token-0123456789";

fn remote_code(e: Error) -> String {
    match e {
        Error::Remote { code, .. } => code,
        other => other.to_string(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_token_stays_in_the_vault_and_the_events_reach_an_observer() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipped: III_ENGINE_BIN unset (the real-engine test did not run)");
        return;
    };
    // The vault, faked: the two calls the worker makes.
    let vault: Arc<Mutex<HashMap<String, String>>> = Arc::default();
    let secrets = engine.client("secrets").await;
    let v = vault.clone();
    secrets.register_function(
        "secrets::resolve",
        RegisterFunction::new_async(move |req: Value| {
            let v = v.clone();
            async move {
                let name = req["ref"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_start_matches("secret://")
                    .to_string();
                match v.lock().unwrap().get(&name) {
                    Some(value) => Ok::<Value, Error>(json!({"name": name, "value": value})),
                    None => Err(Error::Remote {
                        code: "SECRET_NOT_FOUND".into(),
                        message: "no".into(),
                        stacktrace: None,
                    }),
                }
            }
        }),
    );
    let v = vault.clone();
    secrets.register_function(
        "secrets::compare-and-set",
        RegisterFunction::new_async(move |req: Value| {
            let v = v.clone();
            async move {
                let name = req["name"].as_str().unwrap().to_string();
                let mut map = v.lock().unwrap();
                let swapped = map.get(&name).map(String::as_str) == req["expected"].as_str();
                if swapped {
                    map.insert(name, req["value"].as_str().unwrap().to_string());
                }
                Ok::<Value, Error>(json!({"swapped": swapped}))
            }
        }),
    );
    // The mock cloud: the device flow ends at once.
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/api/v1/auth/device")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"device_code": "dc", "user_code": "ABCD-1234", "verification_uri": "https://cloud.test/device", "expires_in": 600, "interval": 5}))).mount(&server).await;
    Mock::given(method("POST")).and(path("/api/v1/auth/device/token")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"token": TOKEN, "session_id": "s", "expires_at": "2027-02-01T00:00:00Z", "user": {"id": "u", "email": "ada@example.test", "name": null}}))).mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"user": {"id": "u", "email": "ada@example.test"}, "teams": []}),
            ),
        )
        .mount(&server)
        .await;

    let iii = engine.client("iii-cloud").await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        cloud_url: server.uri(),
        data_dir: dir.path().join("data").to_string_lossy().into_owned(),
        ..Config::default()
    };
    let store = Arc::new(Store::open(&cfg.data_path()));
    let ctx = Ctx::with_tick(
        Arc::new(RwLock::new(Arc::new(cfg))),
        store,
        Arc::new(IiiPlatform { iii: iii.clone() }),
        Some(Duration::from_millis(10)),
    );
    register_all(&iii, &ctx);

    let probe = engine.client("probe").await;
    for id in [
        "iii-cloud::connect",
        "iii-cloud::secret::provide",
        "iii-cloud::values::save",
        "iii-cloud::on-change",
    ] {
        engine.function(&probe, id).await;
    }
    // The screens' own: registered, and a refusal keeps its code through the engine.
    for (id, payload, code) in [
        (
            "logs::said",
            json!({"environment_id": "a/b", "from": "x", "to": "y"}),
            "INVALID_REQUEST",
        ),
        (
            "logs::lines",
            json!({"environment_id": "e"}),
            "INVALID_REQUEST",
        ),
        (
            "version::changes",
            json!({"environment_id": "e", "from": "../a", "to": "b"}),
            "INVALID_REQUEST",
        ),
        (
            "version::file",
            json!({"environment_id": "e", "path": "/etc/hostname", "from": "a", "to": "b"}),
            "INVALID_REQUEST",
        ),
        (
            "secret::generate",
            json!({"environment_id": "e", "name": "III_KEY"}),
            "NAME_NOT_ALLOWED",
        ),
        (
            "clone",
            json!({"repository": "acme", "path": "x"}),
            "INVALID_REQUEST",
        ),
    ] {
        let id = format!("iii-cloud::{id}");
        engine.function(&probe, &id).await;
        let refused = call(&probe, &id, payload).await.unwrap_err();
        assert_eq!(remote_code(refused), code, "{id}");
    }
    // Hidden functions are marked for the traces page and refuse observers.
    for id in ["iii-cloud::secret::provide", "iii-cloud::values::save"] {
        let info = engine.function(&probe, id).await;
        assert_eq!(
            info["metadata"]["trace_hidden"],
            json!(true),
            "{id}: {info}"
        );
    }
    probe.register_function(
        "probe::sink",
        RegisterFunction::new_async(|_: Value| async { Ok::<Value, Error>(json!({})) }),
    );
    engine.function(&probe, "probe::sink").await;
    for id in [
        "iii-cloud::secret::provide",
        "iii-cloud::values::save",
        "iii-cloud::connect",
    ] {
        let observer = probe.observe(Source::function(id), "probe::sink");
        let refused = tokio::time::timeout(Duration::from_secs(5), observer.ready())
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(remote_code(refused), "NOT_OBSERVABLE", "{id}");
    }

    // on-change reaches an observer, with the record.
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = seen.clone();
    probe.register_function(
        "probe::events",
        RegisterFunction::new_async(move |event: Value| {
            let sink = sink.clone();
            async move {
                sink.lock().unwrap().push(event);
                Ok::<Value, Error>(json!({}))
            }
        }),
    );
    engine.function(&probe, "probe::events").await;
    let observer = probe.observe(
        Source::function("iii-cloud::on-change")
            .filters(json!({"input.kind": {"$eq": "connection"}}))
            .capture([Capture::Output]),
        "probe::events",
    );
    tokio::time::timeout(Duration::from_secs(10), observer.ready())
        .await
        .unwrap()
        .expect("on-change accepts an observer");

    let waiting = call(&probe, "iii-cloud::connect", json!({"method": "browser"}))
        .await
        .unwrap();
    assert_eq!(waiting["status"], "waiting");
    assert_eq!(waiting["device"]["user_code"], "ABCD-1234");
    let mut status = Value::Null;
    for _ in 0..200 {
        status = call(&probe, "iii-cloud::status", json!({})).await.unwrap();
        if status["connection"]["status"] == "connected" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(status["connection"]["status"], "connected", "{status}");
    assert_eq!(
        vault
            .lock()
            .unwrap()
            .get("IIICLOUD_SESSION")
            .map(String::as_str),
        Some(TOKEN),
        "the vault has the token"
    );
    for _ in 0..100 {
        if seen
            .lock()
            .unwrap()
            .iter()
            .any(|e| e["output"]["terminal"] == true)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let events: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|e| e["output"].clone())
        .collect();
    assert!(
        events
            .iter()
            .any(|e| e["kind"] == "connection" && e["record"]["status"] == "connected"),
        "{events:?}"
    );
    // The token is in no output, event, state file or trace.
    let traces = call(&probe, "engine::traces::list", json!({}))
        .await
        .map(|v| v.to_string())
        .unwrap_or_default();
    let state = std::fs::read_to_string(ctx.store.dir().join("state.json")).unwrap();
    for text in [
        waiting.to_string(),
        status.to_string(),
        serde_json::to_string(&events).unwrap(),
        state,
        traces,
    ] {
        assert!(!text.contains(TOKEN));
    }
}

/// Every span payload the engine kept, as text.
/// A key connection, a selected environment with a workspace, and one check.
/// A key connection, production selected and a ready check, in a real git
/// checkout (a hand-off makes its worktree from it). Keep the repo alive.
fn seed_selected(ctx: &Ctx) -> support::repo::Repo {
    use iii_cloud::types::*;
    let repo = support::repo::repo();
    let ws = repo.checkout.clone();
    let (plan, _) = iii_cloud::check::plan_part(&json!({"can_deploy": true, "plan": {}}));
    ctx.store.update(|s| {
        let mut conn = Connection::signed_out("http://cloud.test");
        conn.status = ConnStatus::Connected;
        conn.method = Some(Method::ApiKey);
        conn.api_key = Some(ApiKeyRef {
            secret: "K".into(),
            team_id: "t".into(),
            environment_id: "e".into(),
        });
        s.connection = Some(conn);
        s.project = Some(Project {
            path: ws.to_string_lossy().into(),
            repository: "a/b".into(),
            checkout: Checkout {
                branch: None,
                head: "h".into(),
                changed_files: vec![],
                ahead: 0,
                not_served: None,
                live_as_another: vec![],
                unsent: None,
                branches: vec![],
            },
            team: None,
            teams: vec![],
            cloud_project: None,
            environment: Some(EnvironmentInfo {
                id: "e".into(),
                name: "production".into(),
                production: true,
                branch: "main".into(),
                manifest: None,
                url: None,
            }),
            environments: vec![],
            importable: None,
            github_access: None,
            cloud_projects: vec![],
            other_cloud_projects: vec![],
            default_branch: None,
            workspace: Some(Workspace {
                mode: WorkspaceMode::Checkout,
                path: ws.to_string_lossy().into(),
                branch: "main".into(),
                from_head: None,
                source: None,
                source_sha: None,
            }),
            fell_back_from: None,
        });
        s.put_check_for(
            Check {
                id: "chk".into(),
                environment_id: "e".into(),
                commit: "abc".into(),
                base: String::new(),
                checked_at: "t".into(),
                duration_ms: 0,
                plan,
                here: HerePart {
                    problems: 0,
                    iii_version: None,
                    accepts_cloud_block: true,
                },
                problems: vec![],
                run: None,
                ready: false,
                deployable: false,
                report: String::new(),
                manifest: None,
                handoff_id: None,
                commits: vec![],
                unsent: vec![],
                went_up: false,
            },
            true,
        );
    });
    repo
}

fn fake_fn(iii: &iii_sdk::IIIClient, id: &str, f: impl Fn(Value) -> Value + Send + Sync + 'static) {
    let f = Arc::new(f);
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: Value| {
            let f = f.clone();
            async move { Ok::<Value, Error>(f(req)) }
        }),
    );
}

/// A hand-off follows a session through a real engine: the worker calls the
/// session and harness functions by id, `status.agent` shows the work, and stop
/// reaches `harness::stop`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_handoff_follows_a_session_through_a_real_engine() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipped: III_ENGINE_BIN unset (the real-engine test did not run)");
        return;
    };
    let marker: Arc<Mutex<String>> = Arc::default();
    let stopped: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sessions = engine.client("fake-sessions").await;
    let created = chrono::Utc::now().timestamp_millis() + 60_000;
    // The chat is there once it has its first message: one without the marker is another's, and isn't read again.
    let m = marker.clone();
    fake_fn(&sessions, "session::list", move |_| {
        if m.lock().unwrap().is_empty() {
            return json!({"sessions": []});
        }
        json!({"sessions": [{"session_id": "s1", "status": "working", "created_at": created}]})
    });
    let m = marker.clone();
    fake_fn(&sessions, "session::messages", move |req| {
        if req["roles"] == json!(["user"]) {
            let text = format!("{}\nTake this to iii cloud.", m.lock().unwrap());
            return json!({"messages": [{"entry_id": "u", "message": {"role": "user", "content": [{"type": "text", "text": text}], "timestamp": 1}}]});
        }
        if req.get("after_entry_id").is_some_and(|v| !v.is_null()) {
            return json!({"messages": []});
        }
        json!({"messages": [{"entry_id": "a1", "message": {"role": "assistant", "content": [{"type": "function_call", "id": "c", "function_id": "f", "arguments": null}], "timestamp": 2}}]})
    });
    fake_fn(
        &sessions,
        "session::get",
        |_| json!({"meta": {"session_id": "s1", "status": "working", "updated_at": chrono::Utc::now().timestamp_millis()}}),
    );
    fake_fn(
        &sessions,
        "session::messages-tail",
        |_| json!({"messages": [{"entry_id": "a1", "message": {"role": "assistant", "content": [{"type": "function_call", "id": "c", "function_id": "f", "arguments": {"description": "Reading the compose file"}}], "timestamp": chrono::Utc::now().timestamp_millis()}}], "has_more": false}),
    );
    fake_fn(&sessions, "harness::ask::list", |_| json!({"entries": []}));
    let s = stopped.clone();
    fake_fn(&sessions, "harness::stop", move |req| {
        s.lock().unwrap().push(req);
        json!({"stopping": true})
    });

    let iii = engine.client("iii-cloud").await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        cloud_url: "http://cloud.test".into(),
        data_dir: dir.path().join("data").to_string_lossy().into_owned(),
        ..Config::default()
    };
    let store = Arc::new(Store::open(&cfg.data_path()));
    let ctx = Ctx::with_tick(
        Arc::new(RwLock::new(Arc::new(cfg))),
        store,
        Arc::new(IiiPlatform { iii: iii.clone() }),
        Some(Duration::from_millis(20)),
    );
    let _repo = seed_selected(&ctx);
    register_all(&iii, &ctx);
    let probe = engine.client("probe").await;
    engine.function(&probe, "iii-cloud::handoff").await;
    for id in ["session::list", "harness::stop"] {
        engine.function(&probe, id).await;
    }
    let hooks = || async {
        let listed = call(&probe, "engine::observers::list", json!({})).await;
        let listed = listed.unwrap()["observers"].as_array().unwrap().clone();
        let hears = |o: &Value| o["target"]["function_id"] == iii_cloud::heard::HEARD_FN;
        listed.into_iter().filter(hears).collect::<Vec<Value>>()
    };
    assert!(hooks().await.is_empty(), "no fix has a chat yet");
    // The other conversations are chosen by what is in them, and the engine takes that choice.
    let is_first = |o: &Value| o["target"]["function_id"] == iii_cloud::heard::FIRST_FN;
    let mut first = vec![];
    for _ in 0..200 {
        let listed = call(&probe, "engine::observers::list", json!({})).await;
        first = listed.unwrap()["observers"].as_array().unwrap().clone();
        first.retain(is_first);
        if !first.is_empty() {
            break;
        }
        // The worker asks for it as it starts, beside its functions.
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(first.len(), 1, "{first:?}");
    let filters = first[0]["filters"].to_string();
    assert!(filters.contains(r#""input.step":{"$eq":0}"#), "{filters}");
    // And how the person's work goes live is in the prompt of every one, once a folder here is of a project of iii cloud.
    ctx.store.update(|s| s.has_projects = true);
    let mut tells = vec![];
    for _ in 0..200 {
        let listed = call(&probe, "engine::observers::list", json!({})).await;
        tells = listed.unwrap()["observers"].as_array().unwrap().clone();
        tells.retain(|o| is_first(o) && o["args"]["inject_prompt"].is_string());
        if !tells.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(tells.len(), 1, "{tells:?}");
    let way = tells[0]["args"]["inject_prompt"].as_str().unwrap();
    assert!(
        way.contains("iii-cloud::publish { project: <its name> }"),
        "{way}"
    );
    let filters = tells[0]["filters"].to_string();
    assert!(filters.contains(r#""input.depth":{"$eq":0}"#), "{filters}");
    assert!(
        !filters.contains("generate"),
        "no word is read for it: {filters}"
    );
    let out = call(
        &probe,
        "iii-cloud::handoff",
        json!({"check_id": "chk", "kind": "ready"}),
    )
    .await
    .unwrap();
    *marker.lock().unwrap() = out["marker"].as_str().unwrap().to_string();
    let mut agent = Value::Null;
    for _ in 0..200 {
        agent = call(&probe, "iii-cloud::status", json!({})).await.unwrap()["agent"].clone();
        if agent["state"] == "working" && agent["steps"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(agent["state"], "working", "{agent}");
    assert_eq!(
        (agent["session_id"].as_str(), agent["current"].as_str()),
        (Some("s1"), Some("Reading the compose file"))
    );
    // The harness asks this worker before each step of this chat, and of no other; with the ids and who typed
    // the words, never what the chat says, and without waiting long for it.
    let heard = hooks().await;
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(heard[0]["function_id"], "harness::hook::on-pre-generate");
    let args = json!({ "sessions": ["s1"], "input": ["by_person"], "timeout_ms": 3000, "on_error": "fail_open" });
    assert_eq!(heard[0]["args"], args);
    let stop = call(&probe, "iii-cloud::handoff::stop", json!({"id": out["id"]}))
        .await
        .unwrap();
    assert_eq!(stop["stopping"], true);
    assert_eq!(stopped.lock().unwrap()[0]["session_id"], "s1");
}

/// Read-only probe of a real session on a real engine. Prints only the derived
/// `status.agent`, never a message. Ignored: it connects to the engine named by
/// IIICLOUD_PROBE_URL (and namespace IIICLOUD_PROBE_NAMESPACE) and reads the
/// session IIICLOUD_PROBE_SESSION; it sends nothing to the session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "reads a live engine: set IIICLOUD_PROBE_URL and IIICLOUD_PROBE_SESSION"]
async fn probe_a_live_session_prints_only_the_derived_agent_state() {
    let (Ok(url), Ok(session)) = (
        std::env::var("IIICLOUD_PROBE_URL"),
        std::env::var("IIICLOUD_PROBE_SESSION"),
    ) else {
        eprintln!("skipped: IIICLOUD_PROBE_URL / IIICLOUD_PROBE_SESSION unset");
        return;
    };
    let iii = Arc::new(iii_sdk::register_worker(
        &url,
        iii_sdk::InitOptions {
            metadata: Some(iii_sdk::runtime::WorkerMetadata {
                name: "iii-cloud-probe".into(),
                ..Default::default()
            }),
            namespace: std::env::var("IIICLOUD_PROBE_NAMESPACE").ok(),
            ..Default::default()
        },
    ));
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        data_dir: dir.path().join("data").to_string_lossy().into_owned(),
        ..Config::default()
    };
    let store = Arc::new(Store::open(&cfg.data_path()));
    let ctx = Ctx::new(
        Arc::new(RwLock::new(Arc::new(cfg))),
        store,
        Arc::new(IiiPlatform { iii: iii.clone() }),
    );
    use iii_cloud::types::*;
    let agent = AgentState {
        handoff_id: "probe".into(),
        kind: None,
        session_id: Some(session),
        state: AgentPhase::Starting,
        started_at: "t".into(),
        last_activity_at: None,
        steps: 0,
        current: None,
        question: None,
        working_on: vec![],
        note: None,
        waiting_for: None,
        question_source: None,
        approval: None,
        studying: false,
        went_up: false,
        problem_ids: vec![],
        draft: false,
        unreachable: false,
        chat_unsupported: false,
        pr_open: None,
        environment_id: None,
        path: None,
        cloud_project_id: None,
        intent: Intent::Fix,
        context: None,
    };
    ctx.store.update(|s| {
        s.handoffs.push(Handoff {
            id: "probe".into(),
            marker: "probe".into(),
            environment_id: "e".into(),
            check_id: Some("c".into()),
            kind: HandoffKind::Ready,
            deployment_id: None,
            mode: None,
            asked_at_ms: 0,
            agent,
            checked: true,
            pending_text: None,
            workspace_path: String::new(),
            branch: String::new(),
            team_id: String::new(),
            env: None,
            candidate: false,
            worktree_note: None,
            continues: 0,
            continued_on: None,
            continue_at_ms: None,
            continue_refused: false,
            check_failures: 0,
            waited_run: None,
            person_check: None,
            person_check_told: None,
            person_check_sent: None,
            bound_session: None,
            fix: None,
            next: None,
            aside: None,
            asides: vec![],
            leave: Leave::default(),
            went_up: None,
            live: Default::default(),
        });
    });
    let state = iii_cloud::handoff::poll_now(&ctx, "probe")
        .await
        .expect("the probe hand-off");
    println!(
        "status.agent = {}",
        serde_json::to_string_pretty(&state).unwrap()
    );
}

/// A hand-off that ended, with its chat.
fn previous() -> iii_cloud::types::Handoff {
    use iii_cloud::types::*;
    Handoff {
        id: "prev".into(),
        marker: "m".into(),
        environment_id: "e".into(),
        check_id: Some("chk".into()),
        kind: HandoffKind::Ready,
        deployment_id: None,
        mode: None,
        asked_at_ms: 0,
        agent: AgentState {
            handoff_id: "prev".into(),
            kind: Some(HandoffKind::Ready),
            session_id: Some("s1".into()),
            state: AgentPhase::Done,
            started_at: "t".into(),
            last_activity_at: None,
            steps: 0,
            current: None,
            question: None,
            working_on: vec![],
            note: None,
            waiting_for: None,
            question_source: None,
            approval: None,
            studying: false,
            went_up: false,
            problem_ids: vec![],
            draft: false,
            unreachable: false,
            chat_unsupported: false,
            pr_open: None,
            environment_id: None,
            path: None,
            cloud_project_id: None,
            intent: Intent::Fix,
            context: None,
        },
        checked: true,
        pending_text: None,
        workspace_path: String::new(),
        branch: String::new(),
        team_id: String::new(),
        env: None,
        candidate: false,
        worktree_note: None,
        continues: 0,
        continued_on: None,
        continue_at_ms: None,
        continue_refused: false,
        check_failures: 0,
        waited_run: None,
        person_check: None,
        person_check_told: None,
        person_check_sent: None,
        bound_session: None,
        fix: None,
        next: None,
        aside: None,
        asides: vec![],
        leave: Leave::default(),
        went_up: None,
        live: Default::default(),
    }
}

/// What tells an order of iii cloud from what anybody else asks for, and a permission that was taken back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_control_plane_is_told_apart_and_a_change_of_its_permissions_is_heard() {
    use iii_cloud::ctx::Platform;
    use iii_cloud::types::{AskedFrom, CloudOrder};
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipped: III_ENGINE_BIN unset (the real-engine test did not run)");
        return;
    };
    let iii = engine.client("iii-cloud").await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        cloud_url: "http://cloud.test".into(),
        data_dir: dir.path().join("data").to_string_lossy().into_owned(),
        ..Config::default()
    };
    let store = Arc::new(Store::open(&cfg.data_path()));
    let plat = Arc::new(IiiPlatform { iii: iii.clone() });
    let ctx = Ctx::new(Arc::new(RwLock::new(Arc::new(cfg))), store, plat.clone());
    register_all(&iii, &ctx);
    iii.register_function(
        "iii-cloud::by-control-plane",
        RegisterFunction::new_async(move |_: Value| {
            let plat = plat.clone();
            async move { Ok::<Value, Error>(json!(plat.control_plane_calls().await)) }
        }),
    );

    let control_plane = engine.client("control-plane").await;
    fake_fn(&control_plane, "control-plane::status", |_| json!({}));
    fake_fn(
        &control_plane,
        "control-plane::remote::order",
        |order| json!({ "accepted": true, "permitted": order["work_id"] != "work-1" }),
    );
    let changed = "control-plane::on-federation-changed";
    fake_fn(&control_plane, changed, |event| event);
    let probe = engine.client("probe").await;
    for id in [
        "iii-cloud::by-control-plane",
        "control-plane::status",
        "control-plane::remote::order",
        changed,
    ] {
        engine.function(&probe, id).await;
    }
    for (client, itself) in [(&control_plane, true), (&probe, false)] {
        let by = call(client, "iii-cloud::by-control-plane", json!({})).await;
        assert_eq!(by.unwrap(), json!(itself));
    }

    ctx.store.update(|s| {
        for work_id in ["work-1", "work-2"] {
            let mut h = previous();
            h.id = work_id.into();
            h.agent.state = iii_cloud::types::AgentPhase::Working;
            h.leave.from = AskedFrom::Cloud;
            h.leave.order = Some(CloudOrder {
                work_id: work_id.into(),
                project_id: "p1".into(),
            });
            s.handoffs.push(h);
        }
    });
    let over = || -> Vec<bool> {
        ctx.store
            .read(|s| s.handoffs.iter().map(|h| h.leave.over).collect())
    };
    for _ in 0..50 {
        call(&control_plane, changed, json!({ "revision": 1 }))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        if over()[0] {
            break;
        }
    }
    assert_eq!(over(), [true, false], "only the order taken back");
}

/// A follow-up hand-off is sent into the existing chat with `harness::send`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follow_up_handoff_is_delivered_with_harness_send() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipped: III_ENGINE_BIN unset (the real-engine test did not run)");
        return;
    };
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let fake = engine.client("fake-chat").await;
    fake_fn(
        &fake,
        "session::get",
        |_| json!({"meta": {"session_id": "s1", "status": "idle", "updated_at": 1, "metadata": {"model": "openai::gpt-x"}}}),
    );
    fake_fn(&fake, "session::list", |_| json!({"sessions": []}));
    fake_fn(&fake, "harness::ask::list", |_| json!({"entries": []}));
    let log = sent.clone();
    fake_fn(&fake, "harness::send", move |req| {
        log.lock().unwrap().push(req);
        json!({"session_id": "s1", "turn_id": "t1"})
    });
    let iii = engine.client("iii-cloud").await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        cloud_url: "http://cloud.test".into(),
        data_dir: dir.path().join("data").to_string_lossy().into_owned(),
        ..Config::default()
    };
    let store = Arc::new(Store::open(&cfg.data_path()));
    let ctx = Ctx::with_tick(
        Arc::new(RwLock::new(Arc::new(cfg))),
        store,
        Arc::new(IiiPlatform { iii: iii.clone() }),
        Some(Duration::from_millis(20)),
    );
    let _repo = seed_selected(&ctx);
    // The previous hand-off already has its chat.
    ctx.store.update(|s| s.handoffs.push(previous()));
    register_all(&iii, &ctx);
    let probe = engine.client("probe").await;
    for id in ["iii-cloud::handoff", "harness::send", "session::get"] {
        engine.function(&probe, id).await;
    }
    let out = call(
        &probe,
        "iii-cloud::handoff",
        json!({"check_id": "chk", "kind": "pull_request", "text": "Open the pull request."}),
    )
    .await
    .unwrap();
    assert_eq!(
        (out["delivered"].as_bool(), out["session_id"].as_str()),
        (Some(true), Some("s1"))
    );
    let req = sent.lock().unwrap()[0].clone();
    assert_eq!(req["session_id"], "s1");
    assert_eq!(
        (req["model"].as_str(), req["provider"].as_str()),
        (Some("gpt-x"), Some("openai"))
    );
    assert!(
        req["message"]
            .as_str()
            .unwrap()
            .ends_with("Open the pull request.")
    );
    assert!(req["options"].get("agent").is_none());
    let status = call(&probe, "iii-cloud::status", json!({})).await.unwrap();
    assert_eq!(status["agent"]["kind"], "pull_request");
}

/// Who calls crosses a real engine: the harness's mark on an agent's call keeps it from the person's functions, and
/// tells one chat's hand-off from another's. A payload that carries the mark is only a payload.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agents_call_is_told_from_the_persons_through_a_real_engine() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipped: III_ENGINE_BIN unset (the real-engine test did not run)");
        return;
    };
    let s = support::live::setup().await;
    let (id, chat) = s.trusted().await;
    let iii = engine.client("iii-cloud").await;
    register(&iii, &s);
    let probe = engine.client("probe").await;
    for id in ["iii-cloud::handoff::reach", "iii-cloud::auto::rollback"] {
        engine.function(&probe, id).await;
    }
    let ask = |function: &str, payload: Value, session: Option<&str>| {
        let request = iii_sdk::CallRequest {
            function_id: function.into(),
            payload,
            action: None,
            timeout_ms: Some(10_000),
        };
        let mark = session.map_or(Value::Null, |s| json!({"__harness_session": s}));
        let probe = probe.clone();
        async move { probe.call(request.metadata(mark)).await }
    };
    let screen = screen(&engine, support::live::SCREEN).await;
    // The person said `production`, then takes it back. The agent can't have it again, whatever it writes.
    let reach = |to: &str| json!({"handoff_id": id, "reach": to});
    ask("iii-cloud::handoff::reach", reach("prepare"), None)
        .await
        .unwrap();
    let e = ask(
        "iii-cloud::handoff::reach",
        reach("production"),
        Some(&chat),
    )
    .await;
    assert_eq!(remote_code(e.unwrap_err()), "PERSON_ONLY");
    assert_eq!(
        s.handoff(&id).live.reach,
        Some(iii_cloud::power::Reach::Prepare)
    );
    // Nor can a call without a mark that isn't from a screen.
    let e = ask("iii-cloud::handoff::reach", reach("production"), None).await;
    assert_eq!(remote_code(e.unwrap_err()), "PERSON_ONLY");
    press(&screen, &id).await.unwrap();
    let back = |forged: Option<&str>| {
        let mut r = json!({"handoff_id": id, "deployment_id": support::live::V1, "why": "It broke orders.",
            "expected_serving": support::live::V2});
        if let Some(chat) = forged {
            r["metadata"] = json!({"__harness_session": chat});
        }
        r
    };
    for (payload, session, code) in [
        (back(None), None, "NOT_YOUR_HANDOFF"),
        (back(None), Some("chat-of-another"), "NOT_YOUR_HANDOFF"),
        (
            back(Some(&chat)),
            Some("chat-of-another"),
            "INVALID_REQUEST",
        ),
    ] {
        let e = ask("iii-cloud::auto::rollback", payload, session).await;
        assert_eq!(remote_code(e.unwrap_err()), code);
    }
    assert!(s.handoff(&id).live.acts.is_empty());
    let d = ask("iii-cloud::auto::rollback", back(None), Some(&chat))
        .await
        .unwrap();
    assert_eq!(d["commit"]["sha"], json!(s.v1));
    assert_eq!(s.handoff(&id).live.acts.len(), 1);
}
