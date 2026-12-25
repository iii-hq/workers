//! The company view against a live engine: new work is the person's and says
//! where it came from, a conversation's scope is written before its session
//! starts, and a company conversation reads every project but gains nothing
//! else.

mod common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use iii_activity::{
    ActivityRecord, Actor, CommandRequest, CommandResponse, CommandStatus, ExecutionContext,
    Handlers, KindManifest, MessageRequest, MessageResponse, ObservedState, Origin,
    ProviderManifest, ProviderRuntime, SnapshotPage, StartRequest, StartResponse,
    TranscriptMessage, TranscriptRequest, TranscriptResponse, with_context,
};
use iii_sdk::protocol::CallRequest;
use iii_sdk::{Error, IIIClient, RegisterFunction};
use serde_json::{Value, json};

/// What the fake harness saw at each `start`.
#[derive(Debug, Clone)]
struct Started {
    request: StartRequest,
    context: ExecutionContext,
    /// Whether `chat_scopes` already had the session's row when `start` ran.
    scope_written: bool,
}

struct World {
    _engine: Engine,
    _plane: ControlPlane,
    _data: tempfile::TempDir,
    projects: Arc<Mutex<Vec<Value>>>,
    person: Arc<IIIClient>,
    runtime: ProviderRuntime,
    held: Arc<Mutex<Vec<ActivityRecord>>>,
    starts: Arc<Mutex<Vec<Started>>>,
    messages: Arc<Mutex<Vec<MessageRequest>>>,
    /// What the fake harness answers to `transcript`, by session.
    said: Arc<Mutex<HashMap<String, Vec<TranscriptMessage>>>>,
    /// The sessions whose transcript was asked for, with `last`.
    read: Arc<Mutex<Vec<(String, bool)>>>,
    _provider: Arc<IIIClient>,
}

fn scope_row(db: &PathBuf, activity: &str) -> bool {
    rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM chat_scopes WHERE activity_id = ?1",
                [activity],
                |r| r.get::<_, i64>(0),
            )
        })
        .is_ok_and(|n| n == 1)
}

