//! Phase 4 against a live engine and the real `system` worker: resources are
//! measured, the identity of a process is checked before a command, and a
//! process nobody publishes any more is stopped through `system`.
//!
//! `III_SYSTEM_BIN` names the `system` binary (build it in `system/`); the
//! test is skipped without it unless `III_E2E_REQUIRE` is set.

mod common;

use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::*;
use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, Handlers, KindManifest, ObservedState,
    ProcessIdentity, ProviderManifest, ProviderRuntime, SnapshotPage,
};
use iii_sdk::Error;
use serde_json::json;

struct System(Child);

impl System {
    fn start(url: &str) -> Option<Self> {
        let Ok(binary) = std::env::var("III_SYSTEM_BIN") else {
            assert!(
                std::env::var("III_E2E_REQUIRE").is_err(),
                "III_SYSTEM_BIN is required"
            );
            eprintln!("[skip] III_SYSTEM_BIN is not set");
            return None;
        };
        Some(Self(
            Command::new(binary)
                .args(["--url", url])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("the system binary starts"),
        ))
    }
}

impl Drop for System {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
        && std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .map(|s| !s.contains(") Z"))
            .unwrap_or(false)
}

/// A program outside iii that listens on a port: detached, so no worker's
/// process tree (this test's included, a connected worker) holds it.
struct Outside {
    pid: String,
    port: u16,
}

impl Outside {
    fn listen(dir: &std::path::Path) -> Self {
        Self::spawn(
            dir,
            "s = socket.socket(); s.bind(('127.0.0.1', 0)); s.listen()\n\
             port = s.getsockname()[1]\n",
            "time.sleep(120)\n",
        )
    }

    /// A program that burns a core, with no port (`port` is 0).
    fn busy(dir: &std::path::Path) -> Self {
        Self::spawn(
            dir,
            "port = 0\n",
            "end = time.time() + 120\nwhile time.time() < end: pass\n",
        )
    }

