//! `secret_env` of `shell::exec` and `shell::exec_bg`, with a stand-in for the
//! `secrets` worker. Every value here is made up.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use serde_json::{Value, json};

use ide::background;
use ide::calls::CallFwd;
use ide::config::ShellConfig;
use ide::functions::types::{
    ExecBgRequest, ExecRequest, ExecResponse, KillRequest, KillSessionJobsRequest,
};
use ide::functions::{exec, exec_bg, kill};
use ide::jobs::{self, JobRecord, JobStatus};

const VALUE: &str = "mk_Zq7/Rt+42xLw?ub&Kd=9";
const ONCE: &str = "secret://once.00112233445566778899aabbccddeeff";
const OTHER: &str = "secret://once.ffeeddccbbaa99887766554433221100";
/// The stand-in answers this one as entered in an open field.
const OPEN: &str = "secret://once.0123456789abcdef0123456789abcdef";
/// The stand-in answers this one as a saved secret that has such a name.
const SAVED: &str = "secret://once.fedcba9876543210fedcba9876543210";
const THEIR_WORDS: &str = "words of another worker";

/// Answers `secrets::resolve` from a list: a value, or an error code.
struct Secrets {
    answers: BTreeMap<&'static str, Result<&'static str, &'static str>>,
    calls: Mutex<Vec<(String, Value)>>,
}