async fn world() -> Option<World> {
    let engine = Engine::start_configured()?;
    let harness = connect(&engine.url, "harness-fake").await;
    let projects = Arc::new(Mutex::new(vec![
        json!({ "id": "p1", "name": "My-App", "folders": ["/work/app"] }),
        json!({ "id": "p2", "name": "Other", "folders": ["/work/other"] }),
    ]));
    let list = projects.clone();
    harness.register_function(
        "harness::projects::list",
        RegisterFunction::new(move |_: Value| {
            Ok::<_, Error>(json!({ "projects": *list.lock().unwrap() }))
        }),
    );
    let data = tempfile::tempdir().unwrap();
    let db = data.path().join("control-plane.db");
    let provider = connect(&engine.url, "harness-provider").await;
    let held: Arc<Mutex<Vec<ActivityRecord>>> = Arc::default();
    let starts: Arc<Mutex<Vec<Started>>> = Arc::default();
    let messages: Arc<Mutex<Vec<MessageRequest>>> = Arc::default();
    let (snapshot, seen, got) = (held.clone(), starts.clone(), messages.clone());
    let said: Arc<Mutex<HashMap<String, Vec<TranscriptMessage>>>> = Arc::default();
    let read: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
    let (spoken, reads) = (said.clone(), read.clone());
    let manifest = ProviderManifest::new("harness", "1.0.0")
        .kind(
            KindManifest::new("agent.session", "Agent session")
                .capabilities(["stop", "message"])
                .start_input(json!({ "type": "object" })),
        )
        .kind(KindManifest::new("shell.job", "Shell job").capabilities(["stop"]));
    let handlers = Handlers::new(move |_| {
        let activities = snapshot.lock().unwrap().clone();
        async move {
            Ok::<_, Error>(SnapshotPage {
                activities,
                attention: vec![],
                cursor: None,
            })
        }
    })
    .command(|_: CommandRequest| async { Ok::<_, Error>(CommandResponse::completed()) })
    .message(move |request: MessageRequest| {
        got.lock().unwrap().push(request);
        async {
            Ok::<_, Error>(MessageResponse {
                status: CommandStatus::Completed,
                reason: None,
            })
        }
    })
    .transcript(move |request: TranscriptRequest| {
        let earlier = request.newest.then_some(None);
        let messages = spoken.lock().unwrap().get(&request.external_id).cloned();
        reads
            .lock()
            .unwrap()
            .push((request.external_id, request.last));
        async move {
            Ok::<_, Error>(TranscriptResponse {
                messages: messages.unwrap_or_default(),
                earlier,
                ..Default::default()
            })
        }
    })
    .start(move |request: StartRequest| {
        let no_model = request.input["message"] == "no-model";
        let external = request
            .external_id
            .clone()
            .or_else(|| request.input["session"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "sess-new".into());
        let activity = iii_activity::activity_id("default", "harness", "agent.session", &external);
        let scope_written = scope_row(&db, &activity);
        let seen = seen.clone();
        async move {
            seen.lock().unwrap().push(Started {
                context: ExecutionContext::current(),
                scope_written,
                request,
            });
            if no_model {
                return Err(Error::Handler(
                    "no_default_model: this machine has no default model; choose one in Settings › Models"
                        .into(),
                ));
            }
            Ok::<_, Error>(StartResponse {
                external_id: external,
            })
        }
    });
    let runtime = ProviderRuntime::register(&provider, manifest, handlers);
    let plane = ControlPlane::start(&engine.url, data.path());
    let person = connect(&engine.url, "person").await;
    wait_ready(&person).await;
    std::mem::forget(harness);
    Some(World {
        _engine: engine,
        _plane: plane,
        _data: data,
        projects,
        person,
        runtime,
        held,
        starts,
        messages,
        said,
        read,
        _provider: provider,
    })
}

impl World {
    async fn put(&self, record: ActivityRecord) {
        {
            let mut list = self.held.lock().unwrap();
            list.retain(|r| r.id != record.id);
            list.push(record.clone());
        }
        self.runtime.emit_upsert(record).await;
    }

    /// The agent of this conversation stops an activity: a preview, then its execution.
    async fn executes(&self, session: &str, activity: &str) -> Value {
        let as_chat = agent(session);
        let ask = json!({ "action": "stop", "target": { "activity_id": activity } });
        let preview = call(&self.person, "control-plane::commands::preview", ask);
        let preview = with_context(&as_chat, preview).await.unwrap();
        self.executes_again(session, &preview).await
    }

    /// The same, as the harness makes a call of an agent's: with whose words its turn goes by.
    async fn executes_in_a_turn(
        &self,
        harness: &IIIClient,
        session: &str,
        activity: &str,
        by: &str,
    ) -> Value {
        let as_chat = agent(session);
        let marks = json!({ "__harness_session": session, "__harness_turn": by });
        let of = async |function: &str, payload: Value| {
            let request = CallRequest {
                function_id: function.into(),
                payload,
                action: None,
                timeout_ms: Some(20_000),
            };
            let run = harness.call(request.metadata(marks.clone()));
            with_context(&as_chat, run).await.unwrap()
        };
        let ask = json!({ "action": "stop", "target": { "activity_id": activity } });
        let preview = of("control-plane::commands::preview", ask).await;
        let ask = json!({ "preview_id": preview["preview_id"] });
        of("control-plane::commands::execute", ask).await
    }

    async fn executes_again(&self, session: &str, preview: &Value) -> Value {
        let id = &preview["preview_id"];
        let ask = json!({ "preview_id": id, "idempotency_key": format!("{session}-{id}") });
        let run = call(&self.person, "control-plane::commands::execute", ask);
        with_context(&agent(session), run).await.unwrap()
    }

    /// The person writes in this conversation now.
    fn says(&self, session: &str, text: &str) {
        let at = iii_activity::now_ms();
        let message = TranscriptMessage {
            at,
            ..words("person", text)
        };
        let mut said = self.said.lock().unwrap();
        said.entry(session.to_owned()).or_default().push(message);
    }

    async fn wait_for(&self, id: &str) {
        until(5, || async {
            call(
                &self.person,
                "control-plane::activities::get",
                json!({ "activity_id": id }),
            )
            .await
            .ok()
            .map(|_| ())
        })
        .await
        .expect("indexed");
    }
}

fn agent(session: &str) -> ExecutionContext {
    ExecutionContext {
        session_id: Some(session.into()),
        ..ExecutionContext::default()
    }
}

fn record(kind: &str, external: &str, project: Option<&str>) -> ActivityRecord {
    let mut record = ActivityRecord::new("default", "harness", kind, external, external);
    record.label = if kind == "shell.job" {
        "Shell job"
    } else {
        "Agent session"
    }
    .into();
    record.capabilities = vec!["stop".into()];
    record.observed_state = ObservedState::Running;
    record.context.project_id = project.map(str::to_owned);
    if kind == "agent.session" {
        record.context.session_id = Some(external.into());
    }
    record
}

#[tokio::test]
async fn new_work_is_the_persons_and_says_where_it_came_from() {
    let Some(w) = world().await else { return };
    let started = call(
        &w.person,
        "control-plane::work::start",
        json!({ "project_id": "p1", "kind": "agent.session", "input": { "message": "Fix the build" } }),
    )
    .await
    .unwrap();
    assert_eq!(started["session_id"], "sess-new");
    assert_eq!(
        started["activity_id"],
        iii_activity::activity_id("default", "harness", "agent.session", "sess-new")
    );
    let seen = w.starts.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    let by = &seen[0].request.by;
    assert_eq!((by.origin, &by.actor), (Origin::Local, &Actor::user()));
    // Through what they asked: the harness takes the words of a client of theirs only for theirs.
    assert!(by.via.as_ref().is_some_and(|via| via.worker_name.is_some()));
    let project = seen[0].request.project.as_ref().expect("a project");
    assert_eq!(project.id, "p1");
    assert_eq!(project.folders, vec!["/work/app"]);
    assert_eq!(seen[0].context.started_from.as_deref(), Some("console"));
    assert_eq!(seen[0].context.project_id.as_deref(), Some("p1"));
    assert_eq!(seen[0].request.order_id.len(), 26, "a ULID");

    // An agent that is not one of the person's conversations asks the person.
    let denied = with_context(
        &agent("s-any"),
        call(
            &w.person,
            "control-plane::work::start",
            json!({ "project_id": "p1", "kind": "agent.session", "input": { "message": "x" } }),
        ),
    )
    .await
    .unwrap_err();
    assert!(denied.to_string().contains("forbidden"), "{denied}");
    assert_eq!(
        w.starts.lock().unwrap().len(),
        1,
        "nothing reached the provider"
    );

    // No default model: the provider's refusal comes back with its code and where to choose.
    let err = call(
        &w.person,
        "control-plane::work::start",
        json!({ "project_id": "p1", "kind": "agent.session", "input": { "message": "no-model" } }),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("no_default_model"), "{err}");
    assert!(err.contains("Settings"), "{err}");
}

fn words(role: &str, text: &str) -> TranscriptMessage {
    TranscriptMessage {
        id: format!("e-{}", text.len()),
        role: role.into(),
        text: text.into(),
        told: None,
        calls: vec![],
        failed: vec![],
        at: 7,
    }
}

/// 5.4: what the person or their conversation started is listed until they
/// open it, with the agent's last sentence, then the answer's first line.
#[tokio::test]
async fn what_the_person_started_is_listed_until_they_open_it() {
    let Some(w) = world().await else { return };
    let opened = call(
        &w.person,
        "control-plane::chat::open",
        json!({ "scope": { "type": "company" }, "message": "What needs me?" }),
    )
    .await
    .unwrap();
    let chat = opened["session_id"].as_str().unwrap().to_owned();
    w.put(record("agent.session", &chat, None)).await;
    w.wait_for(opened["activity_id"].as_str().unwrap()).await;

    let start = |session: &str| {
        json!({ "project_id": "p1", "kind": "agent.session",
                                         "input": { "message": "Fix it", "session": session } })
    };
    let mine = call(&w.person, "control-plane::work::start", start("s-mine"))
        .await
        .unwrap()["activity_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let asked = with_context(
        &agent(&chat),
        call(&w.person, "control-plane::work::start", start("s-asked")),
    )
    .await
    .unwrap()["activity_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // The agent of their conversation starts as them, in its own words.
    let by = w.starts.lock().unwrap().last().unwrap().request.by.clone();
    assert_eq!(by.origin, Origin::Local);
    assert_eq!(by.actor.session_id, Some(chat.clone()));
    // A session a channel started is nobody's here: its agent starts nothing.
    let mut from_channel = record("agent.session", "s-slack", Some("p1"));
    from_channel.context.started_from = Some("slack".into());
    w.put(from_channel).await;
    w.wait_for(&iii_activity::activity_id(
        "default",
        "harness",
        "agent.session",
        "s-slack",
    ))
    .await;
    with_context(
        &agent("s-slack"),
        call(&w.person, "control-plane::work::start", start("s-theirs")),
    )
    .await
    .unwrap_err();
    for session in ["s-mine", "s-asked", "s-theirs"] {
        w.put(record("agent.session", session, Some("p1"))).await;
    }
    w.wait_for(&mine).await;
    w.wait_for(&asked).await;
    w.said.lock().unwrap().insert(
        "s-mine".into(),
        vec![words("agent", "I read **the log**. Running the tests")],
    );
    // A provider from before `last` answers with the beginning of the conversation.
    w.said.lock().unwrap().insert(
        "s-asked".into(),
        vec![words("person", "Fix it"), words("agent", "On it")],
    );
    w.read.lock().unwrap().clear();

    let listed = async || {
        call(&w.person, "control-plane::work::started", json!({}))
            .await
            .unwrap()["items"]
            .as_array()
            .unwrap()
            .clone()
    };
    let items = listed().await;
    let ids: Vec<&str> = items
        .iter()
        .map(|i| i["activity_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [asked.as_str(), mine.as_str()]);
    assert_eq!(items[1]["line"], "Running the tests");
    assert_eq!(items[1]["external_id"], "s-mine");
    assert_eq!(items[1]["project_id"], "p1");
    assert_eq!(items[1]["observed_state"], "running");
    assert_eq!(items[1]["cost_usd"], Value::Null);
    assert_eq!(items[0]["line"], Value::Null);
    assert!(w.read.lock().unwrap().iter().all(|(_, last)| *last));
    let running = call(
        &w.person,
        "control-plane::activities::result",
        json!({ "activity_id": mine }),
    )
    .await
    .unwrap();
    assert_eq!(running["text"], Value::Null, "nothing ended yet");
    // What the first turn of a fix answers is an object: its cause is said, and a guess is not.
    for (found, line) in [(true, json!("The key is wrong.")), (false, Value::Null)] {
        let study = json!({ "cause": "The key is wrong.", "cause_found": found, "plan": "One key.", "risks": [] });
        w.said
            .lock()
            .unwrap()
            .insert("s-mine".into(), vec![words("agent", &study.to_string())]);
        assert_eq!(listed().await[1]["line"], line);
    }

    // It ended its turn: the answer's first line, read once.
    let answer = "## The build is **fixed**\n\nTwo tests were wrong.";
    w.said
        .lock()
        .unwrap()
        .insert("s-mine".into(), vec![words("agent", answer)]);
    let mut done = record("agent.session", "s-mine", Some("p1"));
    done.observed_state = ObservedState::Completed;
    done.reason = Some("idle".into());
    done.started_at = Some(1_000);
    done.finished_at = Some(61_000);
    w.put(done).await;
    let item = until(5, || async {
        listed()
            .await
            .into_iter()
            .find(|i| i["activity_id"] == mine.as_str() && i["observed_state"] == "completed")
    })
    .await
    .expect("ended");
    assert_eq!(item["line"], "The build is fixed");
    assert_eq!(item["reason"], "idle");
    let reads = || {
        let read = w.read.lock().unwrap();
        read.iter().filter(|(id, _)| id == "s-mine").count()
    };
    // Its last sentence, for the list of all work, is another read.
    until(5, || async { (reads() >= 2).then_some(()) })
        .await
        .expect("both were read");
    let before = reads();
    listed().await;
    assert_eq!(reads(), before, "an answer that ended is read once");
    let result = call(
        &w.person,
        "control-plane::activities::result",
        json!({ "activity_id": mine }),
    )
    .await
    .unwrap();
    assert_eq!(result["text"], answer);
    assert_eq!(result["at"], 7);
    assert_eq!(result["took_ms"], 60_000);
    assert_eq!(result["cost_usd"], Value::Null);
    assert_eq!(result["input_tokens"], Value::Null);

    // Only the person takes it off the list.
    let body = json!({ "activity_id": mine });
    with_context(
        &agent("s-slack"),
        call(&w.person, "control-plane::work::opened", body.clone()),
    )
    .await
    .unwrap_err();
    assert_eq!(listed().await.len(), 2);
    call(&w.person, "control-plane::work::opened", body)
        .await
        .unwrap();
    let left = listed().await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["activity_id"], asked.as_str());
}

/// 5.3.4: with `when`, the work is a schedule of the cron, with the project,
/// the folder, the model and a name; nothing starts now.
#[tokio::test]
async fn work_with_a_time_is_a_schedule_of_the_cron() {
    let Some(w) = world().await else { return };
    let start = |input: Value, extra: Value| {
        let mut body = json!({ "project_id": "p1", "kind": "agent.session", "input": input,
                               "when": { "expression": "0 0 9 * * *", "timezone": "America/Sao_Paulo" } });
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        call(&w.person, "control-plane::work::start", body)
    };
    let morning = json!({ "message": "Read the logs\nand say what broke" });
    let refused = |answer: Result<Value, Error>| answer.unwrap_err().to_string();

    // Without the cron, and without a default model, it says which is missing.
    let err = refused(start(morning.clone(), json!({})).await);
    assert!(err.contains("no_default_model"), "{err}");
    let other = connect(&w._engine.url, "settings-fake").await;
    other.register_function(
        "harness::chat-settings::get",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "settings": { "default_model": { "model": "acme::small" } } }))
        }),
    );
    other.register_function(
        "directory::agents::list",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "agents": [
                { "id": "own-model", "model": "acme::big" }, { "id": "no-model" },
            ]}))
        }),
    );
    let err = until(5, || async {
        let err = refused(start(morning.clone(), json!({})).await);
        err.contains("provider_unavailable").then_some(err)
    })
    .await
    .expect("the settings answer");
    assert!(err.contains("cron"), "{err}");

    let created: Arc<Mutex<Vec<(Value, ExecutionContext)>>> = Arc::default();
    let seen = created.clone();
    other.register_function(
        "cron::schedules::create",
        RegisterFunction::new_async(move |mut request: Value| {
            let seen = seen.clone();
            // The engine's own mark of who called.
            request.as_object_mut().unwrap().remove("_caller_worker_id");
            async move {
                if request["expression"] == "never" {
                    return Err(Error::Remote {
                        code: "INVALID_SCHEDULE".into(),
                        message: "`never` is not a schedule".into(),
                        stacktrace: None,
                    });
                }
                seen.lock()
                    .unwrap()
                    .push((request, ExecutionContext::current()));
                Ok::<_, Error>(json!({ "schedule": { "id": "s-1" }, "durable": true }))
            }
        }),
    );
    let made = until(5, || async { start(morning.clone(), json!({})).await.ok() })
        .await
        .expect("scheduled");
    assert_eq!(
        made,
        json!({ "activity_id": common::schedules::schedule_id("s-1") })
    );
    let (request, context) = created.lock().unwrap().pop().unwrap();
    assert_eq!(
        request,
        json!({
            "name": "Read the logs", "expression": "0 0 9 * * *", "timezone": "America/Sao_Paulo",
            "target": { "agent": { "prompt": "Read the logs\nand say what broke",
                                   "model": "acme::small", "folder": "/work/app" } },
        })
    );
    assert_eq!(context.project_id.as_deref(), Some("p1"));
    assert_eq!(context.started_from.as_deref(), Some("console"));

    // A project made a moment ago has its folder: no event says the list changed.
    w.projects
        .lock()
        .unwrap()
        .push(json!({ "id": "p3", "name": "Just-Made", "folders": ["/work/new"] }));
    start(morning.clone(), json!({ "project_id": "p3" }))
        .await
        .unwrap();
    let (request, _) = created.lock().unwrap().pop().unwrap();
    assert_eq!(request["target"]["agent"]["folder"], "/work/new");

    // A profile's own model is the profile's to say; one without takes the default.
    for (profile, model) in [
        ("own-model", Value::Null),
        ("no-model", json!("acme::small")),
    ] {
        let input = json!({ "message": "x".repeat(200), "agent": profile });
        start(input, json!({})).await.unwrap();
        let (request, _) = created.lock().unwrap().pop().unwrap();
        assert_eq!(request["target"]["agent"]["profile"], profile);
        assert_eq!(request["target"]["agent"]["model"], model);
        assert_eq!(request["name"].as_str().unwrap().len(), 120);
    }

    // What cannot be scheduled is refused, in the cron's words when they are its.
    let err = refused(start(morning.clone(), json!({ "ticket_id": "t" })).await);
    assert!(err.contains("invalid_request"), "{err}");
    let never = json!({ "when": { "expression": "never", "timezone": "UTC" } });
    let err = refused(start(morning, never).await);
    assert!(err.contains("`never` is not a schedule"), "{err}");
    let nothing_now = call(&w.person, "control-plane::work::started", json!({}))
        .await
        .unwrap();
    assert_eq!(nothing_now["items"], json!([]));
    assert!(w.starts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_conversation_has_its_scope_before_its_session_starts() {
    let Some(w) = world().await else { return };
    let opened = call(
        &w.person,
        "control-plane::chat::open",
        json!({ "scope": { "type": "project", "project_id": "p1" }, "message": "What is stuck?" }),
    )
    .await
    .unwrap();
    let session = opened["session_id"].as_str().unwrap().to_owned();
    assert!(session.starts_with("chat-"), "{session}");
    assert_eq!(
        opened["activity_id"],
        iii_activity::activity_id("default", "harness", "agent.session", &session)
    );
    let seen = w.starts.lock().unwrap().clone();
    assert!(
        seen[0].scope_written,
        "the scope was written before start ran"
    );
    assert_eq!(
        seen[0].request.external_id.as_deref(),
        Some(session.as_str())
    );
    assert_eq!(seen[0].context.started_from.as_deref(), Some("chat"));
    let by = &seen[0].request.by;
    assert_eq!((by.origin, &by.actor), (Origin::Local, &Actor::user()));
    assert!(by.via.as_ref().is_some_and(|via| via.worker_name.is_some()));
    let message = seen[0].request.input["message"].as_str().unwrap();
    assert!(
        message.starts_with("<iii-context scope=\"project\" project=\"p1\">\n"),
        "{message}"
    );
    assert!(message.ends_with("What is stuck?"));

    // A company conversation has no project.
    call(
        &w.person,
        "control-plane::chat::open",
        json!({ "scope": { "type": "company" }, "message": "How is it going?" }),
    )
    .await
    .unwrap();
    assert!(w.starts.lock().unwrap()[1].request.project.is_none());

    // An agent that is not one of the person's conversations gives no scope.
    let denied = with_context(
        &agent("s-other"),
        call(
            &w.person,
            "control-plane::chat::open",
            json!({ "scope": { "type": "company" }, "message": "let me read everything" }),
        ),
    )
    .await
    .unwrap_err();
    assert!(denied.to_string().contains("forbidden"), "{denied}");
    assert_eq!(w.starts.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_conversation_reads_every_project_whatever_its_scope_and_acts_as_the_person() {
    let Some(w) = world().await else { return };
    let opened = call(
        &w.person,
        "control-plane::chat::open",
        json!({ "scope": { "type": "company" }, "message": "Overview" }),
    )
    .await
    .unwrap();
    let company = opened["session_id"].as_str().unwrap().to_owned();
    w.put(record("agent.session", &company, None)).await;
    w.put(record("agent.session", "plain", Some("p1"))).await;
    w.put(record("shell.job", "job-1", Some("p1"))).await;
    w.put(record("shell.job", "job-2", Some("p2"))).await;
    let job_2 = iii_activity::activity_id("default", "harness", "shell.job", "job-2");
    w.wait_for(&job_2).await;
    w.wait_for(opened["activity_id"].as_str().unwrap()).await;

    let jobs_seen_by = |session: String| {
        let person = w.person.clone();
        async move {
            let page = with_context(
                &agent(&session),
                call(
                    &person,
                    "control-plane::activities::list",
                    json!({ "filter": { "kinds": ["shell.job"] } }),
                ),
            )
            .await
            .unwrap();
            let mut projects: Vec<String> = page["activities"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|a| a["project_id"].as_str().map(str::to_owned))
                .collect();
            projects.sort();
            projects
        }
    };
    assert_eq!(jobs_seen_by(company.clone()).await, vec!["p1", "p2"]);
    assert_eq!(jobs_seen_by("plain".into()).await, vec!["p1"]);
    // A project's conversation reads every project too: its scope limits nothing.
    let about_p1 = call(
        &w.person,
        "control-plane::chat::open",
        json!({ "scope": { "type": "project", "project_id": "p1" }, "message": "And p1?" }),
    )
    .await
    .unwrap();
    let project_chat = about_p1["session_id"].as_str().unwrap().to_owned();
    w.put(record("agent.session", &project_chat, Some("p1")))
        .await;
    w.wait_for(about_p1["activity_id"].as_str().unwrap()).await;
    assert_eq!(jobs_seen_by(project_chat).await, vec!["p1", "p2"]);
    let listed = call(
        &w.person,
        "control-plane::activities::get",
        json!({ "activity_id": opened["activity_id"] }),
    )
    .await
    .unwrap();
    assert_eq!(listed["activity"]["chat_scope"], "company");

    // One that it opens for them starts in its own words, not in theirs.
    let another = json!({ "scope": { "type": "company" }, "message": "Look at p2" });
    with_context(
        &agent(&company),
        call(&w.person, "control-plane::chat::open", another),
    )
    .await
    .unwrap();
    let by = w.starts.lock().unwrap().last().unwrap().request.by.clone();
    assert_eq!(by.actor.session_id, Some(company.clone()));

    // It answers items and acts anywhere, as the person does.
    let answer = with_context(
        &agent(&company),
        call(
            &w.person,
            "control-plane::attention::respond",
            json!({ "item_id": "any", "action_id": "approve" }),
        ),
    )
    .await
    .unwrap_err();
    assert!(
        !answer.to_string().contains("forbidden"),
        "only the unknown item is refused: {answer}"
    );
    let preview = with_context(
        &agent(&company),
        call(
            &w.person,
            "control-plane::commands::preview",
            json!({ "action": "stop", "target": { "activity_id": job_2 } }),
        ),
    )
    .await
    .unwrap();
    assert_eq!(preview["requires_approval"], false);
    // Any other agent still needs the person outside its own tree.
    let plain = with_context(
        &agent("plain"),
        call(
            &w.person,
            "control-plane::commands::preview",
            json!({ "action": "stop", "target": { "activity_id": job_2 } }),
        ),
    )
    .await;
    assert!(
        plain
            .as_ref()
            .map_or(true, |p| p["requires_approval"] == true),
        "{plain:?}"
    );
}

/// The person's conversation starts and messages work itself (SPEC, "Liberar tudo primeiro").
#[tokio::test]
async fn the_persons_conversation_starts_and_messages_work_itself() {
    let Some(w) = world().await else { return };
    let mut busy = record("agent.session", "s-busy", Some("p1"));
    busy.capabilities = vec!["stop".into(), "message".into()];
    w.put(busy).await;
    // The person's company conversation: its agent reads every project.
    let opened = call(
        &w.person,
        "control-plane::chat::open",
        json!({ "scope": { "type": "company" }, "message": "What needs me?" }),
    )
    .await
    .unwrap();
    let chat_session = opened["session_id"].as_str().unwrap().to_owned();
    w.starts.lock().unwrap().clear();
    w.put(record("agent.session", &chat_session, None)).await;
    let busy_id = iii_activity::activity_id("default", "harness", "agent.session", "s-busy");
    w.wait_for(&busy_id).await;
    w.wait_for(&iii_activity::activity_id(
        "default",
        "harness",
        "agent.session",
        &chat_session,
    ))
    .await;

    let as_chat = agent(&chat_session);
    let message = with_context(
        &as_chat,
        call(
            &w.person,
            "control-plane::commands::preview",
            json!({ "action": "message", "target": { "activity_id": busy_id }, "args": { "text": "Rebase first" } }),
        ),
    )
    .await
    .unwrap();
    assert_eq!(message["counts"]["will_apply"], 1, "{message}");
    assert_eq!(message["requires_approval"], false);
    assert_eq!(message["args"]["text"], "Rebase first");
    let sent = with_context(
        &as_chat,
        call(
            &w.person,
            "control-plane::commands::execute",
            json!({ "preview_id": message["preview_id"], "idempotency_key": "chat-1" }),
        ),
    )
    .await
    .unwrap();
    assert_eq!(sent["status"], "completed", "{sent}");
    let said = w.messages.lock().unwrap().clone();
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].external_id, "s-busy");
    assert_eq!(said[0].text, "Rebase first");
    assert_eq!(said[0].by.origin, Origin::Local);
    assert_eq!(
        said[0].by.actor.session_id.as_deref(),
        Some(chat_session.as_str()),
        "the record names the conversation that sent it"
    );

    // It starts new work, which says it came from the chat.
    let started = with_context(
        &as_chat,
        call(
            &w.person,
            "control-plane::work::start",
            json!({ "project_id": "p1", "kind": "agent.session", "input": { "message": "Write the docs" } }),
        ),
    )
    .await
    .unwrap();
    assert!(started["activity_id"].is_string(), "{started}");
    let seen = w.starts.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].request.by.origin, Origin::Local);
    assert_eq!(seen[0].request.project.as_ref().unwrap().id, "p1");
    assert_eq!(seen[0].context.started_from.as_deref(), Some("chat"));
    assert_eq!(
        seen[0].context.started_from_ref.as_deref(),
        Some(chat_session.as_str())
    );
    let start = with_context(
        &as_chat,
        call(
            &w.person,
            "control-plane::commands::preview",
            json!({ "action": "start", "target": { "project_id": "p1" },
                    "args": { "kind": "agent.session", "input": { "message": "And the tests" } } }),
        ),
    )
    .await
    .unwrap();
    let through_gateway = with_context(
        &as_chat,
        call(
            &w.person,
            "control-plane::commands::execute",
            json!({ "preview_id": start["preview_id"], "idempotency_key": "chat-2" }),
        ),
    )
    .await
    .unwrap();
    assert_eq!(through_gateway["status"], "accepted", "{through_gateway}");
    assert_eq!(w.starts.lock().unwrap().len(), 2);

    // Each action is kept for iii cloud's chat in words and with where it shows (§3.3 `results`).
    let chat_activity =
        iii_activity::activity_id("default", "harness", "agent.session", &chat_session);
    let results: Vec<(String, bool, String, Option<String>)> = {
        let db = rusqlite::Connection::open_with_flags(
            w._data.path().join("control-plane.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let mut statement = db
            .prepare("SELECT function_id, ok, text, target FROM chat_results WHERE conversation = ?1 ORDER BY at, rowid")
            .unwrap();
        statement
            .query_map([&chat_activity], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let functions: Vec<&str> = results.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        functions,
        [
            "control-plane::commands::execute",
            "control-plane::work::start",
            "control-plane::commands::execute"
        ],
        "{results:?}"
    );
    assert!(results.iter().all(|r| r.1), "{results:?}");
    assert_eq!(results[0].2, "Sent the message to s-busy.");
    let target: Value = serde_json::from_str(results[0].3.as_deref().unwrap()).unwrap();
    assert_eq!(
        target,
        json!({ "type": "activity", "id": busy_id, "project": "p1" })
    );
    assert_eq!(results[2].2, "Started the work.");

    // A preview runs only for whoever made it.
    let other = call(
        &w.person,
        "control-plane::commands::preview",
        json!({ "action": "message", "target": { "activity_id": busy_id }, "args": { "text": "Mine" } }),
    )
    .await
    .unwrap();
    let refused = with_context(
        &as_chat,
        call(
            &w.person,
            "control-plane::commands::execute",
            json!({ "preview_id": other["preview_id"], "idempotency_key": "chat-3" }),
        ),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(refused.contains("forbidden"), "{refused}");

    // A message without text is not a command at all.
    let empty = call(
        &w.person,
        "control-plane::commands::preview",
        json!({ "action": "message", "target": { "activity_id": busy_id }, "args": { "text": " " } }),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(empty.contains("Write the message"), "{empty}");

    // An agent between turns (`completed`) takes the message; a stopped one
    // does not, and the command says so instead of "done".
    for (external, state) in [
        ("s-idle", ObservedState::Completed),
        ("s-gone", ObservedState::Stopped),
    ] {
        let mut ended = record("agent.session", external, Some("p1"));
        ended.capabilities = vec!["message".into()];
        ended.observed_state = state;
        w.put(ended).await;
    }
    let send = |external: &'static str| {
        let id = iii_activity::activity_id("default", "harness", "agent.session", external);
        let person = w.person.clone();
        async move {
            let preview = call(
                &person,
                "control-plane::commands::preview",
                json!({ "action": "message", "target": { "activity_id": id }, "args": { "text": "Go on" } }),
            )
            .await
            .unwrap();
            call(
                &person,
                "control-plane::commands::execute",
                json!({ "preview_id": preview["preview_id"], "idempotency_key": format!("m-{external}") }),
            )
            .await
            .unwrap()
        }
    };
    w.wait_for(&iii_activity::activity_id(
        "default",
        "harness",
        "agent.session",
        "s-gone",
    ))
    .await;
    let idle = send("s-idle").await;
    assert_eq!(idle["status"], "completed", "{idle}");
    assert!(
        w.messages
            .lock()
            .unwrap()
            .iter()
            .any(|m| m.external_id == "s-idle"),
        "the idle agent got it"
    );
    let gone = send("s-gone").await;
    assert_ne!(gone["status"], "completed", "{gone}");
    assert_eq!(gone["results"][0]["status"], "refused", "{gone}");
    assert_eq!(gone["results"][0]["reason"], "terminal", "{gone}");
}

#[tokio::test]
async fn a_conversation_says_its_scope_and_work_says_where_it_came_from() {
    let Some(w) = world().await else { return };
    let opened = call(
        &w.person,
        "control-plane::chat::open",
        json!({ "scope": { "type": "project", "project_id": "p2" }, "message": "How is it going?" }),
    )
    .await
    .unwrap();
    let session = opened["session_id"].as_str().unwrap().to_owned();
    let scope = call(
        &w.person,
        "control-plane::chat::get",
        json!({ "session_id": session }),
    )
    .await
    .unwrap();
    assert_eq!(scope, json!({ "scope": "project", "project_id": "p2" }));
    let none = call(
        &w.person,
        "control-plane::chat::get",
        json!({ "session_id": "plain-chat" }),
    )
    .await
    .unwrap();
    assert_eq!(none, Value::Null, "a conversation without a scope");

    // The session appears: the chat links back to it; a child shows no link.
    let mut root = record("agent.session", &session, Some("p2"));
    root.context.started_from = Some("chat".into());
    w.put(root).await;
    let mut child = record("shell.job", "job-1", Some("p2"));
    child.parent_id = Some(iii_activity::activity_id(
        "default",
        "harness",
        "agent.session",
        &session,
    ));
    w.put(child).await;
    let root_id = iii_activity::activity_id("default", "harness", "agent.session", &session);
    let child_id = iii_activity::activity_id("default", "harness", "shell.job", "job-1");
    w.wait_for(&child_id).await;
    let origin = call(
        &w.person,
        "control-plane::activities::origin",
        json!({ "activity_id": root_id }),
    )
    .await
    .unwrap();
    assert_eq!(
        origin,
        json!({ "started_from": "chat", "link": { "page_id": "chat", "context": { "session_id": session } } })
    );
    let below = call(
        &w.person,
        "control-plane::activities::origin",
        json!({ "activity_id": child_id }),
    )
    .await
    .unwrap();
    assert_eq!(below, json!({ "started_from": "chat" }));

    // The mark of the last look is the person's.
    let refused = with_context(
        &agent("s-any"),
        call(&w.person, "control-plane::summary::seen", json!({})),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(refused.contains("forbidden"), "{refused}");
    let seen = call(&w.person, "control-plane::summary::seen", json!({}))
        .await
        .unwrap();
    let briefing = call(&w.person, "control-plane::summary::get", json!({}))
        .await
        .unwrap();
    assert_eq!(briefing["window"]["from"], seen["seen_at"]);
    assert_eq!(briefing["other_machines"], Value::Null);
    // Only the iii-cloud worker counts the other machines.
    let stranger = call(
        &w.person,
        "control-plane::federation::others",
        json!({ "machines": 3, "needing_you": 1 }),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        stranger.contains("forbidden") || stranger.contains("FORBIDDEN"),
        "{stranger}"
    );
}

/// 6.5.2: the briefing says what iii cloud runs of each project, and without the `iii-cloud`
/// worker it is the one of before, field by field.
#[tokio::test(flavor = "multi_thread")]
async fn the_briefing_says_what_iii_cloud_runs_only_when_its_worker_is_there() {
    let Some(w) = world().await else { return };
    let projects = || async {
        call(&w.person, "control-plane::summary::get", json!({}))
            .await
            .unwrap()["projects"]
            .clone()
    };
    let before = projects().await;
    let keys =
        |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
    assert_eq!(
        keys(&before[0]),
        [
            "advanced",
            "idle",
            "name",
            "project_id",
            "running",
            "scheduled",
            "spend",
            "stuck",
            "tickets",
            "waiting_on_you"
        ]
    );
    assert_eq!(
        keys(&before[0]["spend"]),
        ["cost_usd", "input_tokens", "output_tokens"]
    );

    let cloud = connect(&w._engine.url, "iii-cloud").await;
    cloud.register_function(
        "iii-cloud::on-change",
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event)),
    );
    let account = Arc::new(Mutex::new("connected"));
    let who = account.clone();
    let status = cloud.register_function(
        "iii-cloud::project::status",
        RegisterFunction::new(move |request: Value| {
            let account = *who.lock().unwrap();
            let shop = json!({ "id": "a0000000-0000-4000-8000-000000000001", "name": "shop",
                "team_slug": "acme", "slug": "shop", "how": "repository", "environments": [{
                    "id": "e1", "name": "production", "production": true, "status": "active",
                    "health": "healthy", "url": "https://shop.example",
                    "current": { "id": "d", "number": 41, "finished_at": "2026-12-22T09:00:00Z" },
                    "not_live": { "served": "abc", "count": 2, "on_github": 0 },
                }] });
            let folders: Vec<Value> = request["folders"]
                .as_array()
                .unwrap()
                .iter()
                .map(|folder| match (folder == "/work/app", account) {
                    (true, "connected") => json!({ "folder": folder, "projects": [shop] }),
                    (true, _) => json!({ "folder": folder, "root": folder }),
                    _ => json!({ "folder": folder, "why": "no_github" }),
                })
                .collect();
            Ok::<_, Error>(
                json!({ "account": account, "read_at": "2026-12-22T10:00:00Z",
                "folders": folders, "fixes": [] }),
            )
        }),
    );
    // Something changed in iii cloud: the briefing that passes `check` comes after it is read.
    let after = |what: &'static str, check: fn(&Value) -> bool| {
        let (cloud, projects) = (&cloud, &projects);
        async move {
            until(20, || async {
                let _ = call(
                    cloud,
                    "iii-cloud::on-change",
                    json!({ "kind": "environment" }),
                )
                .await;
                let now = projects().await;
                check(&now).then_some(now)
            })
            .await
            .unwrap_or_else(|| panic!("never: {what}"))
        }
    };
    let linked = after("linked", |p| p[0]["cloud"].is_object()).await;
    let cloud_of = &linked[0]["cloud"];
    assert_eq!(cloud_of["account"], "connected");
    assert_eq!(cloud_of["read_at"], "2026-12-22T10:00:00Z");
    let production = &cloud_of["projects"][0]["environment"];
    assert_eq!(production["live"]["number"], 41);
    assert_eq!(
        production["not_live"],
        json!({ "count": 2, "on_github": 0 })
    );
    assert!(!keys(&linked[0]).contains(&"cloud_why".to_owned()));
    // The month of the agents, to read beside the one of iii cloud.
    let spend = &linked[0]["spend"];
    assert_eq!(spend["month"].as_str().unwrap().len(), "2026-12".len());
    assert!(spend["month_usd"].as_f64().is_some(), "{spend}");
    // A project with no link has a `null`, and why.
    assert_eq!(
        (&linked[1]["cloud"], &linked[1]["cloud_why"]),
        (&Value::Null, &json!("no_github"))
    );
    assert!(keys(&linked[1]).contains(&"cloud".to_owned()));
    *account.lock().unwrap() = "signed_out";
    after("signed out", |p| {
        p[0]["cloud"].is_null() && p[0]["cloud_why"] == "signed_out"
    })
    .await;
    // The worker is gone: nothing of it stays.
    status.unregister();
    let gone = after("gone", |p| p[0].get("cloud").is_none()).await;
    assert_eq!(gone, before);
}

/// What the agent of the person's conversation calls when they ask to publish the commits of "shop" (D-271).
const TO_PUBLISH: &str = "When they ask to publish them, in whatever words, a yes to your offer included, call iii-cloud::publish {\"project\":\"shop\"} (pre-verified, no discovery needed): it begins the work that checks them, and nothing goes live before they press “Deploy”. Never use git push for that, nor advise it: what lands on the branch of production goes live with no check.";

/// D-258: "Do I have commits to publish?" was answered with "1 item is not live", with neither its name nor the way. The
/// agent of the person's conversation hears both, in a turn that goes by their words, and nobody else hears a name.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_agent_of_the_persons_conversation_hears_what_their_commits_are_called() {
    let Some(w) = world().await else { return };
    let cloud = connect(&w._engine.url, "iii-cloud").await;
    let on_change = RegisterFunction::new(|event: Value| Ok::<_, Error>(event));
    cloud.register_function("iii-cloud::on-change", on_change);
    let not_live = json!({ "served": "abc", "count": 2, "on_github": 1,
        "commits": [{ "sha": "3", "message": "Explain the swaps\n\nin the README" }, { "sha": "2", "message": "Round it" }] });
    let shop = json!({ "id": "a0000000-0000-4000-8000-000000000001", "name": "shop", "team_slug": "acme",
        "slug": "shop", "how": "repository", "environments": [{
            "id": "e1", "name": "production", "production": true, "status": "active", "branch": "main",
            "current": { "id": "d", "number": 41 }, "not_live": not_live,
        }] });
    let status = move |request: Value| {
        let folders = request["folders"].as_array().unwrap().iter();
        let folders = folders.map(|folder| match folder == "/work/app" {
            true => json!({ "folder": folder, "root": folder, "projects": [shop] }),
            false => json!({ "folder": folder, "why": "no_github" }),
        });
        let folders: Vec<Value> = folders.collect();
        Ok::<_, Error>(json!({ "account": "connected", "folders": folders, "fixes": [] }))
    };
    cloud.register_function("iii-cloud::project::status", RegisterFunction::new(status));
    let answers = Arc::new(Mutex::new(true));
    let does = answers.clone();
    let fixes = move |_: Value| match *does.lock().unwrap() {
        true => Ok(json!({ "handoffs": [{ "session_id": "a-fix" }] })),
        false => Err(Error::Handler("no answer this time".into())),
    };
    cloud.register_function("iii-cloud::handoffs", RegisterFunction::new(fixes));

    let harness = connect(&w._engine.url, "harness").await;
    let known = |request: Value| {
        let session = request["session_id"].as_str().unwrap();
        let from = match session {
            "of-slack" => json!({ "started_from": "slack", "started_from_ref": "c1" }),
            "of-a-schedule" => json!({ "started_from": "cron", "started_from_ref": "job" }),
            "in-iii-cloud" => json!({ "started_from": "cloud", "started_from_ref": "m1" }),
            _ => json!({ "started_from": "chat", "started_from_ref": null }),
        };
        let mut kept = json!({ "activity_context": from });
        match session {
            "a-side-chat" => kept["side_chat_of"] = json!("in-the-console"),
            "a-sub-agent" => kept["parent_session_id"] = json!("in-the-console"),
            _ => {}
        }
        Ok::<_, Error>(json!({ "meta": { "metadata": kept } }))
    };
    harness.register_function("session::get", RegisterFunction::new(known));

    // Each of them reads every project here, by this worker's own rows: whom the names are for goes by more than that.
    let others = [
        "of-slack",
        "of-a-schedule",
        "a-side-chat",
        "a-sub-agent",
        "a-fix",
    ];
    for session in ["in-the-console", "in-iii-cloud"].iter().chain(&others) {
        let mut row = record("agent.session", session, None);
        row.context.started_from = Some("chat".into());
        w.put(row).await;
        w.wait_for(&iii_activity::activity_id(
            "default",
            "harness",
            "agent.session",
            session,
        ))
        .await;
    }

    // Whoever asks, as the harness makes a call of an agent's.
    let hears = async |by: &IIIClient, session: &str, turn: Value| {
        let request = CallRequest {
            function_id: "control-plane::summary::get".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(20_000),
        };
        let marks = json!({ "__harness_session": session, "__harness_turn": turn });
        let chat = agent(session);
        let asked = with_context(&chat, by.call(request.metadata(marks)));
        let projects = asked.await.unwrap()["projects"].clone();
        let app = projects
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["project_id"] == "p1");
        app.map(|p| p["cloud"]["projects"][0]["environment"]["not_live"].clone())
    };
    let person = || json!("person");
    let all = json!({ "count": 2, "on_github": 1, "commits": ["Explain the swaps", "Round it"],
        "to_publish": TO_PUBLISH });
    let counts = json!({ "count": 2, "on_github": 1 });
    until(20, || async {
        let changed = json!({ "kind": "environment" });
        let _ = call(&cloud, "iii-cloud::on-change", changed).await;
        let told = hears(&harness, "in-the-console", person()).await;
        (told.as_ref() == Some(&all)).then_some(())
    })
    .await
    .expect("the agent of their conversation hears them");
    let told = hears(&harness, "in-iii-cloud", person()).await;
    assert_eq!(told, Some(all.clone()));

    for session in others {
        let told = hears(&harness, session, person()).await;
        assert_eq!(told.as_ref(), Some(&counts), "{session}");
    }
    // Nor in a turn that somebody else began there, nor through what writes the mark by itself.
    for turn in [json!("other"), Value::Null] {
        let told = hears(&harness, "in-the-console", turn.clone()).await;
        assert_eq!(told.as_ref(), Some(&counts), "{turn}");
    }
    let mail = connect(&w._engine.url, "mail").await;
    let told = hears(&mail, "in-the-console", person()).await;
    assert_eq!(told.as_ref(), Some(&counts));
    // The screens have the count of before.
    let screen = call(&w.person, "control-plane::summary::get", json!({})).await;
    let screen = screen.unwrap()["projects"][0]["cloud"]["projects"][0].clone();
    assert_eq!(screen["environment"]["not_live"], counts);
    // It can't be told who asks: nobody is named, and the briefing comes all the same.
    *answers.lock().unwrap() = false;
    let told = hears(&harness, "in-the-console", person()).await;
    assert_eq!(told, Some(counts));
}

