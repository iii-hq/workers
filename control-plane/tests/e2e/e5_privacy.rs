//! E5: what the control plane never stores, answers or logs.
//!
//! Shell jobs start with a sentinel (`SENTINEL-<uuid>`) in their arguments,
//! environment, stdin and working directory, in a project that is shared with
//! iii cloud and whose history is synced (turned on by a person, as a local
//! call without session baggage). One job is stopped, so history has more than
//! a start. Then no sentinel may appear in the bytes of `control-plane.db`,
//! `-wal` and `-shm` (read while the control plane runs and again after it is
//! killed), in `activities::history`, `resources::usage`, `federation::view`,
//! `federation::history`, `activities::get`, or in the control plane's log.
//!
//! The DB scan covers the job sentinels only: the local audit of commands
//! (`commands::list {origin:'cloud'}`, `detail`) may hold the words of a
//! provider that refused work from iii cloud, because it never leaves the
//! machine. The second test, `a_refusal_keeps_the_input_it_names_on_the_machine`,
//! checks that case: a work offer refused by the provider with a sentinel in
//! its input puts the sentinel in nothing sent to iii cloud.
//!
//! Not covered: a browser tab's URL query and fragment (no browser in the
//! stack).

use std::path::Path;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hpke::aead::AesGcm256;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, OpModeS, Serializable, single_shot_seal};
use iii_sdk::RegisterFunction;

use serde_json::{Value, json};

use crate::support::router::Reply;
use crate::support::*;

const JOBS: usize = 3;

fn sentinel(what: &str) -> String {
    format!("SENTINEL-{}-{what}", uuid::Uuid::new_v4().simple())
}

