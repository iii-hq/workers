//! Integration tests for the typed `functions::*::handle` async fns.

use std::sync::Arc;

use iii_sdk::IIIClient;
use serde_json::{Value, json};

use ide::config::ShellConfig;
use ide::functions;
use ide::functions::types::{ExecBgRequest, ExecRequest, KillRequest, StatusRequest};
use ide::jobs::{self, JobHandle, JobRecord, JobStatus, now_ms};

async fn seed(handle: JobHandle) -> String {
    match jobs::try_reserve_and_insert(handle, usize::MAX).await {
        // Drop the running-job gauge guard immediately: these test seeds have no
        // finalize task to decrement it later, so dropping here keeps the gauge
        // net-neutral (one increment, one decrement) rather than leaking a count.
        Ok((id, _guard)) => id,
        Err(_) => panic!("usize::MAX cap must always accept"),
    }
}

fn cfg_with_deny(deny: &[&str]) -> Arc<ShellConfig> {
    let mut c = ShellConfig {
        denylist_patterns: deny.iter().map(|s| s.to_string()).collect(),
        max_timeout_ms: 5000,
        default_timeout_ms: 1500,
        max_output_bytes: 4096,
        ..Default::default()
    };
    c.compile_denylist().unwrap();
    Arc::new(c)
}

fn fresh_iii() -> IIIClient {
    IIIClient::new("ws://stub-not-connected:0")
}

fn tmpdir(prefix: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("shell-fn-{}-{}", prefix, uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn typed<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).expect("test fixture must match the typed shape")
}

fn resp<T: serde::Serialize>(t: T) -> Value {
    serde_json::to_value(t).expect("typed response must serialize")
}

/// Run a payload through the same deserialize path the SDK uses at the engine
/// boundary, returning the error string a caller (e.g. an LLM) would actually
/// see. Mirrors `IntoAsyncHandler::into_handler` in `iii-sdk`.
fn parse_err<T: serde::de::DeserializeOwned>(v: Value) -> String {
    match serde_json::from_value::<T>(v) {
        Ok(_) => panic!("expected deserialization to fail"),
        Err(e) => e.to_string(),
    }
}

async fn finished_job(id: &str) -> JobRecord {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let handle = jobs::get(id).await.expect("created job exists");
            let h = handle.lock().await;
            if h.finalized {
                return h.record.clone();
            }
            drop(h);
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("job finalizes")
}

#[tokio::test]
async fn exec_bg_preserves_a_caller_supplied_job_id() {
    let id = format!("caller-{}", uuid::Uuid::new_v4());
    let response = functions::exec_bg::handle(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({"command": "echo", "args": ["ok"], "job_id": id})),
    )
    .await
    .unwrap();
    let record = finished_job(&response.job_id).await;
    jobs::JOBS.map.lock().await.remove(&response.job_id);
    assert_eq!(response.job_id, id);
    assert_eq!(record.stdout, "ok\n");
}

#[tokio::test]
async fn exec_bg_rejects_duplicate_id_before_starting_a_command() {
    let id = format!("duplicate-{}", uuid::Uuid::new_v4());
    seed(JobHandle {
        record: JobRecord {
            id: id.clone(),
            argv: vec!["original".into()],
            started_at_ms: now_ms(),
            finished_at_ms: Some(now_ms()),
            status: JobStatus::Finished,
            exit_code: Some(0),
            stdout: "original output".into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        },
        finalized: true,
        child: None,
        host_pid: None,
        owner_session_id: None,
    })
    .await;
    let result = functions::exec_bg::handle(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({"command": "/no-such-executable-for-duplicate-job", "job_id": id})),
    )
    .await;
    let original = finished_job(&id).await;
    jobs::JOBS.map.lock().await.remove(&id);
    assert!(result.unwrap_err().contains("already exists"));
    assert_eq!(original.stdout, "original output");
    assert_eq!(original.argv, ["original"]);
}

#[tokio::test]
async fn concurrent_exec_bg_calls_with_one_id_execute_once() {
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("executions");
    let id = format!("concurrent-{}", uuid::Uuid::new_v4());
    let cfg = cfg_with_deny(&[]);
    let iii = fresh_iii();
    let request = json!({
        "command": "sh", "args": ["-c", "printf x >> \"$1\"", "sh", marker],
        "job_id": id,
    });
    let (first, second) = tokio::join!(
        functions::exec_bg::handle(cfg.clone(), iii.clone(), typed(request.clone())),
        functions::exec_bg::handle(cfg, iii, typed(request)),
    );
    let mut successes = 0;
    let mut errors = Vec::new();
    for result in [first, second] {
        match result {
            Ok(response) => {
                successes += 1;
                finished_job(&response.job_id).await;
                jobs::JOBS.map.lock().await.remove(&response.job_id);
            }
            Err(error) => errors.push(error),
        }
    }
    assert_eq!(successes, 1, "only one caller can reserve an ID");
    assert!(errors[0].contains("already exists"));
    assert_eq!(std::fs::read_to_string(marker).unwrap(), "x");
}