    fn spawn(dir: &std::path::Path, setup: &str, run: &str) -> Self {
        let file = dir.join(format!("outside-{}", run.len()));
        let script = format!(
            "import os, socket, time\n{setup}\
             open('{0}.tmp', 'w').write(f'{{port}} {{os.getpid()}}')\n\
             os.rename('{0}.tmp', '{0}')\n\
             {run}",
            file.display()
        );
        let mut detach = Command::new("sh")
            .arg("-c")
            .arg("python3 -c \"$0\" </dev/null >/dev/null 2>&1 &")
            .arg(script)
            .spawn()
            .expect("sh starts");
        detach.wait().unwrap();
        for _ in 0..100 {
            if let Ok(said) = std::fs::read_to_string(&file) {
                let (port, pid) = said.split_once(' ').unwrap();
                return Self {
                    pid: pid.to_owned(),
                    port: port.parse().unwrap(),
                };
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        panic!("the outside program did not listen");
    }
}

impl Drop for Outside {
    fn drop(&mut self) {
        let _ = Command::new("kill").arg(&self.pid).status();
    }
}

/// The harness, with one project whose folder is where the tests run.
fn harness_with_project(client: &iii_sdk::IIIClient) {
    let folder = std::env::current_dir().unwrap().display().to_string();
    client.register_function(
        "harness::projects::list",
        iii_sdk::RegisterFunction::new(move |_: serde_json::Value| {
            Ok::<_, Error>(json!({ "projects": [
                { "id": "p1", "name": "My-App", "folders": [folder] },
            ]}))
        }),
    );
}

/// The row of the activity of `provider` whose process is `pid`.
async fn row_of_pid(
    caller: &iii_sdk::IIIClient,
    provider: &str,
    pid: &str,
) -> Option<serde_json::Value> {
    let listed = call(
        caller,
        "control-plane::activities::list",
        json!({ "filter": { "provider": provider, "state": "all" }, "limit": 500 }),
    )
    .await
    .ok()?;
    for found in listed["activities"].as_array()? {
        let got = call(
            caller,
            "control-plane::activities::get",
            json!({ "activity_id": found["id"] }),
        )
        .await
        .ok()?;
        if got["activity"]["process"]["pid"]
            .as_u64()
            .map(|p| p.to_string())
            .as_deref()
            == Some(pid)
        {
            return Some(got["activity"].clone());
        }
    }
    None
}

/// D-44: the row of `pid` stays running for `seconds` (a sample a second):
/// none of its samples ends it.
async fn stays_running(caller: &iii_sdk::IIIClient, provider: &str, pid: &str, seconds: u64) {
    let ended = until(seconds, || async {
        let row = row_of_pid(caller, provider, pid).await?;
        (row["observed_state"] != "running").then_some(row)
    })
    .await;
    assert!(ended.is_none(), "the row flickered: {ended:?}");
}

async fn stop(caller: &iii_sdk::IIIClient, id: &serde_json::Value, key: &str) -> serde_json::Value {
    let preview = call(
        caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": id } }),
    )
    .await
    .unwrap();
    call(
        caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": key }),
    )
    .await
    .unwrap()
}

/// SPEC, "O que está fora do iii" (D76): with the defaults, a port a program
/// outside iii listens on shows as a `process.listener` of the provider
/// `ports`, named by its program, in the project of its folder, and it stops
/// without being adopted, though nothing of iii runs and nobody watches.
#[tokio::test]
async fn an_unowned_port_shows_by_default_and_stops_without_adopting() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let Some(_system) = System::start(&engine.url) else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let outside = Outside::listen(data.path());
    let harness = connect(&engine.url, "harness-fake").await;
    harness_with_project(&harness);
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let port = outside.port;
    until(60, || row_of_pid(&caller, "ports", &outside.pid))
        .await
        .expect("the port shows without turning anything on");
    // A sample a second: its row stays (it never owns its own port).
    let mut policy = iii_control_plane::config::PolicyConfig::default().to_json();
    policy["resources"]["sample_interval_s"] = json!(1);
    policy["resources"]["sample_interval_observed_s"] = json!(1);
    call_with_namespace(&caller, policy).await;
    stays_running(&caller, "ports", &outside.pid, 6).await;
    let shown = row_of_pid(&caller, "ports", &outside.pid).await.unwrap();
    assert_eq!(shown["ports"], json!([port]), "it lists its port");
    assert_eq!(shown["kind"], "process.listener");
    assert_eq!(shown["management"], "observed");
    assert_eq!(shown["name"], format!("python3 \u{b7} :{port}").as_str());
    assert_eq!(shown["capabilities"], json!(["stop", "adopt"]));
    assert_eq!(shown["attributes"]["port"], port);
    assert_eq!(shown["attributes"]["name"], "python3");
    assert!(shown["attributes"]["cwd"].is_string());
    assert_eq!(shown["project_id"], "p1", "from the folder it works in");

    // `explain` and the plan say the same.
    let explained = call(
        &caller,
        "control-plane::activities::explain",
        json!({ "activity_id": shown["id"] }),
    )
    .await
    .unwrap();
    assert_eq!(explained["safe_to_stop"], true);
    let preview = call(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": shown["id"] } }),
    )
    .await
    .unwrap();
    assert_eq!(
        preview["will_apply"][0]["activity_id"], shown["id"],
        "{preview}"
    );

    // Stopped as it is: observed, never adopted.
    let pid: u32 = outside.pid.parse().unwrap();
    let done = stop(&caller, &shown["id"], "stop-port").await;
    assert_eq!(done["status"], "completed", "{done}");
    let gone = until(10, || async { (!alive(pid)).then_some(()) }).await;
    assert!(gone.is_some(), "the program was signalled");
    let after = call(
        &caller,
        "control-plane::activities::get",
        json!({ "activity_id": shown["id"] }),
    )
    .await
    .unwrap();
    assert_eq!(after["activity"]["management"], "observed");
    assert_eq!(after["activity"]["observed_state"], "stopped");
    drop(outside);
}

/// D78: a busy program outside iii shows as a `process.outside` once it has
/// been above the threshold twice, can be stopped, and leaves once it is gone.
/// A busy program inside an activity's tree never shows.
#[tokio::test]
async fn a_busy_program_outside_iii_shows_and_one_inside_never_does() {
    let Some(engine) = Engine::start_configured() else {
        return;
    };
    let Some(_system) = System::start(&engine.url) else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let outside = Outside::busy(data.path());
    // A busy process that belongs to an activity of iii: a child of this test,
    // published by a provider as a job.
    let mut inside = Command::new("python3")
        // It ends by itself when the test fails before it is killed.
        .args([
            "-c",
            "import time\nend = time.time() + 120\nwhile time.time() < end: pass",
        ])
        .process_group(0)
        .spawn()
        .unwrap();
    let client = connect(&engine.url, "proc-worker").await;
    let manifest = ProviderManifest::new("proc", "1.0.0")
        .kind(KindManifest::new("shell.job", "Shell job").with_process());
    let mut job = ActivityRecord::new("default", "proc", "shell.job", "busy-job", "busy-job");
    job.observed_state = ObservedState::Running;
    job.process = Some(ProcessIdentity::of(inside.id()).unwrap());
    let handlers = Handlers::new(move |_req| {
        let records = vec![job.clone()];
        async move {
            Ok(SnapshotPage {
                activities: records,
                attention: vec![],
                cursor: None,
            })
        }
    });
    let _runtime = ProviderRuntime::register(&client, manifest, handlers);
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    // A sample a second, so the two samples above come quickly.
    let mut policy = iii_control_plane::config::PolicyConfig::default().to_json();
    policy["resources"]["sample_interval_s"] = json!(1);
    policy["resources"]["sample_interval_observed_s"] = json!(1);
    call_with_namespace(&caller, policy).await;

    let shown = until(90, || row_of_pid(&caller, "processes", &outside.pid))
        .await
        .expect("the busy program shows");
    assert_eq!(shown["kind"], "process.outside");
    assert_eq!(shown["label"], "Process");
    assert_eq!(shown["management"], "observed");
    assert_eq!(shown["capabilities"], json!(["stop"]));
    assert_eq!(shown["attributes"]["name"], "python3");
    assert!(shown["attributes"]["cpu_percent"].as_f64().unwrap() >= 80.0);
    // iii cloud's page counts in cores too, so the view says how many there are.
    let view = call(&caller, "control-plane::federation::view", json!({}))
        .await
        .unwrap();
    let cores = view["machine"]["resources"]["cpu_count"].as_u64();
    assert!(cores.is_some_and(|n| n >= 1), "{}", view["machine"]);
    assert!(shown["attributes"]["process_count"].as_u64().unwrap() >= 1);
    assert!(
        row_of_pid(&caller, "processes", &inside.id().to_string())
            .await
            .is_none(),
        "a program in an activity's tree is never heavy"
    );
    // The job of iii is heavy by the same rule (5.5): both are in the summary.
    let heavy = until(30, || async {
        let summary = call(&caller, "control-plane::resources::summary", json!({}))
            .await
            .ok()?;
        let heavy = summary["heavy"].as_array()?.clone();
        // Other programs of the machine may be heavier than the one of this test.
        let of = |field: &str, value: &str| heavy.iter().find(|h| h[field] == value).cloned();
        Some((
            of("activity_id", shown["id"].as_str()?)?,
            of("name", "busy-job")?,
        ))
    })
    .await
    .expect("both are heavy");
    assert_eq!(heavy.0["kind"], "process.outside");
    assert_eq!(heavy.0["why"], "cpu");
    assert_eq!(heavy.0["capabilities"], json!(["stop"]));
    assert_eq!(heavy.1["kind"], "shell.job");
    assert!(heavy.1["cpu_percent"].as_f64().unwrap() > 50.0);
    // It stays while it is busy: it is not a target, so `top` keeps seeing it.
    stays_running(&caller, "processes", &outside.pid, 8).await;

    // It stops by the one rule, and its row leaves once it is gone.
    let pid: u32 = outside.pid.parse().unwrap();
    let done = stop(&caller, &shown["id"], "stop-busy").await;
    assert_eq!(done["status"], "completed", "{done}");
    assert!(
        until(10, || async { (!alive(pid)).then_some(()) })
            .await
            .is_some()
    );
    let ended = until(60, || async {
        let row = row_of_pid(&caller, "processes", &outside.pid).await?;
        (row["observed_state"] == "stopped").then_some(())
    })
    .await;
    assert!(ended.is_some(), "the row is over");
    let _ = inside.kill();
    let _ = inside.wait();
    drop(outside);
}

async fn call_with_namespace(caller: &iii_sdk::IIIClient, value: serde_json::Value) {
    caller
        .call(
            iii_sdk::CallRequest {
                function_id: "configuration::set".into(),
                payload: json!({ "id": iii_control_plane::config::config_id(), "value": value }),
                action: None,
                timeout_ms: Some(10_000),
            }
            .namespace("default"),
        )
        .await
        .expect("the policy is stored");
}

/// D75: an observed row with `stop` and a process (what the tmux worker
/// publishes for an agent outside tmux) is stopped by the control plane
/// through `system`; a pid that is not the recorded process is refused.
#[tokio::test]
async fn an_observed_row_stops_through_system_and_a_changed_pid_is_refused() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let Some(_system) = System::start(&engine.url) else {
        return;
    };
    let mut genuine = Command::new("sleep")
        .arg("120")
        .process_group(0)
        .spawn()
        .unwrap();
    let mut recycled = Command::new("sleep")
        .arg("120")
        .process_group(0)
        .spawn()
        .unwrap();
    let real = ProcessIdentity::of(genuine.id()).unwrap();
    let mut wrong = ProcessIdentity::of(recycled.id()).unwrap();
    wrong.start_time += 1000;