/// Every file of the control plane's data directory that is a database file.
fn db_bytes(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains(".db") {
            files.push((name, std::fs::read(entry.path()).unwrap_or_default()));
        }
    }
    files
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    let needle = needle.as_bytes();
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test(flavor = "multi_thread")]
async fn no_secret_of_a_job_is_stored_answered_or_logged() {
    let Some(mut stack) = Stack::start("e5", Parts::all()).await else {
        return;
    };
    let router_client = connect(&stack.url, "e2e-router").await;
    let router = router::Router::start(&router_client);
    let caller = stack.start_control_plane().await;

    let (arg, env, stdin, cwd_name) = (
        sentinel("arg"),
        sentinel("env"),
        sentinel("stdin"),
        sentinel("cwd"),
    );
    let sentinels = [&arg, &env, &stdin, &cwd_name];
    let cwd = stack.root.join("data/work").join(&cwd_name);
    std::fs::create_dir_all(&cwd).expect("the working directory");

    // A project of the harness, with its folder.
    let folder = stack.root.join("data/work");
    let created = ok(
        &caller,
        "harness::projects::create",
        json!({ "name": "e2e-privacy", "color": "teal", "folders": [folder.display().to_string()] }),
    )
    .await;
    let project = created["project"]["id"]
        .as_str()
        .or_else(|| created["id"].as_str())
        .unwrap_or_else(|| panic!("no project id in {created}"))
        .to_owned();

    // A person shares the project and turns the history sync on.
    ok(
        &caller,
        "control-plane::federation::set",
        json!({ "sharing": true, "history_sync": true, "projects": { project.clone(): true } }),
    )
    .await;

    let jobs: Vec<String> = (1..=JOBS).map(|n| format!("e2e-secret-{n}")).collect();
    let mut steps: Vec<router::Step> = jobs
        .iter()
        .map(|job| {
            Reply::call(
                "shell::exec_bg",
                json!({
                    "job_id": job,
                    "command": "sh",
                    "args": ["-c", "sleep 600", arg],
                    "env": { "E2E_SECRET": env },
                    "stdin": stdin,
                    "cwd": cwd.display().to_string(),
                }),
            )
            .into()
        })
        .collect();
    steps.push(Reply::text("the jobs are started").into());
    router.script("s-secret", steps);
    send(
        &caller,
        "session-secret",
        "s-secret",
        Some(&project),
        &["shell::exec_bg"],
    )
    .await;
    wait_turn_done(&caller, "session-secret", 60).await;

    for job in &jobs {
        let got = wait_activity(&caller, &job_activity(job), 30).await;
        assert_eq!(
            got["activity"]["project_id"],
            project.as_str(),
            "{job}: {got}"
        );
        let pid = got["activity"]["process"]["pid"].as_u64().expect("a pid") as u32;
        stack.track_pid(pid);
        // The sentinels did reach the job (so their absence below means something).
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let environ = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
        assert!(contains(&cmdline, &arg), "{job} did not get its argument");
        assert!(
            contains(&environ, &env),
            "{job} did not get its environment"
        );
        let cwd_link = std::fs::read_link(format!("/proc/{pid}/cwd")).unwrap_or_default();
        assert!(
            cwd_link.to_string_lossy().contains(&cwd_name),
            "{job} is not in its cwd: {cwd_link:?}"
        );
    }
    // Something besides a start in the history.
    ok(&caller, "shell::kill", json!({ "job_id": jobs[0] })).await;
    until(30, || async {
        let got = get(&caller, &job_activity(&jobs[0])).await?;
        (got["activity"]["observed_state"] != "running").then_some(())
    })
    .await
    .expect("the stopped job is not running");

    // The answers that exist must not be vacuous: the shared view shows the
    // project and its jobs, and the history sync has entries.
    let view = ok(&caller, "control-plane::federation::view", json!({})).await;
    assert!(
        view.to_string().contains(&jobs[1]) || view.to_string().contains("e2e-privacy"),
        "the shared view shows nothing of the shared project: {view}"
    );
    let fed_history = until(30, || async {
        let h = ok(
            &caller,
            "control-plane::federation::history",
            json!({ "after_seq": 0 }),
        )
        .await;
        h["entries"]
            .as_array()
            .is_some_and(|e| !e.is_empty())
            .then_some(h)
    })
    .await
    .expect("the synced history has entries");

    let mut answers: Vec<(String, Value)> = vec![
        ("federation::view".into(), view),
        ("federation::history".into(), fed_history),
        (
            "resources::usage".into(),
            ok(
                &caller,
                "control-plane::resources::usage",
                json!({ "project_id": project, "window": "30m" }),
            )
            .await,
        ),
    ];
    for job in &jobs {
        let id = job_activity(job);
        answers.push((
            format!("activities::get {job}"),
            ok(
                &caller,
                "control-plane::activities::get",
                json!({ "activity_id": id }),
            )
            .await,
        ));
        answers.push((
            format!("activities::history {job}"),
            ok(
                &caller,
                "control-plane::activities::history",
                json!({ "activity_id": id }),
            )
            .await,
        ));
    }
    answers.push((
        "activities::list".into(),
        json!(list_all(&caller, json!({ "state": "all" })).await),
    ));
    let mut leaks: Vec<String> = Vec::new();
    for (name, answer) in &answers {
        let text = answer.to_string();
        for secret in sentinels {
            if text.contains(secret.as_str()) {
                leaks.push(format!("{name} answers with {secret}"));
            }
        }
    }

    let log = stack.log_text("control-plane");
    for secret in sentinels {
        if log.contains(secret.as_str()) {
            leaks.push(format!("the log has {secret}"));
        }
    }

    // The bytes on disk, while the control plane runs and after it is gone.
    let data = stack.root.join("data/control-plane");
    let mut seen_files = Vec::new();
    for phase in ["running", "killed"] {
        if phase == "killed" {
            stack.kill("control-plane");
        }
        let files = db_bytes(&data);
        seen_files = files
            .iter()
            .map(|(n, b)| format!("{n}:{}", b.len()))
            .collect();
        for (name, bytes) in &files {
            for secret in sentinels {
                if contains(bytes, secret) {
                    leaks.push(format!("{name} ({phase}) has {secret}"));
                }
            }
        }
    }
    assert!(
        seen_files
            .iter()
            .any(|f| f.starts_with("control-plane.db:")),
        "no control-plane.db in {data:?}: {seen_files:?}"
    );
    assert!(leaks.is_empty(), "E5 found:\n- {}", leaks.join("\n- "));
}

const CLOUD_MACHINE: &str = "0b6c2a9e-4f1d-4e8a-a3c5-7d9e1f2b4c6a";