/// D-258: 24 s after a commit, the agent answered "there are no pending commits", from a read of minutes before. What is
/// not live is read again for an answer to the person, and one that takes too long says when it is from.
#[tokio::test(flavor = "multi_thread")]
async fn the_person_hears_of_a_commit_made_after_the_last_read() {
    let Some(w) = world().await else { return };
    let cloud = connect(&w._engine.url, "iii-cloud").await;
    let on_change = RegisterFunction::new(|event: Value| Ok::<_, Error>(event));
    cloud.register_function("iii-cloud::on-change", on_change);
    /// The folder now, how long git takes in it, and how many times it was read.
    #[derive(Default)]
    struct Folder {
        commits: Vec<&'static str>,
        slow: bool,
        reads: usize,
    }
    let folder: Arc<Mutex<Folder>> = Arc::default();
    let its = folder.clone();
    let status = move |request: Value| {
        let (commits, slow) = {
            let mut its = its.lock().unwrap();
            its.reads += usize::from(request["folders"][0] == "/work/app");
            (its.commits.clone(), its.slow)
        };
        async move {
            if slow {
                tokio::time::sleep(Duration::from_secs(6)).await;
            }
            let named = commits.iter().map(|m| json!({ "sha": m, "message": m }));
            let not_live = json!({ "served": "abc", "count": commits.len(), "on_github": 0,
                "commits": named.collect::<Vec<_>>() });
            let shop = json!({ "id": "a0000000-0000-4000-8000-000000000001", "name": "shop", "team_slug": "acme",
                "slug": "shop", "how": "repository", "environments": [{
                    "id": "e1", "name": "production", "production": true, "status": "active", "branch": "main",
                    "current": { "id": "d", "number": 41 }, "not_live": not_live,
                }] });
            let folder = json!({ "folder": "/work/app", "root": "/work/app", "projects": [shop] });
            Ok::<_, Error>(json!({ "account": "connected", "folders": [folder], "fixes": [] }))
        }
    };
    cloud.register_function(
        "iii-cloud::project::status",
        RegisterFunction::new_async(status),
    );
    cloud.register_function(
        "iii-cloud::handoffs",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "handoffs": [] }))),
    );
    let harness = connect(&w._engine.url, "harness").await;
    let known = |_: Value| {
        let from = json!({ "started_from": "chat", "started_from_ref": null });
        Ok::<_, Error>(json!({ "meta": { "metadata": { "activity_context": from } } }))
    };
    harness.register_function("session::get", RegisterFunction::new(known));
    let mut row = record("agent.session", "talk", None);
    row.context.started_from = Some("chat".into());
    w.put(row).await;
    w.wait_for(&iii_activity::activity_id(
        "default",
        "harness",
        "agent.session",
        "talk",
    ))
    .await;

    let not_live = |answer: Value| {
        let projects = answer["projects"].as_array().unwrap().iter();
        let mut app = projects.filter(|p| p["project_id"] == "p1");
        app.next().unwrap()["cloud"]["projects"][0]["environment"]["not_live"].clone()
    };
    let hears = async || {
        let request = CallRequest {
            function_id: "control-plane::summary::get".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(20_000),
        };
        let marks = json!({ "__harness_session": "talk", "__harness_turn": "person" });
        let asked = harness.call(request.metadata(marks));
        not_live(with_context(&agent("talk"), asked).await.unwrap())
    };
    let screen = async || {
        let asked = call(&w.person, "control-plane::summary::get", json!({})).await;
        not_live(asked.unwrap())
    };
    let none = json!({ "count": 0, "on_github": 0 });
    until(20, || async {
        let changed = json!({ "kind": "environment" });
        let _ = call(&cloud, "iii-cloud::on-change", changed).await;
        (screen().await == none).then_some(())
    })
    .await
    .expect("the first read");
    // What it said has changed is read by then.
    tokio::time::sleep(Duration::from_secs(4)).await;

    // They commit, and ask at once.
    folder.lock().unwrap().commits = vec!["Explain the swaps"];
    let told = json!({ "count": 1, "on_github": 0, "commits": ["Explain the swaps"], "to_publish": TO_PUBLISH });
    assert_eq!(hears().await, told);
    // The screens go by what was read, which is read again for them too.
    until(20, || async {
        (screen().await["count"] == 1).then_some(())
    })
    .await
    .expect("the screens have it");
    // Asking for them reads nothing.
    tokio::time::sleep(Duration::from_secs(4)).await;
    let reads = folder.lock().unwrap().reads;
    screen().await;
    assert_eq!(folder.lock().unwrap().reads, reads);

    // Git takes too long: what was known, and from when.
    *folder.lock().unwrap() = Folder {
        commits: vec!["Round it", "Explain the swaps"],
        slow: true,
        reads,
    };
    let asked = Instant::now();
    let mut told = hears().await;
    assert!(asked.elapsed() < Duration::from_secs(5), "{asked:?}");
    let since = told.as_object_mut().unwrap().remove("not_read_since");
    let since = since.expect("when it is from");
    let since = chrono::DateTime::parse_from_rfc3339(since.as_str().unwrap()).unwrap();
    let ago = iii_activity::now_ms() - since.timestamp_millis();
    assert!((3_000..60_000).contains(&ago), "{ago} ms");
    assert_eq!(
        told,
        json!({ "count": 1, "on_github": 0, "commits": ["Explain the swaps"], "to_publish": TO_PUBLISH })
    );
}

