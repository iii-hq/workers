//! The pure rules of the worker, with no network or process.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use iii_cloud::api::{refuses_secret, valid_path};
use iii_cloud::check::*;
use iii_cloud::local::*;
use iii_cloud::project::{default_environment, parse_remote};
use iii_cloud::run::*;
use iii_cloud::secret::{set_env_line, valid_name};
use iii_cloud::types::*;
use iii_cloud::watch::{health_lines, no_route_in, outcome_of, release_row};
use serde_json::{Value, json};

fn plan_fixture() -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/plan.json"
        ))
        .unwrap(),
    )
    .unwrap()
}

fn compose_fixture() -> Value {
    serde_yaml_ng::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/compose.yaml"
        ))
        .unwrap(),
    )
    .unwrap()
}

// ------------------------------------------------------------ plan -> problems

#[test]
fn issues_become_problems_with_the_iii_code_and_the_owner_table() {
    let problems = plan_problems(&plan_fixture()["plan"]);
    let first = &problems[0];
    assert_eq!(first.code, "MISSING_WORKER_DIRECTORY");
    assert_eq!(first.cloud_code.as_deref(), Some("INVALID_COMPOSE_FILE"));
    assert_eq!(first.title, "A worker directory is missing");
    assert_eq!(
        first.detail.as_deref(),
        Some(
            "The folder workers/api is not in the repository. Version it or use package://. (at containers.api.worker)"
        )
    );
    assert_eq!(
        (first.file.as_deref(), first.line),
        (Some("worker-compose.yaml"), Some(12))
    );
    assert_eq!(first.excerpt.as_ref().unwrap().start_line, 10);
    assert_eq!(first.owner, Owner::Agent, "fix_in_repo is the agent's");
    assert_eq!(first.source, Source::CloudPlan);
    assert_eq!(first.fix.as_deref(), Some("Version the folder."));
    // deploy_issues follow issues.
    assert_eq!(problems.last().unwrap().code, "LOCAL_CONFIG_NOT_SET");
    // Ids are stable across checks.
    assert_eq!(first.id, plan_problems(&plan_fixture()["plan"])[0].id);
    assert_eq!(first.id.len(), 40);
    let mut moved = plan_fixture()["plan"].clone();
    moved["issues"][0]["location"]["line"] = json!(36);
    assert_eq!(first.id, plan_problems(&moved)[0].id);
    moved["issues"][0]["location"]["path"] = json!("containers.jobs.worker");
    assert_ne!(first.id, plan_problems(&moved)[0].id);
}

#[test]
fn the_owner_table_is_pinned() {
    // (code, kind, severity): the rule, one row per case of spec §4 and plan-codes.md.
    let rows: Vec<(&str, Option<&str>, Severity)> = vec![
        ("LOCK_MISSING", Some("fix_in_repo"), Severity::Warn),
        ("INVALID_COMPOSE_FILE", Some("fix_in_repo"), Severity::Block),
        (
            "MISSING_WORKER_DIRECTORY",
            Some("fix_in_repo"),
            Severity::Block,
        ),
        ("RUNTIME_UNSUPPORTED", Some("fix_in_repo"), Severity::Block),
        ("LITERAL_CREDENTIAL", Some("fix_in_repo"), Severity::Block),
        ("SECRET_MISSING", Some("resolve_here"), Severity::Block),
        ("MULTIPLE_HTTP_GROUPS", Some("fix_in_repo"), Severity::Block),
        (
            "WEB_CONTAINER_UNKNOWN",
            Some("fix_in_repo"),
            Severity::Block,
        ),
        ("WEB_API_WITHOUT_HTTP", None, Severity::Warn),
        ("LOCAL_CONFIG_NOT_SET", Some("fix_in_repo"), Severity::Warn),
        ("ENV_FILE_MISSING", None, Severity::Warn),
        ("EMPTY_DEFAULT_VARIABLE", None, Severity::Warn),
        ("SQLITE_DEFAULT_REPLACED", None, Severity::Warn),
        ("QUEUE_SEMANTICS_CHANGED", None, Severity::Warn),
        ("ENGINE_SECTION_IGNORED", None, Severity::Info),
        ("SOME_RESOLVE_CODE", Some("resolve_here"), Severity::Block),
        ("SOME_BLOCK_WITHOUT_KIND", None, Severity::Block),
    ];
    let table: Vec<Value> = rows
        .iter()
        .map(|(code, kind, severity)| json!({"code": code, "kind": kind, "severity": severity, "owner": owner_for(code, *kind, *severity)}))
        .collect();
    let mut text = serde_json::to_string_pretty(&table).unwrap();
    text.push('\n');
    support::check_golden("owners.json", &text).unwrap();
}

#[test]
fn the_plan_digest_ignores_the_commit_and_sees_a_changed_resource() {
    let plan = plan_fixture()["plan"].clone();
    let digest = plan_digest(&plan);
    // Pinned against the recorded plan.
    assert_eq!(
        digest, "185d5cc64be6e9ac4b6b8ee54cccbc564c134f5a023130d4e43aa5498bc1d0f3",
        "digest drifted: {digest}"
    );
    let mut other_commit = plan.clone();
    other_commit["source"]["commit"] = json!("ffffffffffffffffffffffffffffffffffffffff");
    other_commit["source"]["branch"] = json!("elsewhere");
    other_commit["environment"] = json!("staging");
    assert_eq!(plan_digest(&other_commit), digest);
    let mut changed = plan.clone();
    changed["resources"][0]["action"] = json!("reuse");
    assert_ne!(plan_digest(&changed), digest);
    assert_eq!(differing_keys(&plan, &changed), vec!["resources"]);
    // Key order does not matter.
    let reordered: Value = serde_json::from_str(&serde_json::to_string(&plan).unwrap().replace(
        "{\"kind\":\"database\"",
        "{\"alias\":\"primary\",\"kind\":\"database\"",
    ))
    .unwrap();
    assert_eq!(plan_digest(&reordered), digest);
}

#[test]
fn the_plan_part_counts_confirmations_and_stops_at_blocking() {
    let (part, problems) = plan_part(&plan_fixture());
    assert_eq!(part.status, PlanStatus::Blocked);
    assert_eq!((part.blocking, part.warnings), (4, 2));
    assert!(part.at_least);
    assert_eq!(problems.len(), 7);
    assert_eq!(
        part.confirmations.resources.len(),
        1,
        "only a create needs confirming"
    );
    assert_eq!(
        part.confirmations.resources[0].tier.as_deref(),
        Some("shared")
    );
    assert_eq!(part.confirmations.overrides[0].setting, "healthcheck");
    assert_eq!(part.fingerprint.as_deref(), Some("fp-abc"));
    assert!(part.web_candidates.is_some());
}

fn plan_with(status: PlanStatus) -> PlanPart {
    PlanPart {
        status,
        fingerprint: None,
        digest: None,
        blocking: 0,
        warnings: 0,
        at_least: false,
        confirmations: Confirmations {
            resources: vec![],
            overrides: vec![],
        },
        web_candidates: None,
        error: None,
        summary: None,
    }
}

fn passed_run(commit: &str) -> Run {
    Run {
        id: "r".into(),
        check_id: "c".into(),
        commit: commit.into(),
        engine: "0.27.0".into(),
        status: RunStatus::Passed,
        started_at: "t".into(),
        finished_at: None,
        stages: vec![],
        workers: WorkerCount { ready: 3, total: 3 },
        routes: RouteCount {
            count: 14,
            prefix: Some("/api".into()),
        },
        healthcheck: Some(HealthResult {
            path: "/api/health".into(),
            status: Some(200),
        }),
        not_covered: default_not_covered(),
        log_tail: vec![],
        error: None,
        reused: false,
        waiting_on: None,
        restored: vec![],
        moved: vec![],
        log_path: None,
        left_redacted: false,
    }
}

fn here_block() -> Problem {
    iii_cloud::local::here(
        "HEALTHCHECK_MISSING",
        "No healthcheck".into(),
        None,
        Owner::Agent,
        None,
    )
}

#[test]
fn ready_needs_a_clean_plan_no_blocking_check_here_and_a_passed_run_of_this_commit() {
    let clean = plan_with(PlanStatus::Clean);
    let run = passed_run("abc");
    assert!(is_ready(&clean, &[], Some(&run), "abc"));
    assert!(!is_ready(&clean, &[], None, "abc"));
    assert!(!is_ready(&clean, &[], Some(&run), "other"));
    assert!(!is_ready(
        &plan_with(PlanStatus::Blocked),
        &[],
        Some(&run),
        "abc"
    ));
    assert!(!is_ready(
        &plan_with(PlanStatus::NotPushed),
        &[],
        Some(&run),
        "abc"
    ));
    assert!(!is_ready(&clean, &[here_block()], Some(&run), "abc"));
    let mut failed = passed_run("abc");
    failed.status = RunStatus::Failed;
    assert!(!is_ready(&clean, &[], Some(&failed), "abc"));
}

#[test]
fn the_report_is_the_text_for_the_pull_request() {
    let text = report(
        "3c4d2e0aaaa",
        &plan_with(PlanStatus::Clean),
        Some(&passed_run("3c4d2e0aaaa")),
    );
    assert_eq!(
        text,
        "## iii cloud readiness\nCloud plan for 3c4d2e0: no blocking issue.\nRan here like the cloud: 3 of 3 workers, 14 routes under /api, healthcheck 200.\nNot covered: the cloud's build container, production's secret values, its machine size and real traffic.\n"
    );
    // D-330: a project whose only container is the web's was told "0 of 0 workers, 0 routes".
    let mut web = passed_run("3c4d2e0aaaa");
    (web.workers.ready, web.workers.total) = (0, 0);
    (web.routes.count, web.routes.prefix, web.healthcheck) = (0, None, None);
    let text = report("3c4d2e0aaaa", &plan_with(PlanStatus::Clean), Some(&web));
    let says = "\nRan here like the cloud. The app started and stayed up.\n";
    assert!(text.contains(says), "{text}");
    let blocked = PlanPart {
        blocking: 2,
        at_least: true,
        ..plan_with(PlanStatus::Blocked)
    };
    assert!(report("abc1234", &blocked, None).contains("2 blocking issues at least."));
}

// -------------------------------------------------------------- project