impl Secrets {
    fn new(answers: &[(&'static str, Result<&'static str, &'static str>)]) -> Self {
        Self {
            answers: answers.iter().copied().collect(),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<(String, Value)> {
        self.calls.lock().unwrap().clone()
    }

    /// The references asked for, in order.
    fn asked(&self) -> Vec<String> {
        self.calls()
            .iter()
            .map(|(_, payload)| payload["ref"].as_str().unwrap().to_string())
            .collect()
    }
}

#[async_trait]
impl CallFwd for Secrets {
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        let reference = payload["ref"].as_str().unwrap().to_string();
        self.calls
            .lock()
            .unwrap()
            .push((function_id.to_string(), payload));
        // Long enough for another call to get in between.
        tokio::time::sleep(Duration::from_millis(50)).await;
        match self.answers[reference.as_str()] {
            // As a saved secret is answered, and any by a worker from before.
            Ok(value) if reference == SAVED => Ok(json!({ "name": "MADE_UP", "value": value })),
            Ok(value) if reference == OPEN => {
                Ok(json!({ "name": "MADE_UP", "value": value, "once": true, "open": true }))
            }
            Ok(value) => Ok(json!({ "name": "MADE_UP", "value": value, "once": true })),
            Err(code) => Err(Error::Remote {
                code: code.into(),
                message: THEIR_WORDS.into(),
                stacktrace: None,
            }),
        }
    }
}

/// Gives out the value only once it is told to.
#[derive(Default)]
struct Held {
    times: std::sync::atomic::AtomicUsize,
    asked: tokio::sync::Notify,
    go_on: tokio::sync::Notify,
}

#[async_trait]
impl CallFwd for Held {
    async fn call(&self, _function_id: &str, _payload: Value) -> Result<Value, Error> {
        self.times.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.asked.notify_one();
        self.go_on.notified().await;
        Ok(json!({ "name": "MADE_UP", "value": VALUE, "once": true }))
    }
}

fn config() -> ShellConfig {
    let mut cfg = ShellConfig {
        denylist_patterns: vec!["made_up_denied".into()],
        max_timeout_ms: 10_000,
        default_timeout_ms: 10_000,
        max_output_bytes: 4096,
        ..Default::default()
    };
    cfg.compile_denylist().unwrap();
    cfg
}

fn iii() -> IIIClient {
    IIIClient::new("ws://stub-not-connected:0")
}

async fn run_with(
    cfg: ShellConfig,
    secrets: &Secrets,
    request: Value,
) -> Result<ExecResponse, Error> {
    let request: ExecRequest = serde_json::from_value(request).unwrap();
    exec::handle_with(Arc::new(cfg), iii(), secrets, request).await
}

async fn run(secrets: &Secrets, request: Value) -> Result<ExecResponse, Error> {
    run_with(config(), secrets, request).await
}

async fn start(secrets: &dyn CallFwd, request: Value) -> Result<String, String> {
    let request: ExecBgRequest = serde_json::from_value(request).unwrap();
    exec_bg::handle_with(Arc::new(config()), iii(), secrets, request)
        .await
        .map(|started| started.job_id)
}

/// `sh -c script` with the value as `TOKEN`.
fn script(script: &str) -> Value {
    with_once(json!({ "command": "sh", "args": ["-c", script] }))
}

fn touch(marker: &Path, secret_env: Value) -> Value {
    json!({ "command": "touch", "args": [marker], "cwd": "/", "secret_env": secret_env })
}

/// A call with a secret, `true` in `/` where `changes` say nothing else.
fn with_once(changes: Value) -> Value {
    let mut request = json!({
        "command": "true", "args": [], "cwd": "/", "secret_env": { "TOKEN": ONCE },
    });
    for (field, value) in changes.as_object().unwrap() {
        request[field.as_str()] = value.clone();
    }
    request
}

/// The job's record once `ready` holds.
async fn record_when(id: &str, ready: impl Fn(&jobs::JobHandle) -> bool) -> JobRecord {
    let handle = jobs::get(id).await.expect("the job exists");
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            {
                let job = handle.lock().await;
                if ready(&job) {
                    return job.record.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the job gets there")
}

async fn forget(id: &str) {
    jobs::JOBS.map.lock().await.remove(id);
}

#[tokio::test]
async fn the_program_gets_the_value_and_the_caller_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let seen = dir.path().join("seen");
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let out = run(
        &secrets,
        json!({
            "command": "sh",
            "args": [
                "-c",
                "printf %s \"$TOKEN\" > \"$1\"; echo \"out $TOKEN\"; echo \"err $TOKEN\" >&2",
                "sh",
                seen,
            ],
            "cwd": "/",
            "secret_env": { "TOKEN": ONCE },
        }),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read_to_string(seen).unwrap(), VALUE);
    assert_eq!(out.stdout, "out [TOKEN]\n");
    assert_eq!(out.stderr, "err [TOKEN]\n");
    assert_eq!(out.exit_code, Some(0));
}

// Prevents: a failed command that doesn't say which credential it lacked, or
// names a call that wasn't the one that ran.
#[tokio::test]
async fn an_agents_failed_command_names_the_secret_it_lacks() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let says = "echo 'SHOP_TOKEN is not set'; printf oops >&2; exit 2";
    let agents = |changes: Value| {
        let mut call = json!({
            "command": "sh", "args": ["-c", says], "cwd": "/",
            "fs_scope": { "root": "/", "boundary": "configured_roots" },
        });
        for (key, value) in changes.as_object().unwrap() {
            call[key] = value.clone();
        }
        call
    };
    let out = run(&secrets, agents(json!({}))).await.unwrap();
    assert_eq!(out.stdout, "SHOP_TOKEN is not set\n");
    assert_eq!(out.stderr, "oops");
    let missing = serde_json::to_value(out.missing_secrets).unwrap();
    assert_eq!(
        missing,
        json!({ "names": ["SHOP_TOKEN"], "command": "sh", "args": ["-c", says], "cwd": "/" })
    );
    // Without a folder of its own it ran in the chat's, which the card names.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let scope = json!({ "root": root, "boundary": "configured_roots" });
    let out = run(&secrets, agents(json!({ "cwd": null, "fs_scope": scope })))
        .await
        .unwrap();
    assert_eq!(out.missing_secrets.unwrap().cwd, root.to_str().unwrap());
    // Not an agent, or a call the card can't be for.
    for changes in [
        json!({ "fs_scope": null }),
        json!({ "env": { "SHOP": "pears" } }),
        json!({ "stdin": "yes" }),
        json!({ "secret_env": { "TOKEN": ONCE }, "args": ["-c", says] }),
        json!({ "args": ["-c", "echo 'SHOP_TOKEN is not set'; printf oops >&2"] }),
    ] {
        let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
        let out = run(&secrets, agents(changes.clone())).await.unwrap();
        assert_eq!(out.missing_secrets, None, "{changes}");
        let sent = serde_json::to_value(out).unwrap();
        assert!(sent.get("missing_secrets").is_none(), "{sent}");
    }
}

#[tokio::test]
async fn a_secret_is_asked_for_with_what_the_call_says() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE)), (OTHER, Ok(VALUE))]);
    let request = json!({
        "command": "true",
        "args": ["a b", ""],
        "cwd": "/tmp/../tmp",
        "secret_env": { "A": ONCE, "B": OTHER },
    });
    run(&secrets, request.clone()).await.unwrap();
    let id = start(&secrets, request).await.unwrap();
    record_when(&id, |job| job.finalized).await;
    forget(&id).await;
    let identity = |var: &str| {
        json!({
            "command": "true",
            "args": ["a b", ""],
            "cwd": "/tmp/../tmp",
            "var": var,
        })
    };
    let expected = [
        json!({ "ref": ONCE, "for": identity("A") }),
        json!({ "ref": OTHER, "for": identity("B") }),
    ];
    let calls = secrets.calls();
    assert_eq!(calls.len(), 4);
    for (index, (function_id, payload)) in calls.iter().enumerate() {
        assert_eq!(function_id, "secrets::resolve");
        assert_eq!(payload, &expected[index % 2]);
    }
}

