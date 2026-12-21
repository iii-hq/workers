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
        let file = dir.join("outside");
        let script = format!(
            "import os, socket, time\n\
             s = socket.socket(); s.bind(('127.0.0.1', 0)); s.listen()\n\
             open('{0}.tmp', 'w').write(f'{{s.getsockname()[1]}} {{os.getpid()}}')\n\
             os.rename('{0}.tmp', '{0}')\n\
             time.sleep(120)\n",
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

/// SPEC, "O que está fora do iii": with the defaults, a port a program
/// outside iii listens on shows as a `process.listener` of the provider
/// `ports`, though nothing of iii runs and nobody watches.
#[tokio::test]
async fn a_port_nobody_owns_shows_with_the_defaults() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let Some(_system) = System::start(&engine.url) else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let outside = Outside::listen(data.path());
    let name = format!("Port {}", outside.port);
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let shown = until(60, || async {
        let listed = call(
            &caller,
            "control-plane::activities::list",
            json!({ "filter": { "provider": "ports" }, "limit": 500 }),
        )
        .await
        .ok()?;
        listed["activities"]
            .as_array()?
            .iter()
            .find(|a| a["name"] == name.as_str())
            .cloned()
    })
    .await
    .expect("the port shows without turning anything on");
    assert_eq!(shown["kind"], "process.listener");
    assert_eq!(shown["management"], "observed");
    drop(outside);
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
