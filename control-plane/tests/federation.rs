//! Phase 7 against a live engine: what is shared and what is not, each command
//! iii cloud may send and each reason to refuse it, the sealed work from the
//! browser's side to the provider's `start`, and the limits across machines.
//! A stand-in for the `iii-cloud` worker registers the function the control
//! plane trusts it by (`iii-cloud::machine::status`) and plays its part.

mod common;

use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use common::*;
use hpke::aead::AesGcm256;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, OpModeS, Serializable, single_shot_seal};
use iii_activity::{
    ActivityRecord, AttentionAction, AttentionRecord, AttentionSeverity, AttentionState,
    CommandRequest, CommandResponse, ExecutionContext, Handlers, KindManifest, Origin,
    ProviderManifest, ProviderRuntime, RespondRequest, RespondResponse, SnapshotPage, StartRequest,
    StartResponse, with_context,
};
use iii_control_plane::config::{PolicyConfig, config_id};
use iii_sdk::{CallRequest, Error, IIIClient, RegisterFunction};
use serde_json::{Value, json};

const CLOUD_MACHINE: &str = "0b6c2a9e-4f1d-4e8a-a3c5-7d9e1f2b4c6a";
const SECRET_TEXT: &str = "SENTINEL-do-not-leak";

#[derive(Default)]
struct Seen {
    starts: Vec<StartRequest>,
    /// The context each start came with.
    contexts: Vec<iii_activity::ExecutionContext>,
    commands: Vec<CommandRequest>,
    responds: Vec<RespondRequest>,
    /// Set, the next answer handed to the worker is one it tells of too: allowed, or denied.
    tell: Option<bool>,
    /// Set, the worker clears the next item it is answered on before the answer comes back, as the harness does.
    clear: bool,
    /// Set, the next answer handed to the worker comes after another one.
    refuse: bool,
}

struct World {
    _engine: Engine,
    _plane: ControlPlane,
    _data: tempfile::TempDir,
    person: Arc<IIIClient>,
    cloud: Arc<IIIClient>,
    runtime: ProviderRuntime,
    held: Arc<Mutex<Vec<ActivityRecord>>>,
    items: Arc<Mutex<Vec<AttentionRecord>>>,
    seen: Arc<Mutex<Seen>>,
    link: Arc<Mutex<Value>>,
    events: Arc<Mutex<Vec<Value>>>,
    projects: Arc<Mutex<Vec<Value>>>,
    _provider: Arc<IIIClient>,
}

fn shell_schema() -> Value {
    json!({
        "type": "object", "additionalProperties": false, "required": ["command"],
        "properties": {
            "command": { "type": "string", "maxLength": 200 },
            "args": { "type": "array" },
            "cwd": { "type": "string" },
        }
    })
}

fn job(external: &str, project: &str, state: iii_activity::ObservedState) -> ActivityRecord {
    let mut record = ActivityRecord::new("default", "shell", "shell.job", external, SECRET_TEXT);
    record.label = "Shell job".into();
    record.description = Some(SECRET_TEXT.into());
    record.capabilities = vec!["stop".into()];
    record.observed_state = state;
    record.context.project_id = Some(project.into());
    record.attributes.insert("cwd".into(), SECRET_TEXT.into());
    record
}

async fn world() -> Option<World> {
    let engine = Engine::start_configured()?;
    // The harness: the projects and their folders.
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
    // The provider, shaped like the ide: jobs, `start`, `command`, `respond`.
    let provider = connect(&engine.url, "shell-worker").await;
    let held: Arc<Mutex<Vec<ActivityRecord>>> = Arc::default();
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let items: Arc<Mutex<Vec<AttentionRecord>>> = Arc::default();
    let snapshot_items = items.clone();
    let (snapshot, starts, commands, responds) =
        (held.clone(), seen.clone(), seen.clone(), seen.clone());
    let told_by: Arc<std::sync::OnceLock<ProviderRuntime>> = Arc::default();
    let teller = told_by.clone();
    let manifest = ProviderManifest::new("shell", "1.0.0")
        .kind(
            KindManifest::new("shell.job", "Shell job")
                .capabilities(["stop", "pause", "resume"])
                .start_input(shell_schema()),
        )
        .kind(KindManifest::new("agent.session", "Agent session"));
    let handlers = Handlers::new(move |_| {
        let activities = snapshot.lock().unwrap().clone();
        let attention = snapshot_items.lock().unwrap().clone();
        async move {
            Ok::<_, Error>(SnapshotPage {
                activities,
                attention,
                cursor: None,
            })
        }
    })
    .command(move |request: CommandRequest| {
        let answer = match request.external_id.as_str() {
            "busy" | "busy-elsewhere" => CommandResponse::refused("agent_busy", SECRET_TEXT),
            "over" => CommandResponse::refused("not_running", SECRET_TEXT),
            // An agent in the middle of a turn: told, and it ends later.
            "agent" => CommandResponse::accepted(),
            // A provider that says why in words, where a code goes.
            "wordy" => CommandResponse::refused(SECRET_TEXT, SECRET_TEXT),
            _ => CommandResponse::completed(),
        };
        commands.lock().unwrap().commands.push(request);
        async move { Ok::<_, Error>(answer) }
    })
    .respond(move |request: RespondRequest| {
        let (tell, clear, refuse) = {
            let mut seen = responds.lock().unwrap();
            seen.responds.push(request.clone());
            let clear = std::mem::take(&mut seen.clear);
            (seen.tell.take(), clear, std::mem::take(&mut seen.refuse))
        };
        let teller = teller.clone();
        async move {
            if let Some(approved) = tell {
                let runtime: &ProviderRuntime = teller.get().expect("the provider is registered");
                runtime
                    .emit_attention_answered(&request.attention_id, approved)
                    .await;
                // The control plane hears of it before the answer comes back.
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            }
            if clear {
                let runtime: &ProviderRuntime = teller.get().expect("the provider is registered");
                runtime.emit_attention_clear(&request.attention_id).await;
                tokio::time::sleep(std::time::Duration::from_millis(1_000)).await;
            }
            // `gone`: settled elsewhere, or held for something else since it was read.
            let gone = refuse || request.attention_id.ends_with(":gone");
            match request.attention_id.rsplit(':').next() {
                // Its own call to the gate failed, or ran out of time; or it never said a thing.
                Some("gate-down") => return Ok(RespondResponse::refused("failed", SECRET_TEXT)),
                Some("gate-late") => return Ok(RespondResponse::refused("no_answer", SECRET_TEXT)),
                Some("silent") => return Err(Error::Timeout),
                _ => {}
            }
            Ok::<_, Error>(match gone {
                true => RespondResponse::refused("not_open", SECRET_TEXT),
                false => RespondResponse::completed(),
            })
        }
    })
    .start(move |request: StartRequest| {
        let refuse = request.input["command"] == "refuse-me";
        let no_model = request.input["command"] == "no-model";
        let crash = request.input["command"] == "crash-me";
        starts.lock().unwrap().starts.push(request);
        let contexts = starts.clone();
        async move {
            contexts
                .lock()
                .unwrap()
                .contexts
                .push(iii_activity::ExecutionContext::current());
            if crash {
                return Err(Error::Handler("database is locked".into()));
            }
            if refuse {
                return Err(Error::Handler(
                    "invalid_input: refuse-me is not a command here".into(),
                ));
            }
            if no_model {
                return Err(Error::Handler(
                    "no_default_model: this machine has no default model".into(),
                ));
            }
            Ok::<_, Error>(StartResponse {
                external_id: "job-from-cloud".into(),
            })
        }
    });
    let runtime = ProviderRuntime::register(&provider, manifest, handlers);
    let _ = told_by.set(runtime.clone());
    // The stand-in for the iii-cloud worker.
    let cloud = connect(&engine.url, "iii-cloud-fake").await;
    let link = Arc::new(Mutex::new(
        json!({ "state": "linked", "machine_id": "cloud-1" }),
    ));
    let status = link.clone();
    cloud.register_function(
        "iii-cloud::machine::status",
        RegisterFunction::new(move |_: Value| Ok::<_, Error>(status.lock().unwrap().clone())),
    );
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = events.clone();
    cloud.register_function(
        "iii-cloud::on-federation",
        RegisterFunction::new(move |event: Value| {
            sink.lock().unwrap().push(event);
            Ok::<_, Error>(json!({ "ok": true }))
        }),
    );
    cloud.observe(
        iii_sdk::Source::function("control-plane::on-federation-changed")
            .capture([iii_sdk::Capture::Input]),
        "iii-cloud::on-federation",
    );
    let data = tempfile::tempdir().unwrap();
    let plane = ControlPlane::start(&engine.url, data.path());
    let person = connect(&engine.url, "person").await;
    wait_ready(&person).await;
    std::mem::forget(harness);
    Some(World {
        _engine: engine,
        _plane: plane,
        _data: data,
        person,
        cloud,
        runtime,
        held,
        items,
        seen,
        link,
        events,
        projects,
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

    async fn raise(&self, record: AttentionRecord) {
        self.items.lock().unwrap().push(record.clone());
        self.runtime.emit_attention_set(record).await;
    }

    async fn policy(&self, mutate: impl FnOnce(&mut Value)) {
        let mut value = PolicyConfig::default().to_json();
        let current = call(&self.person, "control-plane::policies::get", json!({}))
            .await
            .unwrap();
        value["federation"] = current["effective"]["federation"].clone();
        value["budgets"] = current["effective"]["budgets"].clone();
        mutate(&mut value);
        self.person
            .call(
                CallRequest {
                    function_id: "configuration::set".into(),
                    payload: json!({ "id": config_id(), "value": value }),
                    action: None,
                    timeout_ms: Some(10_000),
                }
                .namespace("default"),
            )
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }

    /// Sharing on with only the grants named: turning sharing on would turn
    /// every grant on, so the first turn-on switches the others off.
    async fn share(&self, grants: Value) -> Value {
        let on = call(&self.person, "control-plane::federation::get", json!({}))
            .await
            .unwrap()["sharing"]
            == true;
        let mut request = json!({ "sharing": true, "projects": { "p1": true } });
        if !on {
            request["remote_commands"] = json!("off");
            request["accept_work"] = json!({ "enabled": false, "kinds": [] });
            request["chat"] = json!(false);
        }
        for (key, value) in grants.as_object().cloned().unwrap_or_default() {
            request[key] = value;
        }
        call(&self.person, "control-plane::federation::set", request)
            .await
            .unwrap()
    }

    async fn execute(&self, kind: &str, payload: Value, expires_in_s: i64) -> Value {
        let now = iii_activity::now_ms();
        let command = json!({
            "id": format!("cmd-{}", uuid::Uuid::new_v4()), "machine_id": CLOUD_MACHINE, "kind": kind,
            "payload": payload, "issued_by": { "platform": "web" },
            "issued_at": now, "expires_at": now + expires_in_s * 1000,
        });
        self.execute_raw(command).await
    }

    async fn execute_raw(&self, command: Value) -> Value {
        call(
            &self.cloud,
            "control-plane::remote::execute",
            json!({ "command": command }),
        )
        .await
        .unwrap()
    }

    async fn public_key(&self) -> String {
        call(&self.person, "control-plane::federation::get", json!({}))
            .await
            .unwrap()["public_key"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn seal(&self, public_key: &str, work: &str, kind: &str, input: &Value) -> Value {
        let pk = <X25519HkdfSha256 as hpke::Kem>::PublicKey::from_bytes(
            &B64.decode(public_key).unwrap(),
        )
        .unwrap();
        let (enc, ct) = single_shot_seal::<AesGcm256, HkdfSha256, X25519HkdfSha256>(
            &OpModeS::Base,
            &pk,
            b"iii-fleet-work-v1",
            input.to_string().as_bytes(),
            format!("{work}:{CLOUD_MACHINE}:{kind}").as_bytes(),
        )
        .unwrap();
        json!({ "enc": B64.encode(enc.to_bytes()), "ct": B64.encode(ct) })
    }

    async fn offer(
        &self,
        work: &str,
        kind: &str,
        project: &str,
        mode: &str,
        input: &Value,
    ) -> Value {
        let sealed = self.seal(&self.public_key().await, work, kind, input);
        self.execute(
            "work.offer",
            json!({ "work_id": work, "kind": kind, "label": "x", "project_id": project, "mode": mode, "sealed": sealed }),
            60,
        )
        .await
    }
}

fn futures_view(w: &World) -> String {
    let person = w.person.clone();
    let handle = tokio::runtime::Handle::current();
    std::thread::scope(|scope| {
        scope
            .spawn(move || {
                handle.block_on(call(&person, "control-plane::federation::view", json!({})))
            })
            .join()
            .map(|r| format!("{r:?}"))
            .unwrap_or_default()
    })
}

fn reason(answer: &Value) -> &str {
    answer["reason"].as_str().unwrap_or("")
}

/// Every key of every object in `value`, with the path it is found at.
fn keys(value: &Value, path: &str, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                out.push(format!("{path}.{key}"));
                keys(inner, &format!("{path}.{key}"), out);
            }
        }
        Value::Array(list) => list.iter().for_each(|v| keys(v, &format!("{path}[]"), out)),
        _ => {}
    }
}

#[tokio::test]
async fn the_link_is_what_the_worker_says_and_a_missing_worker_is_said_so() {
    let Some(w) = world().await else { return };
    for state in [
        "signed_out",
        "off",
        "linking",
        "linked",
        "offline",
        "removed",
        "error",
    ] {
        *w.link.lock().unwrap() = json!({ "state": state, "machine_id": "c1", "last_push_at": "2026-12-18T00:00:00Z",
                                         "error": "e", "pending": ["machine_removal", "history_deletion"] });
        let got = call(&w.person, "control-plane::federation::get", json!({}))
            .await
            .unwrap();
        assert_eq!(got["link"]["state"], state, "{got}");
        assert_eq!(
            got["link"]["pending"],
            json!(["machine_removal", "history_deletion"])
        );
        assert_eq!(got["link"]["machine_id"], "c1");
    }
    *w.link.lock().unwrap() = json!({ "state": "something-new" });
    let got = call(&w.person, "control-plane::federation::get", json!({}))
        .await
        .unwrap();
    assert_eq!(got["link"]["state"], "error");
    // A fresh install warns of nothing: rules without a limit are inactive.
    let policies = call(&w.person, "control-plane::policies::get", json!({}))
        .await
        .unwrap();
    assert_eq!(policies["warnings"], json!([]), "{policies}");
    assert!(!policies["inactive"].as_array().unwrap().is_empty());
    assert_eq!(got["sharing"], false);
    assert!(got["public_key"].as_str().is_some_and(|k| !k.is_empty()));
    assert_eq!(got["machine_id"].as_str().unwrap().len(), 36);
    assert_eq!(
        got["projects"].as_array().unwrap().len(),
        2,
        "the harness's projects, none shared"
    );
    // Without the worker: not installed.
    let alone = Engine::start_configured().unwrap();
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&alone.url, data.path());
    let caller = connect(&alone.url, "alone-caller").await;
    // `get` answers while the control plane is still starting.
    let early = call(&caller, "control-plane::federation::get", json!({})).await;
    assert!(
        early.is_ok()
            || until(30, || async {
                call(&caller, "control-plane::federation::get", json!({}))
                    .await
                    .ok()
            })
            .await
            .is_some()
    );
    wait_ready(&caller).await;
    let got = call(&caller, "control-plane::federation::get", json!({}))
        .await
        .unwrap();
    assert_eq!(got["link"]["state"], "worker_missing");
}

