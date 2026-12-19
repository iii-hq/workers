//! A busy shell job is measured by its own process identity, and the `ide`
//! worker instance that started it does not count the job's processes again
//! (the treemap would count the job twice and blame the worker). Real `system`
//! and `ide` workers: `III_SYSTEM_BIN` and `III_IDE_BIN`.

mod common;

use std::process::{Child, Command, Stdio};

use common::*;
use serde_json::{Value, json};

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn(var: &str, url: &str, seed: Option<&std::path::Path>) -> Option<Worker> {
    let Ok(binary) = std::env::var(var) else {
        eprintln!("[skip] {var} is not set");
        return None;
    };
    let mut command = Command::new(binary);
    command.args(["--url", url]);
    if let Some(seed) = seed {
        command.arg("--config").arg(seed);
    }
    Some(Worker(
        command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the worker starts"),
    ))
}

#[tokio::test]
async fn a_busy_job_shows_its_cpu_on_the_job_and_not_on_the_worker_that_started_it() {
    let Some(engine) = Engine::start_configured() else {
        return;
    };
    let Some(_system) = spawn("III_SYSTEM_BIN", &engine.url, None) else {
        return;
    };
    let work = tempfile::tempdir().unwrap();
    let seed = work.path().join("ide.yaml");
    std::fs::write(
        &seed,
        format!(
            "max_bg_timeout_ms: 0\njob_retention_secs: 3600\nworking_dir: {}\nenv: {{ inherit: true }}\nfs: {{ allow_unjailed: true }}\n",
            work.path().display()
        ),
    )
    .unwrap();
    let Some(_ide) = spawn("III_IDE_BIN", &engine.url, Some(&seed)) else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "attribution-caller").await;
    wait_ready(&caller).await;
    until(60, || async {
        call(&caller, "control-plane::providers::list", json!({}))
            .await
            .ok()
            .filter(|p| p.to_string().contains("\"shell\""))
    })
    .await
    .expect("the ide is a provider");
    let started = call(
        &caller,
        "shell::exec_bg",
        json!({ "job_id": "spin", "command": "sh", "args": ["-c", "while :; do :; done"] }),
    )
    .await
    .unwrap_or_else(|e| panic!("exec_bg: {e}"));
    let _ = started;
    let job = iii_activity::activity_id("default", "shell", "shell.job", "spin");
    let listed = until(90, || async {
        let rows = call(
            &caller,
            "control-plane::activities::list",
            json!({ "state": "active" }),
        )
        .await
        .ok()?;
        let busy = rows["activities"].as_array()?.iter().any(|a| {
            a["id"] == job.as_str()
                && a["cpu_percent"].as_f64().unwrap_or(0.0) > 30.0
                && a["rss_bytes"].as_u64().unwrap_or(0) > 0
        });
        busy.then_some(rows)
    })
    .await;
    let rows = listed.expect("the job shows its own CPU and memory");
    let ide: Vec<&Value> = rows["activities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["name"].as_str().is_some_and(|n| n.contains("ide")))
        .collect();
    assert!(!ide.is_empty(), "the ide instance is listed: {rows}");
    for instance in ide {
        let cpu = instance["cpu_percent"].as_f64().unwrap_or(0.0);
        assert!(
            cpu < 30.0,
            "the worker is blamed for the job's CPU: {instance}"
        );
    }
}