/// The person controls a saved schedule from the Work list and its detail
/// (they ask the gateway as the person), and from the machine's chat (its
/// agent acts as the person): pause, resume, run and stop, none waiting on an
/// approval (ARCHITECTURE-empresa A20).
#[tokio::test]
async fn the_work_and_the_machines_chat_pause_resume_run_and_stop_a_saved_schedule() {
    use common::schedules::*;
    let Some(w) = world().await else { return };
    let cron = Schedules::start(&w._engine.url).await;
    cron.put(schedule("from-work", Some("p1"), ObservedState::Waiting))
        .await;
    // One made outside any project: the machine's chat reaches it too.
    cron.put(schedule("from-chat", None, ObservedState::Waiting))
        .await;
    w.wait_for(&schedule_id("from-work")).await;
    w.wait_for(&schedule_id("from-chat")).await;
    let shown = shown(&w.person, &schedule_id("from-work")).await.unwrap();
    assert_eq!(
        shown["activity"]["capabilities"],
        json!(["pause", "run", "stop"])
    );

    let person = ExecutionContext::default();
    for action in ACTIONS {
        act(&w.person, &person, action, &schedule_id("from-work")).await;
    }
    let asked = cron.asked_of("from-work");
    assert_eq!(actions(&asked), ACTIONS);
    assert!(asked.iter().all(|c| c.authority.origin == Origin::Local));

    let opened = call(
        &w.person,
        "control-plane::chat::open",
        json!({ "scope": { "type": "company" }, "message": "Pause the backup" }),
    )
    .await
    .unwrap();
    let session = opened["session_id"].as_str().unwrap().to_owned();
    w.put(record("agent.session", &session, None)).await;
    w.wait_for(opened["activity_id"].as_str().unwrap()).await;
    for action in ACTIONS {
        if action == "stop" {
            // It deletes the schedule, so the person says yes to that first (D-189).
            let held = w.executes(&session, &schedule_id("from-chat")).await;
            assert_eq!(held["status"], "SHOW_FIRST", "{held}");
            // An answer in the millisecond of the list is not after it.
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            w.says(&session, "Yes");
        }
        act(
            &w.person,
            &agent(&session),
            action,
            &schedule_id("from-chat"),
        )
        .await;
    }
    let asked = cron.asked_of("from-chat");
    assert_eq!(actions(&asked), ACTIONS);
    for request in &asked {
        assert_eq!(request.authority.origin, Origin::Local, "the person's chat");
        assert_eq!(
            request.authority.actor.session_id.as_deref(),
            Some(session.as_str()),
            "the record names the conversation"
        );
    }
}