#[test]
fn remote_urls_parse_in_every_github_form() {
    for url in [
        "https://github.com/ada/hello-iii.git",
        "https://github.com/ada/hello-iii",
        "git@github.com:ada/hello-iii.git",
        "ssh://git@github.com/ada/hello-iii.git",
        "https://github.com/ada/hello-iii/",
        "git@github.com-work:ada/hello-iii.git",
        "git@github-work:ada/hello-iii",
        "github.com:ada/hello-iii.git",
        "https://user@github.com/ada/hello-iii",
        "https://user:token@github.com/ada/hello-iii.git",
        "git://github.com/ada/hello-iii",
        "https://www.github.com/ada/hello-iii",
        "ssh://git@github.com:22/ada/hello-iii.git",
        "git+ssh://git@github.com/ada/hello-iii.git",
        "ssh://git@ssh.github.com:443/ada/hello-iii.git",
        "https://GitHub.com/ada/hello-iii",
        "git@GitHub.com:ada/hello-iii.git",
        "  https://github.com:443/ada/hello-iii\n",
    ] {
        assert_eq!(parse_remote(url).as_deref(), Some("ada/hello-iii"), "{url}");
    }
    for url in [
        "https://gitlab.com/ada/x.git",
        "/srv/git/x.git",
        "file:///tmp/x.git",
        "https://github.com/ada",
        "https://github.company.com/ada/x",
        // An SSH alias is SSH's: in a URL another host is another host.
        "https://github-work.com/ada/x",
        "https://ssh.github.com/ada/x",
        "https://github.com-evil.io/ada/x",
        "git@github.company.com:ada/x.git",
        "https://notgithub.com/ada/x",
        "https://github.com.evil.io/ada/x",
        "https://github.com/ada/x/extra",
        "git@github.com:ada/x/extra.git",
        "ftp://github.com/ada/x",
        "https://github.com:abc/ada/x",
        "https://github.com/ada/x y",
        "",
    ] {
        assert_eq!(parse_remote(url), None, "{url}");
    }
}

#[test]
fn the_default_environment_is_production_else_the_default_branch() {
    let env = |name: &str, production: bool, branch: &str| EnvironmentInfo {
        id: name.into(),
        name: name.into(),
        production,
        branch: branch.into(),
        manifest: None,
        url: None,
    };
    let list = vec![
        env("staging", false, "develop"),
        env("prod", true, "release"),
    ];
    assert_eq!(default_environment(&list, "main").unwrap().name, "prod");
    let list = vec![env("a", false, "x"), env("b", false, "main")];
    assert_eq!(default_environment(&list, "main").unwrap().name, "b");
}

// -------------------------------------------------------------- run here

#[test]
fn the_run_copy_moves_only_ports_and_databases() {
    let mut next = 40_000;
    let mut alloc = || {
        next += 1;
        next
    };
    let dbs = vec![
        Db {
            container: "database".into(),
            alias: "primary".into(),
            url: "postgres://postgres:pw@127.0.0.1:5001/app".into(),
        },
        Db {
            container: "database".into(),
            alias: "analytics".into(),
            url: "postgres://postgres:pw2@127.0.0.1:5002/app".into(),
        },
    ];
    let copy = rewrite_run_copy(
        &compose_fixture(),
        41_000,
        &[("http".into(), 42_000)],
        &dbs,
        &mut alloc,
    )
    .unwrap();
    let mut text = serde_json::to_string_pretty(&copy).unwrap();
    text.push('\n');
    support::check_golden("run-copy.json", &text).unwrap();
    // The harness's ports are gone from the copy.
    let flat = serde_json::to_string(&copy).unwrap();
    for port in FORBIDDEN_PORTS {
        assert!(
            !flat.contains(&format!(":{port}")) && !flat.contains(&format!("\"port\":{port}")),
            "{port}"
        );
    }
    // The cloud block is untouched.
    assert_eq!(copy["cloud"], compose_fixture()["cloud"]);
    // Free ports never are the harness's.
    for _ in 0..50 {
        assert!(!FORBIDDEN_PORTS.contains(&free_port()));
    }
}

#[test]
fn the_install_table_follows_the_cloud() {
    let dir = tempfile::tempdir().unwrap();
    let touch = |f: &str| std::fs::write(dir.path().join(f), "").unwrap();
    assert_eq!(lock_for("node@24", dir.path()), None);
    touch("pnpm-lock.yaml");
    assert_eq!(lock_for("node@24", dir.path()), Some(Lock::Pnpm));
    assert_eq!(
        lock_for("bun@1", dir.path()),
        None,
        "a bun project with only a pnpm lock installs nothing"
    );
    touch("bun.lockb");
    assert_eq!(lock_for("bun", dir.path()), Some(Lock::Bun));
    let table: Vec<(&str, &str)> = [
        (Lock::Npm, "npm ci"),
        (Lock::Pnpm, "pnpm install --frozen-lockfile"),
        (Lock::Yarn, "yarn install --frozen-lockfile"),
        (Lock::Bun, "bun install --frozen-lockfile"),
        (Lock::Uv, "uv sync --frozen --inexact"),
        (Lock::Go, "go mod download"),
        (Lock::Cargo, "cargo fetch --locked"),
    ]
    .iter()
    .map(|(l, c)| (*c, install_command(*l).0))
    .collect();
    for (want, got) in table {
        assert_eq!(want, got);
    }
    assert!(
        install_command(Lock::Pip)
            .0
            .contains(".venv/bin/pip install -r requirements.txt")
    );
    assert_eq!(
        install_command(Lock::Uv).1,
        &[("UV_PROJECT_ENVIRONMENT", ".venv")]
    );
}

#[test]
fn the_healthcheck_path_is_asked_as_the_cloud_asks_it() {
    // iii-cloud `crates/platform/src/health.rs`: the replica gets the path as set,
    // whatever `web.api.prefix` and `strip` say.
    assert_eq!(healthcheck_path("/api/health"), "/api/health");
    assert_eq!(healthcheck_path("health"), "/health");
}

#[test]
fn routes_must_sit_under_a_kept_prefix() {
    let routes = vec![
        "GET /api/users".to_string(),
        "GET /health".to_string(),
        "POST api".to_string(),
    ];
    assert_eq!(
        routes_outside_prefix(&routes, Some("/api"), false),
        vec!["GET /health".to_string()]
    );
    assert!(
        routes_outside_prefix(&routes, Some("/api"), true).is_empty(),
        "a stripped prefix puts every route under it"
    );
    assert!(routes_outside_prefix(&routes, None, false).is_empty());
}

#[test]
fn the_web_container_and_the_prefix_are_read_as_the_cloud_reads_them() {
    let ws = tempfile::tempdir().unwrap();
    let load = |text: &str| {
        std::fs::write(ws.path().join("worker-compose.yaml"), text).unwrap();
        Manifest::load(ws.path(), Some("worker-compose.yaml")).unwrap()
    };
    let two = "containers:\n  api:\n    worker: path://./api\n  web:\n    worker: path://./app\n";
    // `serve: container` is the default: a plain server the run never waits on to register,
    // and the prefix is stripped unless `strip: false` (iii-cloud `crates/plan/src/web.rs`).
    let m = load(&format!(
        "cloud:\n  web:\n    container: web\n    api:\n      prefix: /v1\n{two}"
    ));
    assert_eq!(m.worker_names(), vec!["api".to_string()]);
    assert_eq!(m.web_prefix(), (Some("/v1".to_string()), true));
    // Static files serve the site: every container is a worker.
    let m = load(&format!(
        "cloud:\n  web:\n    serve: static\n    container: web\n{two}"
    ));
    assert_eq!(m.worker_names(), vec!["api".to_string(), "web".to_string()]);
}

#[test]
fn iii_cloud_and_iii_names_are_never_asked_of_the_person() {
    let ws = tempfile::tempdir().unwrap();
    let problems = local(
        ws.path(),
        "containers:\n  web:\n    worker: path://./app\n    environment:\n      API_URL: ${IIICLOUD_URL}/v1\n      ENGINE: ${III_URL}\n      TOKEN: ${TOKEN}\n",
        None,
    );
    let unset: Vec<&str> = problems
        .iter()
        .filter(|p| p.code == "LOCAL_VARIABLE_UNSET")
        .filter_map(|p| p.variable.as_deref())
        .collect();
    assert_eq!(unset, vec!["TOKEN"]);
}

#[test]
fn durations_variables_and_redaction() {
    assert_eq!(parse_duration("15m").unwrap().as_secs(), 900);
    assert_eq!(parse_duration("30s").unwrap().as_secs(), 30);
    assert_eq!(parse_duration("500ms").unwrap().as_millis(), 500);
    assert!(parse_duration("soon").is_none());
    let env = vec![("A".to_string(), "1".to_string())];
    assert_eq!(interpolate("${A}-${B:-x}-${C}-${D:y}", &env), "1-x--y");
    let secrets = vec!["hunter2hunter2".to_string(), "ab".to_string()];
    assert_eq!(
        redact("pw=hunter2hunter2 short", &secrets),
        "pw=[redacted] short",
        "values under 8 characters stay"
    );
}

#[test]
fn the_release_row_is_derived_from_the_workers_stage() {
    let stage = |status: &str| {
        vec![DeployStage {
            name: "workers".into(),
            status: status.into(),
            detail: None,
            started_at: None,
            finished_at: None,
        }]
    };
    assert!(release_row(false, &stage("running"), None).is_none());
    assert_eq!(
        release_row(true, &stage("pending"), None).unwrap().status,
        ReleaseRowStatus::Pending
    );
    assert_eq!(
        release_row(true, &stage("running"), None).unwrap().status,
        ReleaseRowStatus::Running
    );
    assert_eq!(
        release_row(true, &stage("passed"), None).unwrap().status,
        ReleaseRowStatus::Passed
    );
    let err = DeployError {
        stage: "workers".into(),
        worker: None,
        code: "RELEASE_FAILED".into(),
        hint: "x".into(),
        action: None,
    };
    assert_eq!(
        release_row(true, &stage("failed"), Some(&err))
            .unwrap()
            .status,
        ReleaseRowStatus::Failed
    );
    assert_eq!(outcome_of("in_progress"), Outcome::Running);
    assert_eq!(outcome_of("replaced"), Outcome::Replaced);
}

#[test]
fn a_no_route_line_is_a_deployment_event_and_health_is_evidence() {
    let events = vec![
        json!({"type": "log", "log": {"message": "Build ok"}}),
        json!({"type": "log", "log": {"message": "The group web runs http, but no function of this release serves a route. Routes are declared with iii.observe"}}),
    ];
    assert!(
        no_route_in(&events)
            .unwrap()
            .starts_with("The group web runs http")
    );
    assert!(no_route_in(&events[..1]).is_none());
    let lines = health_lines(
        &json!({"status": "degraded", "engine": "ready", "workers": [{"group": "web", "worker": "api", "ready": false, "restarts": 6, "crashloop": true}, {"group": "web", "worker": "http", "ready": true, "restarts": 0, "crashloop": false}]}),
    );
    assert_eq!(
        lines,
        vec![
            "health: degraded (engine ready)",
            "health: web/api not ready, 6 restarts, crashloop"
        ]
    );
}

// ------------------------------------------------------------- secrets