#[tokio::test]
async fn a_refused_call_reads_no_secret() {
    let sandbox = json!({ "kind": "sandbox", "sandbox_id": uuid::Uuid::nil() });
    let secret_env =
        |name: &str, reference: &str| json!({ "secret_env": { "TOKEN": ONCE, name: reference } });
    for (changes, reason) in [
        (json!({ "args": ["made_up_denied"] }), "denylist"),
        (json!({ "command": "echo 'open", "args": null }), "argv"),
        (json!({ "command": "", "args": null }), "empty command"),
        (json!({ "cwd": "/no/such/dir" }), "/no/such/dir"),
        (json!({ "env": { "PATH": "/x" } }), "PATH"),
        (json!({ "env": { "A": "b" } }), "env and stdin"),
        (json!({ "env": { "TOKEN": "x" } }), "env and stdin"),
        (json!({ "stdin": "x" }), "env and stdin"),
        (json!({ "args": null }), "needs args"),
        (json!({ "cwd": null }), "needs cwd"),
        (json!({ "cwd": "tmp" }), "absolute"),
        (json!({ "target": sandbox }), "host only"),
        (secret_env("LD_PRELOAD", OTHER), "LD_PRELOAD"),
        (secret_env("HTTPS_PROXY", OTHER), "HTTPS_PROXY"),
        // It ends like a credential's name: whoever lets it through, it stops here.
        (secret_env("GIT_CONFIG_KEY", OTHER), "GIT_CONFIG_KEY"),
        (secret_env("SECOND", ONCE), "the same secret"),
        (secret_env("SECOND", "made-up-plain"), "is not a secret"),
    ] {
        let secrets = Secrets::new(&[(ONCE, Ok(VALUE)), (OTHER, Ok(VALUE))]);
        let request = with_once(changes);
        let exec = run(&secrets, request.clone()).await.unwrap_err();
        let exec_bg = start(&secrets, request).await.unwrap_err();
        for error in [exec.to_string(), exec_bg] {
            assert!(error.contains(reason), "{reason}: {error}");
            assert!(!error.contains("made-up-plain"), "{error}");
        }
        assert!(secrets.calls().is_empty(), "{reason}");
    }
}

#[tokio::test]
async fn only_a_secret_entered_for_the_command_can_be_used() {
    let secrets = Secrets::new(&[]);
    let saved = json!({ "TOKEN": "secret://MADE_UP" });
    for request in [
        with_once(json!({ "secret_env": saved })),
        json!({ "command": "true", "secret_env": saved }),
    ] {
        let exec = run(&secrets, request.clone()).await.unwrap_err();
        let exec_bg = start(&secrets, request).await.unwrap_err();
        for error in [exec.to_string(), exec_bg] {
            assert!(
                error.contains("the user entered for this command"),
                "{error}"
            );
            assert!(error.contains("harness::ask::secret"), "{error}");
        }
    }
    assert!(secrets.calls().is_empty());
}