#[tokio::test]
async fn exec_bg_rejects_blank_job_ids_before_spawning() {
    for id in ["", " \t\n"] {
        let error = functions::exec_bg::handle(
            cfg_with_deny(&[]),
            fresh_iii(),
            typed(json!({"command": "/no-such-executable-for-blank-id", "job_id": id})),
        )
        .await
        .unwrap_err();
        assert!(error.contains("job_id"), "{error}");
    }
}

#[test]
fn exec_bg_request_rejects_non_string_job_id() {
    assert!(
        parse_err::<ExecBgRequest>(json!({"command": "echo", "job_id": 123})).contains("string")
    );
}

#[test]
fn exec_bg_schema_exposes_an_optional_job_id() {
    let schema = serde_json::to_value(schemars::schema_for!(ExecBgRequest)).unwrap();
    assert_eq!(
        schema["properties"]["job_id"]["type"],
        json!(["string", "null"])
    );
    assert!(
        !schema["required"]
            .as_array()
            .unwrap()
            .contains(&json!("job_id"))
    );
}

#[tokio::test]
async fn exec_bg_spawn_failure_leaves_the_supplied_id_available() {
    let id = format!("spawn-failure-{}", uuid::Uuid::new_v4());
    let error = functions::exec_bg::handle(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({"command": "/no-such-executable-for-spawn-failure", "job_id": id})),
    )
    .await
    .unwrap_err();
    assert!(error.contains("spawn:"));
    assert!(jobs::get(&id).await.is_none());
    let response = functions::exec_bg::handle(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({"command": "echo", "args": ["retry"], "job_id": id})),
    )
    .await
    .unwrap();
    let record = finished_job(&response.job_id).await;
    jobs::JOBS.map.lock().await.remove(&response.job_id);
    assert_eq!(response.job_id, id);
    assert_eq!(record.stdout, "retry\n");
}

#[tokio::test]
async fn exec_bg_null_job_id_still_generates_an_id() {
    let response = functions::exec_bg::handle(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({"command": "true", "job_id": null})),
    )
    .await
    .unwrap();
    finished_job(&response.job_id).await;
    jobs::JOBS.map.lock().await.remove(&response.job_id);
    let uuid = response
        .job_id
        .strip_prefix("job-")
        .expect("generated ID prefix");
    assert!(uuid::Uuid::parse_str(uuid).is_ok());
}

#[tokio::test]
async fn exec_handler_runs_command() {
    let cfg = cfg_with_deny(&[]);
    let r = resp(
        functions::exec::handle(
            cfg,
            fresh_iii(),
            typed::<ExecRequest>(json!({"command": "echo", "args": ["ok"]})),
        )
        .await
        .unwrap(),
    );
    assert_eq!(r["exit_code"], 0);
    assert_eq!(r["stdout"], "ok\n");
    assert_eq!(r["timed_out"], false);
}

/// `command` is a required field — serde produces "missing field `command`"
/// when absent. The SDK forwards that string verbatim as the call error.
#[test]
fn exec_request_rejects_missing_command() {
    let err = parse_err::<ExecRequest>(json!({"args": ["ok"]}));
    assert!(err.contains("missing"), "got: {err}");
    assert!(err.contains("command"), "got: {err}");
}

/// Regression: LLMs commonly send the subprocess-style argv array
/// `{"command": ["sh", "-lc", "..."]}` here. The error message MUST distinguish
/// "wrong type" from "missing" so the LLM can self-correct on its next turn,
/// and MUST hint at the right shape (split program/args across two fields).
#[test]
fn exec_request_rejects_array_command_with_helpful_error() {
    let err = parse_err::<ExecRequest>(json!({"command": ["sh", "-lc", "ls -la"]}));
    assert!(!err.contains("missing"), "got: {err}");
    assert!(
        err.contains("'command'") && err.contains("string"),
        "got: {err}"
    );
    assert!(
        err.contains("args"),
        "error must hint at 'args' field, got: {err}"
    );
}

#[tokio::test]
async fn exec_handler_denylist_rejection_is_plain_string_handler_error() {
    let cfg = cfg_with_deny(&["harness_deny_probe"]);
    let err = functions::exec::handle(
        cfg,
        fresh_iii(),
        typed::<ExecRequest>(json!({"command": "echo", "args": ["harness_deny_probe"]})),
    )
    .await
    .unwrap_err();
    // Denylist rejections are intentionally plain-string (no S-code): they
    // flow through `From<String>` to `Error::Handler`, which the engine maps
    // to `code: "invocation_failed"` with the violation in the message — NOT
    // a Remote S-code. Assert that contract so the split stays explicit.
    assert!(
        matches!(err, iii_sdk::errors::Error::Handler(_)),
        "denylist rejection must be the plain-string Handler path, got {err:?}"
    );
    assert!(err.to_string().contains("denylist"), "got: {err}");
}