#[test]
fn secret_names_and_env_editing() {
    assert!(valid_name("SESSION_SECRET") && valid_name("_X1"));
    assert!(
        !valid_name("session")
            && !valid_name("III_TOKEN")
            && !valid_name("1A")
            && !valid_name("A-B")
            && !valid_name("")
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sub/.env");
    set_env_line(&file, "A", "1").unwrap();
    set_env_line(&file, "B", "two words").unwrap();
    set_env_line(&file, "A", "3").unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "A=3\nB=two words\n",
        "replaced in place, appended otherwise"
    );
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    std::fs::write(&file, "# keep\nexport C=old\nD=1").unwrap();
    set_env_line(&file, "C", "new").unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "# keep\nC=new\nD=1\n"
    );
    assert_eq!(
        set_env_line(&file, "E", "a\nb").unwrap_err().code,
        "INVALID_REQUEST"
    );
    assert!(!std::fs::read_to_string(&file).unwrap().contains("E="));
}

#[test]
fn a_value_in_env_reads_back_exactly_as_it_was_given() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".env");
    std::fs::write(&file, "P=old\nKEEP=1\nP=older\n").unwrap();
    let values = [
        ("P", "p@ss #1"),
        ("Q", "\"x\""),
        ("R", " a "),
        ("S", "it's \"both\""),
        ("T", "#not-a-comment"),
    ];
    for (name, value) in values {
        set_env_line(&file, name, value).unwrap();
    }
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(
        parse_env(&text),
        vec![
            ("P".to_string(), "p@ss #1".to_string()),
            ("KEEP".to_string(), "1".to_string()),
            ("Q".to_string(), "\"x\"".to_string()),
            ("R".to_string(), " a ".to_string()),
            ("S".to_string(), "it's \"both\"".to_string()),
            ("T".to_string(), "#not-a-comment".to_string()),
        ],
        "{text}"
    );
    assert_eq!(
        text.lines().filter(|l| l.starts_with("P=")).count(),
        1,
        "a later line would win: {text}"
    );
    // No way to write it that reads back the same: nothing is written.
    let err = set_env_line(&file, "U", " it's \\n").unwrap_err();
    assert_eq!(err.code, "LOCAL_NOT_SAVED");
    assert!(!err.message.contains("it's"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
}

#[test]
fn api_refuses_secret_values_and_temporary_credentials() {
    use iii_cloud::types::HttpMethod::*;
    let secret = json!({"type": "secret", "value": "x"});
    assert!(refuses_secret(
        Put,
        "/teams/t/environments/e/variables/NAME",
        Some(&secret)
    ));
    assert!(refuses_secret(
        Post,
        "/teams/t/environments/e/variables/NAME",
        Some(&secret)
    ));
    assert!(!refuses_secret(
        Put,
        "/teams/t/environments/e/variables/NAME",
        Some(&json!({"type": "variable", "value": "x"}))
    ));
    assert!(!refuses_secret(
        Get,
        "/teams/t/environments/e/variables",
        None
    ));
    assert!(refuses_secret(
        Get,
        "/teams/t/environments/e/resources/r/temporary-credential",
        None
    ));
    assert!(refuses_secret(
        Post,
        "/teams/t/environments/e/resources/r/temporary-credential",
        Some(&json!({}))
    ));
    // Whoever reads the path undoes its escapes and its `.`.
    for written in [
        "%74emporary-credential",
        "./temporary-credential/",
        "Temporary-Credential",
    ] {
        let path = format!("/teams/t/environments/e/resources/r/{written}");
        assert!(refuses_secret(Post, &path, None), "{path}");
    }
    assert!(refuses_secret(
        Put,
        "/teams/t/environments/e/%76ariables/NAME",
        Some(&secret)
    ));
    assert!(valid_path("/teams/t/projects"));
    for bad in [
        "teams",
        "//evil",
        "/a/../b",
        "https://evil/x",
        "/a//b",
        "/a?x=1",
        "/a\\b",
        // Read as an address, without its tabs and line breaks, each is `/a/../b`.
        "/a/.\t./b",
        "/a/.\n./b",
    ] {
        assert!(!valid_path(bad), "{bad}");
    }
}

// -------------------------------------------------------- the checks here

fn write(dir: &Path, file: &str, text: &str) {
    let path = dir.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn a_build_script_the_folder_lacks_is_named() {
    // `pnpm build` in a worker whose package.json has only test and start: rbac-auth in activity-report.
    let ws = tempfile::tempdir().unwrap();
    let dir = ws.path();
    write(
        dir,
        "package.json",
        r#"{"scripts": {"test": "tsx --test", "start": "tsx src/index.ts"}}"#,
    );
    for cmd in [
        "pnpm build",
        "pnpm run build",
        "npm run build",
        "yarn build",
        "bun run build",
    ] {
        assert_eq!(missing_script(cmd, dir).as_deref(), Some("build"), "{cmd}");
    }
    // Not a script call, a script that is there, or no package.json: nothing to say before it runs.
    assert_eq!(missing_script("make build", dir), None);
    assert_eq!(missing_script("pnpm install", dir), None);
    assert_eq!(missing_script("pnpm start", dir), None);
    assert_eq!(missing_script("pnpm build", &dir.join("none")), None);
}

#[test]
fn a_worker_with_its_own_lock_needs_none_at_the_root() {
    // Like the cloud's build: the worker's folder when it has a lock of its own, else the root. A repository of
    // workers each with its own pnpm-lock.yaml (activity-report) has none at the root and is fine.
    let ws = tempfile::tempdir().unwrap();
    let dir = ws.path();
    write(
        dir,
        "worker-compose.yaml",
        "containers:\n  a:\n    worker: path://./workers/a\n  b:\n    worker: path://./workers/b\n  c:\n    worker: path://./workers/c\n",
    );
    for w in ["a", "b", "c"] {
        write(dir, &format!("workers/{w}/package.json"), "{}");
        write(
            dir,
            &format!("workers/{w}/iii.worker.yaml"),
            "language: typescript\n",
        );
    }
    write(dir, "workers/a/pnpm-lock.yaml", "");
    write(dir, "workers/b/package-lock.json", "{}");
    let manifest = Manifest::load(dir, None).unwrap();
    let settings = json!({});
    let check = || {
        local_checks(&LocalInput {
            workspace: dir,
            manifest: Some(&manifest),
            filled: &[],
            unread: None,
            cloud_set: &[],
            settings: &settings,
            matrix: None,
            local_iii: None,
            plan_workers: None,
        })
    };
    let lock = |ps: Vec<Problem>| ps.into_iter().find(|p| p.code == "RUNTIME_LOCK_MISSING");
    // c alone has none, in its folder or at the root: named, with its folder.
    let missing = lock(check()).expect("c has no lock");
    assert_eq!(missing.title, "Runs with node, but c has no lock");
    assert_eq!(missing.file.as_deref(), Some("workers/c"));
    write(dir, "workers/c/yarn.lock", "");
    assert!(
        lock(check()).is_none(),
        "every worker has a lock of its own"
    );
}

#[test]
fn the_checks_here_find_what_the_cloud_would_trip_on() {
    let ws = tempfile::tempdir().unwrap();
    let dir = ws.path();
    write(
        dir,
        "worker-compose.yaml",
        "containers:\n  http:\n    worker: package://http\n  api:\n    worker: path://./workers/api\n    environment:\n      TOKEN: ${TOKEN}\n      DB: ${DATABASE_PRIMARY_URL}\n      OK: ${OK:-fine}\n  database:\n    worker: package://database\n",
    );
    write(
        dir,
        "workers/api/package.json",
        r#"{"dependencies": {"iii-sdk": "^0.25.3"}}"#,
    );
    write(dir, "workers/api/iii.worker.yaml", "language: typescript\n");
    write(dir, "bun.lock", "");
    write(
        dir,
        ".github/workflows/ci.yml",
        "jobs:\n  x:\n    steps:\n      - run: pnpm db:migrate\n",
    );
    let manifest = Manifest::load(dir, None).unwrap();
    let matrix = json!({"engine": "0.27.0", "minimum_sdk": "0.26"});
    let settings = json!({});
    let problems = local_checks(&LocalInput {
        workspace: dir,
        manifest: Some(&manifest),
        filled: &[],
        unread: None,
        cloud_set: &[],
        settings: &settings,
        matrix: Some(&matrix),
        local_iii: Some("0.26.0"),
        plan_workers: None,
    });
    let by = |code: &str| {
        problems.iter().find(|p| p.code == code).unwrap_or_else(|| {
            panic!(
                "{code} missing in {:?}",
                problems.iter().map(|p| &p.code).collect::<Vec<_>>()
            )
        })
    };
    assert_eq!(
        by("LOCAL_ENGINE_VERSION").title,
        "iii 0.26.0 here, the cloud runs 0.27.0"
    );
    assert_eq!(by("LOCAL_ENGINE_VERSION").owner, Owner::Person);
    let against = |local| iii_cloud::local::engine_version(local, "0.27.1").map(|p| p.severity);
    assert_eq!(against(Some("0.27.1")), None);
    for newer in ["0.27.2", "0.28.0", "0.28.1-rc.1", "1.0.0"] {
        assert_eq!(against(Some(newer)), Some(Severity::Warn), "{newer}");
    }
    for older in [None, Some("0.27.0"), Some("0.26.9")] {
        assert_eq!(against(older), Some(Severity::Block), "{older:?}");
    }
    assert_eq!(by("SDK_TOO_OLD").title, "iii-sdk 0.25.3 is older than 0.26");
    assert_eq!(by("SDK_TOO_OLD").owner, Owner::Agent);
    assert_eq!(
        by("RUNTIME_LOCK_MISSING").title,
        "Runs with node, but api has only a bun.lock lock"
    );
    // Its install writes it: the agent's, not a decision of the person's.
    assert_eq!(by("RUNTIME_LOCK_MISSING").owner, Owner::Agent);
    assert_eq!(
        by("RELEASE_IN_CI").detail.as_deref(),
        Some(".github/workflows/ci.yml runs db:migrate; it moves to cloud.release.")
    );
    assert_eq!(by("HEALTHCHECK_MISSING").owner, Owner::Agent);
    let unset: Vec<_> = problems
        .iter()
        .filter(|p| p.code == "LOCAL_VARIABLE_UNSET")
        .map(|p| p.title.as_str())
        .collect();
    assert_eq!(
        unset,
        vec!["TOKEN has no value here"],
        "bindings and defaults are not asked for"
    );
    assert!(
        problems
            .iter()
            .all(|p| p.severity == Severity::Block && p.source == Source::CheckHere)
    );

    // With everything in place, nothing is found.
    write(
        dir,
        "workers/api/package.json",
        r#"{"dependencies": {"iii-sdk": "^0.26.1"}}"#,
    );
    write(
        dir,
        "workers/api/package-lock.json",
        r#"{"packages": {"node_modules/iii-sdk": {"version": "0.26.2"}}}"#,
    );
    write(dir, "package-lock.json", "{}");
    write(dir, "worker-compose.lock", "");
    write(dir, ".env", "TOKEN=abc\n");
    write(dir, ".github/workflows/ci.yml", "jobs: {}\n");
    write(
        dir,
        "worker-compose.yaml",
        &format!(
            "{}cloud:\n  healthcheck:\n    path: /health\n",
            std::fs::read_to_string(dir.join("worker-compose.yaml")).unwrap()
        ),
    );
    let manifest = Manifest::load(dir, None).unwrap();
    let problems = local_checks(&LocalInput {
        workspace: dir,
        manifest: Some(&manifest),
        filled: &[],
        unread: None,
        cloud_set: &[],
        settings: &settings,
        matrix: Some(&matrix),
        local_iii: Some("0.27.0"),
        plan_workers: None,
    });
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn versions_parse_and_compare() {
    assert_eq!(parse_version("0.27.0\n").as_deref(), Some("0.27.0"));
    assert_eq!(parse_version("iii 0.26.0 (abc)").as_deref(), Some("0.26.0"));
    assert!(
        accepts_cloud_block(Some("0.27.0"))
            && accepts_cloud_block(Some("0.27.1"))
            && !accepts_cloud_block(Some("0.26.9"))
            && !accepts_cloud_block(None)
    );
    assert!(version_tuple("0.26") < version_tuple("0.26.1"));
    assert!(version_tuple("0.25.9") < version_tuple("0.26"));
}

// ------------------------------------------------- review regressions

#[test]
fn every_env_value_of_three_characters_or_more_is_redacted() {
    let secrets = vec!["s3cret".to_string(), "ab".to_string()];
    assert_eq!(redact("pw=s3cret ab", &secrets), "pw=[redacted] ab");
}

#[test]
fn a_compose_file_of_the_wrong_shape_is_an_error_not_a_panic() {
    let mut next = 50_000;
    let mut alloc = || {
        next += 1;
        next
    };
    for text in [
        "engine: nope\n",
        "engine:\n  workers: [a]\n",
        "containers: [a, b]\n",
        "containers:\n  api: just-a-string\n",
        "containers:\n  api:\n    worker: path://./x\n    config_override: text\n",
        "- a list\n",
    ] {
        let yaml: Value = serde_yaml_ng::from_str(text).unwrap();
        assert!(
            rewrite_run_copy(&yaml, 1, &[], &[], &mut alloc).is_err(),
            "{text}"
        );
    }
}

#[test]
fn percent_encoded_dots_slashes_and_backslashes_are_refused() {
    for bad in [
        "/a/%2e%2e/b",
        "/a/%2E%2E/b",
        "/a/%2f/b",
        "/a%5Cb",
        "/a/b%00",
    ] {
        assert!(!valid_path(bad), "{bad}");
    }
    assert!(valid_path("/teams/t/projects"));
}

#[test]
fn an_env_file_that_cannot_be_read_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".env");
    std::fs::write(&file, [0xff, 0xfe, b'A', b'=', b'1', b'\n']).unwrap();
    assert!(set_env_line(&file, "B", "2").is_err());
    assert_eq!(
        std::fs::read(&file).unwrap(),
        vec![0xff, 0xfe, b'A', b'=', b'1', b'\n']
    );
}

#[test]
fn a_manifest_path_from_the_cloud_stays_inside_the_workspace() {
    let ws = tempfile::tempdir().unwrap();
    std::fs::write(ws.path().join("worker-compose.yaml"), "containers: {}\n").unwrap();
    assert!(Manifest::load(ws.path(), Some("worker-compose.yaml")).is_some());
    for bad in ["../x.yaml", "/etc/passwd", "a/../../x", "a\\b.yaml"] {
        assert!(Manifest::load(ws.path(), Some(bad)).is_none(), "{bad}");
    }
}

#[cfg(unix)]
#[test]
fn an_unreadable_state_file_is_set_aside_not_overwritten() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    std::fs::write(&path, "{\"merges\": []}").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&path).is_ok() {
        return; // root reads anything
    }
    let store = iii_cloud::store::Store::open(dir.path());
    let reset = store.read(|s| s.reset.clone()).unwrap();
    assert_eq!(reset.sections, vec!["everything"]);
    // Renamed aside: the same bytes, under the name the reset gives.
    std::fs::set_permissions(&reset.file, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        std::fs::read_to_string(&reset.file).unwrap(),
        "{\"merges\": []}"
    );
}