#[tokio::test]
async fn a_job_that_cannot_start_reads_no_secret() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let id = format!("secret-{}", uuid::Uuid::new_v4());
    let request = with_once(json!({ "job_id": id }));
    start(&secrets, request.clone()).await.unwrap();
    let error = start(&secrets, request).await.unwrap_err();
    record_when(&id, |job| job.finalized).await;
    forget(&id).await;
    assert!(error.contains("already exists"), "{error}");
    assert_eq!(secrets.calls().len(), 1);
}

#[tokio::test]
async fn of_two_jobs_with_one_id_only_one_reads_the_secret() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let id = format!("secret-{}", uuid::Uuid::new_v4());
    let request = with_once(json!({ "job_id": id }));
    let (first, second) = tokio::join!(
        start(&secrets, request.clone()),
        start(&secrets, request.clone()),
    );
    record_when(&id, |job| job.finalized).await;
    forget(&id).await;
    let refused = first.and(second).unwrap_err();
    assert!(refused.contains("already exists"), "{refused}");
    assert_eq!(secrets.asked(), [ONCE]);

    // A secret that can't be read gives the ID back.
    let used = Secrets::new(&[(ONCE, Err("SECRET_USED"))]);
    let error = start(&used, request.clone()).await.unwrap_err();
    assert!(error.starts_with("S223"), "{error}");
    start(&secrets, request).await.unwrap();
    record_when(&id, |job| job.finalized).await;
    forget(&id).await;
}

#[tokio::test]
async fn a_job_stopped_while_its_secret_is_read_does_not_start() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    for by_session in [true, false] {
        let id = format!("secret-{}", uuid::Uuid::new_v4());
        let session = format!("session-{id}");
        let mut request = touch(&marker, json!({ "TOKEN": ONCE, "TOKEN_2": OTHER }));
        request["job_id"] = json!(id);
        request["session_id"] = json!(session);
        let stop = |sessions: &[&str]| {
            kill::handle_session(KillSessionJobsRequest {
                session_ids: sessions.iter().map(|s| s.to_string()).collect(),
            })
        };
        let secrets = Held::default();
        let stopping = async {
            secrets.asked.notified().await;
            assert!(stop(&["made-up-other"]).await.killed.is_empty());
            if by_session {
                assert_eq!(stop(&[session.as_str()]).await.killed, [id.as_str()]);
            } else {
                let job_id = id.clone();
                let stopped = kill::handle(KillRequest { job_id }).await.unwrap();
                assert!(stopped.killed);
                assert_eq!(stopped.status, JobStatus::Killed);
                assert_eq!(stopped.reason.as_deref(), Some("stopped before it started"));
            }
            secrets.go_on.notify_one();
        };
        let both = async { tokio::join!(start(&secrets, request.clone()), stopping) };
        let (started, ()) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("nothing is read after the stop");
        let answer = started.unwrap_err();
        assert!(answer.contains("stopped before the command"), "{answer}");
        assert!(answer.contains("used up"), "{answer}");
        assert_eq!(secrets.times.into_inner(), 1, "the second one still waits");
        assert!(jobs::get(&id).await.is_none());
        assert!(!marker.exists());

        // The ID is free again, and the stop is forgotten.
        let secrets = Secrets::new(&[(ONCE, Ok(VALUE)), (OTHER, Ok(VALUE))]);
        start(&secrets, request).await.unwrap();
        record_when(&id, |job| job.finalized).await;
        forget(&id).await;
        std::fs::remove_file(&marker).unwrap();
    }
}