    let client = connect(&engine.url, "agent-worker").await;
    let manifest = ProviderManifest::new("agents", "1.0.0").kind(
        KindManifest::new("terminal.agent", "Terminal agent")
            .capabilities(["inspect", "stop"])
            .with_process(),
    );
    let records: Vec<ActivityRecord> = [("genuine", real), ("recycled", wrong)]
        .into_iter()
        .map(|(id, process)| {
            let mut r = ActivityRecord::new("default", "agents", "terminal.agent", id, id);
            r.management = iii_activity::Management::Observed;
            r.capabilities = vec!["inspect".into(), "stop".into()];
            r.observed_state = ObservedState::Running;
            r.process = Some(process);
            r
        })
        .collect();
    let commands = Arc::new(AtomicUsize::new(0));
    let counted = commands.clone();
    let handlers = Handlers::new(move |_req| {
        let records = records.clone();
        async move {
            Ok(SnapshotPage {
                activities: records,
                attention: vec![],
                cursor: None,
            })
        }
    })
    .command(move |_req: CommandRequest| {
        counted.fetch_add(1, Ordering::SeqCst);
        async { Ok::<_, Error>(CommandResponse::completed()) }
    });
    let _runtime = ProviderRuntime::register(&client, manifest, handlers);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let genuine_id = iii_activity::activity_id("default", "agents", "terminal.agent", "genuine");
    let recycled_id = iii_activity::activity_id("default", "agents", "terminal.agent", "recycled");
    until(30, || async {
        let got = call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": recycled_id }),
        )
        .await
        .ok()?;
        got["activity"]["id"].is_string().then_some(())
    })
    .await
    .expect("the rows arrive");
    until(30, || async {
        let listed = call(&caller, "engine::functions::list", json!({}))
            .await
            .ok()?;
        listed
            .to_string()
            .contains("\"system::processes::stop\"")
            .then_some(())
    })
    .await
    .expect("the system worker is up");

    let refused = stop(&caller, &json!(recycled_id), "id-changed").await;
    assert_eq!(
        refused["results"][0]["reason"], "identity_changed",
        "{refused}"
    );
    assert!(alive(recycled.id()));
    assert_eq!(
        commands.load(Ordering::SeqCst),
        0,
        "the provider is not asked"
    );

    let done = stop(&caller, &json!(genuine_id), "genuine-stop").await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(
        commands.load(Ordering::SeqCst),
        0,
        "system stopped it, not the provider"
    );
    let waited = tokio::task::spawn_blocking(move || {
        for _ in 0..100 {
            if genuine.try_wait().ok().flatten().is_some() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    })
    .await
    .unwrap();
    assert!(waited, "the process was signalled");
    let _ = recycled.kill();
    let _ = recycled.wait();
}