#[cfg(unix)]
#[test]
fn a_state_file_that_cannot_be_set_aside_is_left_untouched_and_unnamed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    std::fs::write(&path, "{\"merges\": []}").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    // A read-only folder: no rename, no new file; the file itself cannot be read to copy.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let unreadable = std::fs::read(&path).is_err();
    let store = iii_cloud::store::Store::open(dir.path());
    let reset = store.read(|s| s.reset.clone());
    store.update(|s| s.merges.clear());
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    if !unreadable {
        return; // root reads anything
    }
    assert_eq!(reset.unwrap().file, "", "no file is named");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"merges\": []}");
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "nothing was written beside it"
    );
}

#[test]
fn a_state_file_set_aside_whose_new_write_fails_is_put_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    std::fs::write(&path, "{ not json, merges: [").unwrap();
    // A folder where the write's temp file goes stands in for a full disk: the rename aside works, the write does not.
    std::fs::create_dir(dir.path().join("state.json.tmp")).unwrap();
    let store = iii_cloud::store::Store::open(dir.path());
    store.update(|s| s.merges.clear());
    let reset = store.read(|s| s.reset.clone()).unwrap();
    assert_eq!(
        reset.file, "",
        "no file is named: the original is back in place"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{ not json, merges: ["
    );
    // The next start finds it again, so the person still hears of it.
    std::fs::remove_dir(dir.path().join("state.json.tmp")).unwrap();
    let again = iii_cloud::store::Store::open(dir.path());
    assert!(again.read(|s| s.reset.is_some()));
}

#[test]
fn a_state_file_that_does_not_parse_is_kept_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("state.json"), "{ not json, merges: [").unwrap();
    let store = iii_cloud::store::Store::open(dir.path());
    assert!(store.read(|s| s.merges.is_empty()));
    // Kept whole under a dated name (never overwritten), and the reset is recorded in the new state.
    let reset = store.read(|s| s.reset.clone()).unwrap();
    assert!(reset.file.contains("state.json.bad-"));
    assert_eq!(
        std::fs::read_to_string(&reset.file).unwrap(),
        "{ not json, merges: ["
    );
    // Nothing was written over it: the original name now holds the new state, not the old bytes.
    assert!(
        !std::fs::read_to_string(dir.path().join("state.json"))
            .unwrap()
            .contains("not json")
    );
    assert_eq!(reset.sections, vec!["everything"]);
    assert!(!iii_cloud::watch::is_terminal("replaced"));
    assert!(
        iii_cloud::watch::is_terminal("ready")
            && iii_cloud::watch::is_terminal("failed")
            && iii_cloud::watch::is_terminal("canceled")
    );
}

#[test]
fn problems_of_one_code_without_a_file_have_their_own_ids() {
    let ws = tempfile::tempdir().unwrap();
    let dir = ws.path();
    write(
        dir,
        "worker-compose.yaml",
        "containers:\n  api:\n    worker: path://./workers/api\n    environment:\n      A: ${ONE}\n      B: ${TWO}\n",
    );
    let manifest = Manifest::load(dir, None).unwrap();
    let settings = json!({});
    let problems = local_checks(&LocalInput {
        workspace: dir,
        manifest: Some(&manifest),
        filled: &[],
        unread: None,
        cloud_set: &[],
        settings: &settings,
        matrix: None,
        local_iii: None,
        plan_workers: None,
    });
    let unset: Vec<&Problem> = problems
        .iter()
        .filter(|p| p.code == "LOCAL_VARIABLE_UNSET")
        .collect();
    assert_eq!(unset.len(), 2);
    assert_ne!(unset[0].id, unset[1].id);
}

#[test]
fn a_secret_is_redacted_before_a_long_line_is_cut() {
    let secret = "s3cret-value-1234".to_string();
    let line = format!("{}{secret}", "x".repeat(395));
    let redacted = redact(&line, std::slice::from_ref(&secret));
    assert!(!redacted.contains("s3cret"));
    let cut_line: String = redacted.chars().take(400).collect();
    assert!(!cut_line.contains("s3cret-v"), "{cut_line}");
}

fn real_plan() -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/real-plan.json"
        ))
        .unwrap(),
    )
    .unwrap()
}

#[test]
fn a_real_plan_gives_readable_problems_with_a_fix_each() {
    // The registry repo's plan from production: three blocking issues, none with a cloud `fix`.
    let problems = plan_problems(&real_plan()["plan"]);
    assert_eq!(problems.len(), 3);
    let lock = &problems[0];
    assert_eq!(lock.code, "LOCK_MISSING");
    assert_eq!(lock.title, "iii cloud picked the worker versions");
    assert_eq!(
        lock.detail.as_deref(),
        Some(iii_cloud::problems::lock_detail("api/worker-compose-prod.lock").as_str())
    );
    assert!(
        lock.fix
            .as_deref()
            .unwrap()
            .contains("iii compose build -f api/worker-compose-prod.yaml"),
        "{:?}",
        lock.fix
    );
    assert_eq!(lock.owner, Owner::Person);
    let http = &problems[1];
    assert_eq!(http.code, "MISSING_WORKER_DIRECTORY");
    assert_eq!(http.cloud_code.as_deref(), Some("INVALID_COMPOSE_FILE"));
    assert_eq!(http.title, "A worker directory is missing");
    assert_eq!(
        http.detail.as_deref(),
        Some(
            "container 'http': worker directory api/workers/http does not exist (at containers.http.worker)"
        )
    );
    assert_eq!(
        http.fix.as_deref(),
        Some(
            "Point containers.http.worker at an existing directory, or add api/workers/http; paths are relative to api/."
        )
    );
    assert_eq!(
        http.owner,
        Owner::Agent,
        "fix_in_repo is the agent's, as the cloud says"
    );
    assert_eq!(
        (http.file.as_deref(), http.line),
        (Some("api/worker-compose-prod.yaml"), Some(21))
    );
    assert!(
        http.excerpt
            .as_ref()
            .unwrap()
            .lines
            .iter()
            .any(|l| l.contains("path://./workers/http"))
    );
    assert_ne!(problems[1].id, problems[2].id);
    for p in &problems {
        assert!(
            p.fix.as_deref().is_some_and(|f| !f.is_empty()),
            "{} has no fix",
            p.code
        );
        assert!(p.title != p.code && p.title.contains(' '), "{}", p.title);
        assert!(
            !p.detail.as_deref().unwrap_or("").contains(" · "),
            "{:?}",
            p.detail
        );
    }
}

/// A `|` inside a cell splits the row: the worker read only the text after the last one as the fix.
#[test]
fn no_table_row_of_the_codes_has_a_pipe_inside_a_cell() {
    let text = include_str!("../skills/plan-codes.md");
    for line in text.lines().filter(|l| l.starts_with("| `")) {
        let cells = line.trim().trim_matches('|').split('|').count();
        assert!(cells == 3 || cells == 5, "{cells} cells: {line}");
    }
    let fix = iii_cloud::problems::fix_for("LITERAL_CREDENTIAL", false).unwrap();
    assert!(
        fix.starts_with("Edit the file at the issue's line"),
        "{fix}"
    );
    assert!(
        fix.contains("Never put the value in a call's input"),
        "{fix}"
    );
}