#[tokio::test]
async fn one_secret_that_cannot_be_read_stops_the_command() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let both = json!({ "FIRST": ONCE, "TOKEN": OTHER });
    for (code, words) in [
        ("SECRET_NOT_FOUND", "too old"),
        ("SECRET_FORBIDDEN", "command or variable"),
        ("SECRET_USED", "is read once"),
        ("SECRET_EXPIRED", "its time is up"),
        ("INVALID_REQUEST", "too old"),
        ("KEY_UNAVAILABLE", "can't open its store"),
    ] {
        let secrets = Secrets::new(&[(ONCE, Ok(VALUE)), (OTHER, Err(code))]);
        let Error::Remote {
            code: ours,
            message,
            ..
        } = run(&secrets, touch(&marker, both.clone()))
            .await
            .unwrap_err()
        else {
            panic!("a coded error");
        };
        assert_eq!(ours, "S223");
        let background = start(&secrets, touch(&marker, both.clone()))
            .await
            .unwrap_err();
        assert_eq!(background, format!("S223: {message}"));
        for part in [OTHER, "TOKEN", words, code, "did not run"] {
            assert!(message.contains(part), "{part}: {message}");
        }
        for kept_back in [VALUE, THEIR_WORDS] {
            assert!(!message.contains(kept_back), "{message}");
        }
    }
    assert!(!marker.exists());
}

#[tokio::test]
async fn without_a_secrets_worker_nothing_runs() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let request = touch(&marker, json!({ "TOKEN": ONCE }));
    let gone = Secrets::new(&[(ONCE, Err("function_not_found"))]);
    let error = run(&gone, request.clone()).await.unwrap_err().to_string();
    assert!(error.contains("worker is not running"), "{error}");
    // A code nobody here knows is not passed on either.
    let strange = Secrets::new(&[(ONCE, Err("made-up code"))]);
    let error = run(&strange, request).await.unwrap_err().to_string();
    assert!(!error.contains("made-up code"), "{error}");
    let empty = Secrets::new(&[(ONCE, Ok(""))]);
    let error = run(&empty, touch(&marker, json!({ "TOKEN": ONCE })))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("without a value"), "{error}");
    assert!(!marker.exists());
}

#[tokio::test]
async fn a_secret_read_before_a_failure_is_named_as_used_up() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE)), (OTHER, Err("SECRET_EXPIRED"))]);
    let request = with_once(json!({ "secret_env": { "A": ONCE, "B": OTHER } }));
    let error = run(&secrets, request).await.unwrap_err().to_string();
    assert!(error.contains("read before it is used up"), "{error}");
}

#[tokio::test]
async fn encoded_output_is_scrubbed_too() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let encode = "printf 'u:%s' \"$TOKEN\" | base64";
    let out = run(&secrets, script(encode)).await.unwrap();
    assert!(out.stdout.contains("[TOKEN]"), "{}", out.stdout);
    let left = out.stdout.replace("[TOKEN]", "");
    assert!(left.trim().len() <= 8, "{}", out.stdout);
}

#[tokio::test]
async fn the_output_limit_cuts_after_the_scrubbing() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let mut cfg = config();
    cfg.max_output_bytes = 10;
    let print = script("printf 'aaaaaaa%s' \"$TOKEN\"");
    let out = run_with(cfg, &secrets, print).await.unwrap();
    assert_eq!(out.stdout, "aaaaaaa[TO");
    assert!(out.stdout_truncated);
}

/// Prints the value in two writes with a pause between them.
const IN_TWO: &str = "head=${TOKEN%?????????}; printf %s \"$head\"; sleep 0.3; \
                      printf '%s end' \"${TOKEN#\"$head\"}\"";

#[tokio::test]
async fn a_value_written_in_two_pieces_is_scrubbed() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let out = run(&secrets, script(IN_TWO)).await.unwrap();
    assert_eq!(out.stdout, "[TOKEN] end");
}

#[tokio::test]
async fn a_command_killed_inside_a_value_leaves_no_beginning() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let mut request = script("printf %s \"${TOKEN%?????????}\"; exec sleep 30");
    request["timeout_ms"] = json!(1_000);
    let out = run(&secrets, request).await.unwrap();
    assert!(out.timed_out);
    assert_eq!(out.stdout, "[TOKEN]");
}

