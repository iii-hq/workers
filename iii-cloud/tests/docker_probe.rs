//! A run that needs Postgres checks Docker before the install, and says why it cannot go on;
//! a Postgres that never answers is not the app's failure.
//!
//! One test, in a process of its own: it puts a fake `docker` first on `PATH` before any thread reads it.

mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iii_cloud::types::*;
use serde_json::json;
use support::repo::*;
use support::start;
use wiremock::MockServer;

const COMPOSE: &str = "containers:\n  db:\n    worker: package://database\n  api:\n    worker: path://./workers/api\n";

/// Fake `docker` and `iii`: `info` fails while a `down` file exists, `exec` (pg_isready) fails
/// while `unready` exists; every call is logged.
fn fakes(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let write = |name: &str, text: String| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let d = dir.display();
    write(
        "docker",
        format!(
            "#!/bin/sh\necho \"$@\" >> '{d}/docker-calls'\nif [ \"$1\" = info ] && [ -f '{d}/down' ]; then echo 'Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?' >&2; exit 1; fi\nif [ \"$1\" = exec ] && [ -f '{d}/unready' ]; then exit 1; fi\nexit 0\n"
        ),
    );
    // `npm ci` of the worker's install: slow while `slow` exists.
    write(
        "npm",
        format!("#!/bin/sh\nif [ -f '{d}/slow' ]; then exec sleep 20; fi\nexit 0\n"),
    );
    write(
        "iii",
        "#!/bin/sh\ncase \"$1\" in\n  --version) echo 'iii 0.27.0';;\n  compose) exec sleep 20;;\n  kill) ;;\n  call) echo '{\"workers\":[{\"name\":\"db\",\"status\":\"connected\"}]}';;\nesac\n"
            .to_string(),
    );
}

async fn workspace(server: &MockServer) -> (support::Harness, PathBuf) {
    let h = connected(server, "worker-compose.yaml").await;
    let ws = h.dir.path().join("app");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("worker-compose.yaml"), COMPOSE).unwrap();
    git(&ws, &["init", "-b", "main"]);
    git(&ws, &["add", "-A"]);
    git(&ws, &["commit", "-m", "app"]);
    // The run's own files are excluded in a real workspace.
    std::fs::write(
        ws.join(".git/info/exclude"),
        "*.iii-cloud-run.*\n.iii\nconfig\n",
    )
    .unwrap();
    let head = git(&ws, &["rev-parse", "HEAD"]);
    let env = EnvironmentInfo {
        id: ENV.into(),
        name: "production".into(),
        production: true,
        branch: "main".into(),
        manifest: Some("worker-compose.yaml".into()),
        url: None,
    };
    h.ctx.store.update(|s| {
        s.project = Some(Project {
            path: ws.to_string_lossy().into(), repository: "ada/app".into(),
            checkout: Checkout { branch: Some("main".into()), head: head.clone(), changed_files: vec![], ahead: 0, not_served: None, live_as_another: vec![], unsent: None, branches: vec![] },
            team: None, teams: vec![], cloud_project: None, environment: Some(env), environments: vec![], importable: None, github_access: None, cloud_projects: vec![], other_cloud_projects: vec![], default_branch: None,
            workspace: Some(Workspace { mode: WorkspaceMode::Checkout, path: ws.to_string_lossy().into(), branch: "main".into(), from_head: None, source: None, source_sha: None }),
            fell_back_from: None,
        });
        s.put_check_for(Check {
            id: "chk".into(), environment_id: ENV.into(), commit: head, base: String::new(), checked_at: "t".into(), duration_ms: 0,
            plan: serde_json::from_value(json!({"status": "clean", "fingerprint": null, "digest": null, "blocking": 0, "warnings": 0, "at_least": false,
                "confirmations": {"resources": [], "overrides": []}, "web_candidates": null, "error": null})).unwrap(),
            here: HerePart { problems: 0, iii_version: None, accepts_cloud_block: true }, problems: vec![], run: None, ready: false, deployable: false, report: String::new(), manifest: None, handoff_id: None, commits: vec![], unsent: vec![], went_up: false,
        }, true);
    });
    (h, ws)
}