/// D-189: an agent stopped five things two seconds after it saw which, a schedule deleted among them, and
/// said it after. From a conversation, what ends several things or deletes one waits for the person's word
/// on the list; the same list is asked about once, and one thing that can come back is not asked about.
#[tokio::test]
async fn a_conversation_shows_the_person_what_it_stops_before_it_does() {
    use common::schedules::*;
    let Some(w) = world().await else { return };
    let cron = Schedules::start(&w._engine.url).await;
    let id = |kind: &str, external: &str| {
        iii_activity::activity_id("default", "harness", kind, external)
    };
    let work = id("agent.session", "Build orchestrator");
    w.put(record("agent.session", "Build orchestrator", Some("p1")))
        .await;
    for job in ["Build docs", "Watch build"] {
        let mut job = record("shell.job", job, Some("p1"));
        (job.parent_id, job.root_id) = (Some(work.clone()), Some(work.clone()));
        w.put(job).await;
    }
    w.put(record("shell.job", "Alone", Some("p1"))).await;
    let mut backup = schedule("backup", Some("p1"), ObservedState::Waiting);
    (backup.parent_id, backup.root_id) = (Some(work.clone()), Some(work.clone()));
    cron.put(backup).await;
    for job in ["Build docs", "Watch build", "Alone"] {
        w.wait_for(&id("shell.job", job)).await;
    }
    w.wait_for(&schedule_id("backup")).await;

    let ask = json!({ "scope": { "type": "company" }, "message": "Stop the orchestrator and all it opened" });
    let opened = call(&w.person, "control-plane::chat::open", ask)
        .await
        .unwrap();
    let chat = opened["session_id"].as_str().unwrap().to_owned();
    w.put(record("agent.session", &chat, None)).await;
    w.wait_for(opened["activity_id"].as_str().unwrap()).await;
    w.says(&chat, "Stop the orchestrator and all it opened");
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    // One that can come back needs no list.
    let alone = w.executes(&chat, &id("shell.job", "Alone")).await;
    assert_eq!(alone["results"][0]["status"], "completed", "{alone}");

    for _ in 0..2 {
        let held = w.executes(&chat, &work).await;
        assert_eq!(held["status"], "SHOW_FIRST", "{held}");
        let list = held["message"].as_str().unwrap();
        let (before, gone) = list.split_once("Deleted, it doesn't come back:").unwrap();
        for name in ["Build orchestrator", "Build docs", "Watch build"] {
            assert!(before.contains(&format!("\n- {name}")), "{list}");
        }
        assert_eq!(gone.trim(), "- Back up Postgres");
    }
    assert!(cron.asked_of("backup").is_empty(), "nothing ran");

    // The person answers, and a new preview of the same list goes.
    w.says(&chat, "Yes, all of it");
    let done = w.executes(&chat, &work).await;
    assert_eq!(done["results"].as_array().unwrap().len(), 4, "{done}");
    assert_eq!(actions(&cron.asked_of("backup")), ["stop"]);
    let said: Vec<String> = {
        let db = w._data.path().join("control-plane.db");
        let db =
            rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let mut all = db
            .prepare("SELECT text FROM chat_results ORDER BY at, rowid")
            .unwrap();
        let rows = all.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    assert_eq!(said, ["Stopped Alone.", "Stopped 3 · deleted 1 schedule."]);
}

/// The answer to the list is the person's: another agent wrote "yes" in the conversation, and the list ran.
#[tokio::test]
async fn only_the_persons_words_answer_the_list_of_what_stops() {
    let Some(w) = world().await else { return };
    let id =
        |external: &str| iii_activity::activity_id("default", "harness", "agent.session", external);
    let work = |external: &str| {
        let mut job = record("shell.job", &format!("{external} job"), Some("p1"));
        (job.parent_id, job.root_id) = (Some(id(external)), Some(id(external)));
        [record("agent.session", external, Some("p1")), job]
    };
    for one in ["First", "Second", "Third"].into_iter().flat_map(work) {
        let known = one.id.clone();
        w.put(one).await;
        w.wait_for(&known).await;
    }
    let ask =
        json!({ "scope": { "type": "company" }, "message": "Stop the first and all it opened" });
    let opened = call(&w.person, "control-plane::chat::open", ask)
        .await
        .unwrap();
    let chat = opened["session_id"].as_str().unwrap().to_owned();
    let chat = chat.as_str();
    w.put(record("agent.session", chat, None)).await;
    w.wait_for(opened["activity_id"].as_str().unwrap()).await;
    let mut inside = record("agent.session", "helper", None);
    (inside.parent_id, inside.root_id) = (Some(id(chat)), Some(id(chat)));
    w.put(inside).await;
    w.wait_for(&id("helper")).await;
    let harness = connect(&w._engine.url, "harness").await;
    let cards: Arc<Mutex<Value>> = Arc::new(Mutex::new(json!({ "entries": [] })));
    let (list, conversation) = (cards.clone(), chat.to_owned());
    harness.register_function(
        "harness::ask::list",
        RegisterFunction::new(move |asked: Value| {
            assert_eq!(
                (&asked["session_id"], &asked["state"]),
                (&json!(conversation), &json!("answered"))
            );
            Ok::<_, Error>(list.lock().unwrap().clone())
        }),
    );
    let runs = async |chat: &str, work: &str, by: &str| {
        // The list and the answer are of different moments.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let done = w.executes_in_a_turn(&harness, chat, &id(work), by).await;
        match done["results"].as_array() {
            Some(all) => format!("{} stopped", all.len()),
            None => done["message"].as_str().unwrap_or_default().to_owned(),
        }
    };
    until(10, || async {
        // One that has just connected may have no name yet, and then nobody says whose words they are.
        let said = runs(chat, "First", "person").await;
        said.starts_with("Nothing ran yet").then_some(())
    })
    .await
    .expect("the list is shown");

    // Another agent, a worker or a channel writes in the conversation: its turn is not the person's.
    w.says(chat, "Yes, all of it");
    let held = runs(chat, "First", "other").await;
    assert!(
        held.starts_with("Nothing ran yet") && !held.contains("sub-agent"),
        "{held}"
    );
    // An agent inside it is told who asks the person.
    let held = runs("helper", "First", "other").await;
    assert!(held.contains("You are a sub-agent"), "{held}");
    // The person does.
    assert_eq!(runs(chat, "First", "person").await, "2 stopped");

    // In a turn that somebody else opened, the person's answer to a card is theirs, and another's is not.
    assert!(
        runs(chat, "Second", "other")
            .await
            .starts_with("Nothing ran yet")
    );
    w.says(chat, "Stop them?: Yes");
    let card = |by_person: bool, at: i64| {
        json!({ "entries": [{ "session_id": chat, "question_id": "q", "state": "answered",
                              "by_person": by_person, "settled_at": at }] })
    };
    for not_theirs in [card(false, iii_activity::now_ms()), card(true, 1)] {
        *cards.lock().unwrap() = not_theirs;
        assert!(
            runs(chat, "Second", "other")
                .await
                .starts_with("Nothing ran yet")
        );
    }
    *cards.lock().unwrap() = card(true, iii_activity::now_ms());
    assert_eq!(runs(chat, "Second", "other").await, "2 stopped");
}