/// `args[i]` validation is per-index; a non-string element must be rejected
/// with a message that names which index failed and what it actually was.
#[test]
fn exec_request_rejects_non_string_arg() {
    let err = parse_err::<ExecRequest>(json!({"command": "echo", "args": ["a", 5]}));
    assert!(err.contains("must be a string"), "got: {err}");
    assert!(err.contains("args[1]"), "got: {err}");
}

/// `timeout_ms: -1` and `timeout_ms: 1.5` were the original silent-fallback
/// cases on the loose `Value` handler. The custom `deserialize_timeout_ms`
/// preserves that semantic on the typed struct: bad values become None and
/// the call falls through to `cfg.default_timeout_ms`.
#[test]
fn exec_request_silently_drops_negative_or_float_timeout() {
    let req: ExecRequest = typed(json!({"command": "echo", "args": [], "timeout_ms": -1}));
    assert!(req.timeout_ms.is_none());
    let req: ExecRequest = typed(json!({"command": "echo", "args": [], "timeout_ms": 1.5}));
    assert!(req.timeout_ms.is_none());
}

#[test]
fn exec_request_takes_follow_worktree_as_an_optional_boolean() {
    let absent: ExecRequest = typed(json!({"command": "echo"}));
    assert_eq!(absent.follow_worktree, None);
    for flag in [None, Some(true), Some(false)] {
        let req: ExecRequest = typed(json!({"command": "echo", "follow_worktree": flag}));
        assert_eq!(req.follow_worktree, flag);
    }
    for flag in [json!("false"), json!(0)] {
        let err = parse_err::<ExecRequest>(json!({"command": "echo", "follow_worktree": flag}));
        assert!(err.contains("expected a boolean"), "got: {err}");
    }
}

#[test]
fn exec_schema_exposes_an_optional_follow_worktree() {
    let schema = serde_json::to_value(schemars::schema_for!(ExecRequest)).unwrap();
    let flag = &schema["properties"]["follow_worktree"];
    assert_eq!(flag["type"], json!(["boolean", "null"]));
    assert!(flag["description"].as_str().is_some_and(|d| !d.is_empty()));
    assert_eq!(schema["required"], json!(["command"]));
    // A background job never moves its session.
    let bg = serde_json::to_value(schemars::schema_for!(ExecBgRequest)).unwrap();
    assert!(bg["properties"].get("follow_worktree").is_none());
}

#[tokio::test]
async fn exec_handler_returns_truncated_flag_at_max_output_bytes() {
    let cfg = cfg_with_deny(&[]);
    let r = resp(
        functions::exec::handle(
            cfg,
            fresh_iii(),
            typed::<ExecRequest>(json!({
                "command": "sh",
                "args": ["-c", "printf 'x%.0s' $(seq 1 8000)"],
            })),
        )
        .await
        .unwrap(),
    );
    assert_eq!(r["exit_code"], 0);
    assert_eq!(r["stdout_truncated"], true);
    assert_eq!(r["stdout"].as_str().unwrap().len(), 4096);
}

#[tokio::test]
async fn exec_bg_handler_spawns_returns_job_id_and_argv() {
    let cfg = cfg_with_deny(&[]);
    let r = resp(
        functions::exec_bg::handle(
            cfg,
            fresh_iii(),
            typed::<ExecBgRequest>(json!({"command": "sleep", "args": ["0.1"]})),
        )
        .await
        .unwrap(),
    );
    assert!(r["job_id"].is_string());
    assert_eq!(r["argv"], json!(["sleep", "0.1"]));
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
}

/// Regression: same as `exec_request_rejects_array_command_with_helpful_error`,
/// for the background variant.
#[test]
fn exec_bg_request_rejects_array_command_with_helpful_error() {
    let err = parse_err::<ExecBgRequest>(json!({"command": ["sh", "-lc", "ls -la"]}));
    assert!(!err.contains("missing"), "got: {err}");
    assert!(
        err.contains("'command'") && err.contains("string"),
        "got: {err}"
    );
    assert!(
        err.contains("args"),
        "error must hint at 'args' field, got: {err}"
    );
}

#[test]
fn exec_bg_request_rejects_non_string_arg() {
    let err = parse_err::<ExecBgRequest>(json!({"command": "echo", "args": [42]}));
    assert!(err.contains("must be a string"), "got: {err}");
    assert!(err.contains("args[0]"), "got: {err}");
}

#[tokio::test]
async fn status_handler_returns_record_for_inserted_job() {
    let id = "fn-status-handler-test-1";
    seed(JobHandle {
        finalized: false,
        record: JobRecord {
            id: id.into(),
            argv: vec!["echo".into()],
            started_at_ms: now_ms(),
            finished_at_ms: None,
            status: JobStatus::Running,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        },
        child: None,
        host_pid: None,
        owner_session_id: None,
    })
    .await;
    let r = resp(
        functions::status::handle(typed::<StatusRequest>(json!({"job_id": id})))
            .await
            .unwrap(),
    );
    assert_eq!(r["job"]["id"], id);
    assert_eq!(r["job"]["status"], "running");
}