#[tokio::test]
async fn a_job_shows_no_value_while_it_runs_or_after() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let go = tempfile::tempdir().unwrap();
    let wait = "echo \"out $TOKEN\"; echo \"err $TOKEN\" >&2; \
                while [ ! -e \"$1/go\" ]; do sleep 0.05; done; echo \"last $TOKEN\"";
    let id = start(
        &secrets,
        json!({
            "command": "sh",
            "args": ["-c", wait, "sh", go.path()],
            "cwd": "/",
            "secret_env": { "TOKEN": ONCE },
        }),
    )
    .await
    .unwrap();
    let running = record_when(&id, |job| {
        !job.record.stdout.is_empty() && !job.record.stderr.is_empty()
    })
    .await;
    std::fs::write(go.path().join("go"), "").unwrap();
    let ended = record_when(&id, |job| job.finalized).await;
    forget(&id).await;
    assert_eq!(running.stdout, "out [TOKEN]\n");
    assert_eq!(running.stderr, "err [TOKEN]\n");
    assert_eq!(ended.stdout, "out [TOKEN]\nlast [TOKEN]\n");
    assert_eq!(ended.stderr, "err [TOKEN]\n");
    // The whole record, which `shell::status` returns.
    assert!(!serde_json::to_string(&ended).unwrap().contains(VALUE));
}

/// What the person's Chat reads of the job, the whole output so far.
async fn in_the_chat(id: &str) -> String {
    let session_ids = vec!["s_made_up".to_string()];
    let request = json!({ "session_ids": session_ids, "id": id, "after": 0 });
    let answer = background::read(serde_json::from_value(request).unwrap()).await;
    answer.unwrap().text
}

// Prevents: a value in the output that the person's Chat shows of a job, also in what a
// program writes that the command left running and that outlives the agent's job.
#[tokio::test]
async fn the_persons_chat_shows_no_value_either() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let go = tempfile::tempdir().unwrap();
    let leave = "(while [ ! -e \"$1/go\" ]; do sleep 0.05; done; echo \"later $TOKEN\") & \
                 echo \"up $TOKEN\"; echo \"err $TOKEN\" >&2";
    let request = with_once(json!({
        "command": "sh", "args": ["-c", leave, "sh", go.path()], "session_id": "s_made_up",
    }));
    let request: ExecBgRequest = serde_json::from_value(request).unwrap();
    let harness = json!({ "__harness_session": "s_made_up" });
    let request = exec_bg::vouched(request, Some(&harness));
    let started = exec_bg::handle_with(Arc::new(config()), iii(), &secrets, request);
    let id = started.await.unwrap().job_id;
    // The command has ended, and the job with it, after a while for its output.
    let ended = record_when(&id, |job| job.finalized).await;
    let first = in_the_chat(&id).await;
    std::fs::write(go.path().join("go"), "").unwrap();
    let whole = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let text = in_the_chat(&id).await;
            if text.contains("later") && text.ends_with('\n') {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    let whole = whole.await.expect("what was left running writes on");
    forget(&id).await;
    assert_eq!(ended.stdout, "up [TOKEN]\n");
    assert!(first.contains("up [TOKEN]\n"), "{first}");
    assert!(first.contains("err [TOKEN]\n"), "{first}");
    assert_eq!(whole, format!("{first}later [TOKEN]\n"));
}

#[tokio::test]
async fn a_job_that_writes_a_value_in_two_pieces_is_scrubbed() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let id = start(&secrets, script(IN_TWO)).await.unwrap();
    let ended = record_when(&id, |job| job.finalized).await;
    forget(&id).await;
    assert_eq!(ended.stdout, "[TOKEN] end");
}

/// What a command without a secret prints when it echoes `value`, from
/// `shell::exec` and as a job.
async fn echoed(value: &str) -> [String; 2] {
    let secrets = Secrets::new(&[]);
    let request = json!({ "command": "echo", "args": [value] });
    let exec = run(&secrets, request.clone()).await.unwrap().stdout;
    let id = start(&secrets, request).await.unwrap();
    let job = record_when(&id, |job| job.finalized).await;
    forget(&id).await;
    [exec, job.stdout]
}