#[test]
fn every_code_the_worker_can_emit_has_a_title_and_a_one_line_fix() {
    let known = iii_cloud::problems::known_codes();
    assert!(
        known.len() >= 60,
        "the skill's tables were not parsed: {}",
        known.len()
    );
    for (code, fix) in &known {
        assert!(
            !fix.trim().is_empty(),
            "{code} has an empty fix in skills/plan-codes.md"
        );
        let title = iii_cloud::problems::title_for(code);
        assert!(
            title != *code && title.contains(' ') && !title.contains('_'),
            "{code}: {title}"
        );
    }
    // The checks here, and the codes the worker adds, are all in the tables.
    for code in [
        "LOCAL_ENGINE_VERSION",
        "SDK_TOO_OLD",
        "RUNTIME_LOCK_MISSING",
        "RELEASE_IN_CI",
        "HEALTHCHECK_MISSING",
        "LOCAL_VARIABLE_UNSET",
        "BASE_NOT_IN_HISTORY",
        "UNCOMMITTED_CHANGES",
    ] {
        assert!(
            iii_cloud::problems::fix_for(code, true).is_some_and(|f| !f.is_empty()),
            "{code}"
        );
    }
    // And every problem a check here makes carries one.
    let ws = tempfile::tempdir().unwrap();
    write(
        ws.path(),
        "worker-compose.yaml",
        "containers:\n  api:\n    worker: path://./workers/api\n    environment:\n      A: ${ONE}\n",
    );
    let manifest = Manifest::load(ws.path(), None).unwrap();
    let matrix = json!({"engine": "0.27.0", "minimum_sdk": "0.26"});
    let settings = json!({});
    let problems = local_checks(&LocalInput {
        workspace: ws.path(),
        manifest: Some(&manifest),
        filled: &[],
        unread: None,
        cloud_set: &[],
        settings: &settings,
        matrix: Some(&matrix),
        local_iii: Some("0.26.0"),
        plan_workers: None,
    });
    assert!(problems.len() >= 3);
    assert!(
        problems
            .iter()
            .all(|p| p.fix.as_deref().is_some_and(|f| !f.is_empty())),
        "{problems:?}"
    );
}

// ----------------------------------------------------- the database is the cloud's

fn local(dir: &Path, compose: &str, env: Option<&str>) -> Vec<Problem> {
    write(dir, "worker-compose.yaml", compose);
    if let Some(env) = env {
        write(dir, ".env", env);
    }
    let manifest = Manifest::load(dir, None).unwrap();
    let settings = json!({});
    local_checks(&LocalInput {
        workspace: dir,
        manifest: Some(&manifest),
        filled: &[],
        unread: None,
        cloud_set: &[],
        settings: &settings,
        matrix: None,
        local_iii: None,
        plan_workers: None,
    })
}

#[test]
fn database_shaped_names() {
    for yes in [
        "DATABASE_URL",
        "APP_DATABASE_URL",
        "DB_URL",
        "POSTGRES_URL",
        "POSTGRES_PRISMA_URL",
        "PGURL",
        "DATABASE_DIRECT_URL",
        "database_url",
    ] {
        assert!(database_shaped(yes), "{yes}");
    }
    for no in [
        "SESSION_SECRET",
        "API_URL",
        "REDIS_URL",
        "DATABASE_NAME",
        "TOKEN",
    ] {
        assert!(!database_shaped(no), "{no}");
    }
}

#[test]
fn a_database_url_with_an_empty_default_is_not_managed_either() {
    let ws = tempfile::tempdir().unwrap();
    let problems = local(
        ws.path(),
        "containers:\n  api:\n    worker: path://./workers/api\n    environment:\n      DATABASE_URL: ${DATABASE_URL:-}\n      DB_URL: ${DB_URL:-postgres://localhost/app}\n",
        None,
    );
    let db: Vec<&str> = problems
        .iter()
        .filter(|p| p.code == "DATABASE_NOT_MANAGED")
        .map(|p| p.title.as_str())
        .collect();
    assert_eq!(
        db,
        vec!["DATABASE_URL is not a managed database"],
        "a real default is a value, an empty one is not"
    );
    assert!(problems.iter().all(|p| p.code != "LOCAL_VARIABLE_UNSET"));
}

#[test]
fn a_database_url_read_from_the_environment_is_for_the_agent_not_a_person_to_provide() {
    // The registry's case: `DATABASE_URL: ${DATABASE_URL}` and no database worker.
    let ws = tempfile::tempdir().unwrap();
    let problems = local(
        ws.path(),
        "containers:\n  api:\n    worker: path://./workers/api\n    environment:\n      DATABASE_URL: ${DATABASE_URL}\n      TOKEN: ${TOKEN}\n",
        None,
    );
    let db = problems
        .iter()
        .find(|p| p.code == "DATABASE_NOT_MANAGED")
        .expect("flagged");
    assert_eq!((db.owner, db.severity), (Owner::Agent, Severity::Block));
    assert_eq!(
        db.detail.as_deref(),
        Some("api reads DATABASE_URL from the environment; iii cloud can create this database.")
    );
    let fix = db.fix.as_deref().unwrap();
    assert!(
        fix.contains("package://database")
            && fix.contains("worker-compose.yaml")
            && fix.contains("DATABASE_URL: ${DATABASE_PRIMARY_URL}")
            && fix.contains("on api")
            && fix.contains("pgvector"),
        "{fix}"
    );
    assert!(
        !problems
            .iter()
            .any(|p| p.code == "LOCAL_VARIABLE_UNSET" && p.title.contains("DATABASE_URL")),
        "never the person's"
    );
    assert!(
        problems
            .iter()
            .any(|p| p.code == "LOCAL_VARIABLE_UNSET" && p.title.contains("TOKEN")),
        "a real variable still is"
    );
    // A value in the local .env does not make it managed.
    let problems = local(
        ws.path(),
        "containers:\n  api:\n    worker: path://./workers/api\n    environment:\n      DATABASE_URL: ${DATABASE_URL}\n",
        Some("DATABASE_URL=postgres://x\n"),
    );
    assert!(problems.iter().any(|p| p.code == "DATABASE_NOT_MANAGED"));
}

#[test]
fn a_binding_from_a_declared_database_worker_is_fine_and_another_name_gets_the_binding_in_its_fix()
{
    let ws = tempfile::tempdir().unwrap();
    let ok = "containers:\n  database:\n    worker: package://database\n    version: latest\n  api:\n    worker: path://./workers/api\n    environment:\n      DATABASE_URL: ${DATABASE_PRIMARY_URL}\n";
    assert!(
        local(ws.path(), ok, None)
            .iter()
            .all(|p| p.code != "DATABASE_NOT_MANAGED" && p.code != "LOCAL_VARIABLE_UNSET")
    );
    let wrong = ok.replace("${DATABASE_PRIMARY_URL}", "${DATABASE_URL}");
    let problems = local(ws.path(), &wrong, None);
    let db = problems
        .iter()
        .find(|p| p.code == "DATABASE_NOT_MANAGED")
        .unwrap();
    assert!(
        db.fix
            .as_deref()
            .unwrap()
            .contains("${DATABASE_PRIMARY_URL}")
            && db.fix.as_deref().unwrap().contains("already declared")
    );
}

#[test]
fn only_package_http_is_the_http_worker_and_a_path_one_named_http_is_a_problem() {
    let ws = tempfile::tempdir().unwrap();
    let dir = ws.path();
    write(
        dir,
        "worker-compose.yaml",
        "containers:\n  http:\n    worker: path://./workers/http\n  front:\n    worker: path://./workers/front\n  api:\n    worker: path://./workers/api\n  pkg:\n    worker: package://http\n",
    );
    write(
        dir,
        "workers/front/iii.worker.yaml",
        "name: http\nlanguage: rust\n",
    );
    write(
        dir,
        "workers/api/iii.worker.yaml",
        "name: api\nlanguage: rust\n",
    );
    let manifest = Manifest::load(dir, None).unwrap();
    assert_eq!(manifest.http_containers(), vec!["pkg"], "the cloud's rule");
    let mut fake = manifest.fake_http_containers();
    fake.sort();
    assert_eq!(fake, vec!["front", "http"]);
    let problems = iii_cloud::local::local_checks(&iii_cloud::local::LocalInput {
        workspace: dir,
        manifest: Some(&manifest),
        filled: &[],
        unread: None,
        cloud_set: &[],
        settings: &json!({}),
        matrix: None,
        local_iii: None,
        plan_workers: None,
    });
    let p: Vec<_> = problems
        .iter()
        .filter(|p| p.code == "HTTP_WORKER_NOT_PACKAGE")
        .collect();
    assert_eq!(p.len(), 2);
    assert_eq!(p[0].owner, Owner::Agent);
    assert!(p[0].detail.as_deref().unwrap().contains("package://http"));
    // The run copy moves only the package to its own port; path workers are plain code.
    let mut next = 60_000;
    let mut alloc = || {
        next += 1;
        next
    };
    let ports: Vec<(String, u16)> = manifest
        .http_containers()
        .iter()
        .map(|n| (n.clone(), alloc()))
        .collect();
    let copy = rewrite_run_copy(&manifest.yaml, 41_000, &ports, &[], &mut alloc).unwrap();
    assert_eq!(
        copy["containers"]["pkg"]["config_override"]["host"],
        "127.0.0.1"
    );
    assert!(copy["containers"]["http"]["config_override"].is_null());
    assert!(copy["containers"]["front"]["config_override"].is_null());
}

#[test]
fn every_variable_reference_is_found_with_its_default() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "worker-compose.yaml",
        "containers:\n  api:\n    environment:\n      a: ${PLAIN}\n      b: ${EMPTY:-}\n      c: ${EMPTY2-}\n      d: ${WITH:-x}\n      e: ${PLAIN}\n      f: ${1BAD}\n      g: ${A.B}\n      h: ${COLON:}\n",
    );
    let manifest = Manifest::load(dir.path(), None).unwrap();
    let (uses, unsupported) = manifest.variable_uses();
    let found: Vec<(&str, Option<&str>)> = uses
        .iter()
        .map(|u| (u.name.as_str(), u.default.as_deref()))
        .collect();
    assert_eq!(
        found,
        vec![
            ("PLAIN", None),
            ("EMPTY", Some("")),
            ("WITH", Some("x")),
            ("PLAIN", None),
        ],
        "`${{A-}}` and `${{A:}}` outside config_override are text to iii cloud"
    );
    assert_eq!(
        unsupported
            .iter()
            .map(|u| u.written.as_str())
            .collect::<Vec<_>>(),
        vec!["${EMPTY2-}"]
    );
}