/// The input of a work offer sealed for this machine, as iii cloud does.
fn seal(public_key: &str, work: &str, kind: &str, input: &Value) -> Value {
    let pk =
        <X25519HkdfSha256 as hpke::Kem>::PublicKey::from_bytes(&B64.decode(public_key).unwrap())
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

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_keeps_the_input_it_names_on_the_machine() {
    let Some(mut stack) = Stack::start("e5b", Parts::all()).await else {
        return;
    };
    let caller = stack.start_control_plane().await;
    let secret = sentinel("node");

    // The stand-in for the iii-cloud worker: the machine it is linked as, and
    // what it is told when the shared state changes.
    let cloud = connect(&stack.url, "iii-cloud-fake").await;
    cloud.register_function(
        "iii-cloud::machine::status",
        RegisterFunction::new(|_: Value| {
            Ok::<_, iii_sdk::Error>(json!({ "state": "linked", "machine_id": CLOUD_MACHINE }))
        }),
    );
    let told: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = told.clone();
    cloud.register_function(
        "iii-cloud::on-federation",
        RegisterFunction::new(move |event: Value| {
            sink.lock().unwrap().push(event);
            Ok::<_, iii_sdk::Error>(json!({ "ok": true }))
        }),
    );
    cloud.observe(
        iii_sdk::Source::function("control-plane::on-federation-changed")
            .capture([iii_sdk::Capture::Input]),
        "iii-cloud::on-federation",
    );

    let folder = stack.root.join("data/work");
    let created = ok(
        &caller,
        "harness::projects::create",
        json!({ "name": "e2e-refusal", "color": "teal", "folders": [folder.display().to_string()] }),
    )
    .await;
    let project = created["project"]["id"]
        .as_str()
        .or_else(|| created["id"].as_str())
        .unwrap_or_else(|| panic!("no project id in {created}"))
        .to_owned();
    let shared = ok(
        &caller,
        "control-plane::federation::set",
        json!({
            "sharing": true, "history_sync": true, "projects": { project.clone(): true },
            "accept_work": { "enabled": true, "kinds": ["workflow.run"] },
        }),
    )
    .await;
    let public_key = shared["public_key"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_default();
    let public_key = if public_key.is_empty() {
        ok(&caller, "control-plane::federation::get", json!({})).await["public_key"]
            .as_str()
            .expect("the machine's public key")
            .to_owned()
    } else {
        public_key
    };

    // A run whose output names a node that does not exist: the workflow worker
    // refuses it, and its words repeat the name.
    let input = json!({ "definition": { "nodes": { "a": { "task": "t" } }, "output": secret } });
    let sealed = seal(&public_key, "w-refused", "workflow.run", &input);
    let now = now_ms();
    let command = json!({
        "id": format!("cmd-{}", uuid::Uuid::new_v4()), "machine_id": CLOUD_MACHINE,
        "kind": "work.offer", "issued_by": { "platform": "web" },
        "issued_at": now, "expires_at": now + 60_000,
        "payload": {
            "work_id": "w-refused", "kind": "workflow.run", "label": "x",
            "project_id": project, "mode": "machine", "sealed": sealed,
        },
    });
    let answer = ok(
        &cloud,
        "control-plane::remote::execute",
        json!({ "command": command }),
    )
    .await;
    assert_eq!(answer["status"], "refused", "{answer}");
    assert_eq!(answer["reason"], "invalid_input", "{answer}");

    let mut leaks: Vec<String> = Vec::new();
    let mut check = |name: &str, value: &Value| {
        if value.to_string().contains(&secret) {
            leaks.push(format!("{name} has {secret}: {value}"));
        }
    };
    check("the answer of remote::execute", &answer);
    let view = ok(&caller, "control-plane::federation::view", json!({})).await;
    check("federation::view", &view);
    let history = ok(
        &caller,
        "control-plane::federation::history",
        json!({ "after_seq": 0 }),
    )
    .await;
    check("federation::history", &history);
    for event in told.lock().unwrap().iter() {
        check("an event for iii cloud", event);
    }

    // The words stay in the local audit, where the person can read them.
    let audit = ok(
        &caller,
        "control-plane::commands::list",
        json!({ "origin": "cloud" }),
    )
    .await;
    let row = audit["commands"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r.to_string().contains(&secret)));
    assert!(
        row.is_some_and(|r| r["detail"].as_str().is_some_and(|d| d.contains(&secret))),
        "the local audit has no `detail` with the provider's words: {audit}"
    );
    assert!(leaks.is_empty(), "E5 found:\n- {}", leaks.join("\n- "));
}

/// A message of a channel is a shared activity of the project it is about (kind `message.thread`),
/// and iii cloud never gets its words: not the text, the sender's name or the channel's address.
/// They stay in the thread on the machine, where the Console reads them.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_is_in_the_view_as_a_kind_and_never_with_its_words() {
    use iii_activity::channel::{
        self, ChannelManifest, DeliverResponse, InboundFrom, InboundMessage, InboundWhere,
        InboundWhereKind, InboundWhy, SendsAs, WithdrawResponse,
    };
    let Some(mut stack) = Stack::start("e5c", Parts::all()).await else {
        return;
    };
    let caller = stack.start_control_plane().await;
    let (text, name, address) = (sentinel("text"), sentinel("name"), sentinel("address"));
    let folder = stack.root.join("data/work");
    let created = ok(
        &caller,
        "harness::projects::create",
        json!({ "name": "e2e-msgs", "color": "teal", "folders": [folder.display().to_string()] }),
    )
    .await;
    let project = created["project"]["id"]
        .as_str()
        .or_else(|| created["id"].as_str())
        .unwrap_or_else(|| panic!("no project id in {created}"))
        .to_owned();
    ok(
        &caller,
        "control-plane::federation::set",
        json!({ "sharing": true, "history_sync": true, "projects": { project.clone(): true } }),
    )
    .await;
    let slack = connect(&stack.url, "slack-fake").await;
    let mut manifest = ChannelManifest::new("slack", "Slack", "dm");
    manifest.inbound = Some(channel::InboundManifest::new("slack", SendsAs::Person));
    channel::register(
        &slack,
        &manifest,
        |_| async {
            Ok::<_, iii_sdk::Error>(DeliverResponse {
                delivered: true,
                reason: None,
            })
        },
        |_| async { Ok::<_, iii_sdk::Error>(WithdrawResponse {}) },
    );
    let answer = channel::received(
        &slack,
        &InboundMessage {
            contract: 1,
            channel: "slack".into(),
            account: Some(address.clone()),
            thread_ref: format!("T:{address}"),
            message_ref: "m1".into(),
            from: InboundFrom {
                id: address.clone(),
                label: name.clone(),
                me: false,
            },
            why: Some(InboundWhy::Dm),
            place: Some(InboundWhere {
                kind: InboundWhereKind::Dm,
                label: Some(name.clone()),
            }),
            text: format!("is e2e-msgs deploying? {text}"),
            attachments: vec![],
            at: now_ms(),
            earlier: vec![],
        },
    )
    .await
    .expect("the message is accepted");
    assert!(answer.accepted);
    let thread = answer.thread_id.unwrap();
    // The thread is the project's: it is in the shared view, as a kind and nothing more.
    let view = until(30, || async {
        let view = ok(&caller, "control-plane::federation::view", json!({})).await;
        view.to_string().contains("message.thread").then_some(view)
    })
    .await
    .expect("the view carries the thread's kind");
    let history = ok(
        &caller,
        "control-plane::federation::history",
        json!({ "after_seq": 0 }),
    )
    .await;
    let mut leaks = Vec::new();
    for (what, answer) in [("view", &view), ("history", &history)] {
        for secret in [&text, &name, &address] {
            if answer.to_string().contains(secret.as_str()) {
                leaks.push(format!("the {what} has {secret}"));
            }
        }
    }
    let log = stack.log_text("control-plane");
    for secret in [&text, &name, &address] {
        if log.contains(secret.as_str()) {
            leaks.push(format!("the log has {secret}"));
        }
    }
    assert!(leaks.is_empty(), "E5 found:\n- {}", leaks.join("\n- "));
    // On the machine the Console reads it all.
    let read = ok(
        &caller,
        "control-plane::messages::thread",
        json!({ "thread_id": thread }),
    )
    .await;
    assert!(read.to_string().contains(&text), "{read}");
}