#[tokio::test]
async fn resources_identity_and_a_stop_through_the_system_worker() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let Some(_system) = System::start(&engine.url) else {
        return;
    };
    // Two processes of the test: `sleeper` is what the provider publishes
    // truthfully; `impostor` is published with another start time, as a
    // recycled pid would be.
    let mut sleeper = Command::new("sleep")
        .arg("120")
        .process_group(0)
        .spawn()
        .unwrap();
    let mut impostor = Command::new("sleep")
        .arg("120")
        .process_group(0)
        .spawn()
        .unwrap();
    let real = ProcessIdentity::of(sleeper.id()).unwrap();
    let mut wrong = ProcessIdentity::of(impostor.id()).unwrap();
    wrong.start_time += 1000;

    let client = connect(&engine.url, "proc-worker").await;
    let manifest = ProviderManifest::new("proc", "1.0.0").kind(
        KindManifest::new("shell.job", "Shell job")
            .capabilities(["stop"])
            .with_process(),
    );
    let records: Vec<ActivityRecord> = [("sleeper", real.clone()), ("impostor", wrong)]
        .into_iter()
        .map(|(id, process)| {
            let mut r = ActivityRecord::new("default", "proc", "shell.job", id, id);
            r.capabilities = vec!["stop".into()];
            r.observed_state = ObservedState::Running;
            r.process = Some(process);
            r
        })
        .collect();
    let commands = Arc::new(AtomicUsize::new(0));
    let counted = commands.clone();
    let handlers = Handlers::new(move |_req| {
        let records = records.clone();
        async move {
            Ok(SnapshotPage {
                activities: records,
                attention: vec![],
                cursor: None,
            })
        }
    })
    .command(move |_req: CommandRequest| {
        counted.fetch_add(1, Ordering::SeqCst);
        async { Ok::<_, Error>(CommandResponse::completed()) }
    });
    let _runtime = ProviderRuntime::register(&client, manifest, handlers);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    // The `system` worker was found at the start: the summary knows it at once,
    // not at the tick after the next.
    until(5, || async {
        let summary = call(&caller, "control-plane::resources::summary", json!({}))
            .await
            .ok()?;
        (summary["system_worker"] == "present" && summary["machine"].is_object()).then_some(())
    })
    .await
    .expect("the summary shows the system worker right after the start");
    let sleeper_id = iii_activity::activity_id("default", "proc", "shell.job", "sleeper");
    let impostor_id = iii_activity::activity_id("default", "proc", "shell.job", "impostor");

    // 1. A sample reaches the row, the summary, the series and the preview.
    let measured = until(60, || async {
        let got = call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": sleeper_id }),
        )
        .await
        .ok()?;
        got["activity"]["rss_bytes"]
            .as_u64()
            .filter(|b| *b > 0)
            .map(|_| got)
    })
    .await
    .expect("the sleeper is measured");
    assert!(measured["activity"]["rss_bytes"].as_u64().unwrap() > 0);
    let summary = call(&caller, "control-plane::resources::summary", json!({}))
        .await
        .unwrap();
    assert_eq!(summary["system_worker"], "present");
    assert!(summary["machine"]["memory_total"].as_u64().unwrap() > 0);
    assert_eq!(summary["capabilities"]["admission_control"], true);
    assert_eq!(summary["capabilities"]["per_process"], true);
    if cfg!(target_os = "linux") {
        assert_eq!(
            summary["machine"]["pressure"], "unknown",
            "Linux reports no level and this worker invents none"
        );
    }
    let usage = call(
        &caller,
        "control-plane::resources::usage",
        json!({ "window": "30m" }),
    )
    .await
    .unwrap();
    assert_eq!(usage["resolution"], "raw");
    assert!(!usage["series"].as_array().unwrap().is_empty());
    let preview = call(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": sleeper_id } }),
    )
    .await
    .unwrap();
    assert!(preview["memory_in_use_bytes"].as_u64().unwrap() > 0);
    let row = call(
        &caller,
        "control-plane::activities::get",
        json!({ "activity_id": impostor_id }),
    )
    .await
    .unwrap();
    assert!(
        row["activity"]["rss_bytes"].is_null(),
        "a process with another start time is not measured"
    );

    // 2. The identity check refuses the impostor before the provider hears of it.
    let preview = call(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": impostor_id } }),
    )
    .await
    .unwrap();
    let done = call(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "id1" }),
    )
    .await
    .unwrap();
    assert_eq!(done["results"][0]["reason"], "identity_changed", "{done}");
    assert_eq!(commands.load(Ordering::SeqCst), 0);
    assert!(alive(impostor.id()));

    // 3. The provider goes away; the process is still the one recorded, and
    // `system` stops it.
    client.shutdown_async().await;
    let unknown = until(30, || async {
        let got = call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": sleeper_id }),
        )
        .await
        .ok()?;
        (got["activity"]["reason"] == "provider_disconnected").then_some(())
    })
    .await;
    assert!(unknown.is_some(), "the activity is left unknown");
    let preview = call(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": sleeper_id } }),
    )
    .await
    .unwrap();
    let done = call(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "st1" }),
    )
    .await
    .unwrap();
    assert_eq!(done["status"], "completed", "{done}");
    // A killed child stays a zombie until it is waited for.
    let waited = tokio::task::spawn_blocking(move || {
        for _ in 0..100 {
            if sleeper.try_wait().ok().flatten().is_some() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    })
    .await
    .unwrap();
    assert!(waited, "the process was signalled");
    let _ = impostor.kill();
    let _ = impostor.wait();
}