async fn failed_run(h: &support::Harness) -> Run {
    let run = start(&h.ctx, "chk".into()).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let r = h
            .ctx
            .store
            .read(|s| s.find_check("chk").and_then(|c| c.run.clone()))
            .unwrap();
        if r.id == run.id && r.finished_at.is_some() {
            return r;
        }
        assert!(Instant::now() < deadline, "the run never ended");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[test]
fn docker_is_probed_before_the_install_and_a_slow_postgres_is_not_the_apps_failure() {
    let fake_dir = tempfile::tempdir().unwrap();
    fakes(fake_dir.path());
    // SAFETY: nothing else runs yet: this is the file's only test, and no runtime exists.
    unsafe {
        std::env::set_var(
            "PATH",
            format!(
                "{}:{}",
                fake_dir.path().display(),
                std::env::var("PATH").unwrap()
            ),
        );
    }
    let calls =
        || std::fs::read_to_string(fake_dir.path().join("docker-calls")).unwrap_or_default();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let server = MockServer::start().await;
        let (h, ws) = workspace(&server).await;
        *h.ctx.cfg.write().await = std::sync::Arc::new(iii_cloud::config::Config {
            cloud_url: server.uri(),
            iii_bin: fake_dir.path().join("iii").to_string_lossy().into(),
            data_dir: h.dir.path().join("data").to_string_lossy().into(),
            ..iii_cloud::config::Config::default()
        });

        std::fs::create_dir_all(ws.join("workers/api")).unwrap();
        std::fs::write(ws.join("workers/api/package-lock.json"), "{}").unwrap();
        iii_cloud::deploy::save_plan(
            &h.ctx,
            "chk",
            &json!({"workers": [{"name": "api", "kind": "path", "runtime": "node@24", "runtime_source": "detected"}]}),
        );

        // The daemon is down: the install is where it fails, in seconds, and nothing was started.
        std::fs::write(fake_dir.path().join("down"), "").unwrap();
        let run = failed_run(&h).await;
        let e = run.error.unwrap();
        assert_eq!((e.stage, e.code.as_str()), (StageName::Install, "DOCKER_NOT_RUNNING"));
        assert!(e.message.contains("Docker is not running"), "{}", e.message);
        assert!(!calls().contains("run -d"), "{}", calls());

        // The daemon answers but Postgres never does (30 s is 0.3 s under the test tick).
        std::fs::remove_file(fake_dir.path().join("down")).unwrap();
        std::fs::write(fake_dir.path().join("unready"), "").unwrap();
        while !h.ctx.runs.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let run = failed_run(&h).await;
        let e = run.error.unwrap();
        assert_eq!((e.stage, e.code.as_str()), (StageName::Release, "POSTGRES_NOT_READY"));
        assert_eq!(e.owner, Some(iii_cloud::handoff::RunOwner::Interrupted), "{e:?}");
        // The test Postgres carries the label that says it is iii's, not a stranger's.
        let started: Vec<String> = calls()
            .lines()
            .filter(|l| l.starts_with("run -d"))
            .map(str::to_owned)
            .collect();
        assert!(!started.is_empty(), "{}", calls());
        assert!(
            started.iter().all(|l| l.contains("--label dev.iii.worker=iii-cloud ")),
            "{started:?}"
        );

        // A cold install that eats the whole budget is the machine's, not the app's.
        std::fs::remove_file(fake_dir.path().join("unready")).unwrap();
        std::fs::write(fake_dir.path().join("slow"), "").unwrap();
        let cfg = h.ctx.config().await;
        *h.ctx.cfg.write().await = std::sync::Arc::new(iii_cloud::config::Config {
            run_timeout_s: 1,
            ..(*cfg).clone()
        });
        while !h.ctx.runs.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let run = failed_run(&h).await;
        let e = run.error.unwrap();
        assert_eq!((e.stage, e.code.as_str()), (StageName::Install, "RUN_TIMEOUT_SETUP"), "{e:?}");
        assert_eq!(e.owner, Some(iii_cloud::handoff::RunOwner::Interrupted), "{e:?}");

        // The same commit timing out again at the same stage is the agent's: the original sentence.
        h.ctx.store.update(|s| {
            let mut earlier = s.find_check("chk").cloned().unwrap();
            earlier.id = "chk-earlier".into();
            s.checks.push(earlier);
        });
        while !h.ctx.runs.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let run = failed_run(&h).await;
        let e = run.error.unwrap();
        assert_eq!((e.stage, e.code.as_str()), (StageName::Install, "RUN_TIMEOUT"), "{e:?}");
        assert_eq!(e.owner, Some(iii_cloud::handoff::RunOwner::Agent), "{e:?}");
        assert!(!e.message.contains("run the check again"), "{e:?}");
    });
}