#[tokio::test]
async fn status_handler_rejects_unknown_job_id() {
    let err = functions::status::handle(typed::<StatusRequest>(
        json!({"job_id": "fn-status-never-existed"}),
    ))
    .await
    .unwrap_err();
    // The handler now returns the TYPED ExecError carrying the S-code, and it
    // lifts to `Error::Remote { code, .. }` so the engine maps the S-code to
    // the wire `code` verbatim (not the old `invocation_failed`/Handler collapse).
    assert_eq!(err.code, "S211");
    assert!(err.message.contains("no such job"));
    match iii_sdk::errors::Error::from(err) {
        iii_sdk::errors::Error::Remote { code, .. } => assert_eq!(code, "S211"),
        other => panic!("expected Error::Remote, got {other:?}"),
    }
}

#[tokio::test]
async fn status_handler_rejects_missing_job_id() {
    let r: Result<StatusRequest, _> = serde_json::from_value(json!({}));
    assert!(r.is_err());
}

#[tokio::test]
async fn kill_handler_rejects_unknown_job_id() {
    let err = functions::kill::handle(typed::<KillRequest>(
        json!({"job_id": "fn-kill-never-existed"}),
    ))
    .await
    .unwrap_err();
    // Typed ExecError carrying the S-code; lifts to `Error::Remote` so the
    // S-code reaches the wire `code` verbatim.
    assert_eq!(err.code, "S211");
    assert!(err.message.contains("no such job"));
    match iii_sdk::errors::Error::from(err) {
        iii_sdk::errors::Error::Remote { code, .. } => assert_eq!(code, "S211"),
        other => panic!("expected Error::Remote, got {other:?}"),
    }
}

#[tokio::test]
async fn kill_handler_returns_killed_false_when_job_already_terminal() {
    let id = "fn-kill-handler-finished";
    seed(JobHandle {
        finalized: true,
        record: JobRecord {
            id: id.into(),
            argv: vec!["echo".into()],
            started_at_ms: now_ms(),
            finished_at_ms: Some(now_ms()),
            status: JobStatus::Finished,
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        },
        child: None,
        host_pid: None,
        owner_session_id: None,
    })
    .await;
    let r = resp(
        functions::kill::handle(typed::<KillRequest>(json!({"job_id": id})))
            .await
            .unwrap(),
    );
    assert_eq!(r["killed"], false);
    assert_eq!(r["status"], "finished");
    assert!(r["reason"].is_string());
}

#[tokio::test]
async fn list_handler_returns_jobs_array_and_count() {
    let id = "fn-list-handler-marker";
    seed(JobHandle {
        finalized: false,
        record: JobRecord {
            id: id.into(),
            argv: vec!["sleep".into(), "0.01".into()],
            started_at_ms: now_ms(),
            finished_at_ms: None,
            status: JobStatus::Running,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        },
        child: None,
        host_pid: None,
        owner_session_id: None,
    })
    .await;
    let r = resp(functions::list::handle(cfg_with_deny(&[])).await.unwrap());
    let jobs_arr = r["jobs"].as_array().unwrap();
    assert!(
        jobs_arr.iter().any(|j| j["id"] == id),
        "list missing {id}: {jobs_arr:?}",
    );
    assert!(r["count"].is_number());
}

fn fs_host_backend() -> Arc<dyn ide::fs::FsBackend> {
    use std::fmt;

    #[derive(Debug)]
    struct StubChan;
    #[async_trait::async_trait]
    impl ide::fs::host::ChannelMaker for StubChan {
        async fn pipe(&self) -> Result<iii_sdk::Pipe, iii_sdk::errors::Error> {
            Err(iii_sdk::errors::Error::Handler("stub channel".into()))
        }
        fn open_reader(
            &self,
            _: iii_sdk::protocol::StreamChannelRef,
        ) -> Result<iii_sdk::InputStream, iii_sdk::errors::Error> {
            Err(iii_sdk::errors::Error::Handler("stub channel".into()))
        }
    }
    impl fmt::Display for StubChan {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "StubChan")
        }
    }

    Arc::new(ide::fs::host::HostFsBackend::new(
        Arc::new(ide::fs::host::HostFsConfig::default()),
        Arc::new(StubChan),
    ))
}

#[tokio::test]
async fn fs_ls_handler_lists_directory_entries() {
    let root = tmpdir("fn-fs-ls");
    std::fs::write(root.join("a.txt"), b"hi").unwrap();
    let r = resp(
        functions::fs_ls::handle(
            fs_host_backend(),
            fresh_iii(),
            true,
            json!({"path": root.to_string_lossy()}),
        )
        .await
        .unwrap(),
    );
    let entries = r["entries"].as_array().unwrap();
    assert!(entries.iter().any(|e| e["name"] == "a.txt"));
}