/// Waits until a command can print `value` again.
async fn printable_again(value: &str) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while echoed(value).await != [format!("{value}\n"), format!("{value}\n")] {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the value is let go");
}

#[tokio::test]
async fn no_other_command_shows_a_value_while_its_program_runs() {
    const RUNNING: &str = "rv_8Kq2-Tz51+mXe";
    let dir = tempfile::tempdir().unwrap();
    let secrets = Secrets::new(&[(ONCE, Ok(RUNNING))]);
    let request = with_once(json!({
        "command": "sh",
        "args": ["-c", UNTIL_GO, "sh", dir.path()],
        "secret_env": { "RUNNING": ONCE },
    }));
    let id = start(&secrets, request).await.unwrap();
    record_when(&id, |job| !job.record.stdout.is_empty()).await;
    assert_eq!(echoed(RUNNING).await, ["[RUNNING]\n", "[RUNNING]\n"]);

    std::fs::write(dir.path().join("go"), "").unwrap();
    record_when(&id, |job| job.finalized).await;
    forget(&id).await;
    // Afterwards it's a text like any other.
    printable_again(RUNNING).await;
}

/// `echo up` and wait for the file `go` in `$1`.
const UNTIL_GO: &str = "echo up; while [ ! -e \"$1/go\" ]; do sleep 0.05; done";

#[tokio::test]
async fn an_open_value_goes_only_from_the_commands_own_output() {
    const HIDDEN: &str = "hv_6Lp3-Rk28+wZs";
    // No form of it begins with a `p`: `p` and a line break would be held back,
    // and the test waits for them.
    const USER: &str = "kim.made-up";
    let dir = tempfile::tempdir().unwrap();
    let secrets = Secrets::new(&[(OPEN, Ok(USER)), (ONCE, Ok(HIDDEN))]);
    let script = format!("echo \"$DB_USER $DB_PASSWORD\"; {UNTIL_GO}");
    let request = with_once(json!({
        "command": "sh",
        "args": ["-c", script, "sh", dir.path()],
        "secret_env": { "DB_USER": OPEN, "DB_PASSWORD": ONCE },
    }));
    let id = start(&secrets, request).await.unwrap();
    let running = record_when(&id, |job| job.record.stdout.ends_with("up\n")).await;
    let home = format!("/Users/{USER}");
    let elsewhere = echoed(&home).await;
    let hidden = echoed(HIDDEN).await;
    std::fs::write(dir.path().join("go"), "").unwrap();
    record_when(&id, |job| job.finalized).await;
    forget(&id).await;
    assert_eq!(running.stdout, "[DB_USER] [DB_PASSWORD]\nup\n");
    assert_eq!(elsewhere, [format!("{home}\n"), format!("{home}\n")]);
    assert_eq!(hidden, ["[DB_PASSWORD]\n", "[DB_PASSWORD]\n"]);
}

#[tokio::test]
async fn another_commands_output_keeps_the_beginning_of_a_value() {
    const WHOLE: &str = "bv_9Gh5-Xn63+cJt";
    let beginning = &WHOLE[..WHOLE.len() - 1];
    let dir = tempfile::tempdir().unwrap();
    let secrets = Secrets::new(&[(ONCE, Ok(WHOLE))]);
    let request = with_once(json!({
        "command": "sh", "args": ["-c", UNTIL_GO, "sh", dir.path()],
    }));
    let holder = start(&secrets, request).await.unwrap();
    record_when(&holder, |job| !job.record.stdout.is_empty()).await;

    let print = json!({ "command": "printf", "args": ["%s", beginning] });
    let printed = run(&secrets, print).await.unwrap().stdout;
    let wait = "printf %s \"$2\"; while [ ! -e \"$1/go\" ]; do sleep 0.05; done";
    let print = json!({
        "command": "sh", "args": ["-c", wait, "sh", dir.path(), beginning],
    });
    let id = start(&secrets, print).await.unwrap();
    let running = record_when(&id, |job| !job.record.stdout.is_empty()).await;
    std::fs::write(dir.path().join("go"), "").unwrap();
    let ended = record_when(&id, |job| job.finalized).await;
    record_when(&holder, |job| job.finalized).await;
    forget(&id).await;
    forget(&holder).await;
    assert_eq!(printed, beginning);
    assert_eq!(running.stdout, beginning);
    assert_eq!(ended.stdout, beginning);
}