#[test]
fn the_config_the_runs_compose_wrote_is_removed_and_what_was_there_stays() {
    let ws = tempfile::tempdir().unwrap();
    let config = ws.path().join("api/config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("http.yaml"), "tracked").unwrap();
    let before = file_names(&config);
    for new in [
        "iii-cloud-run-database.yaml",
        "iii-cloud-run-secrets.yaml",
        "iii-cloud-run-state.yaml",
        "iii-stream.yaml",
    ] {
        std::fs::write(config.join(new), "written by the run").unwrap();
    }
    std::fs::write(config.join("notes.txt"), "not yaml: left alone").unwrap();
    remove_new_files(&config, &before);
    let mut left = file_names(&config);
    left.sort();
    assert_eq!(left, vec!["http.yaml", "notes.txt"]);
    // A config dir the run made itself goes too, once empty.
    let fresh = ws.path().join("web/config");
    std::fs::create_dir_all(&fresh).unwrap();
    std::fs::write(fresh.join("iii-stream.yaml"), "x").unwrap();
    remove_new_files(&fresh, &[]);
    assert!(!fresh.exists());
}

#[test]
fn a_failed_command_that_printed_no_error_is_silent() {
    use iii_cloud::watch::{failure_source, failure_title, silent_exit};
    let lines = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // drizzle-kit's case: the command ran, the tool printed nothing, the shell says the exit status.
    assert_eq!(
        silent_exit(&lines(&[
            "> api@ db:migrate",
            "> drizzle-kit migrate",
            "ELIFECYCLE  Command exited 1"
        ])),
        Some(1)
    );
    assert_eq!(
        silent_exit(&lines(&[
            "running migrations",
            "process exited with code 2"
        ])),
        Some(2)
    );
    // An error text anywhere means it did say why.
    assert_eq!(
        silent_exit(&lines(&[
            "error: permission denied for schema public",
            "exit status 1"
        ])),
        None
    );
    assert_eq!(
        silent_exit(&lines(&["Cannot find package 'express'", "exited 1"])),
        None
    );
    // No exit status, nothing to say.
    assert_eq!(silent_exit(&lines(&["all good"])), None);
    assert_eq!(silent_exit(&[]), None);
    // Titles and sources per code.
    assert_eq!(
        failure_title("RELEASE_FAILED", Some("pnpm --filter api db:migrate")),
        "The release command failed: `pnpm --filter api db:migrate`"
    );
    assert_eq!(
        failure_title("RELEASE_FAILED", None),
        "The release command failed"
    );
    assert_eq!(failure_title("BUILD_FAILED", None), "The build failed");
    assert_eq!(failure_source("RELEASE_FAILED", "workers"), Some("release"));
    assert_eq!(failure_source("BUILD_FAILED", "build"), Some("build"));
    assert_eq!(
        failure_source("WORKERS_NOT_READY", "workers"),
        Some("worker")
    );
    assert_eq!(failure_source("X", "validation"), None);
}

#[test]
fn diagnostic_lines_keep_each_workers_early_cause_in_the_same_budget() {
    use iii_cloud::error::diagnostic_lines;
    let mut lines: Vec<(Option<String>, String)> = (1..=391)
        .map(|n| (Some(format!("worker-{}", n % 24)), format!("line {n}")))
        .collect();
    lines[54] = (
        Some("auth".into()),
        "[auth] SQLSTATE 42P01: relation accounts does not exist".into(),
    );
    lines[205] = (
        Some("web".into()),
        "[web] RuntimeError: EXAMPLE_SESSION_SECRET must contain at least 32 characters".into(),
    );
    let selected = diagnostic_lines(&lines, 40);
    assert_eq!(selected.len(), 40);
    assert!(
        selected[0].contains("EXAMPLE_SESSION_SECRET"),
        "{selected:?}"
    );
    assert!(selected[1].contains("42P01"), "{selected:?}");
    assert_eq!(selected.last().map(String::as_str), Some("line 1"));
}

#[test]
fn passwords_in_urls_are_hidden() {
    use iii_cloud::run::redact_urls;
    assert_eq!(
        redact_urls("connect postgres://app_login:s3cr3tpw@127.0.0.1:5432/app failed"),
        "connect postgres://app_login:[redacted]@127.0.0.1:5432/app failed"
    );
    assert_eq!(
        redact_urls("see https://example.test/a/b and http://u@host/x"),
        "see https://example.test/a/b and http://u@host/x"
    );
    assert_eq!(
        redact_urls("a postgresql://u:p@h/db b postgres://x:y@z/d"),
        "a postgresql://u:[redacted]@h/db b postgres://x:[redacted]@z/d"
    );
}

#[test]
fn the_web_container_fix_says_where_the_setting_lives() {
    let plan = |source: &str, role: &str| {
        json!({"settings": {"web": {"serve": "container", "container": "http", "container_source": source}},
        "issues": [{"code": "WEB_CONTAINER_NOT_SERVABLE", "severity": "block", "context": {"container": "http", "role": role}}]})
    };
    let fix = |p: Value| iii_cloud::check::plan_problems(&p)[0].fix.clone().unwrap();
    // Stored in the environment (console or an earlier manifest): change it there.
    let stored = fix(plan("console", "code"));
    assert!(stored.contains("Change Web in the environment's settings"));
    assert!(stored.contains("does not clear it") && !stored.contains("package already serves"));
    // From the file: the file is the place.
    assert!(fix(plan("file", "code")).contains("Remove `cloud.web` from the compose file"));
    // The http package: say it already serves the routes.
    assert!(
        fix(plan("console", "http"))
            .contains("The http package already serves your routes: set Web to none.")
    );
}

#[test]
fn a_value_problem_about_a_database_url_is_the_agents_with_the_binding_fix() {
    let plan = json!({"issues": [
        {"code": "EMPTY_DEFAULT_VARIABLE", "severity": "warn", "kind": "resolve_here", "context": {"variable": "DATABASE_URL"}, "message": "DATABASE_URL defaults to empty."},
        {"code": "SECRET_MISSING", "severity": "block", "kind": "resolve_here", "message": "POSTGRES_URL has no value."},
        {"code": "SECRET_MISSING", "severity": "block", "kind": "resolve_here", "context": {"variable": "SESSION_SECRET"}, "message": "SESSION_SECRET has no value."}
    ]});
    let problems = iii_cloud::check::plan_problems(&plan);
    let owners: Vec<(&str, Owner)> = problems
        .iter()
        .map(|p| (p.code.as_str(), p.owner))
        .collect();
    assert_eq!(
        owners,
        vec![
            ("EMPTY_DEFAULT_VARIABLE", Owner::Agent),
            ("SECRET_MISSING", Owner::Agent),
            ("SECRET_MISSING", Owner::Person),
        ]
    );
    assert_eq!(
        problems[0].fix.as_deref(),
        Some(
            "Point DATABASE_URL at the managed database's binding (`${DATABASE_<ALIAS>_URL}`) in the app file; iii cloud makes the database."
        )
    );
    assert!(
        problems[1]
            .fix
            .as_deref()
            .unwrap()
            .starts_with("Point POSTGRES_URL at")
    );
    assert!(
        !problems[2]
            .fix
            .as_deref()
            .unwrap_or("")
            .contains("managed database")
    );
    assert_eq!(problems[2].variable.as_deref(), Some("SESSION_SECRET"));
    // Here, a database URL is never LOCAL_VARIABLE_UNSET: DATABASE_NOT_MANAGED, the agent's, takes it.
    let ws = tempfile::tempdir().unwrap();
    let here = local(
        ws.path(),
        "containers:\n  api:\n    worker: path://./workers/api\n    environment:\n      DATABASE_URL: ${DATABASE_URL}\n",
        None,
    );
    assert!(here.iter().all(|p| p.code != "LOCAL_VARIABLE_UNSET"));
    assert!(
        here.iter()
            .any(|p| p.code == "DATABASE_NOT_MANAGED" && p.owner == Owner::Agent)
    );
}

#[test]
fn a_skipped_name_turns_an_empty_default_to_info_and_keeps_a_missing_secret_blocking() {
    let answer = json!({"can_deploy": false, "plan": {"issues": [
        {"code": "EMPTY_DEFAULT_VARIABLE", "severity": "warn", "kind": "resolve_here", "context": {"variable": "OPT"}, "message": "OPT defaults to empty."},
        {"code": "SECRET_MISSING", "severity": "block", "kind": "resolve_here", "context": {"variable": "TOKEN"}, "message": "TOKEN has no value."},
        {"code": "EMPTY_DEFAULT_VARIABLE", "severity": "warn", "kind": "resolve_here", "context": {"variable": "OTHER"}, "message": "OTHER defaults to empty."}
    ]}});
    let (mut part, mut problems) = iii_cloud::check::plan_part(&answer);
    assert_eq!(part.warnings, 2);
    let skipped = ["OPT", "TOKEN"].map(String::from).into_iter().collect();
    iii_cloud::check::mark_skipped(
        &answer,
        &mut part,
        &mut problems,
        &skipped,
        &Default::default(),
    );
    let got: Vec<(&str, Severity, bool)> = problems
        .iter()
        .map(|p| (p.code.as_str(), p.severity, p.skipped))
        .collect();
    assert_eq!(
        got,
        vec![
            ("EMPTY_DEFAULT_VARIABLE", Severity::Info, true),
            ("SECRET_MISSING", Severity::Block, true),
            ("EMPTY_DEFAULT_VARIABLE", Severity::Warn, false),
        ]
    );
    assert_eq!(part.warnings, 1, "a skipped one never counts");
    assert_eq!(part.blocking, 1, "iii cloud still blocks");
    assert_eq!(
        problems[1].detail.as_deref(),
        Some("iii cloud needs a value to deploy, even an empty one.")
    );
    let wire = serde_json::to_value(&problems[2]).unwrap();
    assert!(wire.get("skipped").is_none(), "absent when false");
}

#[test]
fn a_running_deploy_is_never_pruned_by_newer_ones() {
    let deploy = |id: &str, status: &str, at: &str| {
        iii_cloud::watch::to_deploy(
            "http://cloud.test",
            (None, None, "production"),
            &json!({"id": id, "number": 1, "environment_id": "e", "type": "push", "status": status, "commit": {"sha": "abc"}, "stages": [], "created_at": at}),
            None,
            false,
        )
        .unwrap()
    };
    let mut s = iii_cloud::store::State::default();
    s.put_deploy(deploy("old-running", "in_progress", "2026-01-01T00:00:00Z"));
    s.put_deploy(deploy("old-ready", "ready", "2026-01-01T00:00:01Z"));
    for i in 0..25 {
        s.put_deploy(deploy(
            &format!("new-{i:02}"),
            "ready",
            &format!("2026-11-01T00:00:{i:02}Z"),
        ));
    }
    assert!(s.deploys.iter().any(|d| d.id == "old-running"));
    assert!(s.deploys.iter().all(|d| d.id != "old-ready"));
    assert_eq!(s.deploys.len(), 21);
}

// ------------------------------------------------------------ how an environment deploys

/// The cases `ui/src/__tests__/logic.test.tsx` reads too: one rule, two languages.
#[test]
fn an_environment_deploys_by_pull_request_only_in_production() {
    use iii_cloud::project::{Way, deploy_way};
    let cases: Vec<Value> = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/deploy-way.json"
        ))
        .unwrap(),
    )
    .unwrap();
    assert!(cases.len() >= 11);
    for c in cases {
        let e = &c["env"];
        let env = EnvironmentInfo {
            id: "e".into(),
            name: e["name"].as_str().unwrap().into(),
            production: e["production"].as_bool().unwrap(),
            branch: e["branch"].as_str().unwrap().into(),
            manifest: None,
            url: None,
        };
        let others: Vec<String> = c["others"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o.as_str().unwrap().to_string())
            .collect();
        let want = match c["way"].as_str().unwrap() {
            "pull_request" => Way::PullRequest,
            _ => Way::Assisted {
                own: c["own"].as_str().map(str::to_owned),
                taken: c["taken"].as_bool().unwrap(),
            },
        };
        assert_eq!(
            deploy_way(c["default"].as_str(), &env, &others),
            want,
            "{}",
            c["case"]
        );
    }
}