#[tokio::test]
async fn fs_ls_handler_pages_a_large_directory() {
    let root = tmpdir("fn-fs-ls-page");
    for name in ["c.txt", "a.txt", "b.txt"] {
        std::fs::write(root.join(name), b"").unwrap();
    }
    let p1 = resp(
        functions::fs_ls::handle(
            fs_host_backend(),
            fresh_iii(),
            true,
            json!({"path": root.to_string_lossy(), "page": 1, "page_size": 2}),
        )
        .await
        .unwrap(),
    );
    assert_eq!(p1["entries"].as_array().unwrap().len(), 2);
    assert_eq!(p1["total"], 3);
    assert_eq!(p1["has_more"], true);
}

#[tokio::test]
async fn fs_stat_handler_returns_entry_shape() {
    let root = tmpdir("fn-fs-stat");
    let f = root.join("a.txt");
    std::fs::write(&f, b"hello").unwrap();
    let r = resp(
        functions::fs_stat::handle(
            fs_host_backend(),
            fresh_iii(),
            true,
            json!({"path": f.to_string_lossy()}),
        )
        .await
        .unwrap(),
    );
    assert_eq!(r["size"], 5);
    assert_eq!(r["is_dir"], false);
}

#[tokio::test]
async fn fs_mkdir_handler_creates_directory() {
    let root = tmpdir("fn-fs-mkdir");
    let d = root.join("new");
    let r = resp(
        functions::fs_mkdir::handle(
            fs_host_backend(),
            fresh_iii(),
            true,
            json!({"path": d.to_string_lossy(), "mode": "0755"}),
        )
        .await
        .unwrap(),
    );
    assert_eq!(r["created"], true);
    assert!(d.is_dir());
}

#[tokio::test]
async fn fs_rm_handler_removes_file() {
    let root = tmpdir("fn-fs-rm");
    let f = root.join("doomed.txt");
    std::fs::write(&f, b"x").unwrap();
    let r = resp(
        functions::fs_rm::handle(
            fs_host_backend(),
            fresh_iii(),
            true,
            json!({"path": f.to_string_lossy()}),
        )
        .await
        .unwrap(),
    );
    assert_eq!(r["removed"], true);
    assert!(!f.exists());
}

#[tokio::test]
async fn fs_chmod_handler_sets_mode() {
    use std::os::unix::fs::PermissionsExt;
    let root = tmpdir("fn-fs-chmod");
    let f = root.join("a.txt");
    std::fs::write(&f, b"x").unwrap();
    let r = resp(
        functions::fs_chmod::handle(
            fs_host_backend(),
            fresh_iii(),
            true,
            json!({"path": f.to_string_lossy(), "mode": "0640"}),
        )
        .await
        .unwrap(),
    );
    assert!(r["entries_changed"].as_u64().unwrap() >= 1);
    let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
}

#[tokio::test]
async fn fs_mv_handler_renames() {
    let root = tmpdir("fn-fs-mv");
    let src = root.join("src.txt");
    let dst = root.join("dst.txt");
    std::fs::write(&src, b"x").unwrap();
    let r = resp(
        functions::fs_mv::handle(
            fs_host_backend(),
            fresh_iii(),
            true,
            json!({
                "src": src.to_string_lossy(),
                "dst": dst.to_string_lossy(),
            }),
        )
        .await
        .unwrap(),
    );
    assert_eq!(r["moved"], true);
    assert!(dst.exists() && !src.exists());
}

#[tokio::test]
async fn fs_grep_handler_finds_matches() {
    let root = tmpdir("fn-fs-grep");
    std::fs::write(root.join("a.txt"), b"line one\nfind me\nline three\n").unwrap();
    let r = resp(
        functions::fs_grep::handle(
            fs_host_backend(),
            fresh_iii(),
            true,
            json!({
                "path": root.to_string_lossy(),
                "pattern": "find me",
                "recursive": true,
                "ignore_case": false,
                "include_glob": [],
                "exclude_glob": [],
                "max_matches": 10,
                "max_line_bytes": 4096,
            }),
        )
        .await
        .unwrap(),
    );
    let matches = r["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    assert!(matches[0]["content"].as_str().unwrap().contains("find me"));
}

#[tokio::test]
async fn fs_sed_handler_replaces_in_files() {
    let root = tmpdir("fn-fs-sed");
    let f = root.join("a.txt");
    std::fs::write(&f, b"foo bar foo\n").unwrap();
    let r = resp(
        functions::fs_sed::handle(
            fs_host_backend(),
            fresh_iii(),
            true,
            json!({
                "files": [f.to_string_lossy()],
                "recursive": false,
                "include_glob": [],
                "exclude_glob": [],
                "pattern": "foo",
                "replacement": "qux",
                "regex": false,
                "first_only": false,
                "ignore_case": false,
            }),
        )
        .await
        .unwrap(),
    );
    assert_eq!(r["total_replacements"], 2);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "qux bar qux\n");
}

#[tokio::test]
async fn fs_dispatch_split_target_rejects_unknown_kind() {
    let err = functions::fs_ls::handle(
        fs_host_backend(),
        fresh_iii(),
        true,
        json!({"target": {"kind": "not_real"}, "path": "/tmp"}),
    )
    .await
    .unwrap_err();
    // The S210 payload-deser code is now the top-level wire `code` (Remote),
    // not buried in a stringified-JSON message.
    match err {
        iii_sdk::errors::Error::Remote { code, .. } => assert_eq!(code, "S210"),
        other => panic!("expected Error::Remote {{ code: S210 }}, got {other:?}"),
    }
}