#[tokio::test]
async fn a_program_left_behind_keeps_its_value_out_of_the_output() {
    const LEFT: &str = "lv_3Dn7-Pw94+qYu";
    let dir = tempfile::tempdir().unwrap();
    let secrets = Secrets::new(&[(ONCE, Ok(LEFT))]);
    let leave = "(while [ ! -e \"$1/go\" ]; do sleep 0.05; done) >/dev/null 2>&1 &";
    let request = with_once(json!({
        "command": "sh",
        "args": ["-c", leave, "sh", dir.path()],
        "secret_env": { "LEFT": ONCE },
    }));
    assert_eq!(run(&secrets, request).await.unwrap().exit_code, Some(0));
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(echoed(LEFT).await, ["[LEFT]\n", "[LEFT]\n"]);
    std::fs::write(dir.path().join("go"), "").unwrap();
    printable_again(LEFT).await;
}

#[tokio::test]
async fn a_saved_secret_is_not_taken_for_one_of_one_use() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let secrets = Secrets::new(&[(SAVED, Ok(VALUE))]);
    let error = run(&secrets, touch(&marker, json!({ "TOKEN": SAVED })))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("one use") && !error.contains(VALUE),
        "{error}"
    );
    assert!(!marker.exists());
}

#[tokio::test]
async fn a_program_with_a_secret_leaves_no_core_dump() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let limits = "ulimit -S -c; ulimit -H -c";
    let out = run(&secrets, script(limits)).await.unwrap();
    assert_eq!(out.stdout, "0\n0\n");
    let id = start(&secrets, script(limits)).await.unwrap();
    let job = record_when(&id, |job| job.finalized).await;
    forget(&id).await;
    assert_eq!(job.stdout, "0\n0\n");
}

#[tokio::test]
async fn a_program_that_does_not_start_shows_no_value() {
    let secrets = Secrets::new(&[(ONCE, Ok(VALUE))]);
    let request = with_once(json!({ "command": "/no/such/program" }));
    let error = run(&secrets, request.clone()).await.unwrap_err();
    assert!(!error.to_string().contains(VALUE), "{error}");
    let error = start(&secrets, request).await.unwrap_err();
    assert!(!error.contains(VALUE), "{error}");
}

#[test]
fn a_malformed_field_is_refused_without_quoting_it() {
    for field in [
        json!("made-up-value"),
        json!(["made-up-value"]),
        json!({ "TOKEN": ["made-up-value"] }),
        json!({ "TOKEN": 123_456_789 }),
    ] {
        let request = json!({ "command": "true", "secret_env": field });
        let exec = serde_json::from_value::<ExecRequest>(request.clone())
            .unwrap_err()
            .to_string();
        let exec_bg = serde_json::from_value::<ExecBgRequest>(request)
            .unwrap_err()
            .to_string();
        for error in [exec, exec_bg] {
            assert!(error.contains("secret_env"), "{error}");
            assert!(!error.contains("made-up-value"), "{error}");
            assert!(!error.contains("123456789"), "{error}");
        }
    }
}

#[test]
fn both_schemas_offer_the_field() {
    let exec = serde_json::to_value(schemars::schema_for!(ExecRequest)).unwrap();
    let exec_bg = serde_json::to_value(schemars::schema_for!(ExecBgRequest)).unwrap();
    for schema in [exec, exec_bg] {
        let field = &schema["properties"]["secret_env"];
        assert_eq!(field["type"], json!(["object", "null"]));
        assert_eq!(field["additionalProperties"]["type"], "string");
        assert_eq!(schema["required"], json!(["command"]));
    }
}
