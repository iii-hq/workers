//! The company view against a live engine: new work is the person's and says
//! where it came from, a conversation's scope is written before its session
//! starts, and a company conversation reads every project but gains nothing
//! else.

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::*;
use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, ExecutionContext, Handlers, KindManifest,
    ObservedState, Origin, ProviderManifest, ProviderRuntime, SnapshotPage, StartRequest,
    StartResponse, with_context,
};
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
    person: Arc<IIIClient>,
    runtime: ProviderRuntime,
    held: Arc<Mutex<Vec<ActivityRecord>>>,
    starts: Arc<Mutex<Vec<Started>>>,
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
    harness.register_function(
        "harness::projects::list",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "projects": [
                { "id": "p1", "name": "My-App", "folders": ["/work/app"] },
                { "id": "p2", "name": "Other", "folders": ["/work/other"] },
            ]}))
        }),
    );
    let data = tempfile::tempdir().unwrap();
    let db = data.path().join("control-plane.db");
    let provider = connect(&engine.url, "harness-provider").await;
    let held: Arc<Mutex<Vec<ActivityRecord>>> = Arc::default();
    let starts: Arc<Mutex<Vec<Started>>> = Arc::default();
    let (snapshot, seen) = (held.clone(), starts.clone());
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
    .start(move |request: StartRequest| {
        let no_model = request.input["message"] == "no-model";
        let external = request
            .external_id
            .clone()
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
        person,
        runtime,
        held,
        starts,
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
    assert_eq!(seen[0].request.by.origin, Origin::Local);
    let project = seen[0].request.project.as_ref().expect("a project");
    assert_eq!(project.id, "p1");
    assert_eq!(project.folders, vec!["/work/app"]);
    assert_eq!(seen[0].context.started_from.as_deref(), Some("console"));
    assert_eq!(seen[0].context.project_id.as_deref(), Some("p1"));
    assert_eq!(seen[0].request.order_id.len(), 26, "a ULID");

    // An agent asks the person; it never starts work here.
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
    let message = seen[0].request.input["message"].as_str().unwrap();
    assert!(
        message.starts_with("<iii-context scope=\"project\" project=\"p1\"/>"),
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

    // Only the person gives a scope.
    let denied = with_context(
        &agent(&session),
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
async fn a_company_conversation_reads_every_project_and_gains_nothing_else() {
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
    let listed = call(
        &w.person,
        "control-plane::activities::get",
        json!({ "activity_id": opened["activity_id"] }),
    )
    .await
    .unwrap();
    assert_eq!(listed["activity"]["chat_scope"], "company");

    // Reading is all: it does not answer items, and acting outside its tree needs the person.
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
    assert!(answer.to_string().contains("forbidden"), "{answer}");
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
    assert_eq!(preview["requires_approval"], true);
}