/// D-45: a machine whose entry was stored before the ports nobody owns
/// showed by default (seeded whole, with the old `false`) shows them once
/// the control plane starts again: nobody chose that `false`.
#[tokio::test]
async fn a_machine_stored_with_the_old_default_shows_the_ports() {
    let Some(engine) = Engine::start_configured() else {
        return;
    };
    let Some(_system) = System::start(&engine.url) else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let outside = Outside::listen(data.path());
    let harness = connect(&engine.url, "harness-fake").await;
    harness_with_project(&harness);
    let caller = connect(&engine.url, "test-caller").await;
    {
        // The entry exists once a control plane has started (its own store).
        let first = tempfile::tempdir().unwrap();
        let _plane = ControlPlane::start(&engine.url, first.path());
        wait_ready(&caller).await;
    }
    // The entry as the old defaults seeded it: whole, without a number.
    let mut old = iii_control_plane::config::PolicyConfig::default().to_json();
    old["resources"]["show_unmanaged_listeners"] = json!(false);
    if let Some(entry) = old.as_object_mut() {
        entry.remove("defaults");
    }
    call_with_namespace(&caller, old).await;
    let _plane = ControlPlane::start(&engine.url, data.path());
    wait_ready(&caller).await;
    let shown = until(90, || row_of_pid(&caller, "ports", &outside.pid)).await;
    assert!(
        shown.is_some(),
        "the port shows: the old default was not a choice"
    );
    drop(outside);
}