#[tokio::test]
async fn only_a_person_shares_every_grant_needs_sharing_and_a_kind_needs_a_provider() {
    let Some(w) = world().await else { return };
    let err = call(
        &w.person,
        "control-plane::federation::set",
        json!({ "remote_commands": "respond" }),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("sharing_off"), "{err}");
    let agent = ExecutionContext {
        session_id: Some("agent-1".into()),
        ..ExecutionContext::default()
    };
    let denied = with_context(
        &agent,
        call(
            &w.person,
            "control-plane::federation::set",
            json!({ "sharing": true }),
        ),
    )
    .await;
    assert!(denied.is_err(), "an agent cannot share");
    let err = call(
        &w.person,
        "control-plane::federation::set",
        json!({ "sharing": true, "accept_work": { "enabled": true, "kinds": ["agent.session"] } }),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("kind_not_startable"), "{err}");
    let on = w.share(json!({ "remote_commands": "respond", "accept_work": { "enabled": true, "kinds": ["shell.job"] } })).await;
    assert_eq!(on["sharing"], true);
    assert_eq!(on["remote_commands"], "respond");
    assert_eq!(on["accept_work"]["kinds"], json!(["shell.job"]));
    let shared: Vec<&Value> = on["projects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["shared"] == true)
        .collect();
    assert_eq!(shared.len(), 1);
    // Turning sharing off turns every grant off with it.
    let off = call(
        &w.person,
        "control-plane::federation::set",
        json!({ "sharing": false }),
    )
    .await
    .unwrap();
    assert_eq!(off["remote_commands"], "off");
    assert_eq!(off["accept_work"]["enabled"], false);
    assert_eq!(off["history_sync"], false);
    // Each turn-on is dated, so the iii-cloud worker sees off-and-on again however quick it was.
    let first = on["sharing_since"]
        .as_i64()
        .expect("sharing_since while sharing");
    assert!(off["sharing_since"].is_null(), "{off}");
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let again = call(
        &w.person,
        "control-plane::federation::set",
        json!({ "sharing": true }),
    )
    .await
    .unwrap();
    assert!(again["sharing_since"].as_i64().unwrap() > first, "{again}");
    // Turning sharing on turns on what iii cloud can do, unless the request says otherwise.
    assert_eq!(again["remote_commands"], "respond_and_control");
    assert_eq!(again["accept_work"]["enabled"], true);
    assert!(
        again["projects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["shared"] == true),
        "{again}"
    );
    let kept = call(
        &w.person,
        "control-plane::federation::set",
        json!({ "sharing": true, "machine_name": "Renamed" }),
    )
    .await
    .unwrap();
    assert_eq!(
        kept["sharing_since"], again["sharing_since"],
        "a change while on is not a turn-on"
    );
    call(
        &w.person,
        "control-plane::federation::set",
        json!({ "sharing": false }),
    )
    .await
    .unwrap();
    // Switching the grants off together with sharing is one call, as a person switches them.
    w.share(json!({ "remote_commands": "respond_and_control", "fleet_budgets": true, "history_sync": true }))
        .await;
    let all_off = call(
        &w.person,
        "control-plane::federation::set",
        json!({
            "sharing": false, "remote_commands": "off", "fleet_budgets": false, "history_sync": false,
            "accept_work": { "enabled": false, "kinds": [] },
        }),
    )
    .await
    .unwrap();
    assert_eq!(all_off["sharing"], false, "{all_off}");
    assert_eq!(all_off["remote_commands"], "off");
    assert_eq!(all_off["fleet_budgets"], false);
    // Two changes at once keep each other's: a person switches one grant while
    // the last one is still being saved.
    w.share(json!({})).await;
    for round in 0..3 {
        let (budgets, history) = tokio::join!(
            call(
                &w.person,
                "control-plane::federation::set",
                json!({ "fleet_budgets": true })
            ),
            call(
                &w.person,
                "control-plane::federation::set",
                json!({ "history_sync": true })
            ),
        );
        budgets.unwrap();
        history.unwrap();
        let both = call(&w.person, "control-plane::federation::get", json!({}))
            .await
            .unwrap();
        assert_eq!(
            (&both["fleet_budgets"], &both["history_sync"]),
            (&json!(true), &json!(true)),
            "round {round}: {both}"
        );
        call(
            &w.person,
            "control-plane::federation::set",
            json!({ "fleet_budgets": false, "history_sync": false }),
        )
        .await
        .unwrap();
    }
    call(
        &w.person,
        "control-plane::federation::set",
        json!({ "sharing": false }),
    )
    .await
    .unwrap();
    // A grant switched on still needs sharing.
    let err = call(
        &w.person,
        "control-plane::federation::set",
        json!({ "sharing": false, "history_sync": true }),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("sharing_off"), "{err}");
    // iii cloud is not a person: it cannot call `set`, `budgets` or `execute` as another worker.
    let intruder = call(
        &w.person,
        "control-plane::remote::execute",
        json!({ "command": {} }),
    )
    .await
    .unwrap_err();
    assert!(
        intruder.to_string().to_lowercase().contains("forbidden"),
        "{intruder}"
    );
}

/// The harness tells of a new project after it answers who created it.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_created_a_moment_ago_is_shared_at_once() {
    let Some(w) = world().await else { return };
    // The list is read, and kept, before the project exists. No event says it changed.
    let before = call(&w.person, "control-plane::federation::get", json!({}))
        .await
        .unwrap();
    assert_eq!(before["projects"].as_array().unwrap().len(), 2, "{before}");
    w.projects
        .lock()
        .unwrap()
        .push(json!({ "id": "p3", "name": "Just-Made", "folders": ["/work/new"] }));
    let on = w.share(json!({ "projects": { "p3": true } })).await;
    let made = on["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "p3")
        .unwrap_or_else(|| panic!("{on}"));
    assert_eq!(
        (&made["name"], &made["shared"]),
        (&json!("Just-Made"), &json!(true))
    );
    let err = call(
        &w.person,
        "control-plane::federation::set",
        json!({ "projects": { "p9": true } }),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("has no project p9"), "{err}");
}

/// Turning sharing on without a list shares every project, one made a moment ago included.
#[tokio::test(flavor = "multi_thread")]
async fn the_first_turn_on_shares_a_project_created_a_moment_ago() {
    let Some(w) = world().await else { return };
    call(&w.person, "control-plane::federation::get", json!({}))
        .await
        .unwrap();
    w.projects
        .lock()
        .unwrap()
        .push(json!({ "id": "p3", "name": "Just-Made", "folders": [] }));
    let on = call(
        &w.person,
        "control-plane::federation::set",
        json!({ "sharing": true }),
    )
    .await
    .unwrap();
    let shared = on["projects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["shared"] == true);
    assert_eq!(shared.count(), 3, "{on}");
}

/// D-263: a machine that turned sharing on while its harness still started allowed shell commands only, for good. What
/// the person allows is not what is connected: every kind is, and the offer says that a worker is away. A list that
/// the person chose does not grow.
#[tokio::test(flavor = "multi_thread")]
async fn every_kind_of_work_is_allowed_whatever_is_connected_and_a_chosen_list_does_not_grow() {
    let Some(w) = world().await else { return };
    let set = async |change: Value| call(&w.person, "control-plane::federation::set", change).await;
    // What Sharing shows is what iii cloud gets.
    let allowed = async || {
        let read = async |id: &str| call(&w.person, id, json!({})).await.unwrap();
        let shown = read("control-plane::federation::get").await["accept_work"].take();
        let view = read("control-plane::federation::view").await;
        assert_eq!(view["machine"]["accept_work"], shown["kinds"]);
        (shown["all"] == true, shown["kinds"].clone())
    };
    let offer = async |work: &str, kind: &str| {
        let input = json!({ "command": "npm" });
        w.offer(work, kind, "p1", "machine", &input).await
    };
    // Waits until the provider's `status` is this one.
    let stands = async |provider: &str, status: &str| {
        until(10, || async {
            let list = call(&w.person, "control-plane::providers::list", json!({}));
            let list = list.await.ok()?["providers"].take();
            let is = |p: &Value| p["provider"] == provider && p["status"] == status;
            list.as_array()?.iter().any(is).then_some(())
        })
        .await
        .unwrap_or_else(|| panic!("{provider} is not {status}"));
    };
    let connects = async |name: &str, kind: &str| {
        let worker = connect(&w._engine.url, name).await;
        let kind = KindManifest::new(kind, kind).start_input(shell_schema());
        let handlers = Handlers::new(|_| async { Ok::<_, Error>(SnapshotPage::default()) }).start(
            |_: StartRequest| async {
                Ok::<_, Error>(StartResponse {
                    external_id: "from-cloud".into(),
                })
            },
        );
        let manifest = ProviderManifest::new(name, "1.0.0").kind(kind);
        let runtime = ProviderRuntime::register(&worker, manifest, handlers);
        stands(name, "connected").await;
        (worker, runtime)
    };
    let every = json!(["agent.session", "shell.job", "workflow.run"]);

    set(json!({ "sharing": true })).await.unwrap();
    assert_eq!(allowed().await, (true, every.clone()));
    let early = offer("w-early", "agent.session").await;
    assert_eq!(reason(&early), "provider_unavailable", "{early}");

    // The harness comes up, and its work is taken with nobody touching a thing.
    let (harness, _up) = connects("harness", "agent.session").await;
    let taken = offer("w-late", "agent.session").await;
    assert_eq!(taken["status"], "completed", "{taken}");
    harness.shutdown_async().await;
    stands("harness", "disconnected").await;
    assert_eq!(allowed().await, (true, every.clone()));

    // While it is away, one kind goes off and on again, and it is every kind as before.
    let two = json!(["agent.session", "workflow.run"]);
    set(json!({ "accept_work": { "kinds": two } }))
        .await
        .unwrap();
    assert_eq!(allowed().await, (false, two));
    let off = offer("w-off", "shell.job").await;
    assert_eq!(reason(&off), "kind_not_allowed", "{off}");
    set(json!({ "accept_work": { "all": true } }))
        .await
        .unwrap();
    assert_eq!(allowed().await, (true, every));

    // The person chose: what connects later is not in the list, and one that nothing starts can't be added to it.
    let chosen = json!(["shell.job"]);
    set(json!({ "accept_work": { "kinds": chosen } }))
        .await
        .unwrap();
    let (_workflow, _up) = connects("workflow", "workflow.run").await;
    assert_eq!(allowed().await, (false, chosen.clone()));
    let not = offer("w-not", "workflow.run").await;
    assert_eq!(reason(&not), "kind_not_allowed", "{not}");
    let more = json!(["shell.job", "agent.session"]);
    let err = set(json!({ "accept_work": { "kinds": more } })).await;
    let err = err.unwrap_err().to_string();
    assert!(err.contains("kind_not_startable"), "{err}");

    // What a machine stored before this is a list, and stays one.
    set(json!({ "accept_work": { "all": true } }))
        .await
        .unwrap();
    let stored = json!({ "enabled": true, "kinds": chosen });
    w.policy(|v| v["federation"]["accept_work"] = stored).await;
    assert_eq!(allowed().await, (false, chosen));
}

#[tokio::test]
async fn the_view_is_a_closed_list_of_the_shared_projects_and_its_revision_follows_what_it_says() {
    let Some(w) = world().await else { return };
    w.share(json!({ "fleet_budgets": true })).await;
    w.put(job("a", "p1", iii_activity::ObservedState::Running))
        .await;
    w.put(job("other", "p2", iii_activity::ObservedState::Running))
        .await;
    w.put(job("loose", "p3", iii_activity::ObservedState::Running))
        .await;
    let id = |e: &str| format!("default:shell:shell.job:{e}");
    w.raise(AttentionRecord {
        id: "default:shell:attention:ask:a:q".into(),
        activity_id: Some(id("a")),
        project_id: Some("p1".into()),
        source: "shell".into(),
        kind: "approval".into(),
        severity: AttentionSeverity::Warning,
        title: SECRET_TEXT.into(),
        description: SECRET_TEXT.into(),
        subject: Some(iii_activity::AttentionSubject {
            kind: "function_id".into(),
            value: "github::pr::create".into(),
            words: Some(SECRET_TEXT.into()),
            words_cut: false,
        }),
        actions: vec![
            AttentionAction {
                id: "approve".into(),
                label: SECRET_TEXT.into(),
                style: None,
                input: None,
                open: None,
            },
            AttentionAction {
                id: "deny".into(),
                label: SECRET_TEXT.into(),
                style: None,
                input: None,
                open: None,
            },
        ],
        state: AttentionState::Open,
        created_at: 1,
        resolved_at: None,
        resolved_by: None,
    })
    .await;
    w.raise(AttentionRecord {
        id: "default:shell:attention:ask:a:q2".into(),
        activity_id: Some(id("a")),
        project_id: Some("p1".into()),
        source: "shell".into(),
        kind: "question".into(),
        severity: AttentionSeverity::Info,
        title: SECRET_TEXT.into(),
        description: SECRET_TEXT.into(),
        subject: None,
        actions: vec![AttentionAction {
            id: "answer".into(),
            label: SECRET_TEXT.into(),
            style: None,
            input: None,
            open: None,
        }],
        state: AttentionState::Open,
        created_at: 2,
        resolved_at: None,
        resolved_by: None,
    })
    .await;
    let view = until(10, || async {
        let v = call(&w.person, "control-plane::federation::view", json!({}))
            .await
            .ok()?;
        (v["attention"].as_array()?.len() == 2).then_some(v)
    })
    .await;
    let view = view.unwrap_or_else(|| {
        panic!(
            "the view shows the shared project's work and items: {:?}",
            futures_view(&w)
        )
    });
    assert!(
        !view.to_string().contains(SECRET_TEXT),
        "nothing of a name, description, title or label leaves: {view}"
    );
    assert_eq!(
        view["activities"].as_array().unwrap().len(),
        1,
        "only the shared project's work"
    );
    assert_eq!(view["projects"].as_array().unwrap().len(), 1);
    assert_eq!(view["projects"][0]["name"], "My-App");
    // The month in UTC and what was spent in it, or null when nothing said a cost: always both.
    let spend = &view["projects"][0]["summary"]["spend"];
    let month = spend["month"].as_str().unwrap();
    assert!(month.len() == 7 && month.as_bytes()[4] == b'-', "{month}");
    assert!(
        spend
            .get("month_usd")
            .is_some_and(|m| m.is_null() || m.is_number())
    );
    assert!(
        view["projects"][0]["usage"].is_object(),
        "usage while the machine counts in the budgets"
    );
    let approval = view["attention"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "approval")
        .unwrap();
    assert_eq!(
        approval["subject"],
        json!({ "type": "function_id", "value": "github::pr::create" })
    );
    assert_eq!(approval["actions"], json!(["approve", "deny"]));
    let question = view["attention"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "question")
        .unwrap();
    assert_eq!(
        question["actions"],
        json!([]),
        "a question is answered on the machine"
    );
    assert_eq!(view["activities"][0]["label"], "Shell job");
    // The list of keys is closed.
    let mut found = Vec::new();
    keys(&view, "", &mut found);
    let allowed = [
        ".contract",
        ".revision",
        ".generated_at",
        ".machine",
        ".projects",
        ".activities",
        ".attention",
        ".machine.local_id",
        ".machine.name",
        ".machine.os",
        ".machine.arch",
        ".machine.iii_version",
        ".machine.control_plane_version",
        ".machine.remote_commands",
        ".machine.accept_work",
        ".machine.chat",
        ".machine.names",
        ".machine.fixes",
        ".machine.fleet_budgets",
        ".machine.history_sync",
        ".machine.public_key",
        ".machine.resources",
        ".projects[].id",
        ".projects[].name",
        ".projects[].active",
        ".projects[].attention",
        ".projects[].usage",
        ".projects[].usage.cost_today_usd",
        ".projects[].usage.agents_active",
        ".projects[].cloud",
        ".projects[].summary",
        ".projects[].summary.advanced",
        ".projects[].summary.advanced.total",
        ".projects[].summary.advanced.by_kind",
        ".projects[].summary.stuck",
        ".projects[].summary.stuck.failed",
        ".projects[].summary.stuck.unknown",
        ".projects[].summary.stuck.orphan",
        ".projects[].summary.stuck.queued",
        ".projects[].summary.waiting_on_you",
        ".projects[].summary.waiting_on_you.approval",
        ".projects[].summary.waiting_on_you.question",
        ".projects[].summary.waiting_on_you.action_required",
        ".projects[].summary.waiting_on_you.conflict",
        ".projects[].summary.waiting_on_you.message",
        ".projects[].summary.running",
        ".projects[].summary.idle",
        ".projects[].summary.spend",
        ".projects[].summary.spend.cost_usd",
        ".projects[].summary.spend.input_tokens",
        ".projects[].summary.spend.output_tokens",
        ".projects[].summary.spend.month",
        ".projects[].summary.spend.month_usd",
        ".activities[].id",
        ".activities[].kind",
        ".activities[].label",
        ".activities[].project_id",
        ".activities[].parent_id",
        ".activities[].root_id",
        ".activities[].owner_type",
        ".activities[].desired_state",
        ".activities[].observed_state",
        ".activities[].health",
        ".activities[].capabilities",
        ".activities[].started_at",
        ".activities[].finished_at",
        ".activities[].cpu_percent",
        ".activities[].rss_bytes",
        ".activities[].work_id",
        ".activities[].started_from",
        ".activities[].idle",
        ".attention[].id",
        ".attention[].activity_id",
        ".attention[].project_id",
        ".attention[].kind",
        ".attention[].severity",
        ".attention[].subject",
        ".attention[].subject.type",
        ".attention[].subject.value",
        ".attention[].actions",
        ".attention[].created_at",
    ];
    for key in &found {
        assert!(
            allowed.contains(&key.as_str())
                || key.starts_with(".machine.resources.")
                || key.starts_with(".projects[].summary.advanced.by_kind."),
            "a key outside the list: {key}"
        );
    }
    // The revision moves when the view moves and stays when it does not.
    let again = call(&w.person, "control-plane::federation::view", json!({}))
        .await
        .unwrap();
    assert_eq!(
        again["revision"], view["revision"],
        "an unchanged view keeps its revision"
    );
    let mut stopped = job("a", "p1", iii_activity::ObservedState::Stopped);
    stopped.finished_at = Some(iii_activity::now_ms());
    w.put(stopped).await;
    let moved = until(10, || async {
        let v = call(&w.person, "control-plane::federation::view", json!({}))
            .await
            .ok()?;
        (v["revision"].as_u64()? > view["revision"].as_u64()?).then_some(v)
    })
    .await
    .expect("a changed view has a greater revision");
    assert_eq!(moved["activities"][0]["observed_state"], "stopped");
    // And it was announced, once the view settled.
    let announced = until(10, || async { w.events.lock().unwrap().last().cloned() })
        .await
        .expect("on-federation-changed");
    assert!(
        announced["input"]["revision"].as_u64().is_some(),
        "{announced}"
    );
}

/// The switch is in the configuration entry, which is also written outside Sharing; where the history
/// starts is in the database. An on with no start sent nothing (D-105).
#[tokio::test]
async fn the_history_goes_from_the_moment_its_switch_is_on_whoever_turned_it() {
    let Some(mut w) = world().await else { return };
    w.share(json!({})).await;
    let db = w._data.path().join("control-plane.db");
    let start = || -> Option<i64> {
        rusqlite::Connection::open(&db)
            .unwrap()
            .query_row(
                "SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'history_since_seq'",
                [],
                |r| r.get(0),
            )
            .ok()
    };
    // The activities the history sends once `last` is in it.
    async fn sent(w: &World, last: &str) -> Vec<String> {
        let got = until(10, || async {
            let history = call(
                &w.person,
                "control-plane::federation::history",
                json!({ "after_seq": 0 }),
            )
            .await
            .ok()?;
            let ids: Vec<String> = history["entries"]
                .as_array()?
                .iter()
                .map(|e| {
                    e["activity_id"]
                        .as_str()
                        .unwrap()
                        .replace("default:shell:shell.job:", "")
                })
                .collect();
            ids.iter().any(|id| id == last).then_some(ids)
        })
        .await;
        got.unwrap_or_else(|| panic!("the history never had {last}"))
    }
    // What the history carries: work that began and, once that was seen, ended.
    async fn work(w: &World, id: &str) {
        for state in ["running", "completed"] {
            let as_it_is = serde_json::from_value(json!(state)).unwrap();
            w.put(job(id, "p1", as_it_is)).await;
            until(10, || async {
                let read = call(
                    &w.person,
                    "control-plane::activities::get",
                    json!({ "activity_id": format!("default:shell:shell.job:{id}") }),
                )
                .await
                .ok()?;
                (read["activity"]["observed_state"] == state).then_some(())
            })
            .await
            .unwrap_or_else(|| panic!("{id} never was {state}"));
        }
    }
    let switch = |on: bool| move |v: &mut Value| v["federation"]["history_sync"] = json!(on);

    work(&w, "before").await;
    w.policy(switch(true)).await;
    work(&w, "first").await;
    assert_eq!(sent(&w, "first").await, ["first"], "nothing from before");
    // Off and on again: what happened in between stays here too.
    w.policy(switch(false)).await;
    assert_eq!(start(), None);
    work(&w, "between").await;
    w.policy(switch(true)).await;
    work(&w, "second").await;
    assert_eq!(sent(&w, "second").await, ["second"]);
    // Another change of the entry does not move the start.
    let since = start();
    w.policy(|v| v["federation"]["fleet_budgets"] = json!(true))
        .await;
    assert_eq!(start(), since);

    // A machine that was already on with no start, as the one of D-105, starts when it comes up.
    w._plane.kill();
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute("DELETE FROM settings WHERE key = 'history_since_seq'", [])
        .unwrap();
    w._plane.restart();
    wait_ready(&w.person).await;
    until(10, || async { start() }).await.expect("a start");
    work(&w, "third").await;
    assert_eq!(sent(&w, "third").await, ["third"]);
}

/// "What you approve or deny is kept here", says iii cloud of a machine that syncs its history: the answer
/// closed the item and was in no history (D-105).
#[tokio::test]
async fn what_the_person_approves_or_denies_goes_in_the_history() {
    let Some(w) = world().await else { return };
    w.share(json!({ "remote_commands": "respond", "history_sync": true }))
        .await;
    w.put(job("a", "p1", iii_activity::ObservedState::Running))
        .await;
    let item = |name: &str| format!("default:shell:attention:ask:a:{name}");
    for name in ["there", "here", "gone"] {
        w.raise(AttentionRecord {
            id: item(name),
            activity_id: Some("default:shell:shell.job:a".into()),
            project_id: None,
            source: "shell".into(),
            kind: "approval".into(),
            severity: AttentionSeverity::Warning,
            title: SECRET_TEXT.into(),
            description: SECRET_TEXT.into(),
            subject: None,
            actions: vec![],
            state: AttentionState::Open,
            created_at: 1,
            resolved_at: None,
            resolved_by: None,
        })
        .await;
    }
    until(10, || async {
        call(
            &w.person,
            "control-plane::attention::get",
            json!({ "item_id": item("gone") }),
        )
        .await
        .ok()
    })
    .await
    .expect("the items arrive");
    // Approved from iii cloud, denied on the machine, and one that was answered elsewhere before.
    for (name, status) in [("there", "completed"), ("gone", "refused")] {
        let answer = w
            .execute(
                "attention.respond",
                json!({ "item_id": item(name), "action_id": "approve" }),
                60,
            )
            .await;
        assert_eq!(answer["status"], status, "{answer}");
    }
    call(
        &w.person,
        "control-plane::attention::respond",
        json!({ "item_id": item("here"), "action_id": "deny" }),
    )
    .await
    .unwrap();
    let commands = async || {
        let history = call(
            &w.person,
            "control-plane::federation::history",
            json!({ "after_seq": 0 }),
        )
        .await
        .unwrap();
        assert!(!history.to_string().contains(SECRET_TEXT), "{history}");
        history["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "command")
            .map(|e| {
                assert_eq!(e["activity_id"], "default:shell:shell.job:a");
                e["command"].clone()
            })
            .collect::<Vec<_>>()
    };
    let done = |action: &str, origin: &str| json!({ "action": action, "origin": origin, "status": "completed" });
    assert_eq!(
        commands().await,
        [done("approve", "cloud"), done("deny", "local")]
    );
    // iii cloud knows no channel: an answer from one was done on this machine.
    rusqlite::Connection::open(w._data.path().join("control-plane.db"))
        .unwrap()
        .execute(
            "UPDATE commands SET origin = 'channel' WHERE action = 'deny'",
            [],
        )
        .unwrap();
    assert_eq!(commands().await[1], done("deny", "local"));
}

/// D-141: an item a person answered says who did and from where, by whatever way the control plane heard of it.
/// The worker takes its item back before the answer it was given comes back, and its clear names nobody.
#[tokio::test]
async fn an_answered_item_says_who_answered_it_and_from_where() {
    let Some(w) = world().await else { return };
    w.share(json!({ "remote_commands": "respond" })).await;
    w.put(job("a", "p1", iii_activity::ObservedState::Running))
        .await;
    let item = |name: &str| format!("default:shell:attention:ask:a:{name}");
    let raise = async |name: &str, kind: &str| {
        w.raise(AttentionRecord {
            id: item(name),
            activity_id: Some("default:shell:shell.job:a".into()),
            project_id: None,
            source: "shell".into(),
            kind: kind.into(),
            severity: AttentionSeverity::Warning,
            title: SECRET_TEXT.into(),
            description: SECRET_TEXT.into(),
            subject: None,
            actions: vec![],
            state: AttentionState::Open,
            created_at: 1,
            resolved_at: None,
            resolved_by: None,
        })
        .await;
        until(10, || async {
            let get = json!({ "item_id": item(name) });
            call(&w.person, "control-plane::attention::get", get)
                .await
                .ok()
        })
        .await
        .expect("the item arrives");
    };
    let listed = async |name: &str| {
        let list = json!({ "state": "all", "limit": 100 });
        let list = call(&w.person, "control-plane::attention::list", list)
            .await
            .unwrap();
        let items = list["items"].as_array().unwrap().clone();
        items.into_iter().find(|i| i["id"] == item(name))
    };
    let settled = async |name: &str| {
        until(10, || async {
            listed(name)
                .await
                .filter(|i| i["state"] != "open" && !i["resolved_by"].is_null())
        })
        .await
        .map(|i| {
            let by = &i["resolved_by"];
            (
                i["state"].as_str().unwrap().to_owned(),
                by["origin"].as_str().unwrap_or_default().to_owned(),
                by["actor"]["type"].as_str().unwrap_or_default().to_owned(),
            )
        })
    };
    let by = |state: &str, origin: &str, who: &str| {
        Some((state.to_owned(), origin.to_owned(), who.to_owned()))
    };

    // From iii cloud. While the answer is on its way the item closed with no name: it is not listed as if on its own.
    for (name, kind, action) in [
        ("approved", "approval", "approve"),
        ("denied", "approval", "deny"),
    ] {
        raise(name, kind).await;
        w.seen.lock().unwrap().clear = true;
        let respond = json!({ "item_id": item(name), "action_id": action });
        let watch = async {
            for _ in 0..12 {
                tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                if let Some(read) = listed(name).await.filter(|i| i["state"] != "open") {
                    assert_eq!(read["resolved_by"]["origin"], "cloud", "{read}");
                }
            }
        };
        let (answer, ()) = tokio::join!(w.execute("attention.respond", respond, 60), watch);
        assert_eq!(answer["status"], "completed", "{answer}");
        let state = if action == "deny" {
            "dismissed"
        } else {
            "resolved"
        };
        assert_eq!(settled(name).await, by(state, "cloud", "cloud_user"));
    }

    // A question, from the Console.
    raise("asked", "question").await;
    w.seen.lock().unwrap().clear = true;
    let respond = json!({ "item_id": item("asked"), "action_id": "answer", "input": SECRET_TEXT });
    call(&w.person, "control-plane::attention::respond", respond)
        .await
        .unwrap();
    assert_eq!(settled("asked").await, by("resolved", "local", "user"));

    // In the Chat or in a terminal: the worker says that a person answered, before its clear or after it.
    for (name, kind, answered, late, state) in [
        ("chat", "approval", Some(true), false, "resolved"),
        ("terminal", "approval", Some(false), true, "dismissed"),
        ("question", "question", None, false, "resolved"),
        ("late-question", "question", None, true, "resolved"),
    ] {
        raise(name, kind).await;
        let tell = async || match answered {
            Some(approved) => {
                w.runtime
                    .emit_attention_answered(&item(name), approved)
                    .await
            }
            None => w.runtime.emit_question_answered(&item(name), false).await,
        };
        if !late {
            tell().await;
        }
        w.runtime.emit_attention_clear(&item(name)).await;
        if late {
            tell().await;
        }
        assert_eq!(settled(name).await, by(state, "local", "user"), "{name}");
    }
    // Every question of it left to the agent, there or from here, is kept as that (D-309).
    raise("left-there", "question").await;
    w.runtime.emit_question_left(&item("left-there")).await;
    w.runtime
        .emit_question_answered(&item("left-there"), false)
        .await;
    w.runtime.emit_attention_clear(&item("left-there")).await;
    // The two are sent together, and may come in either order.
    raise("left-late", "question").await;
    w.runtime
        .emit_question_answered(&item("left-late"), false)
        .await;
    assert_eq!(settled("left-late").await, by("resolved", "local", "user"));
    w.runtime.emit_question_left(&item("left-late")).await;
    raise("left-here", "question").await;
    let respond = json!({ "item_id": item("left-here"), "action_id": "answer", "input": { "answers": [null, null] } });
    call(&w.person, "control-plane::attention::respond", respond)
        .await
        .unwrap();
    for (name, left) in [
        ("left-there", json!(true)),
        ("left-late", json!(true)),
        ("left-here", json!(true)),
        ("question", Value::Null),
        ("asked", Value::Null),
    ] {
        assert_eq!(
            settled(name).await,
            by("resolved", "local", "user"),
            "{name}"
        );
        until(10, || async {
            let read = listed(name).await?;
            (read["resolved_by"]["left"] == left).then_some(())
        })
        .await
        .unwrap_or_else(|| panic!("{name}: left is not {left}"));
    }
    raise("dismissed", "question").await;
    w.runtime
        .emit_question_answered(&item("dismissed"), true)
        .await;
    assert_eq!(settled("dismissed").await, by("dismissed", "local", "user"));

    // Nobody answered it: it says so.
    raise("alone", "question").await;
    w.runtime.emit_attention_clear(&item("alone")).await;
    let alone = until(10, || async {
        listed("alone").await.filter(|i| i["state"] != "open")
    })
    .await
    .expect("it closes");
    assert!(alone["resolved_by"].is_null(), "{alone}");
}

/// The same history has what the person answered where the control plane is not asked: the Chat, a terminal, a
/// channel of the worker's own. Each request counts once, by whatever ways it is heard of, and says who did it.
#[tokio::test]
async fn an_answer_given_anywhere_is_in_the_history_once() {
    let Some(w) = world().await else { return };
    w.share(json!({ "remote_commands": "respond", "history_sync": true }))
        .await;
    w.put(job("a", "p1", iii_activity::ObservedState::Running))
        .await;
    let item = |name: &str| format!("default:shell:attention:ask:a:{name}");
    let raise = async |name: &str, kind: &str| {
        w.raise(AttentionRecord {
            id: item(name),
            activity_id: Some("default:shell:shell.job:a".into()),
            project_id: None,
            source: "shell".into(),
            kind: kind.into(),
            severity: AttentionSeverity::Warning,
            title: SECRET_TEXT.into(),
            description: SECRET_TEXT.into(),
            subject: None,
            actions: vec![],
            state: AttentionState::Open,
            created_at: 1,
            resolved_at: None,
            resolved_by: None,
        })
        .await;
        until(10, || async {
            let get = json!({ "item_id": item(name) });
            call(&w.person, "control-plane::attention::get", get)
                .await
                .ok()
        })
        .await
        .expect("the item arrives");
    };
    let commands = async || {
        let history = call(
            &w.person,
            "control-plane::federation::history",
            json!({ "after_seq": 0 }),
        )
        .await
        .unwrap();
        assert!(!history.to_string().contains(SECRET_TEXT), "{history}");
        history["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "command")
            .map(|e| {
                assert_eq!(e["activity_id"], "default:shell:shell.job:a");
                e["command"].clone()
            })
            .collect::<Vec<_>>()
    };
    let done = |action: &str, origin: &str| json!({ "action": action, "origin": origin, "status": "completed" });
    let mut said = Vec::new();
    let settled = async |said: &[Value]| {
        until(10, || async {
            (commands().await.len() >= said.len()).then_some(())
        })
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(commands().await, said);
    };

    // In the Chat, or in a terminal: only the worker knows, and it says it before or after it clears the item.
    for (name, approved, cleared_first) in [("chat", true, false), ("terminal", false, true)] {
        raise(name, "approval").await;
        if cleared_first {
            w.runtime.emit_attention_clear(&item(name)).await;
        }
        w.runtime
            .emit_attention_answered(&item(name), approved)
            .await;
        w.runtime.emit_attention_clear(&item(name)).await;
        said.push(done(if approved { "approve" } else { "deny" }, "local"));
        settled(&said).await;
    }

    // From iii cloud, and the worker tells of it too, while the answer is on its way or after: once, from iii cloud.
    for (name, late) in [("cloud", false), ("cloud-late", true)] {
        raise(name, "approval").await;
        if !late {
            w.seen.lock().unwrap().tell = Some(true);
        }
        let respond = json!({ "item_id": item(name), "action_id": "approve" });
        let answer = w.execute("attention.respond", respond, 60).await;
        assert_eq!(answer["status"], "completed", "{answer}");
        if late {
            w.runtime.emit_attention_answered(&item(name), true).await;
        }
        said.push(done("approve", "cloud"));
        settled(&said).await;
    }

    // Its worker did not take the answer, or did not say so: iii cloud is not told that it did, and nothing is kept.
    for (name, why) in [
        ("gate-down", "failed"),
        ("gate-late", "call_failed"),
        ("silent", "call_failed"),
    ] {
        raise(name, "approval").await;
        let respond = json!({ "item_id": item(name), "action_id": "approve" });
        let answer = w.execute("attention.respond", respond, 60).await;
        assert_eq!(
            (&answer["status"], &answer["reason"]),
            (&json!("failed"), &json!(why)),
            "{name}: {answer}"
        );
        settled(&said).await;
    }

    // An agent's card is a question with options: which of them allow, only its worker knows.
    raise("card", "question").await;
    w.seen.lock().unwrap().tell = Some(false);
    let respond = json!({ "item_id": item("card"), "action_id": "answer", "input": SECRET_TEXT });
    call(&w.person, "control-plane::attention::respond", respond)
        .await
        .unwrap();
    said.push(done("deny", "local"));
    settled(&said).await;

    // A terminal agent's wait, answered from here.
    raise("wait", "action_required").await;
    let respond = json!({ "item_id": item("wait"), "action_id": "approve" });
    call(&w.person, "control-plane::attention::respond", respond)
        .await
        .unwrap();
    said.push(done("approve", "local"));
    settled(&said).await;

    // Refused here because it was answered in the Chat a moment before: what counts is what was said there.
    raise("lost", "approval").await;
    {
        let mut seen = w.seen.lock().unwrap();
        seen.tell = Some(false);
        seen.refuse = true;
    }
    let respond = json!({ "item_id": item("lost"), "action_id": "approve" });
    let answer = w.execute("attention.respond", respond, 60).await;
    assert_eq!(answer["status"], "refused", "{answer}");
    said.push(done("deny", "local"));
    settled(&said).await;

    // The job itself, held at the day's cost: the control plane's own request, about the activity that asked.
    w.policy(|policy| policy["budgets"]["projects"] = json!({ "p1": { "daily_cost_usd": 0.0 } }))
        .await;
    let ask = json!({
        "activity": { "provider": "shell", "kind": "shell.job", "external_id": "a" },
        "context": { "project_id": "p1", "session_id": "agent-1" },
    });
    let held = until(10, || async {
        let held = call(&w.person, "control-plane::resources::request", ask.clone())
            .await
            .unwrap();
        (held["decision"] == "requires_approval").then_some(held)
    })
    .await
    .expect("past the day's cost, a person decides");
    let respond = json!({ "item_id": held["attention_id"], "action_id": "deny" });
    call(&w.person, "control-plane::attention::respond", respond)
        .await
        .unwrap();
    said.push(done("deny", "local"));
    settled(&said).await;

    // Nobody answered: the turn ended, or the question asked for no leave.
    for (name, kind) in [("ended", "approval"), ("question", "question")] {
        raise(name, kind).await;
    }
    w.runtime.emit_attention_clear(&item("ended")).await;
    let respond =
        json!({ "item_id": item("question"), "action_id": "answer", "input": SECRET_TEXT });
    call(&w.person, "control-plane::attention::respond", respond)
        .await
        .unwrap();
    settled(&said).await;
}

#[tokio::test]
async fn each_command_is_judged_in_order_and_answered_without_names() {
    let Some(w) = world().await else { return };
    w.share(json!({ "remote_commands": "respond_and_control" }))
        .await;
    w.put(job("a", "p1", iii_activity::ObservedState::Running))
        .await;
    w.put(job("other", "p2", iii_activity::ObservedState::Running))
        .await;
    let id = |e: &str| format!("default:shell:shell.job:{e}");
    for (item, activity, kind) in [
        ("q", "a", "approval"),
        ("q2", "a", "question"),
        ("gone", "a", "approval"),
        ("o", "other", "approval"),
    ] {
        w.raise(AttentionRecord {
            id: format!("default:shell:attention:ask:{activity}:{item}"),
            activity_id: Some(id(activity)),
            project_id: None,
            source: "shell".into(),
            kind: kind.into(),
            severity: AttentionSeverity::Warning,
            title: SECRET_TEXT.into(),
            description: String::new(),
            subject: None,
            actions: vec![AttentionAction {
                id: "approve".into(),
                label: "Approve".into(),
                style: None,
                input: None,
                open: None,
            }],
            state: AttentionState::Open,
            created_at: 1,
            resolved_at: None,
            resolved_by: None,
        })
        .await;
    }
    until(10, || async {
        call(
            &w.person,
            "control-plane::attention::get",
            json!({ "item_id": "default:shell:attention:ask:other:o" }),
        )
        .await
        .ok()
    })
    .await
    .expect("the items arrive");
    let item = |n: &str, a: &str| format!("default:shell:attention:ask:{a}:{n}");
    // An approval of a shared project is answered, by iii cloud's authority.
    let done = w
        .execute(
            "attention.respond",
            json!({ "item_id": item("q", "a"), "action_id": "approve" }),
            60,
        )
        .await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(w.seen.lock().unwrap().responds[0].by.origin, Origin::Cloud);
    // One the worker does not take, because the call is held for something else by now, is
    // never `completed`.
    let gone = w
        .execute(
            "attention.respond",
            json!({ "item_id": item("gone", "a"), "action_id": "approve" }),
            60,
        )
        .await;
    assert_eq!(gone["status"], "refused", "{gone}");
    assert_eq!(reason(&gone), "item_closed");
    assert!(!gone.to_string().contains(SECRET_TEXT));
    // A question never; another project's item never; a closed item no more.
    let q = w
        .execute(
            "attention.respond",
            json!({ "item_id": item("q2", "a"), "action_id": "approve" }),
            60,
        )
        .await;
    assert_eq!(reason(&q), "action_not_allowed");
    let other = w
        .execute(
            "attention.respond",
            json!({ "item_id": item("o", "other"), "action_id": "approve" }),
            60,
        )
        .await;
    assert_eq!(reason(&other), "project_not_shared");
    // Expired, and repeated.
    let late = w
        .execute(
            "attention.respond",
            json!({ "item_id": item("q", "a"), "action_id": "approve" }),
            -3600,
        )
        .await;
    assert_eq!(reason(&late), "expired");
    let now = iii_activity::now_ms();
    let command = json!({ "id": "same-command", "machine_id": CLOUD_MACHINE, "kind": "commands.preview",
        "payload": { "action": "stop", "target": { "activity_id": id("a") } },
        "issued_by": { "platform": "app" }, "issued_at": now, "expires_at": now + 60_000 });
    let preview = w.execute_raw(command.clone()).await;
    assert_eq!(preview["status"], "completed", "{preview}");
    assert_eq!(preview["result"]["counts"]["will_apply"], 1);
    assert!(
        !preview.to_string().contains(SECRET_TEXT),
        "a preview leaves without names: {preview}"
    );
    assert_eq!(reason(&w.execute_raw(command).await), "duplicate");
    // Not an action it may take, and not a project it may see.
    for payload in [
        json!({ "action": "restart", "target": { "activity_id": id("a") } }),
        json!({ "action": "stop", "target": { "selector": "background" } }),
        json!({ "action": "stop", "target": { "activity_id": id("a") }, "include_shared": true }),
    ] {
        assert_eq!(
            reason(&w.execute("commands.preview", payload, 60).await),
            "action_not_allowed"
        );
    }
    let outside = w
        .execute(
            "commands.preview",
            json!({ "action": "stop", "target": { "activity_id": id("other") } }),
            60,
        )
        .await;
    assert_eq!(reason(&outside), "project_not_shared");
    // Execute only runs a preview a remote preview made.
    let local = call(
        &w.person,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": id("a") } }),
    )
    .await
    .unwrap();
    let wrong = w
        .execute(
            "commands.execute",
            json!({ "preview_id": local["preview_id"] }),
            60,
        )
        .await;
    assert_eq!(reason(&wrong), "preview_unknown");
    let made = w
        .execute(
            "commands.preview",
            json!({ "action": "stop", "target": { "activity_id": id("a") } }),
            60,
        )
        .await;
    let ran = w
        .execute(
            "commands.execute",
            json!({ "preview_id": made["result"]["preview_id"] }),
            60,
        )
        .await;
    assert_eq!(ran["status"], "completed", "{ran}");
    let sent = w
        .seen
        .lock()
        .unwrap()
        .commands
        .iter()
        .find(|c| c.action == "stop")
        .cloned()
        .expect("the provider was told");
    assert_eq!(sent.authority.origin, Origin::Cloud);
    assert!(!ran.to_string().contains(SECRET_TEXT));
    // A lower grant refuses control; turning commands off refuses at once.
    call(
        &w.person,
        "control-plane::federation::set",
        json!({ "remote_commands": "respond" }),
    )
    .await
    .unwrap();
    let low = w
        .execute(
            "commands.preview",
            json!({ "action": "stop", "target": { "activity_id": id("a") } }),
            60,
        )
        .await;
    assert_eq!(reason(&low), "grant_off");
    call(
        &w.person,
        "control-plane::federation::set",
        json!({ "sharing": false }),
    )
    .await
    .unwrap();
    let off = w
        .execute(
            "attention.respond",
            json!({ "item_id": item("q", "a"), "action_id": "approve" }),
            60,
        )
        .await;
    assert_eq!(reason(&off), "sharing_off");
    // Everything is in the audit, with the reason.
    let audit: i64 = w.audited();
    assert!(audit >= 8, "{audit}");
}

/// The ids of a group of a preview, in order.
fn ids(group: &Value) -> Vec<&str> {
    let mut ids: Vec<&str> = (group.as_array().into_iter().flatten())
        .filter_map(|i| i["activity_id"].as_str())
        .collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn a_remote_preview_lists_what_it_reaches_by_id_and_kind_never_by_name() {
    use iii_activity::ObservedState::{Completed, Running};
    let Some(w) = world().await else { return };
    w.share(json!({ "remote_commands": "respond_and_control" }))
        .await;
    let id = |e: &str| format!("default:shell:shell.job:{e}");
    let under = |external: &str, project: &str, state| {
        let mut child = job(external, project, state);
        child.parent_id = Some(id("root"));
        child
    };
    w.put(job("root", "p1", Running)).await;
    w.put(job("reader", "p1", Running)).await;
    w.put(under("child", "p1", Running)).await;
    w.put(under("lent", "p1", Running)).await;
    w.put(under("elsewhere", "p2", Running)).await;
    let mut ended = under("ended", "p1", Completed);
    ended.finished_at = Some(iii_activity::now_ms());
    w.put(ended).await;
    let mut fixed = under("fixed", "p1", Running);
    fixed.capabilities = vec![];
    w.put(fixed).await;
    let mut watched = under("watched", "p1", Running);
    watched.management = iii_activity::Management::Observed;
    watched.capabilities = vec![];
    w.put(watched).await;
    w.put(job("unshared", "p2", Running)).await;
    w.arrived("shell.job", 9).await;
    // Two things outside the tree use one of them.
    for user in ["reader", "unshared"] {
        call(
            &w.person,
            "control-plane::relations::add",
            json!({ "source_id": id(user), "target_id": id("lent"), "relation": "uses" }),
        )
        .await
        .unwrap();
    }

    let preview = &w.preview_stop("root").await;
    // The one of a project that isn't shared is counted, and nothing else is said of it.
    assert_eq!(
        preview["counts"],
        json!({ "will_apply": 3, "stops_with": 0, "kept_shared": 1, "impacted": 0, "skipped": 3 })
    );
    assert_eq!(ids(&preview["will_apply"]), [id("child"), id("root")]);
    assert_eq!(ids(&preview["kept_shared"]), [id("lent")]);
    assert_eq!(preview["kept_shared"][0]["used_by"], json!([id("reader")]));
    assert_eq!(preview["kept_shared"][0]["used_by_more"], 1);
    assert_eq!(preview["impacted"], json!([]));
    let why = |external: &str| {
        (preview["skipped"].as_array().unwrap().iter())
            .find(|i| i["activity_id"] == id(external))
            .map(|i| i["why"].clone())
    };
    assert_eq!(why("fixed"), Some(json!("no_capability")));
    assert_eq!(why("watched"), Some(json!("observed")));
    assert_eq!(why("ended"), Some(json!("terminal")));
    let view = call(&w.person, "control-plane::federation::view", json!({}))
        .await
        .unwrap();
    for group in ["will_apply", "kept_shared", "impacted", "skipped"] {
        for item in preview[group].as_array().unwrap() {
            for key in item.as_object().unwrap().keys() {
                assert!(
                    [
                        "activity_id",
                        "label",
                        "effect",
                        "why",
                        "used_by",
                        "used_by_more"
                    ]
                    .contains(&key.as_str()),
                    "a key outside the list: {key}"
                );
            }
            assert_eq!(item["label"], "Shell job", "the kind, in words");
            assert!(
                (view["activities"].as_array().unwrap().iter())
                    .any(|a| a["id"] == item["activity_id"]),
                "the browser has the name of what it is told: {item}"
            );
        }
    }
    let text = preview.to_string();
    assert!(
        !text.contains(SECRET_TEXT) && !text.contains("elsewhere") && !text.contains("unshared"),
        "{text}"
    );

    // The preview the person saw is the one that runs.
    let ran = w.run(preview).await;
    assert_eq!(ran["status"], "completed", "{ran}");
    let mut stopped = w.stopped();
    stopped.sort_unstable();
    assert_eq!(stopped, ["child", "elsewhere", "root"]);
}

const ANSWER_EXPIRED: &str = r#"{"reason":"preview_expired","result":null,"status":"failed"}"#;
const ANSWER_STALE: &str = r#"{"reason":"preview_stale","result":null,"status":"failed"}"#;

#[tokio::test]
async fn a_remote_stop_never_runs_a_preview_that_expired() {
    let Some(w) = world().await else { return };
    w.share(json!({ "remote_commands": "respond_and_control" }))
        .await;
    w.put(job("a", "p1", iii_activity::ObservedState::Running))
        .await;
    w.arrived("shell.job", 1).await;
    let old = w.preview_stop("a").await;
    w.sql("UPDATE previews SET expires_at = 1");
    assert_eq!(w.run(&old).await.to_string(), ANSWER_EXPIRED);
    // So long ago that the machine no longer keeps it.
    w.sql("DELETE FROM previews");
    assert_eq!(w.run(&old).await.to_string(), ANSWER_EXPIRED);
    assert_eq!(w.stopped(), Vec::<String>::new());
}

#[tokio::test]
async fn a_remote_stop_never_runs_a_preview_that_changed() {
    use iii_activity::ObservedState::Running;
    let Some(w) = world().await else { return };
    w.share(json!({ "remote_commands": "respond_and_control" }))
        .await;
    w.put(job("a", "p1", Running)).await;
    w.put(job("reader", "p1", Running)).await;
    w.arrived("shell.job", 2).await;
    let id = |e: &str| format!("default:shell:shell.job:{e}");
    // It would stop one more than the person saw.
    let seen = w.preview_stop("a").await;
    let mut child = job("b", "p1", Running);
    child.parent_id = Some(id("a"));
    w.put(child).await;
    w.arrived("shell.job", 3).await;
    assert_eq!(w.run(&seen).await.to_string(), ANSWER_STALE);
    // It would stop something that other work now uses.
    let seen = w.preview_stop("a").await;
    call(
        &w.person,
        "control-plane::relations::add",
        json!({ "source_id": id("reader"), "target_id": id("b"), "relation": "uses" }),
    )
    .await
    .unwrap();
    assert_eq!(w.run(&seen).await.to_string(), ANSWER_STALE);
    assert_eq!(w.stopped(), Vec::<String>::new(), "neither ran");
    // Asked again, it says what it reaches now, and that is what runs.
    let now = w.preview_stop("a").await;
    assert_eq!(ids(&now["will_apply"]), [id("a")]);
    assert_eq!(ids(&now["kept_shared"]), [id("b")]);
    let ran = w.run(&now).await;
    assert_eq!(ran["status"], "completed", "{ran}");
    assert_eq!(w.stopped(), ["a"]);
}

#[tokio::test]
async fn a_remote_stop_that_left_something_running_is_not_done() {
    use iii_activity::ObservedState::Running;
    let Some(w) = world().await else { return };
    w.share(json!({ "remote_commands": "respond_and_control" }))
        .await;
    let under = |external: &str, project: &str, parent: &str| {
        let mut child = job(external, project, Running);
        child.parent_id = Some(format!("default:shell:shell.job:{parent}"));
        child
    };
    for root in ["a", "c", "wordy", "agent"] {
        w.put(job(root, "p1", Running)).await;
    }
    w.put(under("busy", "p1", "a")).await;
    w.put(under("busy-elsewhere", "p2", "a")).await;
    w.put(under("over", "p1", "c")).await;
    w.arrived("shell.job", 7).await;
    // Two of the three go on, and the only one, whose provider says why in words. What went on is said by its id,
    // as in a preview, and the browser opens its name: of what is in a project that isn't shared, only the count.
    for (target, reason, count, went_on) in [
        ("a", "agent_busy", 2, "busy"),
        ("wordy", "failed", 1, "wordy"),
    ] {
        let ran = w.run(&w.preview_stop(target).await).await;
        let left = json!([{
            "activity_id": format!("default:shell:shell.job:{went_on}"), "label": "Shell job", "why": reason,
        }]);
        assert_eq!(
            ran,
            json!({
                "status": "failed", "reason": reason,
                "result": { "counts": { "left": count }, "left": left },
            })
        );
    }
    // One that had ended by the time it was told is stopped all the same.
    let ran = w.run(&w.preview_stop("c").await).await;
    assert_eq!(ran["status"], "completed", "{ran}");
    assert_eq!(ran["reason"], Value::Null, "{ran}");
    // One that was told and ends later says so.
    let ran = w.run(&w.preview_stop("agent").await).await;
    assert_eq!(ran["status"], "completed", "{ran}");
    assert_eq!(ran["reason"], "accepted", "{ran}");
}

impl World {
    /// Waits until the control plane holds `n` activities of `kind`.
    async fn arrived(&self, kind: &str, n: i64) {
        let conn = rusqlite::Connection::open(self._data.path().join("control-plane.db")).unwrap();
        let held = || {
            let sql = "SELECT COUNT(*) FROM activities WHERE kind = ?1";
            conn.query_row(sql, [kind], |r| r.get::<_, i64>(0)).unwrap()
        };
        until(10, || async { (held() == n).then_some(()) })
            .await
            .unwrap_or_else(|| panic!("{} of {n} {kind} arrived", held()));
    }

    /// The preview of a stop of `external`, as iii cloud gets it.
    async fn preview_stop(&self, external: &str) -> Value {
        let target = json!({ "activity_id": format!("default:shell:shell.job:{external}") });
        let payload = json!({ "action": "stop", "target": target });
        let made = self.execute("commands.preview", payload, 60).await;
        assert_eq!(made["status"], "completed", "{made}");
        made["result"].clone()
    }

    /// Runs `preview`, as the person who confirmed it.
    async fn run(&self, preview: &Value) -> Value {
        let payload = json!({ "preview_id": preview["preview_id"] });
        self.execute("commands.execute", payload, 60).await
    }

    /// What the provider was told to stop, in order.
    fn stopped(&self) -> Vec<String> {
        (self.seen.lock().unwrap().commands.iter())
            .filter(|c| c.action == "stop")
            .map(|c| c.external_id.clone())
            .collect()
    }

    /// Changes the control plane's own database, as time would.
    fn sql(&self, statement: &str) {
        let conn = rusqlite::Connection::open(self._data.path().join("control-plane.db")).unwrap();
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        conn.execute(statement, []).unwrap();
    }

    /// The number of audited remote commands, read from the database file.
    fn audited(&self) -> i64 {
        let conn = rusqlite::Connection::open(self._data.path().join("control-plane.db")).unwrap();
        conn.query_row("SELECT COUNT(*) FROM remote_commands", [], |r| r.get(0))
            .unwrap()
    }
}

#[tokio::test]
async fn sealed_work_opens_passes_the_checks_in_order_and_starts_at_the_provider() {
    let Some(w) = world().await else { return };
    w.share(json!({ "accept_work": { "enabled": true, "kinds": ["shell.job"] } }))
        .await;
    let input = json!({ "command": "npm", "args": ["test"], "cwd": "packages/api" });
    // The checks, in the order of §7.11.
    let grant_kind = w
        .offer("w-kind", "agent.session", "p1", "machine", &input)
        .await;
    assert_eq!(reason(&grant_kind), "kind_not_allowed");
    assert_eq!(
        reason(
            &w.offer("w-project", "shell.job", "p2", "machine", &input)
                .await
        ),
        "project_not_shared"
    );
    let now = iii_activity::now_ms();
    let sealed = w.seal(&w.public_key().await, "w-exp", "shell.job", &input);
    let stale = w.execute_raw(json!({ "id": "c-exp", "machine_id": CLOUD_MACHINE, "kind": "work.offer",
        "payload": { "work_id": "w-exp", "kind": "shell.job", "label": "x", "project_id": "p1", "mode": "machine", "sealed": sealed },
        "issued_by": { "platform": "web" }, "issued_at": now - 400_000, "expires_at": now - 300_000 })).await;
    assert_eq!(reason(&stale), "expired");
    // A seal made for another machine id, or another kind, does not open.
    let foreign = w.seal(&w.public_key().await, "w-aad", "agent.session", &input);
    let bad = w.execute("work.offer", json!({ "work_id": "w-aad", "kind": "shell.job", "label": "x", "project_id": "p1", "mode": "machine", "sealed": foreign }), 60).await;
    assert_eq!(reason(&bad), "cannot_open");
    let junk = w.execute("work.offer", json!({ "work_id": "w-junk", "kind": "shell.job", "label": "x", "project_id": "p1", "mode": "machine", "sealed": { "enc": "x", "ct": "y" } }), 60).await;
    assert_eq!(reason(&junk), "cannot_open");
    // An input outside `start_input`.
    for (n, bad) in [
        json!({ "args": [] }),
        json!({ "command": "ls", "env": { "A": "b" } }),
        json!({ "command": 5 }),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            reason(
                &w.offer(&format!("w-bad-{n}"), "shell.job", "p1", "machine", &bad)
                    .await
            ),
            "invalid_input"
        );
    }
    // Nothing of that started anything.
    assert!(w.seen.lock().unwrap().starts.is_empty());
    // The good one: started, with the project's folders and the cloud's authority.
    let started = w.offer("w-ok", "shell.job", "p1", "any", &input).await;
    assert_eq!(started["status"], "completed", "{started}");
    assert_eq!(started["result"]["state"], "started");
    let activity = started["result"]["activity_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(activity, "default:shell:shell.job:job-from-cloud");
    {
        let seen = w.seen.lock().unwrap();
        assert_eq!(seen.starts.len(), 1);
        assert_eq!(seen.starts[0].input, input);
        assert_eq!(seen.starts[0].project.as_ref().unwrap().id, "p1");
        assert_eq!(
            seen.starts[0].project.as_ref().unwrap().folders,
            vec!["/work/app".to_string()]
        );
        assert_eq!(seen.starts[0].order_id, "w-ok");
        assert_eq!(seen.starts[0].by.origin, Origin::Cloud);
        // It says where it came from: iii cloud's Send work, this order (D-42).
        let context = &seen.contexts[0];
        assert_eq!(context.started_from.as_deref(), Some("cloud"));
        assert_eq!(context.started_from_ref.as_deref(), Some("w-ok"));
        assert_eq!(context.project_id.as_deref(), Some("p1"));
    }
    // The activity the provider reports carries the order's id, and says so.
    w.put(job(
        "job-from-cloud",
        "p1",
        iii_activity::ObservedState::Running,
    ))
    .await;
    let explained = until(10, || async {
        let e = call(
            &w.person,
            "control-plane::activities::explain",
            json!({ "activity_id": activity }),
        )
        .await
        .ok()?;
        (e["reason"]["code"] == "started_from_cloud").then_some(e)
    })
    .await
    .expect("explain says where it came from");
    assert_eq!(
        explained["reason"]["text"],
        "Started from iii cloud by you."
    );
    let view = call(&w.person, "control-plane::federation::view", json!({}))
        .await
        .unwrap();
    assert_eq!(view["activities"][0]["work_id"], "w-ok");
    // The same order again is a repeat, and what was opened is nowhere on disk.
    assert_eq!(
        reason(&w.offer("w-ok", "shell.job", "p1", "machine", &input).await),
        "duplicate"
    );
    let conn = rusqlite::Connection::open(w._data.path().join("control-plane.db")).unwrap();
    let dump: String = conn
        .query_row("SELECT group_concat(COALESCE(target,'') || COALESCE(reason,'') || COALESCE(activity_id,''), '|') FROM remote_commands", [], |r| r.get(0))
        .unwrap();
    assert!(
        !dump.contains("packages/api") && !dump.contains("npm"),
        "the opened input is not stored: {dump}"
    );
    // The provider's own refusal is `invalid_input` with its words, not a failure.
    let refusal = w
        .offer(
            "w-refuse",
            "shell.job",
            "p1",
            "machine",
            &json!({ "command": "refuse-me" }),
        )
        .await;
    assert_eq!(refusal["status"], "refused", "{refusal}");
    assert_eq!(reason(&refusal), "invalid_input");
    // The provider's words may repeat the input: they stay on this machine (the log's `detail`).
    assert!(refusal["result"].is_null(), "{refusal}");
    assert!(!refusal.to_string().contains("refuse-me"), "{refusal}");
    // A machine without a default model says so with its own code, not as a fault of the input.
    let no_model = w
        .offer(
            "w-no-model",
            "shell.job",
            "p1",
            "machine",
            &json!({ "command": "no-model" }),
        )
        .await;
    assert_eq!(no_model["status"], "refused", "{no_model}");
    assert_eq!(reason(&no_model), "no_default_model");
    assert!(
        !no_model.to_string().contains("no default model"),
        "{no_model}"
    );
    // A provider that crashes is a failure, not a refusal of the input.
    let crash = w
        .offer(
            "w-crash",
            "shell.job",
            "p1",
            "machine",
            &json!({ "command": "crash-me" }),
        )
        .await;
    assert_eq!(crash["status"], "failed", "{crash}");
    assert_eq!(reason(&crash), "start_failed");
    // What iii cloud asked is listed, refused ones too, with the reason and its text.
    let log = call(
        &w.person,
        "control-plane::commands::list",
        json!({ "origin": "cloud" }),
    )
    .await
    .unwrap();
    let rows = log["commands"].as_array().unwrap();
    assert!(rows.len() >= 8, "{log}");
    let refused = rows.iter().find(|r| r["target"] == "w-refuse").unwrap();
    assert_eq!(refused["origin"], "cloud");
    assert_eq!(refused["kind"], "work.offer");
    assert_eq!(refused["result"], "refused");
    assert_eq!(refused["reason"], "invalid_input");
    assert_eq!(refused["detail"], "refuse-me is not a command here");
    let no_model = rows.iter().find(|r| r["target"] == "w-no-model").unwrap();
    assert_eq!(no_model["reason"], "no_default_model");
    assert_eq!(
        no_model["text"],
        "This machine has no default model: pick one in its chat settings."
    );
    assert!(!refused["text"].as_str().unwrap().is_empty());
    assert!(refused["received_at"].as_i64().unwrap() > 0);
    let accepted = rows
        .iter()
        .find(|r| r["target"] == "w-ok" && r["result"] == "accepted")
        .unwrap();
    assert_eq!(accepted["activity_id"], activity.as_str());
    // The grant is separate: switched off, the same offer is refused.
    call(
        &w.person,
        "control-plane::federation::set",
        json!({ "accept_work": { "enabled": false } }),
    )
    .await
    .unwrap();
    assert_eq!(
        reason(&w.offer("w-off", "shell.job", "p1", "machine", &input).await),
        "grant_off"
    );
}

#[tokio::test]
async fn limits_here_and_across_machines_hold_work_from_iii_cloud_and_the_tighter_wins() {
    let Some(w) = world().await else { return };
    w.share(json!({ "accept_work": { "enabled": true, "kinds": ["shell.job"] }, "fleet_budgets": true })).await;
    let input = json!({ "command": "npm", "args": ["test"] });
    // The allowance only comes from iii cloud's worker.
    let allowance = json!({ "at": 1, "timezone": "UTC", "budgets": [
        { "scope": "*", "kind": "daily_cost_usd", "limit": 1.0, "used_elsewhere": 1.0 }] });
    let refused = call(
        &w.person,
        "control-plane::federation::budgets",
        json!({ "allowance": allowance }),
    )
    .await
    .unwrap_err();
    assert!(
        refused.to_string().to_lowercase().contains("forbidden"),
        "{refused}"
    );
    let applied = call(
        &w.cloud,
        "control-plane::federation::budgets",
        json!({ "allowance": allowance }),
    )
    .await
    .unwrap();
    assert_eq!(applied["applied"], true);
    let shown = call(&w.person, "control-plane::federation::get", json!({}))
        .await
        .unwrap();
    assert!(
        shown["fleet_allowance"]["received_at"].as_i64().unwrap() > 0,
        "the allowance says when it arrived: {shown}"
    );
    assert_eq!(
        reason(&w.offer("w-fleet", "shell.job", "p1", "any", &input).await),
        "budget",
        "the cost is spent across machines"
    );
    // Not counting in the budgets: the allowance is ignored and nothing is kept.
    call(
        &w.person,
        "control-plane::federation::set",
        json!({ "fleet_budgets": false }),
    )
    .await
    .unwrap();
    let ignored = call(
        &w.cloud,
        "control-plane::federation::budgets",
        json!({ "allowance": allowance }),
    )
    .await
    .unwrap();
    assert_eq!(ignored["applied"], false);
    let started = w.offer("w-free", "shell.job", "p1", "any", &input).await;
    assert_eq!(started["status"], "completed", "{started}");
    // A limit here holds work that cannot start now: `busy`.
    w.policy(|v| v["budgets"]["machine"]["max_concurrent"] = json!({ "build": 0 }))
        .await;
    assert_eq!(
        reason(
            &w.offer("w-busy", "shell.job", "p1", "machine", &input)
                .await
        ),
        "busy"
    );
    assert_eq!(
        reason(
            &w.offer("w-busy-any", "shell.job", "p1", "any", &input)
                .await
        ),
        "busy"
    );
}