#[tokio::test]
async fn fs_handler_rejects_bad_payload_shape() {
    // path must be a string. Hits the S210 mapping in fs_ls::handle, which now
    // lifts to `Error::Remote { code: "S210", .. }`.
    let err = functions::fs_ls::handle(fs_host_backend(), fresh_iii(), true, json!({"path": 42}))
        .await
        .unwrap_err();
    match err {
        iii_sdk::errors::Error::Remote { code, .. } => assert_eq!(code, "S210"),
        other => panic!("expected Error::Remote {{ code: S210 }}, got {other:?}"),
    }
}

/// What a streamed job sent to its stdout pipe, in order.
#[derive(Debug, Clone, PartialEq)]
enum Sent {
    Bytes(Vec<u8>),
    Text(String),
}

/// The read side of a streamed job's stdout pipe, as a test sees it.
#[derive(Default)]
struct Collected {
    frames: std::sync::Mutex<Vec<Sent>>,
    closed: std::sync::atomic::AtomicBool,
}

impl Collected {
    /// Everything sent, once the job closed the stream.
    async fn finished(&self) -> Vec<Sent> {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !self.closed.load(std::sync::atomic::Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the job closes its stdout stream");
        self.frames.lock().unwrap().clone()
    }
}

fn bytes_of(frames: &[Sent]) -> Vec<u8> {
    frames
        .iter()
        .flat_map(|frame| match frame {
            Sent::Bytes(bytes) => bytes.clone(),
            Sent::Text(_) => Vec::new(),
        })
        .collect()
}

#[async_trait::async_trait]
impl functions::exec_bg::StreamSink for Collected {
    async fn write(&self, data: &[u8]) -> Result<(), String> {
        self.frames.lock().unwrap().push(Sent::Bytes(data.to_vec()));
        Ok(())
    }
    async fn send_text(&self, text: &str) -> Result<(), String> {
        self.frames.lock().unwrap().push(Sent::Text(text.into()));
        Ok(())
    }
    async fn close(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// In-process pipes in place of the engine's: the test holds the write end of
/// stdin and reads what reached stdout.
struct TestPipes {
    stdin: std::sync::Mutex<Option<tokio::io::DuplexStream>>,
    stdout: Arc<Collected>,
    opened: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl functions::exec_bg::StreamMaker for TestPipes {
    async fn open(&self) -> Result<functions::exec_bg::StreamEnds, String> {
        self.opened
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let stdin = self.stdin.lock().unwrap().take().expect("opened once");
        Ok(functions::exec_bg::StreamEnds {
            stdin: Box::new(stdin),
            stdout: self.stdout.clone(),
            stdin_ref: ide::fs::ContentRef {
                channel_id: "test-stdin".into(),
                access_key: "k".into(),
                direction: ide::fs::ContentDirection::Write,
            },
            stdout_ref: ide::fs::ContentRef {
                channel_id: "test-stdout".into(),
                access_key: "k".into(),
                direction: ide::fs::ContentDirection::Read,
            },
        })
    }
}

/// The pipes of one streamed job, the write end of its stdin, and its stdout.
fn stream_pipes() -> (TestPipes, tokio::io::DuplexStream, Arc<Collected>) {
    let (writer, reader) = tokio::io::duplex(64 * 1024);
    let stdout = Arc::new(Collected::default());
    let pipes = TestPipes {
        stdin: std::sync::Mutex::new(Some(reader)),
        stdout: stdout.clone(),
        opened: std::sync::atomic::AtomicUsize::new(0),
    };
    (pipes, writer, stdout)
}

fn stream_job_id(name: &str) -> String {
    format!("fn-stream-{name}-{}", uuid::Uuid::new_v4())
}

#[tokio::test]
async fn exec_bg_stream_round_trip() {
    use tokio::io::AsyncWriteExt;

    let (pipes, mut stdin, stdout) = stream_pipes();
    let r = resp(
        functions::exec_bg::handle_with(
            cfg_with_deny(&[]),
            fresh_iii(),
            typed(json!({
                "command": "cat",
                "args": [],
                "stream": true,
                "job_id": stream_job_id("cat"),
            })),
            &pipes,
        )
        .await
        .unwrap(),
    );
    assert_eq!(r["stdin"]["channel_id"], "test-stdin");
    assert_eq!(r["stdin"]["direction"], "write");
    assert_eq!(r["stdout"]["channel_id"], "test-stdout");
    assert_eq!(r["stdout"]["direction"], "read");

    stdin.write_all(b"hello\nworld\n").await.unwrap();
    stdin.shutdown().await.unwrap();
    drop(stdin);

    let frames = stdout.finished().await;
    assert_eq!(bytes_of(&frames), b"hello\nworld\n");
    assert_eq!(
        frames.last(),
        Some(&Sent::Text(r#"{"exit_code":0}"#.into())),
        "the exit message comes last: {frames:?}"
    );
}

#[tokio::test]
async fn exec_bg_stream_ignores_output_cap() {
    // cfg_with_deny keeps 4096 bytes of a job's output; the child writes 100000.
    let (pipes, stdin, stdout) = stream_pipes();
    let id = stream_job_id("cap");
    functions::exec_bg::handle_with(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({
            "command": "sh",
            "args": ["-c", "head -c 100000 /dev/zero | tr '\\0' x"],
            "stream": true,
            "job_id": id,
        })),
        &pipes,
    )
    .await
    .unwrap();
    drop(stdin);

    let frames = stdout.finished().await;
    let bytes = bytes_of(&frames);
    assert_eq!(bytes.len(), 100_000);
    assert!(bytes.iter().all(|b| *b == b'x'));
    let record = finished_job(&id).await;
    assert!(!record.stdout_truncated);
}

#[tokio::test]
async fn exec_bg_stream_killed_sends_null_exit() {
    // The stdin end stays open: a killed job must not wait for its caller.
    let (pipes, _stdin, stdout) = stream_pipes();
    let id = stream_job_id("kill");
    functions::exec_bg::handle_with(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({
            "command": "sleep",
            "args": ["30"],
            "stream": true,
            "job_id": id,
        })),
        &pipes,
    )
    .await
    .unwrap();
    let killed = resp(
        functions::kill::handle(typed::<KillRequest>(json!({"job_id": id})))
            .await
            .unwrap(),
    );
    assert_eq!(killed["killed"], true);

    let frames = stdout.finished().await;
    assert_eq!(
        frames.last(),
        Some(&Sent::Text(r#"{"exit_code":null}"#.into())),
        "{frames:?}"
    );
    assert_eq!(finished_job(&id).await.status, JobStatus::Killed);
}

#[tokio::test]
async fn exec_bg_stream_refuses_sandbox() {
    let (pipes, _stdin, _stdout) = stream_pipes();
    let id = stream_job_id("sandbox");
    let error = functions::exec_bg::handle_with(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({
            "command": "cat",
            "args": [],
            "stream": true,
            "job_id": id,
            "target": {"kind": "sandbox", "sandbox_id": uuid::Uuid::new_v4().to_string()},
        })),
        &pipes,
    )
    .await
    .unwrap_err();
    assert!(error.contains("S210"), "{error}");
    assert!(error.contains("host-only"), "{error}");
    assert!(jobs::get(&id).await.is_none(), "nothing started");
    assert_eq!(pipes.opened.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn exec_bg_stream_refuses_stdin_string() {
    for stdin in ["input", ""] {
        let (pipes, _stdin, _stdout) = stream_pipes();
        let id = stream_job_id("stdin");
        let error = functions::exec_bg::handle_with(
            cfg_with_deny(&[]),
            fresh_iii(),
            typed(json!({
                "command": "cat",
                "args": [],
                "stream": true,
                "stdin": stdin,
                "job_id": id,
            })),
            &pipes,
        )
        .await
        .unwrap_err();
        assert!(error.contains("invalid arguments"), "{error}");
        assert!(error.contains("stdin"), "{error}");
        assert!(jobs::get(&id).await.is_none(), "nothing started");
        assert_eq!(pipes.opened.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn exec_bg_stream_keeps_stdout_out_of_record() {
    let (pipes, stdin, stdout) = stream_pipes();
    let id = stream_job_id("record");
    functions::exec_bg::handle_with(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({
            "command": "sh",
            "args": ["-c", "echo out; echo err >&2"],
            "stream": true,
            "job_id": id,
        })),
        &pipes,
    )
    .await
    .unwrap();
    drop(stdin);

    let frames = stdout.finished().await;
    assert_eq!(bytes_of(&frames), b"out\n");
    let record = finished_job(&id).await;
    assert_eq!(record.stdout, "");
    assert_eq!(record.stderr, "err\n");
    assert_eq!(record.exit_code, Some(0));
}

/// Start `sleep <secs>` as a streamed job with `keep_alive_s`, and return its
/// id, the write end of its stdin (kept open) and its stdout.
async fn sleeping_stream_job(
    name: &str,
    secs: &str,
    keep_alive_s: Value,
) -> (String, tokio::io::DuplexStream, Arc<Collected>) {
    let (pipes, stdin, stdout) = stream_pipes();
    let id = stream_job_id(name);
    functions::exec_bg::handle_with(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({
            "command": "sleep",
            "args": [secs],
            "stream": true,
            "keep_alive_s": keep_alive_s,
            "job_id": id,
        })),
        &pipes,
    )
    .await
    .unwrap();
    (id, stdin, stdout)
}

#[tokio::test]
async fn exec_bg_stream_keep_alive() {
    let (unseen, _unseen_stdin, unseen_out) = sleeping_stream_job("unseen", "30", json!(1)).await;
    let (seen, _seen_stdin, seen_out) = sleeping_stream_job("seen", "30", json!(1)).await;

    // Refresh one job every 300 ms for 2.5 s; leave the other alone.
    let until = std::time::Instant::now() + std::time::Duration::from_millis(2_500);
    while std::time::Instant::now() < until {
        functions::status::handle(typed::<StatusRequest>(json!({"job_id": seen})))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }

    let frames = unseen_out.finished().await;
    assert_eq!(
        frames.last(),
        Some(&Sent::Text(r#"{"exit_code":null}"#.into())),
        "{frames:?}"
    );
    let record = finished_job(&unseen).await;
    assert_eq!(record.status, JobStatus::Killed);
    assert!(record.stderr.contains("keep_alive_s"), "{}", record.stderr);

    let alive = jobs::get(&seen).await.expect("job exists");
    assert_eq!(alive.lock().await.record.status, JobStatus::Running);
    assert!(!seen_out.closed.load(std::sync::atomic::Ordering::SeqCst));
    functions::kill::handle(typed::<KillRequest>(json!({"job_id": seen})))
        .await
        .unwrap();
    seen_out.finished().await;
}

#[tokio::test]
async fn exec_bg_stream_keep_alive_zero() {
    // Neither job is refreshed: with no watchdog both outlive a second and exit.
    let (zero, _zero_stdin, zero_out) = sleeping_stream_job("zero", "2", json!(0)).await;
    let (none, _none_stdin, none_out) = sleeping_stream_job("none", "2", Value::Null).await;
    for (id, out) in [(zero, zero_out), (none, none_out)] {
        let frames = out.finished().await;
        assert_eq!(
            frames.last(),
            Some(&Sent::Text(r#"{"exit_code":0}"#.into())),
            "{frames:?}"
        );
        let record = finished_job(&id).await;
        assert_eq!(record.status, JobStatus::Finished);
        assert_eq!(record.exit_code, Some(0));
    }
}

/// Wait for a streamed job's stream to close and its record to finalize, and
/// assert it exited 0 on its own: `{"exit_code":0}` last on the stream,
/// status `finished`, exit code 0.
async fn assert_exits_on_its_own(id: &str, out: Arc<Collected>) {
    let frames = out.finished().await;
    assert_eq!(
        frames.last(),
        Some(&Sent::Text(r#"{"exit_code":0}"#.into())),
        "{frames:?}"
    );
    let record = finished_job(id).await;
    assert_eq!(record.status, JobStatus::Finished);
    assert_eq!(record.exit_code, Some(0));
}

#[tokio::test]
async fn exec_bg_stream_keep_alive_max() {
    // A deadline past what the clock can hold is a watchdog that never fires.
    let (id, _stdin, out) = sleeping_stream_job("max", "1", json!(u64::MAX)).await;
    assert_exits_on_its_own(&id, out).await;
}

#[tokio::test]
async fn exec_bg_stream_keep_alive_i64_max() {
    let (id, _stdin, out) = sleeping_stream_job("i64-max", "1", json!(i64::MAX)).await;
    assert_exits_on_its_own(&id, out).await;
}

#[tokio::test]
async fn exec_bg_stream_keep_alive_max_refresh() {
    let (id, _stdin, out) = sleeping_stream_job("max-refresh", "2", json!(u64::MAX)).await;
    let status = functions::status::handle(typed::<StatusRequest>(json!({"job_id": id})))
        .await
        .unwrap();
    assert_eq!(status.job.status, JobStatus::Running);
    assert_exits_on_its_own(&id, out).await;
}

#[tokio::test]
async fn exec_bg_keep_alive_out_of_range() {
    let id = stream_job_id("out-of-range");
    // `u64::MAX + 1` cannot be written with `json!`; parse it as a caller sends it.
    let payload: Value = serde_json::from_str(&format!(
        r#"{{"command":"sleep","args":["1"],"stream":true,"keep_alive_s":18446744073709551616,"job_id":"{id}"}}"#
    ))
    .unwrap();
    let err = parse_err::<ExecBgRequest>(payload);
    assert!(err.contains("u64"), "{err}");
    assert!(jobs::get(&id).await.is_none(), "nothing started");
}

#[tokio::test]
async fn exec_bg_keep_alive_without_stream() {
    let id = format!("fn-keep-alive-plain-{}", uuid::Uuid::new_v4());
    functions::exec_bg::handle(
        cfg_with_deny(&[]),
        fresh_iii(),
        typed(json!({
            "command": "sleep",
            "args": ["2"],
            "keep_alive_s": 1,
            "job_id": id,
        })),
    )
    .await
    .unwrap();
    // Never refreshed, and still it runs its two seconds and exits 0.
    let record = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let handle = jobs::get(&id).await.expect("created job exists");
            let h = handle.lock().await;
            if h.finalized {
                return h.record.clone();
            }
            drop(h);
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("job finalizes");
    assert_eq!(record.status, JobStatus::Finished);
    assert_eq!(record.exit_code, Some(0));
}

#[allow(dead_code)]
fn _unused_value_marker(_: Value) {}