/// D-47: a row an earlier run of the control plane showed ends once this run
/// does not see it (a run knows only what it showed itself).
#[tokio::test]
async fn a_heavy_row_an_earlier_run_left_open_ends() {
    let Some(engine) = Engine::start_configured() else {
        return;
    };
    let Some(_system) = System::start(&engine.url) else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let outside = Outside::busy(data.path());
    let caller = connect(&engine.url, "test-caller").await;
    let pid = outside.pid.clone();
    {
        let _plane = ControlPlane::start(&engine.url, data.path());
        wait_ready(&caller).await;
        let mut policy = iii_control_plane::config::PolicyConfig::default().to_json();
        policy["resources"]["sample_interval_s"] = json!(1);
        policy["resources"]["sample_interval_observed_s"] = json!(1);
        call_with_namespace(&caller, policy).await;
        until(90, || row_of_pid(&caller, "processes", &pid))
            .await
            .expect("the busy program shows");
    }
    // Gone while no control plane ran.
    drop(outside);
    let _plane = ControlPlane::start(&engine.url, data.path());
    wait_ready(&caller).await;
    let ended = until(60, || async {
        let row = row_of_pid(&caller, "processes", &pid).await?;
        (row["observed_state"] == "stopped").then_some(())
    })
    .await;
    assert!(ended.is_some(), "the row of the earlier run ends");
}