#[test]
fn an_environment_whose_production_flag_cannot_be_read_counts_as_production() {
    let read = |v: Value| iii_cloud::project::env_info(&v).unwrap().production;
    assert!(read(json!({"id": "e", "name": "n", "branch": "b"})));
    assert!(read(
        json!({"id": "e", "name": "n", "branch": "b", "production": "yes"})
    ));
    assert!(!read(
        json!({"id": "e", "name": "n", "branch": "b", "production": false})
    ));
}

#[test]
fn an_empty_default_the_cloud_has_a_value_for_needs_one_here() {
    let ws = tempfile::tempdir().unwrap();
    let dir = ws.path();
    write(
        dir,
        "worker-compose.yaml",
        "containers:\n  api:\n    worker: package://http\n    environment:\n      FLAG: ${FLAG:-}\n      PORT: ${PORT:-80}\n",
    );
    let manifest = Manifest::load(dir, None).unwrap();
    let unset = |filled: &[String], cloud_set: &[String]| {
        iii_cloud::local::local_checks(&iii_cloud::local::LocalInput {
            workspace: dir,
            manifest: Some(&manifest),
            filled,
            unread: None,
            cloud_set,
            settings: &json!({}),
            matrix: None,
            local_iii: None,
            plan_workers: None,
        })
        .into_iter()
        .filter(|p| p.code == "LOCAL_VARIABLE_UNSET")
        .map(|p| (p.title, p.detail.unwrap_or_default()))
        .collect::<Vec<_>>()
    };
    let both = ["FLAG".to_string(), "PORT".to_string()];
    let said = unset(&[], &both);
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].0, "FLAG has no value here");
    assert_eq!(
        said[0].1,
        "iii cloud has a value for it, so the run here needs one too: add it to an env file of your folder, or skip it to run it empty."
    );
    assert!(
        unset(&["FLAG".into()], &both).is_empty(),
        "filled or skipped"
    );
    assert!(
        unset(&[], &[]).is_empty(),
        "the cloud lacks it: empty, as the cloud will"
    );
}

#[test]
fn a_command_the_runtimes_image_does_not_have_is_found_in_the_run_and_release_commands() {
    let found = |runtime: &str, run: &str, release: Option<&str>| {
        let ws = tempfile::tempdir().unwrap();
        let rel = release
            .map(|c| format!("  release:\n    worker: api\n    command: {c}\n"))
            .unwrap_or_default();
        let compose = format!(
            "containers:\n  api:\n    worker: path://./workers/api\n    scripts:\n      run: {run}\n  http:\n    worker: package://http\ncloud:\n  runtimes:\n    api: {runtime}\n{rel}"
        );
        write(ws.path(), "bun.lock", "");
        write(ws.path(), "package-lock.json", "{}");
        write(
            ws.path(),
            "workers/api/iii.worker.yaml",
            "language: typescript\n",
        );
        local(ws.path(), &compose, None)
            .into_iter()
            .filter(|p| p.code == "RUN_COMMAND_NOT_IN_IMAGE")
            .map(|p| p.title)
            .collect::<Vec<_>>()
    };
    // The real case.
    let p = found("node@24", "bun run dist/index-production.js", None);
    assert_eq!(p, vec!["api runs with bun, but its runtime is node"]);
    assert_eq!(found("node@24", "FOO=1 exec bun x", None).len(), 1);
    assert_eq!(
        found("node@24", "pnpm build && bunx y", None),
        vec!["api runs with bunx, but its runtime is node"]
    );
    assert_eq!(
        found("node@24", "node a.js | tee log; bun b", None).len(),
        1
    );
    // The release command tied to the worker.
    assert_eq!(found("node@24", "node x", Some("bun migrate")).len(), 1);
    // What is fine, or not known, raises nothing.
    assert!(found("node@24", "node x", None).is_empty());
    assert!(found("bun@1", "bun x", None).is_empty());
    assert!(found("mystery@1", "bun x", None).is_empty());
    assert!(found("node@24", "echo bun is nice", None).is_empty());
    // An unpushed commit (no plan) of a bun project with no `cloud.runtimes`: the guess from the
    // folder's language is not the cloud's runtime, so nothing is raised.
    let ws = tempfile::tempdir().unwrap();
    write(
        ws.path(),
        "workers/api/iii.worker.yaml",
        "language: typescript\n",
    );
    write(ws.path(), "package-lock.json", "{}");
    let compose = "containers:\n  api:\n    worker: path://./workers/api\n    scripts:\n      run: bun run dist/index.js\n";
    assert!(
        local(ws.path(), compose, None)
            .iter()
            .all(|p| p.code != "RUN_COMMAND_NOT_IN_IMAGE")
    );
}

#[test]
fn a_command_that_prints_the_environment_is_a_problem() {
    use iii_cloud::local::prints_environment;
    for yes in [
        "env",
        "printenv",
        "printenv DATABASE_URL",
        "set",
        "export -p",
        "pnpm build && env",
        "FOO=1 exec printenv | sort",
        "env > /tmp/env.txt",
        "env >/tmp/x",
        "env >> /tmp/x 2>&1",
        "printenv &>/tmp/x",
        "export",
        "pnpm build\nenv\npnpm start",
        "cat <<< \"$X\" > f\nenv",
        "echo $((1<<2))\nprintenv",
    ] {
        assert!(prints_environment(yes).is_some(), "{yes}");
    }
    for no in [
        "env FOO=1 node x.js",
        "node env.js",
        "set -e",
        "export FOO=1",
        "pnpm env use",
        "echo env",
        "pnpm build 2>&1 | tee log",
        "node a.js > out.txt",
        "export FOO=1\nnode x",
        "cat <<'SH' > run.sh\nenv\nset\nSH\nnode x",
        "cat <<-EOF\nprintenv\nEOF",
    ] {
        assert!(prints_environment(no).is_none(), "{no}");
    }
    // In the compose file: a run script, the release command tied to a worker, the build command.
    let ws = tempfile::tempdir().unwrap();
    write(ws.path(), "package-lock.json", "{}");
    write(
        ws.path(),
        "workers/api/iii.worker.yaml",
        "language: typescript\n",
    );
    let compose = "containers:\n  api:\n    worker: path://./workers/api\n    scripts:\n      run: printenv\ncloud:\n  build:\n    command: env\n  release:\n    worker: api\n    command: set\n";
    let titles: Vec<String> = local(ws.path(), compose, None)
        .into_iter()
        .filter(|p| p.code == "COMMAND_PRINTS_ENVIRONMENT")
        .map(|p| p.title)
        .collect();
    assert_eq!(titles.len(), 3, "{titles:?}");
}

#[test]
fn no_skill_or_agent_file_tells_the_agent_to_stage_everything() {
    for file in [
        "skills/SKILL.md",
        "skills/onboarding.md",
        "agents/cloud-ready.md",
    ] {
        let text =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        for line in text.lines() {
            // The sentence that forbids it is the only place that names these forms.
            if line.contains("never `git add -A`") {
                continue;
            }
            assert!(
                !line.contains("git add -A")
                    && !line.contains("git add .")
                    && !line.contains("commit -a"),
                "{file}: {line}"
            );
        }
    }
}

/// The agent repeats the name it reads here, and the person looks for that button (D-220): no button of the
/// page has the commit in its name.
#[test]
fn the_skills_name_the_deploy_button_as_the_page_does() {
    for file in [
        "skills/SKILL.md",
        "skills/onboarding.md",
        "agents/cloud-ready.md",
        "README.md",
    ] {
        let text =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        assert!(!text.contains("\"Deploy <"), "{file}");
        assert!(text.contains("\"Deploy\""), "{file}");
    }
}

#[test]
fn the_stream_worker_moves_even_without_a_port_in_the_file() {
    let mut next = 50_000;
    let mut alloc = || {
        next += 1;
        next
    };
    let yaml: Value = serde_yaml_ng::from_str("containers: {}\n").unwrap();
    let copy = rewrite_run_copy(&yaml, 41_000, &[], &[], &mut alloc).unwrap();
    {
        let name = "iii-stream";
        let port = copy["engine"]["workers"][name]["port"].as_u64().unwrap();
        assert!(
            port > 50_000 && !FORBIDDEN_PORTS.contains(&(port as u16)),
            "{name} {port}"
        );
        assert_eq!(copy["engine"]["workers"][name]["host"], "127.0.0.1");
    }
    // iii-http-functions takes no host or port (the engine refuses them): never added.
    assert!(
        copy["engine"]["workers"]
            .get("iii-http-functions")
            .is_none()
    );
}

/// An official package is one by its bare name or by the official registry's host,
/// as the cloud reads it; another registry's package of the same name is not.
#[test]
fn an_official_package_is_known_with_or_without_the_registry_host() {
    let c = |w: &str| json!({ "worker": w });
    for w in [
        "package://ade",
        "package://ade@1.10.0",
        "package://api.workers.iii.dev/ade",
        "package://api.workers.iii.dev/ade@1.10.0",
    ] {
        assert!(Manifest::is_package(&c(w), "ade"), "{w}");
    }
    for w in [
        "package://example.com/ade",
        "package://api.workers.iii.dev/ade-x",
        "path://./ade",
    ] {
        assert!(!Manifest::is_package(&c(w), "ade"), "{w}");
    }
}

/// The environment's console config reaches the run as iii cloud lays it: an applied
/// field set in the console, by its dotted key; never a default, a manifest or a draft-only
/// field; and the run keeps the console it starts on loopback.
#[test]
fn the_run_reads_the_environments_console_config() {
    let mut yaml: Value = serde_yaml_ng::from_str(
        "containers:\n  app:\n    worker: path://./app\n  ade:\n    worker: package://ade\n  database:\n    worker: package://api.workers.iii.dev/database\n",
    )
    .unwrap();
    let view = json!({"version": 2, "workers": [
        {"name": "app", "fields": [
            {"key": "database", "value": "primary", "source": "ui"},
            {"key": "sync.every", "value": 5, "source": "ui"},
            {"key": "cohort", "value": "Real Users", "source": "default"},
            {"key": "mode", "value": "fast", "source": "manifest"},
            {"key": "draft_only", "value": null, "source": "ui"},
            {"key": "api_key", "value": "${OPENAI_API_KEY}", "source": "ui"}
        ]},
        {"name": "database", "fields": [{"key": "databases.primary.url", "value": "postgres://prod/db", "source": "ui"}]},
        {"name": "ade", "fields": [{"key": "http_host", "value": "0.0.0.0", "source": "ui"}]},
        {"name": "gone", "fields": [{"key": "x", "value": 1, "source": "ui"}]}
    ]});
    apply_console(&mut yaml, &view);
    assert_eq!(
        yaml["containers"]["app"]["config_override"],
        json!({"database": "primary", "sync": {"every": 5}})
    );
    assert!(yaml["containers"].get("gone").is_none());
    // A resource worker keeps the run's own connections, never the environment's.
    assert!(
        yaml["containers"]["database"]
            .get("config_override")
            .is_none()
    );
    let copy = rewrite_run_copy(&yaml, 41_000, &[], &[], &mut || 50_001).unwrap();
    assert_eq!(
        copy["containers"]["ade"]["config_override"]["http_host"],
        "127.0.0.1"
    );
    // No view (iii cloud did not answer): the file as it is.
    let before = yaml.clone();
    apply_console(&mut yaml, &Value::Null);
    assert_eq!(yaml, before);
}

#[test]
fn a_value_problem_carries_its_variable_itself() {
    let problems = plan_problems(&plan_fixture()["plan"]);
    let secret = problems
        .iter()
        .find(|p| p.code == "SECRET_MISSING")
        .expect("the fixture has one");
    assert_eq!(secret.variable.as_deref(), Some("SESSION_SECRET"));
}

#[test]
fn a_literal_credential_never_leaves_in_the_excerpt_or_the_detail() {
    let plan = json!({"issues": [{
        "code": "LITERAL_CREDENTIAL", "kind": "fix_in_repo", "severity": "block",
        "message": "api has a credential written in the file: sk_live_abc123def456.",
        "location": {"file": "worker-compose.yaml", "line": 6},
        "excerpt": {"start_line": 5, "lines": ["    env:", "      API_KEY: \"sk_live_abc123def456\"", "      MODE: prod"]}
    }]});
    let problems = plan_problems(&plan);
    let all = serde_json::to_string(&problems).unwrap();
    assert!(!all.contains("sk_live_abc123def456"), "{all}");
    let p = &problems[0];
    assert_eq!(
        p.excerpt.as_ref().unwrap().lines[1],
        "      API_KEY: \"[redacted]\""
    );
    // The other lines stay as written: the agent finds the line by them.
    assert_eq!(p.excerpt.as_ref().unwrap().lines[2], "      MODE: prod");
    assert_eq!(p.line, Some(6));
}

/// The fix does not name an iii version that goes stale.
#[test]
fn the_lock_missing_fix_names_no_iii_version() {
    let issue = serde_json::json!({"location": {"file": "worker-compose.lock"}});
    let fix =
        iii_cloud::problems::plan_fix("LOCK_MISSING", &issue, &serde_json::json!({})).unwrap();
    assert!(
        fix.contains("worker-compose.yaml") && !fix.contains("0.27"),
        "{fix}"
    );
}

#[test]
fn a_lock_the_cloud_wrote_itself_is_a_warning_that_names_what_it_picked() {
    let detail = |resolved: Value| {
        let issue =
            json!({"code": "LOCK_MISSING", "message": "plain", "context": {"resolved": resolved}});
        iii_cloud::problems::plan_detail(&issue)
    };
    assert_eq!(
        detail(json!({"http": "iii-http@1.2.3"})).as_deref(),
        Some("iii cloud locked 1 package itself (http: iii-http@1.2.3). Commit a lock to pin it.")
    );
    assert_eq!(
        detail(json!({"http": "iii-http@1.2.3", "queue": "iii-queue@0.4.0"})).as_deref(),
        Some(
            "iii cloud locked 2 packages itself (http: iii-http@1.2.3, queue: iii-queue@0.4.0). Commit a lock to pin them."
        )
    );
    // Nothing to list: the generic detail.
    assert_eq!(detail(json!({})).as_deref(), Some("plain"));
    assert_eq!(
        detail(json!({"http": 3, "queue": null})).as_deref(),
        Some("plain")
    );
}

#[test]
fn a_refused_worker_version_shows_the_registrys_reason() {
    let issue = json!({"code": "WORKER_VERSION_REFUSED", "severity": "block", "kind": "fix_in_repo",
        "context": {"worker": "http", "package": "http", "reason": "container 'http': the registry does not have http@9.9.9", "needs_iii": null, "runs": "0.27.0"}});
    let detail = iii_cloud::problems::plan_detail(&issue).unwrap();
    assert!(
        detail.contains("the registry does not have http@9.9.9"),
        "{detail}"
    );
}

#[test]
fn a_name_iii_cloud_binds_for_a_managed_state_queue_or_storage_is_never_unset_here() {
    let ws = tempfile::tempdir().unwrap();
    let dir = ws.path();
    let api = "  api:\n    worker: path://./workers/api\n    environment:\n      S: ${STATE_URL}\n      Q: ${QUEUE_URL}\n      B: ${STORAGE_SCRATCH_BUCKET}\n      K: ${STORAGE_FILES_SECRET_ACCESS_KEY}\n      X: ${STORAGE_X}\n      T: ${TOKEN}\n";
    let unset = |compose: String| {
        write(dir, "worker-compose.yaml", &compose);
        let manifest = Manifest::load(dir, None).unwrap();
        let settings = json!({});
        local_checks(&LocalInput {
            workspace: dir,
            manifest: Some(&manifest),
            filled: &[],
            unread: None,
            cloud_set: &[],
            settings: &settings,
            matrix: None,
            local_iii: None,
            plan_workers: None,
        })
        .into_iter()
        .filter(|p| p.code == "LOCAL_VARIABLE_UNSET")
        .filter_map(|p| p.variable)
        .collect::<Vec<_>>()
    };
    // With the workers, iii cloud binds them at deploy: only the app's own names (and a
    // STORAGE_ name that is no bucket's value) are unset.
    let managed = "containers:\n  state:\n    worker: package://state\n  queue:\n    worker: package://api.workers.iii.dev/queue\n  files:\n    worker: package://storage\n";
    assert_eq!(unset(format!("{managed}{api}")), vec!["STORAGE_X", "TOKEN"]);
    // Without them, the same names are the app's own: unset like any other.
    assert_eq!(
        unset(format!("containers:\n{api}")),
        vec![
            "STATE_URL",
            "QUEUE_URL",
            "STORAGE_SCRATCH_BUCKET",
            "STORAGE_FILES_SECRET_ACCESS_KEY",
            "STORAGE_X",
            "TOKEN"
        ]
    );
}

#[test]
fn an_issue_with_no_message_shows_its_plain_context_fields() {
    let issue = json!({"code": "QUEUE_SEMANTICS_CHANGED",
        "context": {"queue": "release-control-deployments", "differs": ["max_retries", "redeliver_on_engine_restart"], "nested": {"a": 1}}});
    let detail = iii_cloud::problems::plan_detail(&issue).unwrap();
    assert_eq!(
        detail,
        "differs: max_retries, redeliver_on_engine_restart; queue: release-control-deployments"
    );
    // A message of its own still wins, and a bare issue still has no detail.
    let own = json!({"message": "Plain.", "context": {"queue": "q"}});
    assert_eq!(
        iii_cloud::problems::plan_detail(&own).as_deref(),
        Some("Plain.")
    );
    assert_eq!(
        iii_cloud::problems::plan_detail(&json!({"code": "X"})),
        None
    );
}

#[test]
fn a_database_url_the_person_gave_iii_cloud_is_an_ordinary_value_not_a_block() {
    // AD-01: DATABASE_URL set in iii cloud (or kept outside it with `external`) no longer blocks.
    let ws = tempfile::tempdir().unwrap();
    write(
        ws.path(),
        "worker-compose.yaml",
        "containers:\n  api:\n    worker: path://./workers/api\n    environment:\n      DATABASE_URL: ${DATABASE_URL}\n",
    );
    let manifest = Manifest::load(ws.path(), None).unwrap();
    let settings = json!({});
    let cloud_set = vec!["DATABASE_URL".to_string()];
    let problems = local_checks(&LocalInput {
        workspace: ws.path(),
        manifest: Some(&manifest),
        filled: &[],
        unread: None,
        cloud_set: &cloud_set,
        settings: &settings,
        matrix: None,
        local_iii: None,
        plan_workers: None,
    });
    assert!(problems.iter().all(|p| p.code != "DATABASE_NOT_MANAGED"));
    // The normal value rule applies: no value here is a value to set.
    let unset = problems
        .iter()
        .find(|p| p.code == "LOCAL_VARIABLE_UNSET")
        .expect("a value missing here becomes a value");
    assert_eq!(unset.owner, Owner::Person);
}

/// D-247: what the agent reads of a healthcheck shows one that passes, and what iii cloud refuses is known here.
#[test]
fn the_healthcheck_that_the_agent_reads_is_one_that_passes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("worker-compose.yaml");
    let of = |block: &str| {
        std::fs::write(&file, format!("containers: {{}}\ncloud:\n  {block}\n")).unwrap();
        Manifest::load(dir.path(), None).unwrap()
    };
    for code in ["HEALTHCHECK_MISSING", "INVALID_CLOUD_BLOCK"] {
        let fix = iii_cloud::problems::fix_for(code, true).unwrap();
        let mut shown = fix.split('`').filter(|s| s.starts_with("healthcheck: "));
        let app = of(shown.next().expect("it shows one"));
        let check = app.cloud_healthcheck().unwrap();
        assert_eq!(check.path, "/health");
        assert_eq!(check.timeout.as_deref(), Some("5s"));
        assert_eq!(app.healthcheck_wrong(), None);
    }
    for good in ["{path: /}", "{path: /up, timeout: 2m}"] {
        let app = of(&format!("healthcheck: {good}"));
        assert_eq!(app.healthcheck_wrong(), None, "{good}");
    }
    for bad in [
        "/health",
        "{timeout: 5s}",
        "{path: health}",
        "{path: /, timeout: 10}",
        "{path: /, timeout: '10'}",
        "{path: /, timeout: 0s}",
        "{path: /, timeout: 1h}",
    ] {
        let app = of(&format!("healthcheck: {bad}"));
        assert!(app.healthcheck_wrong().is_some(), "{bad}");
    }
    // iii cloud takes these as none set, and that has its own code.
    for none in ["web: {container: site}", "healthcheck:"] {
        assert_eq!(of(none).healthcheck_wrong(), None, "{none}");
    }
}
